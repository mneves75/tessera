//! Self-contained, zero-network HTML export (plan U17).
//!
//! Guarantees zero external requests when opened in a browser:
//! - enforces `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:;">`
//! - escapes all raw HTML tags (`<script>`, `<iframe>`, inline handlers)
//! - replaces remote image URLs (`http://`, `https://`, `//`) with a static placeholder span
//! - embeds verified local vault images via `safe_save::read_bound_at_most` as `data:` URIs
//! - embeds MathJax inline/display SVGs without external fonts or scripts

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Cursor;
use std::path::{Component, Path};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageDecoder as _, ImageFormat, ImageReader, Limits, metadata::Orientation};
use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd,
};

use crate::preview::math::MathRenderer;

/// Maximum local image size embedded into an exported HTML file (8 MiB).
const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SVG_METADATA_BYTES: usize = 256 * 1024;
const MAX_SVG_METADATA_NODES: u32 = 4096;
const SVG_NS: &str = "http://www.w3.org/2000/svg";

const CSP_META: &str = r#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:;">"#;

const EMBEDDED_STYLE: &str = r#"
:root {
  color-scheme: light dark;
  --bg: #ffffff;
  --fg: #1a1a1c;
  --muted: #5b5b66;
  --border: #e3e3e8;
  --surface: #f5f5f7;
  --code-bg: #f5f5f7;
  --accent: #0b5bd3;
  --quote-bar: #c4c4cc;
  --measure: 68ch;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #0f1013;
    --fg: #e8eaf0;
    --muted: #a6a9b4;
    --border: #2a2c33;
    --surface: #17181d;
    --code-bg: #17181d;
    --accent: #7cb0ff;
    --quote-bar: #4a4d57;
  }
}
* { box-sizing: border-box; }
html {
  -webkit-text-size-adjust: 100%;
  scrollbar-gutter: stable;
}
@media (prefers-reduced-motion: no-preference) {
  html { scroll-behavior: smooth; }
}
body {
  margin: 0;
  background: var(--bg);
  color: var(--fg);
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
  font-size: 1rem;
  line-height: 1.65;
  overflow-wrap: break-word;
  font-synthesis-weight: none;
}
main {
  max-width: var(--measure);
  margin: 0 auto;
  padding: clamp(1.5rem, 5vw, 4rem) clamp(1rem, 4vw, 1.5rem) 4.5rem;
}
h1, h2, h3, h4, h5, h6 {
  margin: 1.6em 0 0.6em;
  line-height: 1.22;
  font-weight: 640;
  letter-spacing: -0.011em;
  text-wrap: balance;
  scroll-margin-top: 1.5rem;
}
h1 {
  font-size: clamp(1.75rem, 1.35rem + 1.2vw, 2.15rem);
  margin-top: 0;
  padding-bottom: 0.35em;
  border-bottom: 1px solid var(--border);
}
h2 { font-size: clamp(1.35rem, 1.15rem + 0.7vw, 1.6rem); }
h3 { font-size: 1.22rem; }
p { margin: 0 0 1em; text-wrap: pretty; }
::selection { background: color-mix(in oklab, var(--accent) 24%, transparent); }
a {
  color: var(--accent);
  text-decoration: underline;
  text-decoration-thickness: 0.08em;
  text-underline-offset: 0.18em;
}
a:hover { text-decoration-thickness: 0.14em; }
a:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; border-radius: 2px; }
.table-wrapper:focus-visible, pre:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
code, pre, kbd, samp {
  font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", monospace;
  font-size: 0.9em;
}
code {
  background: var(--code-bg);
  padding: 0.15em 0.35em;
  border-radius: 0.3rem;
  overflow-wrap: anywhere;
}
pre {
  background: var(--code-bg);
  border: 1px solid var(--border);
  border-radius: 0.5rem;
  padding: 0.9rem 1rem;
  max-inline-size: 100%;
  overflow-x: auto;
  overscroll-behavior-x: contain;
  tab-size: 4;
  line-height: 1.55;
  margin: 1.1em 0;
}
pre code {
  background: none;
  padding: 0;
  border-radius: 0;
  overflow-wrap: normal;
}
blockquote {
  margin: 1.2em 0;
  padding: 0.1em 0 0.1em 1em;
  border-left: 3px solid var(--quote-bar);
  color: var(--muted);
}
ul, ol { margin: 0 0 1em; padding-left: 1.5em; }
ol li::marker, .footnote-ref, .footnote-label { font-variant-numeric: tabular-nums; }
li { margin: 0.25em 0; }
li > p { margin-bottom: 0.35em; }
input[type="checkbox"] {
  width: 1em;
  height: 1em;
  margin-inline-end: 0.35em;
  vertical-align: -0.08em;
  accent-color: var(--accent);
}
hr {
  border: none;
  border-top: 1px solid var(--border);
  margin: 2.25em 0;
}
.table-wrapper {
  overflow-x: auto;
  overscroll-behavior-x: contain;
  max-inline-size: 100%;
  margin: 1.2em 0;
  border-radius: 0.3rem;
}
table {
  width: 100%;
  border-collapse: collapse;
  margin: 0;
  font-size: 0.95em;
  font-variant-numeric: tabular-nums;
}
th, td {
  border: 1px solid var(--border);
  padding: 0.5rem 0.65rem;
  text-align: start;
  vertical-align: top;
}
th { background: var(--surface); font-weight: 600; }
img {
  max-width: 100%;
  height: auto;
  border-radius: 0.4rem;
}
.remote-image, .blocked-link {
  display: inline-block;
  padding: 0.1rem 0.4rem;
  border: 1px dashed var(--border);
  border-radius: 0.3rem;
  color: var(--muted);
  font-size: 0.9em;
  text-decoration: none;
}
.math-inline svg { display: inline-block; vertical-align: middle; }
.math-display { margin: 1.2em 0; max-inline-size: 100%; overflow-x: auto; text-align: center; }
.math-display svg { max-width: 100%; height: auto; }
.math-fallback { color: var(--muted); }
.footnote-definition {
  margin-top: 0.8em;
  padding-top: 0.6em;
  border-top: 1px solid var(--border);
  font-size: 0.9em;
  color: var(--muted);
  scroll-margin-top: 1.5rem;
}
.wikilink {
  color: var(--accent);
  text-decoration: none;
  border-bottom: 1px dotted var(--accent);
}
@media (forced-colors: active) {
  :root { --bg: Canvas; --fg: CanvasText; --muted: GrayText; --border: ButtonBorder; --surface: Canvas; --code-bg: Canvas; --accent: LinkText; --quote-bar: ButtonBorder; }
}
@media print {
  :root { color-scheme: light; --bg: #ffffff; --fg: #111111; --muted: #444444; --border: #cccccc; --surface: #f2f2f2; --code-bg: #f2f2f2; --accent: #111111; }
  body { font-size: 11pt; }
  main { max-width: none; padding: 0; }
  a { color: inherit; text-decoration: underline; }
  .table-wrapper { overflow: visible; }
  pre, blockquote, table, figure { break-inside: avoid; }
  h1, h2, h3 { break-after: avoid; }
  img { break-inside: avoid; }
}
"#;

/// Exports `markdown` into a self-contained HTML5 document that triggers zero network requests.
pub fn export_html(
    markdown: &str,
    title: &str,
    vault: Option<&Path>,
    note_dir: Option<&Path>,
    math: Option<&MathRenderer>,
) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS;

    let mut html = String::with_capacity(EMBEDDED_STYLE.len() + markdown.len() * 2 + 256);
    html.push_str(
        "<!DOCTYPE html>\n<html lang=\"pt-BR\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta name=\"color-scheme\" content=\"light dark\">\n",
    );
    html.push_str(CSP_META);
    html.push_str("\n<title>");
    push_escaped_html(&mut html, title);
    html.push_str("</title>\n<style>");
    html.push_str(EMBEDDED_STYLE);
    html.push_str("</style>\n</head>\n<body>\n<main>\n");
    let mut state = RenderState {
        vault,
        note_dir,
        math,
        image: None,
        link_stack: Vec::new(),
        table_alignments: Vec::new(),
        in_table_head: false,
        in_table_body: false,
        table_col: 0,
        in_code_block: false,
        in_heading: None,
        heading_text: String::new(),
        heading_html: String::new(),
        heading_counts: HashMap::new(),
        heading_redirects: HashMap::new(),
    };

    if markdown.contains("[^") {
        let mut footnote_ids = Vec::new();
        for event in Parser::new_ext(markdown, options) {
            if let Event::Start(Tag::FootnoteDefinition(label)) = event {
                let mut fn_id = String::from("fn-");
                push_slug_id(&mut fn_id, &label);
                state.heading_counts.insert(fn_id.clone(), 1);
                footnote_ids.push(fn_id);
            }
        }
        if !footnote_ids.is_empty() {
            let mut sim_counts = state.heading_counts.clone();
            let mut active_id: Option<String> = None;
            let mut heading_text = String::new();
            let mut in_image = false;
            for event in Parser::new_ext(markdown, options) {
                match event {
                    Event::Start(Tag::Heading { id, .. }) => {
                        active_id = Some(id.map(Into::into).unwrap_or_default());
                        heading_text.clear();
                    }
                    Event::Start(Tag::Image { .. }) if active_id.is_some() => in_image = true,
                    Event::End(TagEnd::Image) if active_id.is_some() => in_image = false,
                    Event::Text(t) | Event::Code(t) if active_id.is_some() && !in_image => {
                        heading_text.push_str(&t);
                    }
                    Event::SoftBreak | Event::HardBreak if active_id.is_some() && !in_image => {
                        heading_text.push(' ');
                    }
                    Event::End(TagEnd::Heading(_)) => {
                        if let Some(explicit) = active_id.take() {
                            let raw = if explicit.is_empty() {
                                heading_text.trim()
                            } else {
                                explicit.trim()
                            };
                            let mut base = String::new();
                            push_slug_id(&mut base, raw);
                            let assigned = unique_heading_id(raw, &mut sim_counts);
                            if state.heading_counts.contains_key(&base) && assigned != base {
                                state.heading_redirects.entry(base).or_insert(assigned);
                            }
                            heading_text.clear();
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    for event in Parser::new_ext(markdown, options) {
        render_event(&mut html, event, &mut state);
    }
    html.push_str("</main>\n</body>\n</html>\n");
    html
}

struct PendingImage {
    dest_url: String,
    title: String,
    alt: String,
}

enum LinkKind {
    Anchor,
    Blocked,
}

struct RenderState<'a> {
    vault: Option<&'a Path>,
    note_dir: Option<&'a Path>,
    math: Option<&'a MathRenderer>,
    image: Option<PendingImage>,
    link_stack: Vec<LinkKind>,
    table_alignments: Vec<Alignment>,
    in_table_head: bool,
    in_table_body: bool,
    table_col: usize,
    in_code_block: bool,
    in_heading: Option<(u8, Option<String>)>,
    heading_text: String,
    heading_html: String,
    heading_counts: HashMap<String, usize>,
    heading_redirects: HashMap<String, String>,
}

fn render_image_event(out: &mut String, event: Event<'_>, state: &mut RenderState<'_>) {
    let Some(pending) = &mut state.image else {
        return;
    };
    match event {
        Event::End(TagEnd::Image) => {
            if let Some(img) = state.image.take() {
                emit_image(out, &img, state.vault, state.note_dir);
            }
        }
        Event::Text(t) | Event::Code(t) => pending.alt.push_str(&t),
        Event::SoftBreak | Event::HardBreak => pending.alt.push(' '),
        _ => {}
    }
}

fn render_start_tag(out: &mut String, tag: Tag<'_>, state: &mut RenderState<'_>) {
    match tag {
        Tag::Paragraph => out.push_str("<p>"),
        Tag::Heading { level, id, .. } => {
            state.in_heading = Some((heading_num(level), id.map(Into::into)));
            state.heading_text.clear();
            state.heading_html.clear();
        }
        Tag::BlockQuote(_) => out.push_str("<blockquote>\n"),
        Tag::CodeBlock(kind) => {
            state.in_code_block = true;
            match kind {
                CodeBlockKind::Fenced(lang) if !lang.trim().is_empty() => {
                    out.push_str("<pre><code class=\"language-");
                    push_escaped_html(out, lang.trim());
                    out.push_str("\">");
                }
                _ => out.push_str("<pre><code>"),
            }
        }
        Tag::HtmlBlock => {}
        Tag::List(None) => out.push_str("<ul>\n"),
        Tag::List(Some(1)) => out.push_str("<ol>\n"),
        Tag::List(Some(start)) => {
            let _ = writeln!(out, "<ol start=\"{start}\">");
        }
        Tag::Item => out.push_str("<li>"),
        Tag::FootnoteDefinition(label) => {
            out.push_str("<div class=\"footnote-definition\" id=\"fn-");
            push_slug_id(out, &label);
            out.push_str("\"><span class=\"footnote-label\">[");
            push_escaped_html(out, &label);
            out.push_str("]</span> ");
        }
        Tag::Table(alignments) => {
            state.table_alignments = alignments;
            state.in_table_body = false;
            out.push_str(
                "<div class=\"table-wrapper\" tabindex=\"0\" role=\"region\" aria-label=\"Tabela\">\n<table>\n",
            );
        }
        Tag::TableHead => {
            state.in_table_head = true;
            state.table_col = 0;
            out.push_str("<thead>\n<tr>");
        }
        Tag::TableRow => {
            if !state.in_table_head && !state.in_table_body {
                out.push_str("<tbody>\n");
                state.in_table_body = true;
            }
            state.table_col = 0;
            out.push_str("<tr>");
        }
        Tag::TableCell => {
            let tag_name = if state.in_table_head { "th" } else { "td" };
            let scope_attr = if state.in_table_head {
                " scope=\"col\""
            } else {
                ""
            };
            let align_attr = match state.table_alignments.get(state.table_col) {
                Some(Alignment::Left) => " style=\"text-align:left\"",
                Some(Alignment::Center) => " style=\"text-align:center\"",
                Some(Alignment::Right) => " style=\"text-align:right\"",
                _ => "",
            };
            state.table_col += 1;
            out.push('<');
            out.push_str(tag_name);
            out.push_str(scope_attr);
            out.push_str(align_attr);
            out.push('>');
        }
        Tag::Emphasis => out.push_str("<em>"),
        Tag::Strong => out.push_str("<strong>"),
        Tag::Strikethrough => out.push_str("<del>"),
        Tag::Superscript => out.push_str("<sup>"),
        Tag::Subscript => out.push_str("<sub>"),
        Tag::Link {
            link_type,
            dest_url,
            title,
            ..
        } => {
            if matches!(link_type, LinkType::WikiLink { .. }) {
                let mut slug = String::new();
                push_slug_id(&mut slug, &dest_url);
                let target = state
                    .heading_redirects
                    .get(&slug)
                    .map(String::as_str)
                    .unwrap_or(&slug);
                out.push_str("<a class=\"wikilink\" href=\"#");
                out.push_str(target);
                out.push_str("\">");
                state.link_stack.push(LinkKind::Anchor);
            } else if is_dangerous_url(&dest_url) {
                out.push_str("<span class=\"blocked-link\">");
                state.link_stack.push(LinkKind::Blocked);
            } else {
                out.push_str("<a href=\"");
                if matches!(link_type, LinkType::Email) && !dest_url.starts_with("mailto:") {
                    out.push_str("mailto:");
                }
                push_escaped_html(out, &dest_url);
                out.push('"');
                if !title.is_empty() {
                    out.push_str(" title=\"");
                    push_escaped_html(out, &title);
                    out.push('"');
                }
                out.push('>');
                state.link_stack.push(LinkKind::Anchor);
            }
        }
        Tag::Image {
            dest_url, title, ..
        } => {
            state.image = Some(PendingImage {
                dest_url: dest_url.into_string(),
                title: title.into_string(),
                alt: String::new(),
            });
        }
        Tag::DefinitionList => out.push_str("<dl>\n"),
        Tag::DefinitionListTitle => out.push_str("<dt>"),
        Tag::DefinitionListDefinition => out.push_str("<dd>"),
        Tag::MetadataBlock(_) => {}
    }
}

fn render_end_tag(out: &mut String, end: TagEnd, state: &mut RenderState<'_>) {
    match end {
        TagEnd::Paragraph => out.push_str("</p>\n"),
        TagEnd::Heading(level) => {
            let n = heading_num(level);
            let _ = writeln!(out, "</h{n}>");
        }
        TagEnd::BlockQuote(_) => out.push_str("</blockquote>\n"),
        TagEnd::CodeBlock => {
            state.in_code_block = false;
            out.push_str("</code></pre>\n");
        }
        TagEnd::HtmlBlock => {}
        TagEnd::List(ordered) => out.push_str(if ordered { "</ol>\n" } else { "</ul>\n" }),
        TagEnd::Item => out.push_str("</li>\n"),
        TagEnd::FootnoteDefinition => out.push_str("</div>\n"),
        TagEnd::Table => {
            if state.in_table_body {
                out.push_str("</tbody>\n");
                state.in_table_body = false;
            }
            out.push_str("</table>\n</div>\n");
        }
        TagEnd::TableHead => {
            state.in_table_head = false;
            out.push_str("</tr>\n</thead>\n");
        }
        TagEnd::TableRow => out.push_str("</tr>\n"),
        TagEnd::TableCell => {
            out.push_str(if state.in_table_head {
                "</th>"
            } else {
                "</td>"
            });
        }
        TagEnd::Emphasis => out.push_str("</em>"),
        TagEnd::Strong => out.push_str("</strong>"),
        TagEnd::Strikethrough => out.push_str("</del>"),
        TagEnd::Superscript => out.push_str("</sup>"),
        TagEnd::Subscript => out.push_str("</sub>"),
        TagEnd::Link => match state.link_stack.pop() {
            Some(LinkKind::Blocked) => out.push_str("</span>"),
            _ => out.push_str("</a>"),
        },
        TagEnd::Image => {}
        TagEnd::DefinitionList => out.push_str("</dl>\n"),
        TagEnd::DefinitionListTitle => out.push_str("</dt>\n"),
        TagEnd::DefinitionListDefinition => out.push_str("</dd>\n"),
        TagEnd::MetadataBlock(_) => {}
    }
}

fn flush_heading(
    out: &mut String,
    state: &mut RenderState<'_>,
    n: u8,
    explicit_id: Option<String>,
) {
    let slug = unique_heading_id(
        explicit_id.as_deref().unwrap_or(&state.heading_text),
        &mut state.heading_counts,
    );
    state.heading_text.clear();
    out.push_str("<h");
    out.push(char::from(b'0' + n));
    if !slug.is_empty() {
        out.push_str(" id=\"");
        out.push_str(&slug);
        out.push('"');
    }
    out.push('>');
    out.push_str(&state.heading_html);
    state.heading_html.clear();
    out.push_str("</h");
    out.push(char::from(b'0' + n));
    out.push_str(">\n");
}

fn render_event(out: &mut String, event: Event<'_>, state: &mut RenderState<'_>) {
    if state.in_heading.is_some() {
        if let Event::End(TagEnd::Heading(level)) = event {
            let (_, explicit_id) = state.in_heading.take().expect("heading active");
            flush_heading(out, state, heading_num(level), explicit_id);
            return;
        }
        if state.image.is_none() {
            match &event {
                Event::Text(t) | Event::Code(t) => state.heading_text.push_str(t),
                Event::SoftBreak | Event::HardBreak => state.heading_text.push(' '),
                _ => {}
            }
        }
        let mut buf = std::mem::take(&mut state.heading_html);
        render_event_inner(&mut buf, event, state);
        state.heading_html = buf;
        return;
    }
    render_event_inner(out, event, state);
}

fn render_event_inner(out: &mut String, event: Event<'_>, state: &mut RenderState<'_>) {
    if state.image.is_some() {
        render_image_event(out, event, state);
        return;
    }
    match event {
        Event::Start(tag) => render_start_tag(out, tag, state),
        Event::End(end) => render_end_tag(out, end, state),
        Event::Text(text) => push_escaped_html(out, &text),
        Event::Code(code) => {
            out.push_str("<code>");
            push_escaped_html(out, &code);
            out.push_str("</code>");
        }
        Event::InlineMath(tex) => {
            if let Some(rendered) = state.math.and_then(|r| r.render(&tex, false).ok()) {
                out.push_str("<span class=\"math-inline\">");
                out.push_str(&rendered.svg);
                out.push_str("</span>");
            } else {
                out.push_str("<code class=\"math-fallback\">$");
                push_escaped_html(out, &tex);
                out.push_str("$</code>");
            }
        }
        Event::DisplayMath(tex) => {
            if let Some(rendered) = state.math.and_then(|r| r.render(&tex, true).ok()) {
                out.push_str("<div class=\"math-display\">");
                out.push_str(&rendered.svg);
                out.push_str("</div>\n");
            } else {
                out.push_str("<pre class=\"math-fallback\"><code>$$");
                push_escaped_html(out, &tex);
                out.push_str("$$</code></pre>\n");
            }
        }
        Event::Html(raw) | Event::InlineHtml(raw) => {
            // Escape raw HTML so Markdown cannot inject <script>, <iframe>, or <img src="http...">.
            push_escaped_html(out, &raw);
        }
        Event::FootnoteReference(label) => {
            out.push_str("<sup class=\"footnote-ref\"><a href=\"#fn-");
            push_slug_id(out, &label);
            out.push_str("\">[");
            push_escaped_html(out, &label);
            out.push_str("]</a></sup>");
        }
        Event::SoftBreak => out.push(if state.in_code_block { '\n' } else { ' ' }),
        Event::HardBreak => out.push_str("<br>\n"),
        Event::Rule => out.push_str("<hr>\n"),
        Event::TaskListMarker(checked) => {
            out.push_str(if checked {
                "<input type=\"checkbox\" disabled checked> "
            } else {
                "<input type=\"checkbox\" disabled> "
            });
        }
    }
}

fn emit_image(out: &mut String, img: &PendingImage, vault: Option<&Path>, note_dir: Option<&Path>) {
    let url = img.dest_url.trim();
    if is_remote_url(url) {
        let label = if img.alt.trim().is_empty() {
            "sem descrição"
        } else {
            img.alt.trim()
        };
        out.push_str("<span class=\"remote-image\">[Imagem externa: ");
        push_escaped_html(out, label);
        out.push_str("]</span>");
        return;
    }

    if let Some((mime, bytes)) = read_vault_image(url, vault, note_dir) {
        out.push_str("<img src=\"data:");
        out.push_str(mime);
        out.push_str(";base64,");
        out.reserve(bytes.len().div_ceil(3) * 4);
        STANDARD.encode_string(&bytes, out);
        out.push_str("\" alt=\"");
        push_escaped_html(out, &img.alt);
        out.push('"');
        if !img.title.is_empty() {
            out.push_str(" title=\"");
            push_escaped_html(out, &img.title);
            out.push('"');
        }
        if let Some((width, height)) = intrinsic_dimensions(mime, &bytes) {
            let _ = write!(out, " width=\"{width}\" height=\"{height}\"");
        }
        out.push('>');
    } else {
        let label = if img.alt.trim().is_empty() {
            "imagem local"
        } else {
            img.alt.trim()
        };
        out.push_str("<span class=\"remote-image\">[Imagem indisponível: ");
        push_escaped_html(out, label);
        out.push_str("]</span>");
    }
}

fn intrinsic_dimensions(mime: &str, bytes: &[u8]) -> Option<(u32, u32)> {
    let format = match mime {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => return webp_dimensions(bytes),
        "image/svg+xml" => return svg_dimensions(bytes),
        _ => return None,
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_IMAGE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    oriented_dimensions(decoder.dimensions(), decoder.orientation().ok()?)
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
    // Browsers differ on WebP orientation. Reject any EXIF chunk without allocating it.
    decoder.set_memory_limit(0);
    if !matches!(decoder.exif_metadata(), Ok(None)) {
        return None;
    }
    oriented_dimensions(decoder.dimensions(), Orientation::NoTransforms)
}

fn oriented_dimensions(
    (width, height): (u32, u32),
    orientation: Orientation,
) -> Option<(u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }

    // Browsers honor EXIF orientation when laying out the decoded image.
    match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => Some((height, width)),
        _ => Some((width, height)),
    }
}

fn svg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() > MAX_SVG_METADATA_BYTES {
        return None;
    }
    let xml = std::str::from_utf8(bytes).ok()?;
    let doc = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            nodes_limit: MAX_SVG_METADATA_NODES,
            ..Default::default()
        },
    )
    .ok()?;
    let root = doc.root_element();
    if !root.has_tag_name((SVG_NS, "svg")) || root.attribute("style").is_some() {
        return None;
    }
    let width = svg_pixels(root.attribute("width")?)?;
    let height = svg_pixels(root.attribute("height")?)?;
    if doc.descendants().any(|node| {
        node.has_tag_name((SVG_NS, "style"))
            || node.pi().is_some_and(|pi| pi.target == "xml-stylesheet")
            || matches!(node.attribute("attributeName"), Some("width" | "height"))
    }) {
        return None;
    }
    Some((width, height))
}

fn svg_pixels(value: &str) -> Option<u32> {
    let value = value.trim();
    let pixels = value.strip_suffix("px").unwrap_or(value).parse().ok()?;
    (pixels > 0).then_some(pixels)
}

fn read_vault_image(
    raw_url: &str,
    vault: Option<&Path>,
    note_dir: Option<&Path>,
) -> Option<(&'static str, Vec<u8>)> {
    let vault = vault?;
    let base_dir = note_dir.unwrap_or(vault);

    if raw_url.is_empty() || is_remote_url(raw_url) || has_url_scheme(raw_url) {
        return None;
    }

    let decoded = percent_decode(raw_url)?;
    if decoded.contains('\0') {
        return None;
    }

    let rel_path = Path::new(&decoded);
    if rel_path.is_absolute() {
        return None;
    }

    let canon_vault = vault.canonicalize().ok()?;
    let canon_base = base_dir.canonicalize().ok()?;
    let base_rel = canon_base.strip_prefix(&canon_vault).ok()?;

    // Normalize lexically from vault root so `..` can never step above the vault.
    let mut parts: Vec<std::ffi::OsString> = base_rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_os_string()),
            _ => None,
        })
        .collect();

    for comp in rel_path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(s) => parts.push(s.to_os_string()),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }

    if parts.is_empty() {
        return None;
    }

    // Walk component-by-component from the canonicalized vault root, refusing hidden entries and symlinks.
    let mut cursor = canon_vault.clone();
    for part in &parts {
        if part.as_encoded_bytes().starts_with(b".") {
            return None;
        }
        cursor.push(part);
        let meta = std::fs::symlink_metadata(&cursor).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
    }

    let canon_file = cursor.canonicalize().ok()?;
    if !canon_file.starts_with(&canon_vault) || canon_file == canon_vault {
        return None;
    }

    let mime = image_mime(&canon_file)?;
    let (bytes, _) = safe_save::read_bound_at_most(&canon_file, MAX_IMAGE_BYTES).ok()?;
    Some((mime, bytes))
}

