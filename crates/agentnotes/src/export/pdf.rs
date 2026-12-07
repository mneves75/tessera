//! Pure-Rust multi-page PDF 1.4 generator with selectable WinAnsi text layer (plan U17).
//!
//! Generates standard PDF 1.4 documents with zero external dependencies, using the PDF built-in
//! Type1 font family (`Helvetica`, `Helvetica-Bold`, `Courier`, `Helvetica-Oblique`) with
//! `/Encoding /WinAnsiEncoding` so Portuguese characters (`áéíóúâêôãõç...`) render and copy
//! cleanly.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::Write as _;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use unicode_normalization::UnicodeNormalization as _;

use crate::slides::Slide;

const A4_WIDTH: f32 = 595.0;
const A4_HEIGHT: f32 = 842.0;

const SLIDE_WIDTH: f32 = 842.0;
const SLIDE_HEIGHT: f32 = 474.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PdfFont {
    Regular,
    Bold,
    Mono,
    Italic,
}

impl PdfFont {
    fn resource_name(self) -> &'static str {
        match self {
            PdfFont::Regular => "/F1",
            PdfFont::Bold => "/F2",
            PdfFont::Mono => "/F3",
            PdfFont::Italic => "/F4",
        }
    }

    fn avg_width_ratio(self) -> f32 {
        match self {
            PdfFont::Regular => 0.51,
            PdfFont::Bold => 0.55,
            PdfFont::Mono => 0.60,
            PdfFont::Italic => 0.51,
        }
    }
}

#[derive(Clone)]
struct Span {
    text: String,
    font: PdfFont,
}

struct PageBuilder {
    width: f32,
    height: f32,
    margin_x: f32,
    margin_top: f32,
    margin_bottom: f32,
    y: f32,
    pages: Vec<Vec<u8>>,
    current: Vec<u8>,
}

impl PageBuilder {
    fn new(width: f32, height: f32, margin_x: f32, margin_top: f32, margin_bottom: f32) -> Self {
        Self {
            width,
            height,
            margin_x,
            margin_top,
            margin_bottom,
            y: height - margin_top,
            pages: Vec::new(),
            current: Vec::new(),
        }
    }

    fn content_width(&self) -> f32 {
        self.width - 2.0 * self.margin_x
    }

    fn ensure_space(&mut self, needed: f32, allow_page_break: bool) -> bool {
        if self.y - needed >= self.margin_bottom {
            return true;
        }
        if !allow_page_break {
            return false;
        }
        self.new_page();
        true
    }

    fn new_page(&mut self) {
        let finished = std::mem::take(&mut self.current);
        self.pages.push(finished);
        self.y = self.height - self.margin_top;
    }

    fn draw_text_line(
        &mut self,
        x: f32,
        y: f32,
        font: PdfFont,
        size: f32,
        rgb: [f32; 3],
        text: &str,
    ) {
        if text.is_empty() {
            return;
        }
        append_text_cmd(&mut self.current, x, y, font, size, rgb, text);
    }

    fn draw_spans_line(&mut self, x: f32, y: f32, size: f32, rgb: [f32; 3], spans: &[Span]) {
        let mut cursor_x = x;
        for span in spans {
            if span.text.is_empty() {
                continue;
            }
            self.draw_text_line(cursor_x, y, span.font, size, rgb, &span.text);
            cursor_x += estimate_width(&span.text, span.font, size);
        }
    }

    fn draw_rect(&mut self, x: f32, y: f32, w: f32, h: f32, fill_rgb: [f32; 3]) {
        let _ = writeln!(
            self.current,
            "q {:.3} {:.3} {:.3} rg {:.2} {:.2} {:.2} {:.2} re f Q",
            fill_rgb[0], fill_rgb[1], fill_rgb[2], x, y, w, h
        );
    }

    fn draw_line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, rgb: [f32; 3]) {
        let _ = writeln!(
            self.current,
            "q {:.2} w {:.3} {:.3} {:.3} RG {:.2} {:.2} m {:.2} {:.2} l S Q",
            width, rgb[0], rgb[1], rgb[2], x1, y1, x2, y2
        );
    }

    fn finish(mut self) -> Vec<Vec<u8>> {
        if !self.current.is_empty() || self.pages.is_empty() {
            self.pages.push(self.current);
        }
        self.pages
    }
}

/// A PDF and the characters its WinAnsi fonts could not show.
pub struct PdfExport {
    pub bytes: Vec<u8>,
    pub unsupported: Vec<char>,
}

fn nfc_cow(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfc().collect())
    }
}

/// Exports `markdown` as a PDF. Text is composed (NFC) first, so decomposed accents such as
/// `c` + U+0327 print as `ç`; characters WinAnsi still lacks print as `?` and are reported.
pub fn export_pdf(markdown: &str, title: &str) -> PdfExport {
    let markdown = nfc_cow(markdown);
    let title = nfc_cow(title);
    PdfExport {
        bytes: render_pdf(&markdown, &title),
        unsupported: unsupported_chars([markdown.as_ref(), title.as_ref()]),
    }
}

