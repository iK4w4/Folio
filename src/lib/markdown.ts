import { Marked } from 'marked';
import type { Token, Tokens } from 'marked';
import { markedHighlight } from 'marked-highlight';
import { gfmHeadingId } from 'marked-gfm-heading-id';
import hljs from 'highlight.js/lib/common';
import DOMPurify from 'dompurify';

/**
 * The Markdown pipeline for the preview: a dedicated `Marked` instance
 * (never the global — Folio's options must not leak into or out of any
 * other marked consumer), GFM with `breaks: false` (standard file
 * rendering: a soft newline is a space, not a <br>), standard heading
 * ids, highlight.js syntax colors, and a DOMPurify sanitize pass with
 * Folio's policy.
 *
 * Folio policy (carried over from the old hand-rolled sanitizer in
 * utils.ts, which this module replaces for the preview):
 * - Dangerous tags (script/svg/math/iframe/form/…) never survive.
 * - Images stay offline: only `data:image/*` rasters and asset-protocol
 *   URLs produced by the image resolver are allowed — remote images are
 *   dropped (no tracking pixels, no IP leak).
 * - Links keep a strict scheme allowlist and always get
 *   rel="noopener noreferrer".
 * - Attributes are narrow: `class` only on code/span and only hljs /
 *   language-* tokens, `id` only on headings, `start` only on <ol>,
 *   `align` only on table cells. `data-line` is NOT an allowed source
 *   attribute — it is stamped by the post-pass below, never taken from
 *   the note.
 * - marked's task checkboxes (emitted disabled) come back as LIVE
 *   checkboxes stamped `data-task="N"` in document order.
 *
 * `data-line`: block-level tokens are stamped with the 1-based source
 * line they start on, so split view can scroll-sync the textarea and
 * the preview by interpolation. Lines are computed from the SAME lexer
 * pass that feeds the parser (cumulative raw lengths) and applied to
 * the sanitized DOM: top-level block elements in the output correspond
 * in order to the lexer's block tokens. Raw-HTML tokens are accounted
 * for explicitly (see BlockAnchor): the elements they produce are
 * counted and SKIPPED by the stamping pass, so a hand-written <p> in
 * a note can never consume the anchor that belongs to the Markdown
 * block after it. Paragraph tokens are fragment-counted the same
 * way: block HTML written inline can split one paragraph into
 * several top-level elements, and only the first takes its anchor.
 */

export interface MarkdownRenderContext {
  /**
   * Rewrite a relative image src to a displayable URL (the Tauri asset
   * protocol). Called only for relative srcs — data: and absolute URLs
   * pass through untouched (and the sanitizer judges them).
   */
  resolveImage: (src: string) => string;
}

const md = new Marked(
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
  { gfm: true, breaks: false }
);

// The current render's image resolver. Rendering is synchronous, so a
// module-level slot set by renderMarkdown for the duration of the parse
// is safe (no await can interleave).
let activeResolveImage: ((src: string) => string) | null = null;

function isRelativeSrc(src: string): boolean {
  const v = src.trim().toLowerCase();
  if (!v) return false;
  if (v.startsWith('data:') || v.startsWith('//') || v.startsWith('#')) return false;
  return !/^[a-z][a-z0-9+.-]*:/i.test(v);
}

function escAttr(s: string): string {
  return s
    .replace(/&/g, '&amp;')
    .replace(/"/g, '&quot;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;');
}

md.use({
  walkTokens(token) {
    // Raw author HTML must never contribute an <input>: a hand-written
    // `<input type="checkbox" disabled>` in a note is indistinguishable
    // from marked's own task checkboxes by the time the HTML reaches
    // the sanitizer, so it would be stamped data-task and shift every
    // real task's index (clicking checkbox N would flip task N+1).
    // Stripping input tags from html tokens (block and inline) before
    // the parse makes marked's task renderer the ONLY source of
    // <input> elements, so the DOM checkbox count provably equals the
    // lexer task count findTaskCheckbox() reports. Code spans/blocks
    // are different token types and keep their literal text.
    if (token.type === 'html') {
      const t = token as Tokens.HTML;
      const stripped = t.text.replace(/<input\b[^>]*>/gi, '');
      if (stripped !== t.text) {
        t.text = stripped;
        t.raw = stripped;
      }
    }
  },
  renderer: {
    image(token: Tokens.Image): string {
      let href = token.href ?? '';
      if (activeResolveImage && isRelativeSrc(href)) {
        href = activeResolveImage(href);
      }
      const title = token.title ? ` title="${escAttr(token.title)}"` : '';
      return `<img src="${escAttr(href)}" alt="${escAttr(token.text ?? '')}"${title}>`;
    },
  },
});

// --- URL policy (mirrors the old sanitizer's scheme rules) ---------------

function decodeUrl(value: string): string {
  return value
    .replace(/&#(x?[0-9a-fA-F]+);?/g, (_m, entity: string) => {
      const code = entity.toLowerCase().startsWith('x')
        ? parseInt(entity.slice(1), 16)
        : parseInt(entity, 10);
      return Number.isFinite(code)
        ? String.fromCharCode(Math.max(0, Math.min(0x10FFFF, code)))
        : '';
    })
    .trim()
    .replace(/[\u0000-\u0020\u007F-\u009F\u200B-\u200D\uFEFF]+/g, '')
    .toLowerCase();
}

