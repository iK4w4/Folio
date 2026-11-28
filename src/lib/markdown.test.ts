import { describe, it, expect } from 'vitest';
import { Marked } from 'marked';
import { markedHighlight } from 'marked-highlight';
import { gfmHeadingId } from 'marked-gfm-heading-id';
import hljs from 'highlight.js/lib/common';
import { sanitizeMarkdownHtml, renderMarkdown, findTaskCheckbox } from './markdown';

// Ported from sanitize.test.ts (the old hand-rolled sanitizer suite in
// utils.ts) to the DOMPurify-based implementation: the preview renders
// marked output through innerHTML, so this policy is the only thing
// between a note's raw HTML and the webview. Hostile markup must never
// survive; the allowances the revamp added (hljs classes, heading ids,
// ol start, table align, data-line) are pinned too.

const noResolve = (src: string) => src;

describe('sanitizeMarkdownHtml (DOMPurify policy)', () => {
  it('keeps safe markdown HTML untouched', () => {
    expect(sanitizeMarkdownHtml('<p>Hello <strong>world</strong></p>')).toBe(
      '<p>Hello <strong>world</strong></p>',
    );
    expect(sanitizeMarkdownHtml('<h2>Title</h2><ul><li>one</li></ul>')).toBe(
      '<h2>Title</h2><ul><li>one</li></ul>',
    );
  });

  it('drops script, style and iframe with their contents', () => {
    expect(sanitizeMarkdownHtml('<p>a</p><script>alert(1)</script>')).toBe('<p>a</p>');
    expect(sanitizeMarkdownHtml('<style>body{display:none}</style><p>x</p>')).toBe('<p>x</p>');
    expect(sanitizeMarkdownHtml('<iframe src="https://evil.example"></iframe>')).toBe('');
  });

  it('drops svg and math with their contents', () => {
    expect(sanitizeMarkdownHtml('<svg><a href="https://x"><text>hi</text></a></svg>')).toBe('');
    expect(sanitizeMarkdownHtml('<math><mi>x</mi></math>')).toBe('');
  });

  it('drops forms and form controls with their contents', () => {
    expect(sanitizeMarkdownHtml('<form action="https://evil.example"><p>fake</p></form>')).toBe('');
    expect(sanitizeMarkdownHtml('<input type="text" value="x">')).toBe('');
    expect(sanitizeMarkdownHtml('<button>Click</button>')).toBe('');
  });

  it('unwraps unknown tags but keeps their text', () => {
    expect(sanitizeMarkdownHtml('<div>keep <section>this</section></div>')).toBe('keep this');
  });

  it('strips event handlers, styles and other attributes', () => {
    expect(sanitizeMarkdownHtml('<p onclick="evil()" style="color:red">x</p>')).toBe('<p>x</p>');
    expect(sanitizeMarkdownHtml('<strong onmouseover="evil()">y</strong>')).toBe('<strong>y</strong>');
  });

  it('removes javascript: hrefs, plain and entity-encoded', () => {
    const plain = sanitizeMarkdownHtml('<a href="javascript:alert(1)">x</a>');
    expect(plain).not.toContain('javascript:');
    expect(plain).toContain('rel="noopener noreferrer"');
    const encoded = sanitizeMarkdownHtml('<a href="java&#115;cript:alert(1)">x</a>');
    expect(encoded).not.toContain('javascript:');
    expect(encoded).not.toContain('href="java');
    const mixed = sanitizeMarkdownHtml('<a href="JaVaScRiPt:alert(1)">x</a>');
    expect(mixed.toLowerCase()).not.toContain('javascript:');
  });

  it('removes other dangerous schemes from hrefs', () => {
    expect(sanitizeMarkdownHtml('<a href="data:text/html;base64,PHNjcmlwdD4=">x</a>')).not.toContain('data:');
    expect(sanitizeMarkdownHtml('<a href="vbscript:msgbox(1)">x</a>')).not.toContain('vbscript:');
  });

  it('keeps https, http, mailto, tel and anchor hrefs, adding rel', () => {
    expect(sanitizeMarkdownHtml('<a href="https://example.com">x</a>')).toBe(
      '<a href="https://example.com" rel="noopener noreferrer">x</a>',
    );
    expect(sanitizeMarkdownHtml('<a href="mailto:a@b.c">m</a>')).toContain('href="mailto:a@b.c"');
    expect(sanitizeMarkdownHtml('<a href="tel:+123">t</a>')).toContain('href="tel:+123"');
    expect(sanitizeMarkdownHtml('<a href="#part">a</a>')).toContain('href="#part"');
  });

  it('drops remote images entirely (offline: no tracking pixels)', () => {
    expect(sanitizeMarkdownHtml('<p>a</p><img src="https://evil.example/x.png" alt="x">')).toBe('<p>a</p>');
    expect(sanitizeMarkdownHtml('<img src="//evil.example/x.png">')).toBe('');
  });

  it('keeps raster data: images, drops svg and html data URIs', () => {
    expect(sanitizeMarkdownHtml('<img src="data:image/png;base64,iVBOR" alt="dot">')).toContain(
      'src="data:image/png;base64,iVBOR"',
    );
    expect(sanitizeMarkdownHtml('<img src="data:image/svg+xml;base64,PHN2Zz4=">')).toBe('');
    expect(sanitizeMarkdownHtml('<img src="data:text/html;base64,PHNjcmlwdD4=">')).toBe('');
  });

  it('turns a marked task checkbox into a live indexed checkbox', () => {
    const out = sanitizeMarkdownHtml('<ul><li><input type="checkbox" disabled> todo</li></ul>');
    expect(out).toContain('<input type="checkbox" data-task="0">');
    expect(out).toContain('todo');
    const checked = sanitizeMarkdownHtml('<input type="checkbox" disabled checked>');
    expect(checked).toContain('data-task="0"');
    expect(checked).toContain('checked');
    expect(checked).not.toContain('disabled');
  });

  it('drops checkboxes that are not marked task items', () => {
    expect(sanitizeMarkdownHtml('<input type="checkbox">')).toBe('');
  });

  it('escapes text nodes', () => {
    expect(sanitizeMarkdownHtml('<p>1 < 2 & 3</p>')).toBe('<p>1 &lt; 2 &amp; 3</p>');
  });

  it('drops comments', () => {
    expect(sanitizeMarkdownHtml('<p>a</p><!-- secret -->')).toBe('<p>a</p>');
  });

  it('returns an empty string for empty input', () => {
    expect(sanitizeMarkdownHtml('')).toBe('');
  });

  it('allows only the revamp attribute allowances', () => {
    // hljs / language classes on code and span survive; other classes die.
    expect(sanitizeMarkdownHtml('<code class="hljs language-js">x</code>')).toContain('class="hljs language-js"');
    expect(sanitizeMarkdownHtml('<span class="hljs-keyword">k</span>')).toContain('class="hljs-keyword"');
    expect(sanitizeMarkdownHtml('<code class="evil">x</code>')).not.toContain('class');
    expect(sanitizeMarkdownHtml('<p class="hljs">x</p>')).not.toContain('class');
    // heading ids survive; ids elsewhere die.
    expect(sanitizeMarkdownHtml('<h2 id="part">t</h2>')).toContain('id="part"');
    expect(sanitizeMarkdownHtml('<p id="x">t</p>')).not.toContain('id=');
    // ol start and table align survive.
    expect(sanitizeMarkdownHtml('<ol start="3"><li>x</li></ol>')).toContain('start="3"');
    expect(sanitizeMarkdownHtml('<table><tr><td align="center">x</td></tr></table>')).toContain('align="center"');
    expect(sanitizeMarkdownHtml('<table><tr><td align="evil">x</td></tr></table>')).not.toContain('align');
    // u/sub/sup/kbd/mark are allowed tags now.
    expect(sanitizeMarkdownHtml('<p><u>u</u> <sub>s</sub> <sup>p</sup> <kbd>k</kbd> <mark>m</mark></p>')).toContain('<mark>m</mark>');
  });
});