/// Exports `slides` as a PDF deck, composed and reported like [`export_pdf`]. Speaker notes are
/// not part of the deck.
pub fn export_slides_pdf(slides: &[Slide], title: &str) -> PdfExport {
    let slides: Vec<Slide> = slides
        .iter()
        .map(|slide| Slide {
            title: slide.title.as_deref().map(|t| nfc_cow(t).into_owned()),
            body: nfc_cow(&slide.body).into_owned(),
            notes: slide.notes.clone(),
        })
        .collect();
    let title = nfc_cow(title);
    let shown = slides
        .iter()
        .flat_map(|slide| [slide.title.as_deref().unwrap_or(""), slide.body.as_str()])
        .chain([title.as_ref()]);
    PdfExport {
        unsupported: unsupported_chars(shown),
        bytes: render_slides_pdf(&slides, &title),
    }
}

/// Distinct characters, in first-seen order, that [`unicode_to_winansi`] turns into `?`.
fn unsupported_chars<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<char> {
    let mut unsupported = Vec::new();
    for text in texts {
        if text.is_ascii() {
            continue;
        }
        for ch in text.chars() {
            if ch != '?'
                && !ch.is_control()
                && unicode_to_winansi(ch) == b'?'
                && !unsupported.contains(&ch)
            {
                unsupported.push(ch);
            }
        }
    }
    unsupported
}

/// Exports `markdown` to a multi-page A4 portrait PDF 1.4 with selectable text.
fn render_pdf(markdown: &str, title: &str) -> Vec<u8> {
    let mut builder = PageBuilder::new(A4_WIDTH, A4_HEIGHT, 54.0, 56.0, 56.0);
    if markdown.trim().is_empty() && !title.trim().is_empty() {
        let y = builder.y - 20.0;
        builder.draw_text_line(
            builder.margin_x,
            y,
            PdfFont::Bold,
            20.0,
            [0.1, 0.1, 0.12],
            title.trim(),
        );
        builder.y = y - 10.0;
    } else {
        render_markdown_to_pages(&mut builder, markdown, 1.0, true);
    }

    let mut pages = builder.finish();
    let total = pages.len();
    for (idx, stream) in pages.iter_mut().enumerate() {
        let footer = format!("{} / {}", idx + 1, total);
        let footer_w = estimate_width(&footer, PdfFont::Regular, 9.0);
        append_text_cmd(
            stream,
            A4_WIDTH - 54.0 - footer_w,
            28.0,
            PdfFont::Regular,
            9.0,
            [0.45, 0.45, 0.50],
            &footer,
        );
    }

    serialize_pdf(A4_WIDTH, A4_HEIGHT, title, &pages)
}

/// Exports a slice of [`Slide`]s to a 16:9 landscape PDF 1.4 deck (one slide per page).
fn render_slides_pdf(slides: &[Slide], title: &str) -> Vec<u8> {
    if slides.is_empty() {
        let mut builder = PageBuilder::new(SLIDE_WIDTH, SLIDE_HEIGHT, 56.0, 48.0, 52.0);
        builder.draw_rect(
            0.0,
            SLIDE_HEIGHT - 6.0,
            SLIDE_WIDTH,
            6.0,
            [0.145, 0.388, 0.922],
        );
        let heading = if title.trim().is_empty() {
            "Apresentação"
        } else {
            title.trim()
        };
        builder.draw_text_line(
            56.0,
            SLIDE_HEIGHT / 2.0,
            PdfFont::Bold,
            24.0,
            [0.09, 0.09, 0.11],
            heading,
        );
        let mut pages = builder.finish();
        append_slide_footer(&mut pages[0], title, 1, 1);
        return serialize_pdf(SLIDE_WIDTH, SLIDE_HEIGHT, title, &pages);
    }

    let total = slides.len();
    let mut pages = Vec::with_capacity(total);

    for (idx, slide) in slides.iter().enumerate() {
        let mut builder = PageBuilder::new(SLIDE_WIDTH, SLIDE_HEIGHT, 56.0, 44.0, 50.0);
        // Subtle top accent bar.
        builder.draw_rect(
            0.0,
            SLIDE_HEIGHT - 5.0,
            SLIDE_WIDTH,
            5.0,
            [0.145, 0.388, 0.922],
        );

        if let Some(slide_title) = &slide.title {
            let max_w = builder.content_width();
            let wrapped = wrap_spans(
                &[Span {
                    text: slide_title.clone(),
                    font: PdfFont::Bold,
                }],
                24.0,
                max_w,
            );
            for line in wrapped {
                if !builder.ensure_space(30.0, false) {
                    break;
                }
                builder.y -= 24.0;
                builder.draw_spans_line(
                    builder.margin_x,
                    builder.y,
                    24.0,
                    [0.09, 0.09, 0.11],
                    &line,
                );
                builder.y -= 6.0;
            }
            builder.y -= 6.0;
            builder.draw_line(
                builder.margin_x,
                builder.y,
                SLIDE_WIDTH - builder.margin_x,
                builder.y,
                0.75,
                [0.84, 0.85, 0.88],
            );
            builder.y -= 16.0;
        }

        if !slide.body.trim().is_empty() {
            render_markdown_to_pages(&mut builder, &slide.body, 1.32, false);
        }

        let mut finished = builder.finish();
        if let Some(stream) = finished.first_mut() {
            append_slide_footer(stream, title, idx + 1, total);
            pages.push(std::mem::take(stream));
        }
    }

    serialize_pdf(SLIDE_WIDTH, SLIDE_HEIGHT, title, &pages)
}