function isSafeHref(value: string): boolean {
  const v = decodeUrl(value);
  if (!v) return false;
  if (
    v.startsWith('https://') ||
    v.startsWith('http://') ||
    v.startsWith('mailto:') ||
    v.startsWith('tel:') ||
    v.startsWith('#')
  ) {
    return true;
  }
  return !/^[a-z][a-z0-9+.-]*:/i.test(v) && !v.startsWith('//');
}

function isSafeImgSrc(value: string): boolean {
  const v = decodeUrl(value);
  if (!v) return false;
  if (v.startsWith('data:')) {
    return /^data:image\/(?:png|jpeg|jpg|gif|webp)(?:;|,)/.test(v);
  }
  // Tauri asset protocol URLs produced by convertFileSrc.
  if (
    v.startsWith('asset:') ||
    v.startsWith('http://asset.localhost') ||
    v.startsWith('https://asset.localhost')
  ) {
    return true;
  }
  if (v.startsWith('http://') || v.startsWith('https://') || v.startsWith('//')) {
    return false;
  }
  return !/^[a-z][a-z0-9+.-]*:/i.test(v);
}

// --- DOMPurify policy ------------------------------------------------------

const ALLOWED_TAGS = [
  'p', 'br', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'ul', 'ol', 'li',
  'blockquote', 'pre', 'code', 'em', 'strong', 'a', 'img', 'hr',
  'table', 'thead', 'tbody', 'tr', 'th', 'td', 'span', 'del', 's',
  'u', 'sub', 'sup', 'kbd', 'mark', 'input',
];
const ALLOWED_ATTR = [
  'href', 'src', 'alt', 'title', 'class', 'id', 'start', 'align',
  'type', 'checked', 'disabled',
];

let hooksInstalled = false;
function installHooks(): void {
  if (hooksInstalled) return;
  hooksInstalled = true;

  // Only marked's own task checkboxes survive as <input>: marked stamps
  // them `disabled`; any other input (author-written raw HTML) is
  // removed whole.
  DOMPurify.addHook('uponSanitizeElement', (node, data) => {
    if (data.tagName === 'input') {
      const el = node as Element;
      const type = (el.getAttribute('type') ?? '').toLowerCase();
      if (type !== 'checkbox' || !el.hasAttribute('disabled')) {
        el.remove();
      }
    }
  });

  DOMPurify.addHook('uponSanitizeAttribute', (node, data) => {
    const tag = node.tagName.toLowerCase();
    const name = data.attrName;
    if (name === 'class') {
      // Only code/span, only hljs / language-* class tokens.
      if (tag !== 'code' && tag !== 'span') {
        data.keepAttr = false;
        return;
      }
      const tokens = data.attrValue.split(/\s+/).filter(Boolean);
      if (
        tokens.length === 0 ||
        !tokens.every((t) => /^(hljs|hljs-[\w-]+|language-[\w-]+)$/.test(t))
      ) {
        data.keepAttr = false;
      }
      return;
    }
    if (name === 'id') {
      if (!/^h[1-6]$/.test(tag)) data.keepAttr = false;
      return;
    }
    if (name === 'start') {
      if (tag !== 'ol' || !/^\d+$/.test(data.attrValue.trim())) data.keepAttr = false;
      return;
    }
    if (name === 'align') {
      if ((tag !== 'th' && tag !== 'td') || !/^(left|center|right)$/.test(data.attrValue)) {
        data.keepAttr = false;
      }
      return;
    }
    if (name === 'href') {
      if (!isSafeHref(data.attrValue)) data.keepAttr = false;
      return;
    }
    if (name === 'src') {
      if (!isSafeImgSrc(data.attrValue)) data.keepAttr = false;
    }
  });
}