describe('renderMarkdown', () => {
  it('renders GFM with heading ids and no <br> for soft newlines', () => {
    const html = renderMarkdown('# Hello World\n\nline one\nline two', { resolveImage: noResolve });
    expect(html).toContain('id="hello-world"');
    expect(html).not.toContain('<br>');
  });

  it('highlights fenced code with hljs classes', () => {
    const html = renderMarkdown('```js\nconst x = 1;\n```', { resolveImage: noResolve });
    expect(html).toContain('hljs');
    expect(html).toContain('language-js');
  });

  it('stamps data-line anchors on block elements', () => {
    const html = renderMarkdown('first para\n\nsecond para', { resolveImage: noResolve });
    expect(html).toContain('data-line="1"');
    expect(html).toContain('data-line="3"');
  });

  it('strips YAML front matter before parsing', () => {
    const html = renderMarkdown('---\ntitle: Test\n---\n\n# Real heading', { resolveImage: noResolve });
    expect(html).toContain('Real heading');
    expect(html).not.toContain('title: Test');
  });

  it('does not strip a --- pair around ordinary prose', () => {
    // A horizontal-rule pair around a paragraph is body text, not
    // metadata: the block's lines are not key-shaped, so nothing is
    // stripped and the prose survives.
    const html = renderMarkdown('---\njust some prose\n---\n\nafter', { resolveImage: noResolve });
    expect(html).toContain('just some prose');
    expect(html).toContain('after');
  });

  it('strips an empty --- block', () => {
    const html = renderMarkdown('---\n\n---\n\nbody text', { resolveImage: noResolve });
    expect(html).toContain('body text');
  });

  it('keeps the paragraph anchor when raw HTML sits between blocks', () => {
    // The raw <p> is produced by an html token: it must be SKIPPED by
    // the stamping pass, not consume the paragraph's line.
    const html = renderMarkdown('# Title\n\n<p>raw para</p>\n\nreal para', {
      resolveImage: noResolve,
    });
    expect(html).toMatch(/<h1[^>]*data-line="1"/);
    expect(html).toContain('<p>raw para</p>');
    expect(html).toContain('<p data-line="5">real para</p>');
  });

  it('rewrites relative image srcs through the resolver and keeps them', () => {
    const html = renderMarkdown('![alt](pic.png)', {
      resolveImage: (src) => `asset://localhost/Notes/${src}`,
    });
    expect(html).toContain('src="asset://localhost/Notes/pic.png"');
  });

  it('drops remote images even after rendering', () => {
    const html = renderMarkdown('![x](https://evil.example/x.png)', { resolveImage: noResolve });
    expect(html).not.toContain('evil.example');
  });

  it('renders task lists with live indexed checkboxes', () => {
    const html = renderMarkdown('- [ ] one\n- [x] two', { resolveImage: noResolve });
    expect(html).toContain('data-task="0"');
    expect(html).toContain('data-task="1"');
    expect(html).toContain('checked');
  });

  it('never stamps a raw author HTML checkbox as a task', () => {
    // A hand-written <input type="checkbox" disabled> looks exactly
    // like marked's own task checkbox in the rendered HTML. It must
    // not survive the render at all — otherwise it would take a
    // data-task index and every real task after it would flip the
    // wrong source line.
    const html = renderMarkdown('- [ ] real\n\n<input type="checkbox" disabled> fake', {
      resolveImage: noResolve,
    });
    expect(html.match(/<input/g)).toHaveLength(1);
    expect(html).toContain('data-task="0"');
    expect(html).not.toContain('data-task="1"');
  });

  it('keeps data-line anchors aligned when block HTML splits a paragraph', () => {
    // The <div> written inline closes the paragraph in the browser's
    // parse: the token produces a <p>, the unwrapped <ul>, and an
    // empty <p>. Assuming one element per token stamped the <ul>
    // with line 3 and left "after para" anchorless.
    const html = renderMarkdown(
      'intro text <div><ul><li>one</li></ul></div> tail\n\nafter para',
      { resolveImage: noResolve },
    );
    expect(html).toContain('<p data-line="1">intro text');
    expect(html).not.toContain('<ul data-line');
    expect(html).toContain('<p data-line="3">after para</p>');
    expect(html.match(/data-line=/g)).toHaveLength(2);
  });

  it('keeps data-line anchors aligned after an HTML comment block', () => {
    // The comment produces no top-level element; counting its token
    // would stamp the paragraph with the comment's line instead.
    const html = renderMarkdown('<!-- a comment -->\n\nfirst para', { resolveImage: noResolve });
    expect(html).toContain('data-line="3"');
    expect(html).not.toContain('data-line="1"');
  });

  it('does not let author-supplied data-line attributes survive', () => {
    expect(sanitizeMarkdownHtml('<p data-line="99">x</p>')).toBe('<p>x</p>');
  });
});