fn append_slide_footer(stream: &mut Vec<u8>, title: &str, index: usize, total: usize) {
    if !title.trim().is_empty() {
        append_text_cmd(
            stream,
            56.0,
            22.0,
            PdfFont::Regular,
            9.5,
            [0.45, 0.46, 0.50],
            title.trim(),
        );
    }
    let counter = format!("{index} / {total}");
    let w = estimate_width(&counter, PdfFont::Regular, 9.5);
    append_text_cmd(
        stream,
        SLIDE_WIDTH - 56.0 - w,
        22.0,
        PdfFont::Regular,
        9.5,
        [0.35, 0.36, 0.40],
        &counter,
    );
}

fn append_text_cmd(
    stream: &mut Vec<u8>,
    x: f32,
    y: f32,
    font: PdfFont,
    size: f32,
    rgb: [f32; 3],
    text: &str,
) {
    let _ = write!(
        stream,
        "BT {} {:.2} Tf {:.3} {:.3} {:.3} rg 1 0 0 1 {:.2} {:.2} Tm ",
        font.resource_name(),
        size,
        rgb[0],
        rgb[1],
        rgb[2],
        x,
        y
    );
    encode_pdf_string_into(stream, text);
    stream.extend_from_slice(b" Tj ET\n");
}

struct InlineState {
    spans: Vec<Span>,
    bold: usize,
    italic: usize,
    code: usize,
    quote_depth: usize,
    list_stack: Vec<Option<u64>>,
    in_code_block: bool,
    code_buf: String,
    heading: Option<HeadingLevel>,
    in_table_head: bool,
    table_row: Vec<String>,
    cell_buf: String,
    in_cell: bool,
    link_url: Option<String>,
    pending_list_prefix: Option<String>,
    item_has_emitted: bool,
}

impl InlineState {
    fn new() -> Self {
        Self {
            spans: Vec::new(),
            bold: 0,
            italic: 0,
            code: 0,
            quote_depth: 0,
            list_stack: Vec::new(),
            in_code_block: false,
            code_buf: String::new(),
            heading: None,
            in_table_head: false,
            table_row: Vec::new(),
            cell_buf: String::new(),
            in_cell: false,
            link_url: None,
            pending_list_prefix: None,
            item_has_emitted: false,
        }
    }

    fn current_font(&self) -> PdfFont {
        if self.code > 0 {
            PdfFont::Mono
        } else if self.heading.is_some() || self.bold > 0 || self.in_table_head {
            PdfFont::Bold
        } else if self.italic > 0 || self.quote_depth > 0 {
            PdfFont::Italic
        } else {
            PdfFont::Regular
        }
    }

    fn push_text(&mut self, text: &str) {
        if self.in_cell {
            self.cell_buf.push_str(text);
            return;
        }
        let font = self.current_font();
        if let Some(last) = self.spans.last_mut()
            && last.font == font
        {
            last.text.push_str(text);
        } else {
            self.spans.push(Span {
                text: text.to_owned(),
                font,
            });
        }
    }

    fn push_span(&mut self, text: String, font: PdfFont) {
        if self.in_cell {
            self.cell_buf.push_str(&text);
            return;
        }
        if let Some(last) = self.spans.last_mut()
            && last.font == font
        {
            last.text.push_str(&text);
        } else {
            self.spans.push(Span { text, font });
        }
    }
}