const BLOCK_TAGS = new Set([
  'P', 'H1', 'H2', 'H3', 'H4', 'H5', 'H6', 'UL', 'OL', 'PRE', 'TABLE',
  'BLOCKQUOTE', 'HR',
]);
// Lexer token types that produce top-level block elements — exactly
// one each, except 'paragraph': a paragraph's inline HTML can break
// out of its <p> in the browser's parse (a <div> wrapping a list
// splits the paragraph into several top-level blocks), so paragraph
// tokens are fragment-counted like html tokens (see
// countParagraphBlocks). 'html' and 'text' are deliberately absent
// from the one-element assumption: a raw HTML block may produce zero
// top-level elements (a comment, an unwrapped <div>) or several, and
// a top-level text token is wrapped by the parser — counting either
// would shift every later block's data-line anchor.
const BLOCK_TOKEN_TYPES = new Set([
  'heading', 'paragraph', 'code', 'table', 'blockquote', 'list', 'hr',
]);

// Elements dropped WITH their contents (the old sanitizer's
// DROPPED_TAGS). DOMPurify only unwraps unknown tags — it keeps their
// text — so these are removed in a pre-pass parse before DOMPurify
// runs. svg/math are here too: declarative-hostile foreign content
// never reaches the preview.
const DROP_WITH_CONTENTS =
  'script, style, iframe, object, embed, form, applet, frame, frameset, base, link, meta, title, noscript, template, slot, portal, svg, math, video, audio, button, select, textarea, details, dialog, canvas, map, area, aside, fieldset, legend, summary, source, track, bgsound';

/**
 * One entry per top-level token that produces top-level DOM elements,
 * in document order. A 'block' entry stamps the FIRST element its
 * token produced with the token's source line and counts the rest
 * (only paragraph tokens can produce more than one — see
 * BLOCK_TOKEN_TYPES); an 'html' entry counts the block-level elements
 * a raw-HTML token produced, which the stamping pass SKIPS — raw HTML
 * must never consume a Markdown block's anchor.
 */
export type BlockAnchor =
  | { kind: 'block'; line: number; blockCount: number }
  | { kind: 'html'; blockCount: number };

/**
 * Sanitize marked output for innerHTML rendering. `blockAnchors`, when
 * given, aligns the top-level elements with the lexer's block tokens;
 * the matching elements get `data-line` stamped on them.
 *
 * Throws on pipeline failure (the caller surfaces it as a preview
 * error) — silently returning '' would blank the preview with no
 * explanation and no way to retry.
 */