fn image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

fn is_remote_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("//")
}

fn has_url_scheme(url: &str) -> bool {
    let trimmed = url.trim();
    if let Some(colon) = trimmed.find(':') {
        let before = &trimmed[..colon];
        !before.is_empty()
            && before
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    } else {
        false
    }
}

fn starts_with_ignore_ws_and_case(url: &str, scheme: &[u8]) -> bool {
    let mut matched = 0usize;
    for ch in url.chars() {
        if ch.is_ascii_whitespace() || ch.is_control() {
            continue;
        }
        if !ch.is_ascii() || (ch as u8).to_ascii_lowercase() != scheme[matched] {
            return false;
        }
        matched += 1;
        if matched == scheme.len() {
            return true;
        }
    }
    false
}

fn is_dangerous_url(url: &str) -> bool {
    [b"javascript:".as_slice(), b"vbscript:", b"file:", b"data:"]
        .into_iter()
        .any(|scheme| starts_with_ignore_ws_and_case(url, scheme))
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn heading_num(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn push_slug_id(out: &mut String, raw: &str) {
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c.to_ascii_lowercase());
        } else {
            out.push('-');
        }
    }
}

fn unique_heading_id(raw: &str, counts: &mut HashMap<String, usize>) -> String {
    let mut base = String::new();
    push_slug_id(&mut base, raw.trim());
    if base.is_empty() {
        return base;
    }
    let next = counts.entry(base.clone()).or_insert(0);
    *next += 1;
    if *next == 1 {
        return base;
    }
    let mut suffix = *next;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !counts.contains_key(&candidate) {
            counts.insert(candidate.clone(), 1);
            return candidate;
        }
        suffix += 1;
    }
}