fn render_markdown_to_pages(
    builder: &mut PageBuilder,
    markdown: &str,
    scale: f32,
    allow_page_break: bool,
) {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS;

    let mut st = InlineState::new();

    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    st.spans.clear();
                }
                Tag::Heading { level, .. } => {
                    st.spans.clear();
                    st.heading = Some(level);
                }
                Tag::BlockQuote(_) => {
                    st.quote_depth += 1;
                }
                Tag::CodeBlock(CodeBlockKind::Fenced(_))
                | Tag::CodeBlock(CodeBlockKind::Indented) => {
                    st.in_code_block = true;
                    st.code_buf.clear();
                }
                Tag::List(start) => {
                    st.list_stack.push(start);
                }
                Tag::Item => {
                    let depth = st.list_stack.len().saturating_sub(1);
                    let bullet = match st.list_stack.last_mut() {
                        Some(Some(num)) => {
                            let label = format!("{num}. ");
                            *num += 1;
                            label
                        }
                        _ => "• ".to_owned(),
                    };
                    let _ = depth;
                    st.pending_list_prefix = Some(bullet);
                    st.item_has_emitted = false;
                    st.spans.clear();
                }
                Tag::FootnoteDefinition(label) => {
                    st.spans.clear();
                    st.push_span(format!("[{label}]: "), PdfFont::Bold);
                }
                Tag::TableHead => {
                    st.in_table_head = true;
                    st.table_row.clear();
                }
                Tag::TableRow => {
                    st.table_row.clear();
                }
                Tag::TableCell => {
                    st.in_cell = true;
                    st.cell_buf.clear();
                }
                Tag::Strong => st.bold += 1,
                Tag::Emphasis => st.italic += 1,
                Tag::Link { dest_url, .. } => {
                    st.link_url = Some(dest_url.into_string());
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    flush_inline_block(builder, &mut st, scale, allow_page_break, false);
                }
                TagEnd::Heading(level) => {
                    let size = heading_size(level) * scale;
                    let spans = std::mem::take(&mut st.spans);
                    let indent = quote_indent(&st, scale);
                    let max_w = (builder.content_width() - indent).max(60.0);
                    let lines = wrap_spans(&spans, size, max_w);
                    if builder.y < builder.height - builder.margin_top - 4.0 {
                        builder.y -= 6.0 * scale;
                    }
                    let leading = size * 1.32;
                    for line in &lines {
                        if !builder.ensure_space(leading, allow_page_break) {
                            break;
                        }
                        builder.y -= size;
                        builder.draw_spans_line(
                            builder.margin_x + indent,
                            builder.y,
                            size,
                            [0.09, 0.10, 0.12],
                            line,
                        );
                        builder.y -= leading - size;
                    }
                    if matches!(level, HeadingLevel::H1) && builder.y - 6.0 >= builder.margin_bottom
                    {
                        builder.y -= 2.0;
                        builder.draw_line(
                            builder.margin_x,
                            builder.y,
                            builder.width - builder.margin_x,
                            builder.y,
                            0.75,
                            [0.82, 0.84, 0.88],
                        );
                        builder.y -= 8.0 * scale;
                    } else {
                        builder.y -= 4.0 * scale;
                    }
                    st.heading = None;
                }
                TagEnd::BlockQuote(_) => {
                    flush_inline_block(builder, &mut st, scale, allow_page_break, false);
                    st.quote_depth = st.quote_depth.saturating_sub(1);
                }
                TagEnd::CodeBlock => {
                    st.in_code_block = false;
                    let code = std::mem::take(&mut st.code_buf);
                    draw_code_block(builder, &code, &st, scale, allow_page_break);
                }
                TagEnd::List(_) => {
                    st.list_stack.pop();
                    if st.list_stack.is_empty() {
                        builder.y -= 4.0 * scale;
                    }
                }
                TagEnd::Item => {
                    flush_inline_block(builder, &mut st, scale, allow_page_break, true);
                    st.pending_list_prefix = None;
                }
                TagEnd::FootnoteDefinition => {
                    flush_inline_block(builder, &mut st, scale, allow_page_break, false);
                }
                TagEnd::TableHead => {
                    let row_text = st.table_row.join("  |  ");
                    draw_table_row(builder, &row_text, true, scale, allow_page_break);
                    if builder.y - 4.0 >= builder.margin_bottom {
                        builder.draw_line(
                            builder.margin_x,
                            builder.y + 2.0,
                            builder.width - builder.margin_x,
                            builder.y + 2.0,
                            0.6,
                            [0.65, 0.68, 0.72],
                        );
                    }
                    st.in_table_head = false;
                    st.table_row.clear();
                }
                TagEnd::TableRow => {
                    let row_text = st.table_row.join("  |  ");
                    draw_table_row(builder, &row_text, false, scale, allow_page_break);
                    st.table_row.clear();
                }
                TagEnd::TableCell => {
                    st.in_cell = false;
                    let cell = std::mem::take(&mut st.cell_buf).trim().to_owned();
                    st.table_row.push(cell);
                }
                TagEnd::Table => {
                    builder.y -= 6.0 * scale;
                }
                TagEnd::Strong => st.bold = st.bold.saturating_sub(1),
                TagEnd::Emphasis => st.italic = st.italic.saturating_sub(1),
                TagEnd::Link => {
                    if let Some(url) = st.link_url.take()
                        && (url.starts_with("http://") || url.starts_with("https://"))
                    {
                        let last_text = st.spans.last().map(|s| s.text.as_str()).unwrap_or("");
                        if !last_text.contains(&url) {
                            st.push_span(format!(" ({url})"), PdfFont::Regular);
                        }
                    }
                }
                _ => {}
            },
            Event::Text(text) => {
                if st.in_code_block {
                    st.code_buf.push_str(&text);
                } else {
                    st.push_text(&text);
                }
            }
            Event::Code(code) => {
                st.push_span(code.into_string(), PdfFont::Mono);
            }
            Event::InlineMath(tex) => {
                st.push_span(format!("${tex}$"), PdfFont::Mono);
            }
            Event::DisplayMath(tex) => {
                draw_code_block(builder, &format!("$${tex}$$"), &st, scale, allow_page_break);
            }
            Event::Html(raw) | Event::InlineHtml(raw) => {
                let trimmed = raw.trim();
                if !trimmed.is_empty() && !trimmed.starts_with("<!--") {
                    st.push_span(trimmed.to_owned(), PdfFont::Mono);
                }
            }
            Event::FootnoteReference(label) => {
                st.push_span(format!("[{label}]"), PdfFont::Regular);
            }
            Event::SoftBreak => {
                if st.in_code_block {
                    st.code_buf.push('\n');
                } else {
                    st.push_text(" ");
                }
            }
            Event::HardBreak => {
                let in_list = !st.list_stack.is_empty();
                flush_inline_block(builder, &mut st, scale, allow_page_break, in_list);
            }
            Event::Rule => {
                if builder.ensure_space(16.0 * scale, allow_page_break) {
                    builder.y -= 8.0 * scale;
                    builder.draw_line(
                        builder.margin_x,
                        builder.y,
                        builder.width - builder.margin_x,
                        builder.y,
                        0.75,
                        [0.80, 0.82, 0.86],
                    );
                    builder.y -= 8.0 * scale;
                }
            }
            Event::TaskListMarker(checked) => {
                st.pending_list_prefix = Some(if checked {
                    "[x] ".to_owned()
                } else {
                    "[ ] ".to_owned()
                });
            }
        }
    }

    flush_inline_block(builder, &mut st, scale, allow_page_break, false);
}