export function sanitizeMarkdownHtml(html: string, blockAnchors: BlockAnchor[] = []): string {
  if (typeof html !== 'string' || !html) return '';
  installHooks();
  {
    const preDoc = new DOMParser().parseFromString(`<body>${html}</body>`, 'text/html');
    preDoc.body.querySelectorAll(DROP_WITH_CONTENTS).forEach((el) => el.remove());
    const preCleaned = preDoc.body.innerHTML;

    const clean = DOMPurify.sanitize(preCleaned, {
      ALLOWED_TAGS,
      ALLOWED_ATTR,
      ALLOW_DATA_ATTR: false,
      // Heading ids must survive byte-exact: in-page anchor links
      // (href="#part") target them, and DOMPurify's named-props
      // prefixing would rewrite every id. SANITIZE_DOM would also
      // strip an id whose slug collides with a document/form named
      // property (a heading literally titled "Part" loses id="part"
      // to the Element.part IDL attribute); the preview holds no
      // forms and ids are hook-restricted to h1-h6, so both guards
      // are safe to turn off here.
      SANITIZE_NAMED_PROPS: false,
      SANITIZE_DOM: false,
      // DOMPurify's own URI check runs alongside the hooks: it must let
      // the asset-protocol URLs and raster data: images through so the
      // stricter per-attribute hook policy gets the final say (the hook
      // still rejects data: in hrefs, remote images, and every other
      // scheme).
      ALLOWED_URI_REGEXP:
        /^(?:(?:https?|mailto|tel|asset):|data:image\/(?:png|jpeg|jpg|gif|webp)[;,]|[^a-z]|[a-z+.-]+(?:[^a-z+.-:]|$))/i,
    }) as string;

    // Post-pass on the (already sanitized) DOM: images whose src did
    // not survive the policy are removed whole (an <img> with no src
    // is how a stripped remote image would otherwise linger), task
    // checkboxes go live with their document-order index, every link
    // gets its rel, and block elements get their data-line anchors.
    const doc = new DOMParser().parseFromString(`<body>${clean}</body>`, 'text/html');
    const body = doc.body;
    if (!body) return clean;

    body.querySelectorAll('img').forEach((el) => {
      const src = el.getAttribute('src');
      if (!src || !isSafeImgSrc(src)) el.remove();
    });

    let taskIndex = 0;
    body.querySelectorAll('input[type="checkbox"]').forEach((el) => {
      el.removeAttribute('disabled');
      el.setAttribute('data-task', String(taskIndex++));
    });
    body.querySelectorAll('a').forEach((el) => {
      el.setAttribute('rel', 'noopener noreferrer');
    });
    if (blockAnchors.length > 0) {
      // Walk the anchors and the top-level block elements in lockstep.
      // A 'block' anchor stamps the first element its token produced
      // and skips the token's remaining elements; an 'html' anchor
      // skips every element the raw-HTML token produced.
      let ai = 0;
      let skip = 0;
      for (const child of Array.from(body.children)) {
        if (!BLOCK_TAGS.has(child.tagName)) continue;
        if (skip > 0) {
          skip -= 1;
          continue;
        }
        // Anchors that produce no elements (an html token sanitized
        // away entirely) are passed over without consuming this one.
        while (ai < blockAnchors.length && blockAnchors[ai]!.kind === 'html' && blockAnchors[ai]!.blockCount === 0) {
          ai += 1;
        }
        const anchor = blockAnchors[ai];
        if (!anchor) break;
        ai += 1;
        if (anchor.kind === 'block') {
          child.setAttribute('data-line', String(anchor.line));
        }
        skip = anchor.blockCount - 1;
      }
    }
    return body.innerHTML;
  }
}

// --- Front matter + block anchors -----------------------------------------

const FRONT_MATTER_RE = /^---\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/;

/**
 * Strip a leading YAML front-matter block; returns the body + how many
 * lines it occupied. The block only counts as front matter when every
 * non-empty line inside it is key-shaped (`key: …`) or the block is
 * empty: a `---` pair around ordinary prose (an hr, a quote, a diary
 * separator) is body text, not metadata, and stays.
 */
function stripFrontMatter(content: string): { body: string; lines: number } {
  const m = content.match(FRONT_MATTER_RE);
  if (!m) return { body: content, lines: 0 };
  const inner = m[1] ?? '';
  const nonEmpty = inner.split(/\r?\n/).filter((l) => l.trim() !== '');
  if (nonEmpty.length > 0 && !nonEmpty.every((l) => /^\S[^:]*:/.test(l))) {
    return { body: content, lines: 0 };
  }
  const lines = (m[0].match(/\n/g) ?? []).length;
  return { body: content.slice(m[0].length), lines };
}

// Tags dropped WITH their contents by the sanitize pre-pass (mirrors
// DROP_WITH_CONTENTS): for anchor counting they produce nothing, not
// even unwrapped children.
const DROP_TAGS_SET = new Set(DROP_WITH_CONTENTS.split(',').map((t) => t.trim()));

/**
 * How many top-level BLOCK elements a raw-HTML token's text produces
 * once sanitized. Mirrors the sanitizer's shape: dropped tags vanish
 * with their contents, non-allowed tags are unwrapped (their children
 * surface), allowed non-block tags count as zero. Used so the
 * data-line stamping pass can skip exactly the elements raw HTML
 * contributed.
 */
function countFragmentBlocks(htmlText: string): number {
  try {
    const doc = new DOMParser().parseFromString(`<body>${htmlText}</body>`, 'text/html');
    const count = (nodes: ArrayLike<Element>): number => {
      let n = 0;
      for (const el of Array.from(nodes)) {
        const tag = el.tagName.toLowerCase();
        if (DROP_TAGS_SET.has(tag)) continue;
        if (BLOCK_TAGS.has(el.tagName)) n += 1;
        else if (!ALLOWED_TAGS.includes(tag)) n += count(el.children);
      }
      return n;
    };
    return count(doc.body.children);
  } catch {
    return 0;
  }
}