describe('renderMarkdown replicates md.parse (fixture corpus)', () => {
  // renderMarkdown hand-replicates marked's parse pipeline (one lexer
  // pass feeding anchors + parser). This corpus pins the claim: for
  // each fixture, renderMarkdown's output — minus the data-line
  // stamps only it adds — equals a reference instance's md.parse run
  // through the same sanitizer. The reference instance is configured
  // exactly like the module's (same extensions, same options); it
  // lacks only the image-renderer override and the raw-<input> walk
  // token, neither of which the corpus exercises.
  const reference = new Marked(
    markedHighlight({
      langPrefix: 'hljs language-',
      highlight(code: string, lang: string) {
        const language = lang && hljs.getLanguage(lang) ? lang : 'plaintext';
        try {
          return hljs.highlight(code, { language }).value;
        } catch {
          return code;
        }
      },
    }),
    gfmHeadingId(),
    { gfm: true, breaks: false },
  );

  const corpus: [string, string][] = [
    ['headings', '# Title\n\n## Section One\n\nbody text'],
    ['tasks', '- [ ] one\n- [x] two\n\n1. first\n2. second'],
    ['code', '```js\nconst x = 1;\n```\n\ninline `code` here'],
    ['table', '| A | B |\n| --- | --- |\n| 1 | 2 |'],
    ['raw html', 'before\n\n<p>raw para</p>\n\nafter'],
    ['links', 'a [link](https://example.com) and an [anchor](#section-one)'],
  ];

  for (const [name, src] of corpus) {
    it(name, () => {
      const expected = sanitizeMarkdownHtml(reference.parse(src) as string);
      const actual = renderMarkdown(src, { resolveImage: noResolve }).replace(
        / data-line="\d+"/g,
        '',
      );
      expect(actual).toBe(expected);
    });
  }
});