fn flush_inline_block(
    builder: &mut PageBuilder,
    st: &mut InlineState,
    scale: f32,
    allow_page_break: bool,
    in_list_item: bool,
) {
    let mut spans = std::mem::take(&mut st.spans);
    if spans.is_empty() && st.pending_list_prefix.is_none() {
        return;
    }

    let size = 10.5 * scale;
    let leading = 15.0 * scale;
    let list_depth = st.list_stack.len();
    let base_indent =
        quote_indent(st, scale) + (list_depth.saturating_sub(1) as f32) * 14.0 * scale;

    let prefix = if !st.item_has_emitted {
        st.pending_list_prefix.take()
    } else {
        None
    };

    if let Some(pref) = &prefix {
        st.item_has_emitted = true;
        let mut prefixed = Vec::with_capacity(spans.len() + 1);
        prefixed.push(Span {
            text: pref.clone(),
            font: PdfFont::Bold,
        });
        prefixed.extend(spans);
        spans = prefixed;
    } else if in_list_item && list_depth > 0 {
        // Subsequent lines/paragraphs of a list item align past the bullet.
    }

    let bullet_hang = if list_depth > 0 { 12.0 * scale } else { 0.0 };
    let first_x = builder.margin_x + base_indent;
    let cont_x = builder.margin_x + base_indent + bullet_hang;
    let max_w = (builder.content_width() - base_indent).max(60.0);
    let lines = wrap_spans(&spans, size, max_w);
    let rgb = if st.quote_depth > 0 {
        [0.34, 0.36, 0.40]
    } else {
        [0.12, 0.13, 0.16]
    };

    for (line_idx, line) in lines.iter().enumerate() {
        if !builder.ensure_space(leading, allow_page_break) {
            break;
        }
        let top_y = builder.y;
        builder.y -= size;
        if st.quote_depth > 0 {
            let bar_x = builder.margin_x + (st.quote_depth.saturating_sub(1) as f32) * 10.0 * scale;
            builder.draw_line(
                bar_x,
                top_y,
                bar_x,
                top_y - leading,
                2.0,
                [0.72, 0.75, 0.80],
            );
        }
        let x = if line_idx == 0 && prefix.is_some() {
            first_x
        } else {
            cont_x
        };
        builder.draw_spans_line(x, builder.y, size, rgb, line);
        builder.y -= leading - size;
    }

    builder.y -= if list_depth > 0 {
        3.0 * scale
    } else {
        6.0 * scale
    };
}