/**
 * How many top-level BLOCK elements a paragraph token produces once
 * rendered and sanitized. A plain paragraph is exactly one <p>, but
 * block-level HTML written inline splits it in the browser's parse:
 * `intro <div><ul>…</ul></div> tail` renders as a <p>, the unwrapped
 * <ul>, and the empty <p> the stray closing tag leaves behind — three
 * top-level blocks from ONE token. Counting only one shifted every
 * later block's data-line anchor (the <ul> consumed the next
 * paragraph's line). Only a paragraph whose raw contains '<' can
 * split this way, so only those are rendered standalone and
 * fragment-counted, with the same sanitizer mirror countFragmentBlocks
 * applies to html tokens.
 */
function countParagraphBlocks(token: Token): number {
  const raw = (token as { raw?: string }).raw ?? '';
  if (!raw.includes('<')) return 1;
  try {
    const html = md.parser([token]) as string;
    // A paragraph token always emits its <p>; a count of 0 would be
    // a counting failure, and stamping zero elements would hand this
    // paragraph's element to the NEXT token's anchor — the very
    // shift this exists to prevent.
    return Math.max(1, countFragmentBlocks(html));
  } catch {
    return 1;
  }
}

/**
 * The anchor list for a token stream: each top-level block token's
 * source line (1-based, in the ORIGINAL content, computed from
 * cumulative token raw lengths), plus an entry per raw-HTML token
 * counting the block elements it will produce.
 */
function computeAnchors(tokens: readonly Token[], lineOffset: number): BlockAnchor[] {
  const anchors: BlockAnchor[] = [];
  let line = 1 + lineOffset;
  for (const token of tokens) {
    const raw = (token as { raw?: string }).raw ?? '';
    if (BLOCK_TOKEN_TYPES.has(token.type)) {
      anchors.push({
        kind: 'block',
        line,
        blockCount: token.type === 'paragraph' ? countParagraphBlocks(token) : 1,
      });
    } else if (token.type === 'html') {
      anchors.push({ kind: 'html', blockCount: countFragmentBlocks((token as Tokens.HTML).text) });
    }
    line += (raw.match(/\n/g) ?? []).length;
  }
  return anchors;
}

/** A Markdown render failure, surfaced by the Editor as a preview error with a retry. */
export class MarkdownRenderError extends Error {
  constructor(message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = 'MarkdownRenderError';
  }
}

/**
 * Render note Markdown to sanitized HTML (synchronous).
 *
 * ONE lexer pass feeds everything: the block anchors, the task map's
 * token stream shape, and the parser itself (marked's parser consumes
 * the lexed tokens directly). The token pipeline replicates
 * md.parse()'s own order — hooks.preprocess (resets the heading
 * slugger) → lexer → hooks.processAllTokens → the composed walkTokens
 * (strips raw <input>s, highlights code) → parser — so the output is
 * byte-identical to md.parse, minus the second lex.
 *
 * Throws MarkdownRenderError on failure; the Editor's render effect
 * catches it into the preview error UI instead of blanking silently.
 */
export function renderMarkdown(content: string, ctx: MarkdownRenderContext): string {
  const { body, lines: fmLines } = stripFrontMatter(content ?? '');
  activeResolveImage = ctx.resolveImage;
  try {
    const hooks = md.defaults.hooks;
    if (hooks) {
      // md.parse() wires the hooks to the active options and the
      // block mode BEFORE preprocess runs, and extensions read both
      // (the heading-id extension's preprocess is exactly such a
      // hook). The replication must do the same, or it is not the
      // parse pipeline — it merely resembles it for extensions that
      // never look.
      hooks.options = md.defaults;
      hooks.block = true;
    }
    const src = hooks?.preprocess ? (hooks.preprocess(body) as string) : body;
    let tokens: Token[] = md.lexer(src);
    if (hooks?.processAllTokens) {
      tokens = hooks.processAllTokens(tokens) as Token[];
    }
    const walk = md.defaults.walkTokens;
    if (walk) md.walkTokens(tokens, walk);
    const anchors = computeAnchors(tokens, fmLines);
    const html = md.parser(tokens) as string;
    const out = hooks?.postprocess ? (hooks.postprocess(html) as string) : html;
    return sanitizeMarkdownHtml(out, anchors);
  } catch (err) {
    throw err instanceof MarkdownRenderError
      ? err
      : new MarkdownRenderError('The Markdown renderer failed.', { cause: err });
  } finally {
    activeResolveImage = null;
  }
}