describe('findTaskCheckbox', () => {
  it('locates tasks in document order, including inside code-free lists', () => {
    const content = '- [ ] one\n- [x] two\n\ntext\n\n- [ ] three';
    const first = findTaskCheckbox(content, 0);
    expect(first).not.toBeNull();
    expect(content[first!.pos]).toBe(' ');
    const second = findTaskCheckbox(content, 1);
    expect(content[second!.pos]).toBe('x');
    expect(second!.checked).toBe(true);
    const third = findTaskCheckbox(content, 2);
    expect(third).not.toBeNull();
    expect(content.slice(third!.pos - 1, third!.pos + 2)).toBe('[ ]');
  });

  it('does not count task-looking lines inside fenced code', () => {
    const content = '```\n- [ ] not a task\n```\n\n- [ ] real';
    const loc = findTaskCheckbox(content, 0);
    expect(loc).not.toBeNull();
    expect(loc!.pos).toBeGreaterThan(content.indexOf('real') - 10);
    expect(findTaskCheckbox(content, 1)).toBeNull();
  });

  it('flips the real task when a fenced copy of it comes first', () => {
    // The fence contains a byte-identical copy of the task line. The
    // search is confined to the real list token's own span, so the
    // copy can never be located.
    const content = '```\n- [ ] task\n```\n\n- [ ] task';
    const loc = findTaskCheckbox(content, 0);
    expect(loc).not.toBeNull();
    expect(loc!.pos).toBeGreaterThan(content.lastIndexOf('```'));
    expect(content.slice(loc!.pos - 1, loc!.pos + 2)).toBe('[ ]');
    expect(loc!.checked).toBe(false);
  });

  it('counts tasks inside blockquotes', () => {
    const content = '> - [ ] quoted task';
    const loc = findTaskCheckbox(content, 0);
    expect(loc).not.toBeNull();
    expect(content[loc!.pos]).toBe(' ');
  });

  it('ignores task-looking lines inside front matter and offsets positions', () => {
    // renderMarkdown strips front matter before parsing, so the lexer
    // here must strip it too — and the returned position must point
    // into the ORIGINAL content, past the stripped block.
    const content = '---\ntitle: Test\n---\n\n- [ ] real task';
    const loc = findTaskCheckbox(content, 0);
    expect(loc).not.toBeNull();
    expect(content[loc!.pos]).toBe(' ');
    expect(loc!.pos).toBe(content.indexOf('[ ]') + 1);
    expect(findTaskCheckbox(content, 1)).toBeNull();
  });
});