fn draw_code_block(
    builder: &mut PageBuilder,
    code: &str,
    st: &InlineState,
    scale: f32,
    allow_page_break: bool,
) {
    let size = 9.5 * scale;
    let leading = 13.0 * scale;
    let pad = 8.0 * scale;
    let indent = quote_indent(st, scale);
    let box_x = builder.margin_x + indent;
    let box_w = (builder.content_width() - indent).max(80.0);
    let inner_w = (box_w - 2.0 * pad).max(40.0);

    let mut wrapped_lines: Vec<String> = Vec::new();
    for raw_line in code.trim_end_matches('\n').lines() {
        let chunks = wrap_spans(
            &[Span {
                text: raw_line.to_owned(),
                font: PdfFont::Mono,
            }],
            size,
            inner_w,
        );
        if chunks.is_empty() {
            wrapped_lines.push(String::new());
        } else {
            for c in chunks {
                let joined: String = c.into_iter().map(|s| s.text).collect();
                wrapped_lines.push(joined);
            }
        }
    }
    if wrapped_lines.is_empty() {
        wrapped_lines.push(String::new());
    }

    let mut idx = 0;
    while idx < wrapped_lines.len() {
        if !builder.ensure_space(leading + 2.0 * pad, allow_page_break) {
            break;
        }
        let avail = (builder.y - builder.margin_bottom - 2.0 * pad).max(leading);
        let fit = ((avail / leading).floor() as usize)
            .max(1)
            .min(wrapped_lines.len() - idx);
        let chunk = &wrapped_lines[idx..idx + fit];
        let box_h = (chunk.len() as f32) * leading + 2.0 * pad;
        let box_bottom = builder.y - box_h;
        builder.draw_rect(box_x, box_bottom, box_w, box_h, [0.95, 0.96, 0.97]);

        let mut text_y = builder.y - pad - size;
        for line in chunk {
            builder.draw_text_line(
                box_x + pad,
                text_y,
                PdfFont::Mono,
                size,
                [0.14, 0.16, 0.20],
                line,
            );
            text_y -= leading;
        }
        builder.y = box_bottom - 6.0 * scale;
        idx += fit;
    }
}

fn draw_table_row(
    builder: &mut PageBuilder,
    row_text: &str,
    header: bool,
    scale: f32,
    allow_page_break: bool,
) {
    let size = 9.5 * scale;
    let leading = 14.0 * scale;
    let font = if header {
        PdfFont::Bold
    } else {
        PdfFont::Regular
    };
    let lines = wrap_spans(
        &[Span {
            text: row_text.to_owned(),
            font,
        }],
        size,
        builder.content_width(),
    );
    for line in lines {
        if !builder.ensure_space(leading, allow_page_break) {
            break;
        }
        builder.y -= size;
        builder.draw_spans_line(builder.margin_x, builder.y, size, [0.12, 0.13, 0.16], &line);
        builder.y -= leading - size;
    }
}

fn quote_indent(st: &InlineState, scale: f32) -> f32 {
    (st.quote_depth as f32) * 14.0 * scale
}

fn heading_size(level: HeadingLevel) -> f32 {
    match level {
        HeadingLevel::H1 => 20.0,
        HeadingLevel::H2 => 16.0,
        HeadingLevel::H3 => 13.5,
        HeadingLevel::H4 => 12.0,
        HeadingLevel::H5 | HeadingLevel::H6 => 11.0,
    }
}

fn estimate_width(text: &str, font: PdfFont, size: f32) -> f32 {
    let base = font.avg_width_ratio() * size;
    text.chars()
        .map(|ch| match ch {
            'i' | 'l' | 'í' | 'ì' | '!' | '.' | ',' | ':' | ';' | '|' => base * 0.55,
            'm' | 'w' | 'M' | 'W' | '—' => base * 1.45,
            ' ' => base * 0.60,
            _ => base,
        })
        .sum()
}

fn wrap_spans(spans: &[Span], size: f32, max_width: f32) -> Vec<Vec<Span>> {
    if spans.is_empty() {
        return Vec::new();
    }
    let mut tokens: Vec<(String, PdfFont, bool)> = Vec::new();
    for span in spans {
        let mut word = String::new();
        for ch in span.text.chars() {
            if ch == ' ' || ch == '\t' {
                if !word.is_empty() {
                    tokens.push((std::mem::take(&mut word), span.font, false));
                }
                tokens.push((" ".to_owned(), span.font, true));
            } else {
                word.push(ch);
            }
        }
        if !word.is_empty() {
            tokens.push((word, span.font, false));
        }
    }

    let mut lines: Vec<Vec<Span>> = Vec::new();
    let mut cur_line: Vec<Span> = Vec::new();
    let mut cur_w = 0.0_f32;

    for (tok, font, is_space) in tokens {
        if is_space && cur_line.is_empty() {
            continue;
        }
        let tok_w = estimate_width(&tok, font, size);
        if !cur_line.is_empty() && cur_w + tok_w > max_width {
            trim_trailing_space(&mut cur_line);
            if !cur_line.is_empty() {
                lines.push(std::mem::take(&mut cur_line));
            }
            cur_w = 0.0;
            if is_space {
                continue;
            }
        }
        if !is_space && tok_w > max_width {
            // Break long unspaced words / URLs across lines.
            for ch in tok.chars() {
                let ch_s = ch.to_string();
                let ch_w = estimate_width(&ch_s, font, size);
                if !cur_line.is_empty() && cur_w + ch_w > max_width {
                    lines.push(std::mem::take(&mut cur_line));
                    cur_w = 0.0;
                }
                append_span(&mut cur_line, &ch_s, font);
                cur_w += ch_w;
            }
        } else {
            append_span(&mut cur_line, &tok, font);
            cur_w += tok_w;
        }
    }
    trim_trailing_space(&mut cur_line);
    if !cur_line.is_empty() {
        lines.push(cur_line);
    }
    lines
}

