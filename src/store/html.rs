//! One note as a standalone HTML file. Rendered from the
//! markdown model's sanitised tree (which cannot hold script),
//! with every text run and attribute escaped here and every
//! link/image destination re-checked, so raw HTML in a note can
//! never inject markup into the export. The original Markdown
//! is kept at the end in a collapsed section, escaped, so the
//! export is lossless.

use crate::model::markdown::{self, Align, Block, BlockKind, Span};

/// Escape text for HTML content.
pub(crate) fn escape_text(text: &str) -> String {
    // Bulk-copy the runs between specials; per-character pushing
    // dominates exporting a large note with few specials.
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['&', '<', '>']) {
        out.push_str(&rest[..at]);
        out.push_str(match rest.as_bytes()[at] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            _ => "&gt;",
        });
        rest = &rest[at + 1..];
    }
    out.push_str(rest);
    out
}

/// Escape text for a double-quoted HTML attribute.
fn escape_attr(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn render_span(span: &Span, out: &mut String) {
    if let Some(image) = &span.image {
        // Only raster data: images embed; local files would not
        // travel with a standalone export, and remote images
        // are never fetched. Alt text always survives.
        if image.src.starts_with("data:image/") && markdown::is_safe_img_src(&image.src) {
            out.push_str(&format!(
                "<img src=\"{}\" alt=\"{}\"",
                escape_attr(&image.src),
                escape_attr(&image.alt)
            ));
            if !image.title.is_empty() {
                out.push_str(&format!(" title=\"{}\"", escape_attr(&image.title)));
            }
            out.push('>');
        } else if !image.alt.is_empty() {
            out.push_str(&escape_text(&image.alt));
        }
        return;
    }
    if span.hard_break {
        out.push_str("<br>");
        return;
    }
    let mut inner = escape_text(&span.text);
    if span.code {
        inner = format!("<code>{inner}</code>");
    }
    if span.bold {
        inner = format!("<strong>{inner}</strong>");
    }
    if span.italic {
        inner = format!("<em>{inner}</em>");
    }
    if span.strike {
        inner = format!("<del>{inner}</del>");
    }
    if span.underline {
        inner = format!("<u>{inner}</u>");
    }
    if span.sub {
        inner = format!("<sub>{inner}</sub>");
    }
    if span.sup {
        inner = format!("<sup>{inner}</sup>");
    }
    if span.kbd {
        inner = format!("<kbd>{inner}</kbd>");
    }
    if span.mark {
        inner = format!("<mark>{inner}</mark>");
    }
    // The stored href is the sanitised one: safe_href trims and
    // unescapes, so what is written is exactly what was checked,
    // never the raw spelling that merely passed the check.
    if let Some(href) = span.link.as_deref().and_then(markdown::safe_href) {
        let title = if span.link_title.is_empty() {
            String::new()
        } else {
            format!(" title=\"{}\"", escape_attr(&span.link_title))
        };
        inner = format!("<a href=\"{}\"{}>{}</a>", escape_attr(&href), title, inner);
    }
    out.push_str(&inner);
}

fn render_spans(spans: &[Span], out: &mut String) {
    for span in spans {
        render_span(span, out);
    }
}

fn align_attr(align: Option<Align>) -> &'static str {
    match align {
        Some(Align::Left) => " style=\"text-align:left\"",
        Some(Align::Center) => " style=\"text-align:center\"",
        Some(Align::Right) => " style=\"text-align:right\"",
        _ => "",
    }
}