fn push_escaped_html(out: &mut String, text: &str) {
    let mut last = 0usize;
    for (idx, &b) in text.as_bytes().iter().enumerate() {
        let escaped = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => continue,
        };
        out.push_str(&text[last..idx]);
        out.push_str(escaped);
        last = idx + 1;
    }
    out.push_str(&text[last..]);
}

#[cfg(test)]
pub(crate) fn encode_base64(input: &[u8]) -> String {
    STANDARD.encode(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_raster_reserves_oriented_dimensions_and_keeps_each_label() {
        use image::ExtendedColorType;
        use image::codecs::jpeg::JpegEncoder;

        let dir = tempfile::tempdir().expect("tempdir");
        let mut jpeg = Vec::new();
        JpegEncoder::new(&mut jpeg)
            .encode(&[128; 24], 4, 2, ExtendedColorType::Rgb8)
            .expect("encode JPEG");
        // APP1 EXIF with an IFD0 orientation tag set to 6 (90° clockwise).
        jpeg.splice(
            2..2,
            *b"\xFF\xE1\x00\x22Exif\0\0II\x2A\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0",
        );
        std::fs::write(dir.path().join("foto.jpg"), &jpeg).expect("write JPEG");

        let html = export_html(
            "![Primeira](foto.jpg \"Legenda A\")\n\n![Segunda](foto.jpg \"Legenda B\")",
            "Nota",
            Some(dir.path()),
            None,
            None,
        );
        let data = encode_base64(&jpeg);
        assert!(html.contains(&format!(
            "<img src=\"data:image/jpeg;base64,{data}\" alt=\"Primeira\" title=\"Legenda A\" width=\"2\" height=\"4\">"
        )));
        assert!(html.contains(&format!(
            "<img src=\"data:image/jpeg;base64,{data}\" alt=\"Segunda\" title=\"Legenda B\" width=\"2\" height=\"4\">"
        )));
    }

    #[test]
    fn embedded_images_without_readable_raster_dimensions_keep_the_existing_markup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let png = b"\x89PNG\r\n\x1A\n\0\0\0\x0DIHDR";
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 8"/>"#;
        std::fs::write(dir.path().join("incompleta.png"), png).expect("write PNG");
        std::fs::write(dir.path().join("icone.svg"), svg).expect("write SVG");

        let html = export_html(
            "![Incompleta](incompleta.png)\n\n![Ícone](icone.svg)",
            "Nota",
            Some(dir.path()),
            None,
            None,
        );
        assert!(html.contains(&format!(
            "<img src=\"data:image/png;base64,{}\" alt=\"Incompleta\">",
            encode_base64(png)
        )));
        assert!(html.contains(&format!(
            "<img src=\"data:image/svg+xml;base64,{}\" alt=\"Ícone\">",
            encode_base64(svg)
        )));
    }

    #[test]
    fn export_reserves_sizes_for_plain_webp_and_explicit_svg() {
        use image::{ExtendedColorType, ImageEncoder as _, codecs::webp::WebPEncoder};

        let dir = tempfile::tempdir().expect("tempdir");
        let mut webp = Vec::new();
        WebPEncoder::new_lossless(&mut webp)
            .encode(&[128; 24], 4, 2, ExtendedColorType::Rgb8)
            .expect("encode plain WebP");
        std::fs::write(dir.path().join("simples.webp"), &webp).expect("write plain WebP");
        webp.clear();
        let mut encoder = WebPEncoder::new_lossless(&mut webp);
        encoder
            .set_exif_metadata(
                b"II\x2A\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec(),
            )
            .expect("EXIF orientation");
        encoder
            .write_image(&[128; 24], 4, 2, ExtendedColorType::Rgb8)
            .expect("encode WebP");
        std::fs::write(dir.path().join("foto.webp"), &webp).expect("write WebP");
        let exif_chunk = webp
            .windows(4)
            .position(|b| b == b"EXIF")
            .expect("EXIF chunk");
        webp[exif_chunk + 4..exif_chunk + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        std::fs::write(dir.path().join("truncada.webp"), &webp).expect("write truncated WebP");
        std::fs::write(
            dir.path().join("icone.svg"),
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="12px" height="8"/>"#,
        )
        .expect("write SVG");
        std::fs::write(
            dir.path().join("estilo.svg"),
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="8"><style>svg { width: 20px; }</style></svg>"#,
        )
        .expect("write SVG with style");

        let html = export_html(
            "![Simples](simples.webp)\n\n![Foto](foto.webp)\n\n![Truncada](truncada.webp)\n\n![Ícone](icone.svg)\n\n![Estilo](estilo.svg)",
            "Nota",
            Some(dir.path()),
            None,
            None,
        );
        assert!(html.contains("alt=\"Simples\" width=\"4\" height=\"2\">"));
        assert!(html.contains("alt=\"Foto\">"));
        assert!(html.contains("alt=\"Ícone\" width=\"12\" height=\"8\">"));
        assert!(html.contains("alt=\"Truncada\">"));
        assert!(html.contains("alt=\"Estilo\">"));
    }

    #[test]
    fn table_renders_inside_keyboard_accessible_wrapper_with_col_scope() {
        let md = "| Coluna A | Coluna B | Coluna C |\n| :--- | :---: | ---: |\n| 1 | 2 | <script>alert(1)</script> |\n";
        let html = export_html(md, "Tabela", None, None, None);

        assert!(html.contains(
            "<div class=\"table-wrapper\" tabindex=\"0\" role=\"region\" aria-label=\"Tabela\">\n<table>\n"
        ));
        assert!(html.contains("</table>\n</div>\n"));
        assert!(html.contains("<th scope=\"col\" style=\"text-align:left\">Coluna A</th>"));
        assert!(html.contains("<th scope=\"col\" style=\"text-align:center\">Coluna B</th>"));
        assert!(html.contains("<th scope=\"col\" style=\"text-align:right\">Coluna C</th>"));
        assert!(html.contains("<td style=\"text-align:left\">1</td>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains(CSP_META));
        assert!(html.contains("<meta name=\"color-scheme\" content=\"light dark\">"));
        assert!(html.contains(":root {\n  color-scheme: light dark;"));
        assert!(html.contains(".table-wrapper:focus-visible, pre:focus-visible"));
        assert!(html.contains(".table-wrapper { overflow: visible; }"));
        assert!(html.contains("scrollbar-gutter: stable;"));
        assert!(html.contains("scroll-margin-top: 1.5rem;"));
        assert!(html.contains("prefers-reduced-motion: no-preference"));
    }

    #[test]
    fn headings_emit_deduplicated_ids_matching_wikilinks() {
        let md = "# Resumo\n\n[[Resumo]]\n\n## Resumo 2\n\n## Resumo\n\n[[Resumo 2]]\n";
        let html = export_html(md, "Títulos", None, None, None);
        assert!(html.contains("<h1 id=\"resumo\">Resumo</h1>"));
        assert!(html.contains("<h2 id=\"resumo-2\">Resumo 2</h2>"));
        assert!(html.contains("<h2 id=\"resumo-3\">Resumo</h2>"));
        assert!(html.contains("<a class=\"wikilink\" href=\"#resumo\">Resumo</a>"));
    }

    #[test]
    fn rich_note_preserves_anchors_dimensions_and_safe_csp() {
        use image::codecs::png::PngEncoder;
        use image::{ExtendedColorType, ImageEncoder as _};

        let dir = tempfile::tempdir().expect("tempdir");
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(
                &vec![140u8; 320 * 180 * 3],
                320,
                180,
                ExtendedColorType::Rgb8,
            )
            .expect("encode PNG");
        std::fs::write(dir.path().join("grafico.png"), &png).expect("write PNG");
        std::fs::write(
            dir.path().join("diagrama.svg"),
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="80" viewBox="0 0 240 80"><rect width="240" height="80" rx="8" fill="#0b5bd3"/></svg>"##,
        )
        .expect("write SVG");

        let md = "\
# Nota de Auditoria Web\n\n\
Um parágrafo longo com palavra sem quebra `https://example.invalid/caminho/muito/longo/para/quebrar/em/tela/estreita/sem/transbordamento/horizontal` e link [[Secao Tecnica]] além de nota[^n1].\n\n\
## Secao Tecnica\n\n\
Equação em linha $E = mc^2$ e bloco:\n\n\
$$\n\\sum_{k=1}^{n} k = \\frac{n(n+1)}{2}\n$$\n\n\
## Secao Tecnica\n\n\
- [x] Tarefa concluída\n- [ ] Tarefa pendente\n\n\
| Métrica | Linha de Base | Candidata | Ganho |\n\
| :--- | ---: | ---: | ---: |\n\
| Busca reversa exata | 12.84 ms | 0.15 ms | 86.8x |\n\
| Leitura do cofre | 29.34 ms | 4.92 ms | 5.97x |\n\
| Exportação HTML completa com colunas extras | 1.314 ms | 0.824 ms | 1.60x |\n\n\
```rust\nfn exemplo_muito_longo_para_rolagem_horizontal_em_mobile(alpha: usize, beta: usize, gamma: usize, delta: usize) -> usize { alpha + beta + gamma + delta }\n```\n\n\
![Gráfico Local](grafico.png \"Gráfico com dimensões reservadas\")\n\n\
![Diagrama SVG](diagrama.svg)\n\n\
![Externa](https://example.com/blocked.png)\n\n\
[^n1]: Nota de rodapé verificada com rolagem segura.\n";

        let math = MathRenderer::start();
        let html = export_html(md, "Auditoria Web", Some(dir.path()), None, Some(&math));
        assert!(html.contains("<h2 id=\"secao-tecnica\">Secao Tecnica</h2>"));
        assert!(html.contains("<h2 id=\"secao-tecnica-2\">Secao Tecnica</h2>"));
        assert!(html.contains("width=\"320\" height=\"180\""));
        assert!(html.contains("width=\"240\" height=\"80\""));
        assert!(html.contains("<svg"));
        assert!(html.contains(CSP_META));
    }

    #[test]
    #[ignore = "release benchmark, run with --ignored --nocapture"]
    fn bench_export_large_markdown() {
        use std::fmt::Write as _;
        use std::hint::black_box;
        use std::time::Instant;

        let mut md = String::with_capacity(260_000);
        for i in 0..500 {
            let _ = writeln!(md, "## Capítulo {i}: & <teste> \"aspas\"\n");
            let _ = writeln!(
                md,
                "Texto com `código <inline>` & [[Link {i}]] e [url](https://example.com/?a=1&b=2) 'simples'.\n"
            );
            let _ = writeln!(
                md,
                "| Col A | Col B | Col C |\n| --- | ---: | :---: |\n| {i} & <1> | 123.45 | `ok` |\n"
            );
            let _ = writeln!(
                md,
                "```rust\nfn f_{i}(x: i32) -> bool {{ x < 10 && x > 0 }}\n```\n"
            );
        }
        let mut min_ns = u128::MAX;
        for _ in 0..5 {
            let start = Instant::now();
            let out = black_box(export_html(black_box(&md), "Benchmark", None, None, None));
            min_ns = min_ns.min(start.elapsed().as_nanos());
            assert!(out.len() > md.len());
        }
        println!("html_export_bytes={} min_ns={min_ns}", md.len());
    }

    #[test]
    fn heading_id_does_not_collide_with_footnote_definition_id() {
        let md = "Veja [[fn-1]].\n\n# fn-1\n\nTexto com referência[^1].\n\n[^1]: Nota de rodapé.\n";
        let html = export_html(md, "Colisao", None, None, None);
        assert_eq!(html.matches("id=\"fn-1\"").count(), 1);
        assert!(html.contains("<a class=\"wikilink\" href=\"#fn-1-2\">fn-1</a>"));
        assert!(html.contains("<div class=\"footnote-definition\" id=\"fn-1\">"));
        assert!(html.contains("<h1 id=\"fn-1-2\">fn-1</h1>"));
    }
}