fn append_span(line: &mut Vec<Span>, text: &str, font: PdfFont) {
    if let Some(last) = line.last_mut()
        && last.font == font
    {
        last.text.push_str(text);
    } else {
        line.push(Span {
            text: text.to_owned(),
            font,
        });
    }
}

fn trim_trailing_space(line: &mut Vec<Span>) {
    while let Some(last) = line.last_mut() {
        let trimmed = last.text.trim_end_matches(' ');
        if trimmed.is_empty() {
            line.pop();
        } else {
            last.text.truncate(trimmed.len());
            break;
        }
    }
}

fn serialize_pdf(width: f32, height: f32, title: &str, page_streams: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    // PDF 1.4 header + binary marker per PDF 1.4 specification section 3.4.1.
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let page_count = page_streams.len().max(1);
    let first_page_obj = 8usize;
    let total_objs = 7 + page_count * 2;
    let mut offsets = vec![0usize; total_objs + 1];

    // 1: Catalog
    offsets[1] = out.len();
    out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // 2: Pages
    offsets[2] = out.len();
    let mut kids = String::new();
    for i in 0..page_count {
        let page_id = first_page_obj + i * 2;
        if i > 0 {
            kids.push(' ');
        }
        let _ = write!(kids, "{page_id} 0 R");
    }
    let pages_obj =
        format!("2 0 obj\n<< /Type /Pages /Kids [ {kids} ] /Count {page_count} >>\nendobj\n");
    out.extend_from_slice(pages_obj.as_bytes());

    // 3: Info
    offsets[3] = out.len();
    out.extend_from_slice(b"3 0 obj\n<< /Title ");
    encode_pdf_string_into(&mut out, title);
    out.extend_from_slice(b" /Producer (Agents Notes) >>\nendobj\n");

    // 4..=7: Built-in Type1 fonts with WinAnsiEncoding.
    let fonts = [
        (4, "Helvetica"),
        (5, "Helvetica-Bold"),
        (6, "Courier"),
        (7, "Helvetica-Oblique"),
    ];
    for (id, base_font) in fonts {
        offsets[id] = out.len();
        let font_obj = format!(
            "{id} 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /{base_font} /Encoding /WinAnsiEncoding >>\nendobj\n"
        );
        out.extend_from_slice(font_obj.as_bytes());
    }

    for (i, stream) in page_streams.iter().enumerate() {
        let page_id = first_page_obj + i * 2;
        let content_id = page_id + 1;

        offsets[page_id] = out.len();
        let page_obj = format!(
            "{page_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width:.2} {height:.2}] /Resources << /Font << /F1 4 0 R /F2 5 0 R /F3 6 0 R /F4 7 0 R >> >> /Contents {content_id} 0 R >>\nendobj\n"
        );
        out.extend_from_slice(page_obj.as_bytes());

        offsets[content_id] = out.len();
        let stream_hdr = format!(
            "{content_id} 0 obj\n<< /Length {} >>\nstream\n",
            stream.len()
        );
        out.extend_from_slice(stream_hdr.as_bytes());
        out.extend_from_slice(stream);
        out.extend_from_slice(b"\nendstream\nendobj\n");
    }

    let xref_offset = out.len();
    let xref_hdr = format!("xref\n0 {}\n0000000000 65535 f \n", total_objs + 1);
    out.extend_from_slice(xref_hdr.as_bytes());
    for offset in offsets.iter().skip(1) {
        let entry = format!("{offset:010} 00000 n \n");
        out.extend_from_slice(entry.as_bytes());
    }

    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        total_objs + 1
    );
    out.extend_from_slice(trailer.as_bytes());
    out
}

/// Appends `text` as a PDF literal string `(...)` using WinAnsi byte codes and PDF escaping.
fn encode_pdf_string_into(out: &mut Vec<u8>, text: &str) {
    out.reserve(text.len() + 2);
    out.push(b'(');
    if text.is_ascii() {
        for &byte in text.as_bytes() {
            match byte {
                b'(' => out.extend_from_slice(b"\\("),
                b')' => out.extend_from_slice(b"\\)"),
                b'\\' => out.extend_from_slice(b"\\\\"),
                b'\n' | b'\r' | b'\t' => out.push(b' '),
                0x00..=0x1F | 0x7F => out.push(b'?'),
                b => out.push(b),
            }
        }
    } else {
        for ch in text.chars() {
            let byte = unicode_to_winansi(ch);
            match byte {
                b'(' => out.extend_from_slice(b"\\("),
                b')' => out.extend_from_slice(b"\\)"),
                b'\\' => out.extend_from_slice(b"\\\\"),
                0x00..=0x1F => out.push(b' '),
                b => out.push(b),
            }
        }
    }
    out.push(b')');
}