fn render_block(block: &Block, out: &mut String) {
    match block.kind {
        BlockKind::Heading => {
            let level = block.level.clamp(1, 6);
            out.push_str(&format!("<h{level} dir=\"auto\""));
            if !block.heading_id.is_empty() {
                out.push_str(&format!(" id=\"{}\"", escape_attr(&block.heading_id)));
            }
            out.push('>');
            render_spans(&block.spans, out);
            out.push_str(&format!("</h{level}>\n"));
        }
        BlockKind::Paragraph => {
            out.push_str("<p dir=\"auto\">");
            render_spans(&block.spans, out);
            out.push_str("</p>\n");
        }
        BlockKind::BlockQuote => {
            out.push_str("<blockquote dir=\"auto\">\n");
            if !block.spans.is_empty() {
                out.push_str("<p dir=\"auto\">");
                render_spans(&block.spans, out);
                out.push_str("</p>\n");
            }
            for child in &block.children {
                render_block(child, out);
            }
            out.push_str("</blockquote>\n");
        }
        BlockKind::CodeBlock => {
            out.push_str("<pre><code");
            if !block.code_lang.is_empty() {
                out.push_str(&format!(
                    " class=\"language-{}\"",
                    escape_attr(&block.code_lang)
                ));
            }
            out.push('>');
            out.push_str(&escape_text(&block.code));
            out.push_str("</code></pre>\n");
        }
        BlockKind::List => {
            match block.ordered_start {
                Some(start) if start != 1 => {
                    out.push_str(&format!("<ol start=\"{start}\" dir=\"auto\">\n"));
                }
                Some(_) => out.push_str("<ol dir=\"auto\">\n"),
                None => out.push_str("<ul dir=\"auto\">\n"),
            }
            for child in &block.children {
                render_block(child, out);
            }
            out.push_str(if block.ordered_start.is_some() {
                "</ol>\n"
            } else {
                "</ul>\n"
            });
        }
        BlockKind::Item => {
            out.push_str("<li dir=\"auto\">");
            if let Some(task) = block.task {
                out.push_str(if task.checked {
                    "<input type=\"checkbox\" disabled checked> "
                } else {
                    "<input type=\"checkbox\" disabled> "
                });
            }
            render_spans(&block.spans, out);
            for child in &block.children {
                render_block(child, out);
            }
            out.push_str("</li>\n");
        }
        BlockKind::Table => {
            out.push_str("<table>\n");
            for child in &block.children {
                render_block(child, out);
            }
            out.push_str("</table>\n");
        }
        BlockKind::TableHead => {
            out.push_str("<thead><tr>");
            for (at, cell) in block.children.iter().enumerate() {
                out.push_str(&format!("<th{}>", align_attr(block.align.get(at).copied())));
                render_spans(&cell.spans, out);
                out.push_str("</th>");
            }
            out.push_str("</tr></thead>\n");
        }
        BlockKind::TableRow => {
            out.push_str("<tr>");
            for (at, cell) in block.children.iter().enumerate() {
                out.push_str(&format!("<td{}>", align_attr(block.align.get(at).copied())));
                render_spans(&cell.spans, out);
                out.push_str("</td>");
            }
            out.push_str("</tr>\n");
        }
        BlockKind::TableCell => {
            out.push_str("<td dir=\"auto\">");
            render_spans(&block.spans, out);
            out.push_str("</td>");
        }
        BlockKind::Rule => out.push_str("<hr>\n"),
    }
}

/// The note body as HTML (no document wrapper).
pub(crate) fn render_body_html(content: &str) -> String {
    let document = markdown::parse(content);
    let mut out = String::with_capacity(content.len() + content.len() / 8);
    for block in &document.blocks {
        render_block(block, &mut out);
    }
    out
}

/// A whole standalone HTML document for one note: title, body,
/// and the original Markdown in a collapsed section.
pub fn render_note_html(title: &str, content: &str) -> String {
    let title = if title.trim().is_empty() {
        "Untitled"
    } else {
        title.trim()
    };
    format!(
        "<!DOCTYPE html>\n<html dir=\"auto\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>body{{font-family:system-ui,sans-serif;max-width:44rem;margin:2rem auto;padding:0 1rem;line-height:1.6}}pre{{overflow-x:auto;background:#f4f4f4;padding:1rem}}code{{font-family:ui-monospace,monospace}}table{{border-collapse:collapse}}th,td{{border:1px solid #ccc;padding:.3rem .6rem}}img{{max-width:100%}}</style>\n</head>\n<body>\n<article dir=\"auto\">\n{}</article>\n<details><summary>Original Markdown</summary><pre dir=\"auto\">{}</pre></details>\n</body>\n</html>\n",
        escape_text(title),
        render_body_html(content),
        escape_text(content),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_html_and_bad_links_cannot_inject() {
        let content = "# Title <script>alert(1)</script>\n\nHello <img src=x onerror=alert(1)> **bold** [click](javascript:alert(1)) [ok](https://example.com/?a=1&b=2)\n\n<script>alert(2)</script>\n\n`code <b>`\n";
        let html = render_note_html("T <x>", content);
        let rendered = html.split("<details>").next().unwrap();
        assert!(!rendered.contains("<script>"), "{html}");
        assert!(!rendered.contains("onerror"), "{html}");
        assert!(!rendered.contains("javascript:"), "{html}");
        assert!(html.contains("<strong>bold</strong>"), "{html}");
        assert!(
            html.contains("href=\"https://example.com/?a=1&amp;b=2\""),
            "{html}"
        );
        assert!(html.contains("<title>T &lt;x&gt;</title>"), "{html}");
        // Original kept, escaped.
        assert!(
            html.contains("&lt;script&gt;alert(2)&lt;/script&gt;"),
            "{html}"
        );
    }

    #[test]
    fn structure_renders() {
        let html = render_note_html(
            "Doc",
            "# Head\n\n- [x] done\n- plain\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```rust\nlet x = 1 < 2;\n```\n",
        );
        assert!(html.contains("<h1"), "{html}");
        assert!(html.contains("checkbox\" disabled checked"), "{html}");
        assert!(html.contains("<table>"), "{html}");
        assert!(html.contains("let x = 1 &lt; 2;"), "{html}");
    }

    #[test]
    fn rtl_text_gets_direction_metadata() {
        let html = render_note_html("t", "سلام **دنیا**\n\n- English\n");
        assert!(html.contains("<html dir=\"auto\">"), "{html}");
        assert!(!html.contains("lang=\"en\""), "{html}");
        assert!(html.contains("<p dir=\"auto\">"), "{html}");
        assert!(html.contains("<li dir=\"auto\">"), "{html}");
        assert!(html.contains("<pre dir=\"auto\">سلام"), "{html}");
    }
}