// --- Task checkbox → source position map -----------------------------------

export interface TaskLocation {
  /** UTF-16 index of the state character inside `[ ]` / `[x]` in the source. */
  pos: number;
  checked: boolean;
}

interface TaskItem {
  raw: string;
  checked: boolean;
  /**
   * The body span of the TOP-LEVEL token this item belongs to. The
   * source search for the item is confined to this span: a fenced
   * code block containing a byte-identical copy of the task line is a
   * different top-level token, so the copy can never be located —
   * and flipped — by mistake.
   */
  regionStart: number;
  regionEnd: number;
}

function collectTaskItems(
  tokens: readonly Token[],
  regionStart: number,
  regionEnd: number,
  out: TaskItem[],
): void {
  for (const token of tokens) {
    if (token.type === 'list') {
      const list = token as Tokens.List;
      for (const item of list.items) {
        if (item.task) {
          out.push({
            raw: item.raw,
            checked: item.checked === true,
            regionStart,
            regionEnd,
          });
        }
        collectTaskItems(item.tokens, regionStart, regionEnd, out);
      }
    } else if (token.type === 'blockquote') {
      collectTaskItems((token as Tokens.Blockquote).tokens, regionStart, regionEnd, out);
    }
  }
}

/**
 * Locate the Nth rendered task checkbox (document order) in the source.
 * The index is derived from marked's OWN token stream — list items the
 * lexer flags `task` — so the count can never diverge from what the
 * renderer produced (the old regex + fence-tracker re-implementation
 * could, and did: indented code blocks and mismatched fences shifted
 * every later index). Each item's `raw` is located sequentially in the
 * source, so duplicate items still resolve in order.
 */
export function findTaskCheckbox(content: string, index: number): TaskLocation | null {
  // Lex the same body renderMarkdown renders: front matter is stripped
  // there, so a task-looking line inside the front matter must not be
  // counted here either. Positions are then offset back into the
  // original content by the stripped length.
  const { body } = stripFrontMatter(content);
  const offset = content.length - body.length;
  let tokens: Token[];
  try {
    tokens = md.lexer(body);
  } catch {
    return null;
  }
  // Top-level token spans from cumulative raw lengths: the top-level
  // raws tile the body exactly, so each span is precise.
  const items: TaskItem[] = [];
  let spanStart = 0;
  for (const token of tokens) {
    const raw = (token as { raw?: string }).raw ?? '';
    if (token.type === 'list' || token.type === 'blockquote') {
      collectTaskItems([token], spanStart, spanStart + raw.length, items);
    }
    spanStart += raw.length;
  }
  // Each item is located by its FIRST line only, searched strictly
  // inside its own top-level token's span, in document order (the
  // cursor restarts at each new span). The checkbox always sits on
  // the item's first line, so the first line is all the position
  // needs — and confining the search to the span is what keeps a
  // fenced copy of the same line from being found instead.
  let cursor = 0;
  let cursorRegion = -1;
  for (let i = 0; i < items.length; i++) {
    const item = items[i]!;
    if (item.regionStart !== cursorRegion) {
      cursorRegion = item.regionStart;
      cursor = item.regionStart;
    }
    const nl = item.raw.indexOf('\n');
    const firstLine = nl === -1 ? item.raw : item.raw.slice(0, nl);
    if (!firstLine) {
      if (i === index) return null;
      continue;
    }
    const rawStart = body.indexOf(firstLine, cursor);
    if (rawStart === -1 || rawStart + firstLine.length > item.regionEnd) {
      if (i === index) return null;
      continue;
    }
    // Advance past this item: the whole raw when it is contiguous
    // here (the common case), else just the first line (inside a
    // blockquote the raw is interleaved with "> " markers).
    cursor = body.startsWith(item.raw, rawStart)
      ? rawStart + item.raw.length
      : rawStart + firstLine.length;
    if (i !== index) continue;
    const bracket = item.raw.match(/\[( |x|X)\]/);
    if (!bracket || bracket.index === undefined) return null;
    return { pos: offset + rawStart + bracket.index + 1, checked: item.checked };
  }
  return null;
}