/// Maps Unicode codepoints (notably pt-BR accented letters and punctuation) to WinAnsi (CP1252).
fn unicode_to_winansi(ch: char) -> u8 {
    let code = ch as u32;
    if (0x20..=0x7E).contains(&code) || (0xA0..=0xFF).contains(&code) {
        return code as u8;
    }
    match ch {
        '\n' | '\r' | '\t' => b' ',
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8A,
        '‹' => 0x8B,
        'Œ' => 0x8C,
        'Ž' => 0x8E,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9A,
        '›' => 0x9B,
        'œ' => 0x9C,
        'ž' => 0x9E,
        'Ÿ' => 0x9F,
        _ => b'?',
    }
}

#[cfg(test)]
fn winansi_to_unicode(b: u8) -> char {
    match b {
        0x80 => '€',
        0x82 => '‚',
        0x83 => 'ƒ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => 'ˆ',
        0x89 => '‰',
        0x8A => 'Š',
        0x8B => '‹',
        0x8C => 'Œ',
        0x8E => 'Ž',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => '˜',
        0x99 => '™',
        0x9A => 'š',
        0x9B => '›',
        0x9C => 'œ',
        0x9E => 'ž',
        0x9F => 'Ÿ',
        other => char::from(other),
    }
}

/// Reads `/Count N` from the `/Type /Pages` catalog object of a PDF byte slice.
#[cfg(test)]
pub fn page_count(pdf: &[u8]) -> Option<usize> {
    let text = String::from_utf8_lossy(pdf);
    let pages_pos = text.find("/Type /Pages")?;
    let after = &text[pages_pos..];
    let obj_end = after.find("endobj").unwrap_or(after.len());
    let dict = &after[..obj_end];
    let count_pos = dict.find("/Count ")?;
    let num_part = dict[count_pos + "/Count ".len()..].trim_start();
    let digits: String = num_part
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// Extracts all strings emitted via `(...) Tj` operators across content streams, decoded from WinAnsi.
#[cfg(test)]
pub fn extract_text_layer(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut pos = 0;

    while let Some(rel) = find_bytes(&pdf[pos..], b"stream") {
        let mut start = pos + rel + b"stream".len();
        if pdf.get(start) == Some(&b'\r') {
            start += 1;
        }
        if pdf.get(start) == Some(&b'\n') {
            start += 1;
        } else {
            pos = start;
            continue;
        }
        let Some(end_rel) = find_bytes(&pdf[start..], b"endstream") else {
            break;
        };
        let stream = &pdf[start..start + end_rel];
        extract_tj_from_stream(stream, &mut out);
        pos = start + end_rel + b"endstream".len();
    }

    out
}

#[cfg(test)]
fn extract_tj_from_stream(stream: &[u8], out: &mut String) {
    let mut i = 0;
    while i < stream.len() {
        if stream[i] != b'(' {
            i += 1;
            continue;
        }
        i += 1;
        let mut depth = 1usize;
        let mut raw = Vec::new();
        while i < stream.len() && depth > 0 {
            let b = stream[i];
            if b == b'\\' {
                i += 1;
                if i >= stream.len() {
                    break;
                }
                match stream[i] {
                    b'n' => {
                        raw.push(b'\n');
                        i += 1;
                    }
                    b'r' => {
                        raw.push(b'\r');
                        i += 1;
                    }
                    b't' => {
                        raw.push(b'\t');
                        i += 1;
                    }
                    b'b' => {
                        raw.push(0x08);
                        i += 1;
                    }
                    b'f' => {
                        raw.push(0x0C);
                        i += 1;
                    }
                    b'(' | b')' | b'\\' => {
                        raw.push(stream[i]);
                        i += 1;
                    }
                    b'0'..=b'7' => {
                        let mut val = (stream[i] - b'0') as u16;
                        i += 1;
                        for _ in 0..2 {
                            if i < stream.len() && (b'0'..=b'7').contains(&stream[i]) {
                                val = val * 8 + (stream[i] - b'0') as u16;
                                i += 1;
                            } else {
                                break;
                            }
                        }
                        raw.push((val & 0xFF) as u8);
                    }
                    other => {
                        raw.push(other);
                        i += 1;
                    }
                }
            } else if b == b'(' {
                depth += 1;
                raw.push(b);
                i += 1;
            } else if b == b')' {
                depth -= 1;
                if depth > 0 {
                    raw.push(b);
                }
                i += 1;
            } else {
                raw.push(b);
                i += 1;
            }
        }

        let mut j = i;
        while j < stream.len() && stream[j].is_ascii_whitespace() {
            j += 1;
        }
        if stream.get(j..j + 2) == Some(b"Tj")
            && !stream.get(j + 2).is_some_and(|c| c.is_ascii_alphanumeric())
        {
            if !out.is_empty() {
                out.push('\n');
            }
            for byte in raw {
                out.push(winansi_to_unicode(byte));
            }
            i = j + 2;
        }
    }
}

#[cfg(test)]
fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}
