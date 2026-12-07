//! Self-contained PNG export via SVG + `resvg` (plan U17).
//!
//! Renders the note onto a clean paper card SVG (with optional inline/display MathJax SVGs) and
//! rasterizes it through `resvg::usvg` and `resvg::tiny_skia`.

use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::preview::math::MathRenderer;

const CARD_WIDTH: f32 = 800.0;
const OUTER_PAD: f32 = 24.0;
const INNER_PAD: f32 = 44.0;
const CONTENT_WIDTH: f32 = CARD_WIDTH - 2.0 * (OUTER_PAD + INNER_PAD);
const MAX_SVG_HEIGHT: f32 = 4000.0;

const SANS_STACK: &str = "Helvetica, Arial, Liberation Sans, DejaVu Sans, Noto Sans, sans-serif";
const MONO_STACK: &str = "Menlo, Monaco, Consolas, Liberation Mono, DejaVu Sans Mono, monospace";

/// Builds hardened `usvg` options that never resolve external files or `data:` image hrefs,
/// reusing a process-wide cached system font database.
fn usvg_options() -> resvg::usvg::Options<'static> {
    static FONTS: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    let fontdb = FONTS.get_or_init(|| {
        let mut fonts = resvg::usvg::fontdb::Database::new();
        fonts.load_system_fonts();
        Arc::new(fonts)
    });
    resvg::usvg::Options {
        resources_dir: None,
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        fontdb: Arc::clone(fontdb),
        ..Default::default()
    }
}

/// Exports `markdown` to a PNG image byte buffer via SVG + `resvg`.
pub fn export_png(
    markdown: &str,
    title: &str,
    math: Option<&MathRenderer>,
) -> Result<Vec<u8>, String> {
    let svg = build_svg(markdown, title, math)?;
    let options = usvg_options();

    let tree = resvg::usvg::Tree::from_str(&svg, &options)
        .map_err(|e| format!("Erro ao interpretar SVG para PNG: {e}"))?;
    let size = tree.size().to_int_size();
    let scale = 2.0_f32;
    let width = ((size.width() as f32) * scale).ceil().max(1.0) as u32;
    let height = ((size.height() as f32) * scale).ceil().max(1.0) as u32;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| "Não foi possível criar o buffer da imagem PNG.".to_owned())?;
    pixmap.fill(resvg::tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|e| format!("Erro ao codificar PNG: {e}"))
}

struct SvgBuilder<'a> {
    math: Option<&'a MathRenderer>,
    elements: String,
    y: f32,
    left_x: f32,
}

impl<'a> SvgBuilder<'a> {
    fn new(math: Option<&'a MathRenderer>) -> Self {
        Self {
            math,
            elements: String::new(),
            y: OUTER_PAD + INNER_PAD,
            left_x: OUTER_PAD + INNER_PAD,
        }
    }

    fn at_limit(&self) -> bool {
        self.y >= MAX_SVG_HEIGHT - OUTER_PAD - INNER_PAD
    }

    #[expect(clippy::too_many_arguments, reason = "SVG text primitive parameters")]
    fn draw_text(
        &mut self,
        x: f32,
        baseline_y: f32,
        size: f32,
        bold: bool,
        italic: bool,
        mono: bool,
        fill: &str,
        text: &str,
    ) {
        if text.is_empty() {
            return;
        }
        let family = if mono { MONO_STACK } else { SANS_STACK };
        let weight = if bold { " font-weight=\"700\"" } else { "" };
        let style = if italic { " font-style=\"italic\"" } else { "" };
        let _ = writeln!(
            self.elements,
            "<text x=\"{x:.2}\" y=\"{baseline_y:.2}\" font-family=\"{family}\" font-size=\"{size:.1}\"{weight}{style} fill=\"{fill}\" xml:space=\"preserve\">{}</text>",
            escape_xml(text)
        );
    }

    #[expect(clippy::too_many_arguments, reason = "SVG rect primitive parameters")]
    fn draw_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rx: f32,
        fill: &str,
        stroke: Option<&str>,
    ) {
        let stroke_attr = match stroke {
            Some(color) => format!(" stroke=\"{color}\" stroke-width=\"1\""),
            None => String::new(),
        };
        let _ = writeln!(
            self.elements,
            "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{rx:.1}\" fill=\"{fill}\"{stroke_attr}/>"
        );
    }

    fn draw_line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, stroke: &str) {
        let _ = writeln!(
            self.elements,
            "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{stroke}\" stroke-width=\"{width:.2}\"/>"
        );
    }

    fn draw_math_svg(&mut self, x: f32, y: f32, w: f32, h: f32, view_box: &str, inner: &str) {
        let _ = writeln!(
            self.elements,
            "<svg x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" viewBox=\"{}\">{inner}</svg>",
            escape_xml(view_box)
        );
    }
}

#[derive(Clone)]
enum SegKind {
    Text {
        text: String,
        bold: bool,
        italic: bool,
        mono: bool,
    },
    Math {
        view_box: String,
        inner: String,
        width: f32,
        height: f32,
    },
}

struct ParseState {
    segs: Vec<SegKind>,
    bold: usize,
    italic: usize,
    heading: Option<HeadingLevel>,
    quote_depth: usize,
    list_stack: Vec<Option<u64>>,
    in_code_block: bool,
    code_buf: String,
    in_table_head: bool,
    table_row: Vec<String>,
    cell_buf: String,
    in_cell: bool,
    pending_prefix: Option<String>,
    item_emitted: bool,
}

impl ParseState {
    fn new() -> Self {
        Self {
            segs: Vec::new(),
            bold: 0,
            italic: 0,
            heading: None,
            quote_depth: 0,
            list_stack: Vec::new(),
            in_code_block: false,
            code_buf: String::new(),
            in_table_head: false,
            table_row: Vec::new(),
            cell_buf: String::new(),
            in_cell: false,
            pending_prefix: None,
            item_emitted: false,
        }
    }

    fn push_text(&mut self, text: &str, mono: bool) {
        if self.in_cell {
            self.cell_buf.push_str(text);
            return;
        }
        let bold = self.bold > 0 || self.heading.is_some() || self.in_table_head;
        let italic = self.italic > 0 || self.quote_depth > 0;
        if let Some(SegKind::Text {
            text: last,
            bold: lb,
            italic: li,
            mono: lm,
        }) = self.segs.last_mut()
            && *lb == bold
            && *li == italic
            && *lm == mono
        {
            last.push_str(text);
        } else {
            self.segs.push(SegKind::Text {
                text: text.to_owned(),
                bold,
                italic,
                mono,
            });
        }
    }
}

/// Lays the note out as one SVG card; a note taller than the card limit is refused, not cut.
fn build_svg(markdown: &str, title: &str, math: Option<&MathRenderer>) -> Result<String, String> {
    let svg = render_svg(markdown, title, math);
    // Drawing stops once the limit is reached, so reaching it means content may be missing.
    if svg.at_limit() {
        return Err("A nota é longa demais para uma imagem PNG; exporte em PDF.".to_owned());
    }

    let total_height = (svg.y + INNER_PAD + OUTER_PAD).max(240.0);
    let card_h = total_height - 2.0 * OUTER_PAD;
    let card_w = CARD_WIDTH - 2.0 * OUTER_PAD;

    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{CARD_WIDTH:.0}\" height=\"{total_height:.0}\" viewBox=\"0 0 {CARD_WIDTH:.0} {total_height:.0}\">\n\
         <rect x=\"0\" y=\"0\" width=\"{CARD_WIDTH:.0}\" height=\"{total_height:.0}\" fill=\"#f3f4f6\"/>\n\
         <rect x=\"{OUTER_PAD:.0}\" y=\"{OUTER_PAD:.0}\" width=\"{card_w:.0}\" height=\"{card_h:.0}\" rx=\"8\" fill=\"#ffffff\" stroke=\"#d0d5dd\" stroke-width=\"1\"/>\n\
         <rect x=\"{OUTER_PAD:.0}\" y=\"{OUTER_PAD:.0}\" width=\"{card_w:.0}\" height=\"4\" rx=\"2\" fill=\"#2563eb\"/>\n\
         {}\
         </svg>\n",
        svg.elements
    ))
}

fn render_svg<'a>(markdown: &str, title: &str, math: Option<&'a MathRenderer>) -> SvgBuilder<'a> {
    let mut svg = SvgBuilder::new(math);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS;

    let mut st = ParseState::new();

    if markdown.trim().is_empty() && !title.trim().is_empty() {
        svg.draw_text(
            svg.left_x,
            svg.y + 24.0,
            26.0,
            true,
            false,
            false,
            "#111827",
            title.trim(),
        );
        svg.y += 42.0;
    } else {
        for event in Parser::new_ext(markdown, options) {
            if svg.at_limit() {
                break;
            }
            match event {
                Event::Start(tag) => match tag {
                    Tag::Paragraph => st.segs.clear(),
                    Tag::Heading { level, .. } => {
                        st.segs.clear();
                        st.heading = Some(level);
                    }
                    Tag::BlockQuote(_) => st.quote_depth += 1,
                    Tag::CodeBlock(CodeBlockKind::Fenced(_))
                    | Tag::CodeBlock(CodeBlockKind::Indented) => {
                        st.in_code_block = true;
                        st.code_buf.clear();
                    }
                    Tag::List(start) => st.list_stack.push(start),
                    Tag::Item => {
                        let prefix = match st.list_stack.last_mut() {
                            Some(Some(n)) => {
                                let label = format!("{n}. ");
                                *n += 1;
                                label
                            }
                            _ => "• ".to_owned(),
                        };
                        st.pending_prefix = Some(prefix);
                        st.item_emitted = false;
                        st.segs.clear();
                    }
                    Tag::FootnoteDefinition(label) => {
                        st.segs.clear();
                        st.push_text(&format!("[{label}]: "), false);
                    }
                    Tag::TableHead => {
                        st.in_table_head = true;
                        st.table_row.clear();
                    }
                    Tag::TableRow => st.table_row.clear(),
                    Tag::TableCell => {
                        st.in_cell = true;
                        st.cell_buf.clear();
                    }
                    Tag::Strong => st.bold += 1,
                    Tag::Emphasis => st.italic += 1,
                    _ => {}
                },
                Event::End(end) => match end {
                    TagEnd::Paragraph => flush_block(&mut svg, &mut st),
                    TagEnd::Heading(level) => {
                        let size = match level {
                            HeadingLevel::H1 => 26.0,
                            HeadingLevel::H2 => 21.0,
                            HeadingLevel::H3 => 17.5,
                            _ => 15.5,
                        };
                        let segs = std::mem::take(&mut st.segs);
                        if svg.y > OUTER_PAD + INNER_PAD + 4.0 {
                            svg.y += 8.0;
                        }
                        let left_x = svg.left_x;
                        render_wrapped_segs(
                            &mut svg,
                            &segs,
                            left_x,
                            CONTENT_WIDTH,
                            size,
                            size * 1.32,
                            "#0f172a",
                        );
                        if matches!(level, HeadingLevel::H1) {
                            svg.y += 4.0;
                            svg.draw_line(
                                svg.left_x,
                                svg.y,
                                svg.left_x + CONTENT_WIDTH,
                                svg.y,
                                1.5,
                                "#e2e8f0",
                            );
                            svg.y += 12.0;
                        } else {
                            svg.y += 6.0;
                        }
                        st.heading = None;
                    }
                    TagEnd::BlockQuote(_) => {
                        flush_block(&mut svg, &mut st);
                        st.quote_depth = st.quote_depth.saturating_sub(1);
                    }
                    TagEnd::CodeBlock => {
                        st.in_code_block = false;
                        let code = std::mem::take(&mut st.code_buf);
                        draw_code_box(&mut svg, &code, &st);
                    }
                    TagEnd::List(_) => {
                        st.list_stack.pop();
                        if st.list_stack.is_empty() {
                            svg.y += 6.0;
                        }
                    }
                    TagEnd::Item => {
                        flush_block(&mut svg, &mut st);
                        st.pending_prefix = None;
                    }
                    TagEnd::FootnoteDefinition => flush_block(&mut svg, &mut st),
                    TagEnd::TableHead => {
                        let line = st.table_row.join("  |  ");
                        svg.draw_text(
                            svg.left_x,
                            svg.y + 14.0,
                            14.0,
                            true,
                            false,
                            false,
                            "#0f172a",
                            &line,
                        );
                        svg.y += 22.0;
                        svg.draw_line(
                            svg.left_x,
                            svg.y,
                            svg.left_x + CONTENT_WIDTH,
                            svg.y,
                            1.0,
                            "#cbd5e1",
                        );
                        svg.y += 8.0;
                        st.in_table_head = false;
                        st.table_row.clear();
                    }
                    TagEnd::TableRow => {
                        let line = st.table_row.join("  |  ");
                        svg.draw_text(
                            svg.left_x,
                            svg.y + 14.0,
                            14.0,
                            false,
                            false,
                            false,
                            "#1e293b",
                            &line,
                        );
                        svg.y += 22.0;
                        st.table_row.clear();
                    }
                    TagEnd::TableCell => {
                        st.in_cell = false;
                        st.table_row
                            .push(std::mem::take(&mut st.cell_buf).trim().to_owned());
                    }
                    TagEnd::Table => svg.y += 10.0,
                    TagEnd::Strong => st.bold = st.bold.saturating_sub(1),
                    TagEnd::Emphasis => st.italic = st.italic.saturating_sub(1),
                    _ => {}
                },
                Event::Text(t) => {
                    if st.in_code_block {
                        st.code_buf.push_str(&t);
                    } else {
                        st.push_text(&t, false);
                    }
                }
                Event::Code(c) => st.push_text(&c, true),
                Event::InlineMath(tex) => {
                    let font_px = 15.0;
                    if let Some(rendered) = svg.math.and_then(|r| r.render(&tex, false).ok())
                        && let Some((vb, inner)) =
                            extract_svg_inner(&rendered.colored([17, 24, 39]))
                    {
                        st.segs.push(SegKind::Math {
                            view_box: vb,
                            inner,
                            width: (rendered.width_em * font_px).max(6.0),
                            height: (rendered.height_em * font_px).max(6.0),
                        });
                    } else {
                        st.push_text(&format!("${tex}$"), true);
                    }
                }
                Event::DisplayMath(tex) => {
                    let font_px = 18.0;
                    if let Some(rendered) = svg.math.and_then(|r| r.render(&tex, true).ok())
                        && let Some((vb, inner)) =
                            extract_svg_inner(&rendered.colored([17, 24, 39]))
                    {
                        let w = (rendered.width_em * font_px).clamp(12.0, CONTENT_WIDTH);
                        let h = (rendered.height_em * font_px).max(12.0);
                        let x = svg.left_x + ((CONTENT_WIDTH - w) / 2.0).max(0.0);
                        svg.draw_math_svg(x, svg.y, w, h, &vb, &inner);
                        svg.y += h + 14.0;
                    } else {
                        draw_code_box(&mut svg, &format!("$${tex}$$"), &st);
                    }
                }
                Event::Html(raw) | Event::InlineHtml(raw) => {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with("<!--") {
                        st.push_text(trimmed, true);
                    }
                }
                Event::FootnoteReference(label) => st.push_text(&format!("[{label}]"), false),
                Event::SoftBreak => {
                    if st.in_code_block {
                        st.code_buf.push('\n');
                    } else {
                        st.push_text(" ", false);
                    }
                }
                Event::HardBreak => flush_block(&mut svg, &mut st),
                Event::Rule => {
                    svg.y += 8.0;
                    svg.draw_line(
                        svg.left_x,
                        svg.y,
                        svg.left_x + CONTENT_WIDTH,
                        svg.y,
                        1.0,
                        "#cbd5e1",
                    );
                    svg.y += 14.0;
                }
                Event::TaskListMarker(checked) => {
                    st.pending_prefix = Some(if checked {
                        "[x] ".to_owned()
                    } else {
                        "[ ] ".to_owned()
                    });
                }
            }
        }
        flush_block(&mut svg, &mut st);
    }
    svg
}

fn flush_block(svg: &mut SvgBuilder<'_>, st: &mut ParseState) {
    let mut segs = std::mem::take(&mut st.segs);
    if segs.is_empty() && st.pending_prefix.is_none() {
        return;
    }

    let raw_indent =
        (st.quote_depth as f32) * 16.0 + (st.list_stack.len().saturating_sub(1) as f32) * 18.0;
    let indent = raw_indent.min((CONTENT_WIDTH - 80.0).max(0.0));
    let x = svg.left_x + indent;
    let max_w = (CONTENT_WIDTH - indent).max(80.0);

    if !st.item_emitted
        && let Some(prefix) = st.pending_prefix.take()
    {
        st.item_emitted = true;
        let mut prefixed = Vec::with_capacity(segs.len() + 1);
        prefixed.push(SegKind::Text {
            text: prefix,
            bold: true,
            italic: false,
            mono: false,
        });
        prefixed.extend(segs);
        segs = prefixed;
    }

    let start_y = svg.y;
    let color = if st.quote_depth > 0 {
        "#475569"
    } else {
        "#111827"
    };
    render_wrapped_segs(svg, &segs, x, max_w, 15.0, 23.0, color);
    if st.quote_depth > 0 && svg.y > start_y {
        let raw_bar_x = svg.left_x + (st.quote_depth.saturating_sub(1) as f32) * 16.0 + 4.0;
        let bar_x = raw_bar_x.min(x - 12.0).max(svg.left_x + 4.0);
        svg.draw_rect(
            bar_x,
            start_y,
            3.0,
            (svg.y - start_y - 4.0).max(12.0),
            1.5,
            "#94a3b8",
            None,
        );
    }
    svg.y += if st.list_stack.is_empty() { 8.0 } else { 4.0 };
}

fn draw_code_box(svg: &mut SvgBuilder<'_>, code: &str, st: &ParseState) {
    if svg.at_limit() {
        return;
    }
    let indent = (st.quote_depth as f32) * 16.0;
    let box_x = svg.left_x + indent;
    let box_w = (CONTENT_WIDTH - indent).max(120.0);
    let pad = 12.0;
    let size = 13.0;
    let leading = 19.0;
    let max_chars = ((box_w - 2.0 * pad) / (size * 0.60)).floor().max(12.0) as usize;
    let limit_y = MAX_SVG_HEIGHT - OUTER_PAD - INNER_PAD;
    let first_baseline = svg.y + pad + size;
    let max_lines = if first_baseline >= limit_y {
        1
    } else {
        ((limit_y - first_baseline) / leading).ceil() as usize + 1
    };

    let mut lines = Vec::with_capacity(max_lines.min(256));
    'outer: for raw in code.trim_end_matches('\n').lines() {
        if raw.is_empty() {
            lines.push(String::new());
            if lines.len() >= max_lines {
                break;
            }
            continue;
        }
        let mut buf = String::new();
        let mut count = 0;
        for ch in raw.chars() {
            buf.push(ch);
            count += 1;
            if count == max_chars {
                lines.push(std::mem::take(&mut buf));
                count = 0;
                if lines.len() >= max_lines {
                    break 'outer;
                }
            }
        }
        if !buf.is_empty() {
            lines.push(buf);
            if lines.len() >= max_lines {
                break;
            }
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }

    let box_h = (lines.len() as f32) * leading + 2.0 * pad;
    svg.draw_rect(box_x, svg.y, box_w, box_h, 6.0, "#f8fafc", Some("#e2e8f0"));
    let box_start_y = svg.y;
    svg.y += pad + size;
    for line in &lines {
        if svg.at_limit() {
            break;
        }
        svg.draw_text(
            box_x + pad,
            svg.y,
            size,
            false,
            false,
            true,
            "#1e293b",
            line,
        );
        svg.y += leading;
    }
    if !svg.at_limit() {
        svg.y = box_start_y + box_h + 12.0;
    }
}

fn render_wrapped_segs(
    svg: &mut SvgBuilder<'_>,
    segs: &[SegKind],
    x: f32,
    max_w: f32,
    size: f32,
    leading: f32,
    color: &str,
) {
    let mut cursor_x = x;
    let mut line_h = leading;

    for seg in segs {
        if svg.at_limit() {
            break;
        }
        match seg {
            SegKind::Text {
                text,
                bold,
                italic,
                mono,
            } => {
                let mut rest = text.as_str();
                while !rest.is_empty() {
                    let remaining_w = x + max_w - cursor_x;
                    let char_w = size * if *mono { 0.60 } else { 0.52 };
                    if cursor_x > x && remaining_w < char_w {
                        svg.y += line_h;
                        cursor_x = x;
                        line_h = leading;
                        continue;
                    }
                    let avail_w = remaining_w.max(char_w);
                    let max_chars = (avail_w / char_w).floor().max(1.0) as usize;
                    let (chunk, next) = take_wrapped_chunk(rest, max_chars, cursor_x > x);
                    if chunk.is_empty() && cursor_x > x {
                        svg.y += line_h;
                        cursor_x = x;
                        line_h = leading;
                        continue;
                    }
                    let used = if chunk.is_empty() {
                        // Force at least one character to guarantee progress.
                        let mut chars = rest.char_indices();
                        let end = chars.nth(1).map(|(i, _)| i).unwrap_or(rest.len());
                        (&rest[..end], &rest[end..])
                    } else {
                        (chunk, next)
                    };
                    svg.draw_text(
                        cursor_x,
                        svg.y + size,
                        size,
                        *bold,
                        *italic,
                        *mono,
                        color,
                        used.0,
                    );
                    cursor_x += (used.0.chars().count() as f32) * char_w;
                    rest = used.1.trim_start_matches(' ');
                    if !rest.is_empty() {
                        svg.y += line_h;
                        cursor_x = x;
                        line_h = leading;
                    }
                }
            }
            SegKind::Math {
                view_box,
                inner,
                width,
                height,
            } => {
                if cursor_x > x && cursor_x + *width > x + max_w {
                    svg.y += line_h;
                    cursor_x = x;
                    line_h = leading;
                }
                let scale = if *width > max_w && *width > 0.0 {
                    max_w / *width
                } else {
                    1.0
                };
                let draw_w = *width * scale;
                let draw_h = *height * scale;
                let math_y = svg.y + (size - draw_h * 0.75).max(0.0);
                svg.draw_math_svg(cursor_x, math_y, draw_w, draw_h, view_box, inner);
                cursor_x += draw_w + 3.0;
                line_h = line_h.max(draw_h + 6.0);
            }
        }
    }
    svg.y += line_h;
}

fn take_wrapped_chunk(text: &str, max_chars: usize, has_line_content: bool) -> (&str, &str) {
    let total_chars = text.chars().count();
    if total_chars <= max_chars {
        return (text, "");
    }
    let cutoff = text
        .char_indices()
        .nth(max_chars)
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    if let Some(space_idx) = text[..cutoff].rfind(' ')
        && space_idx > 0
    {
        return (&text[..space_idx], &text[space_idx + 1..]);
    }
    if has_line_content {
        return ("", text);
    }
    (&text[..cutoff], &text[cutoff..])
}

fn extract_svg_inner(svg: &str) -> Option<(String, String)> {
    let open_end = svg.find('>')?;
    let open_tag = &svg[..open_end];
    let vb_start = open_tag.find("viewBox=\"")? + "viewBox=\"".len();
    let vb_len = open_tag[vb_start..].find('"')?;
    let view_box = open_tag[vb_start..vb_start + vb_len].to_owned();
    let close_start = svg.rfind("</svg>")?;
    if close_start <= open_end + 1 {
        return None;
    }
    let inner = svg[open_end + 1..close_start].to_owned();
    Some((view_box, inner))
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usvg_options_drops_local_image_hrefs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secret_png = dir.path().join("secret.png");
        let mut src = resvg::tiny_skia::Pixmap::new(20, 20).expect("pixmap");
        src.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 255, 255));
        std::fs::write(&secret_png, src.encode_png().expect("encode")).expect("write");

        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><image width="40" height="40" href="{}"/></svg>"#,
            secret_png.display()
        );
        let options = usvg_options();
        let tree = resvg::usvg::Tree::from_str(&svg, &options).expect("svg parses");
        let mut pixmap = resvg::tiny_skia::Pixmap::new(40, 40).expect("pixmap");
        pixmap.fill(resvg::tiny_skia::Color::WHITE);
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::identity(),
            &mut pixmap.as_mut(),
        );
        assert!(
            !pixmap
                .pixels()
                .iter()
                .any(|p| p.red() > 200 && p.green() < 50 && p.blue() > 200),
            "export_png usvg options must never load local image hrefs"
        );
    }

    #[test]
    fn draw_code_box_stops_at_height_limit() {
        let huge_code = "line\n".repeat(5000);
        let md = format!("```\n{huge_code}```\n");
        let err = export_png(&md, "Huge Code", None).expect_err("oversized code block refused");
        assert!(err.contains("longa demais"), "{err}");

        let svg = render_svg(&md, "Huge Code", None);
        assert!(svg.at_limit());
        let text_count = svg.elements.matches("<text").count();
        assert!(
            text_count < 600,
            "expected bounded <text emission, got {text_count}"
        );
        let rect_height: f32 = svg
            .elements
            .split("height=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .and_then(|h| h.parse().ok())
            .expect("code box rect height");
        assert!(
            rect_height < 5000.0,
            "expected bounded code box wrapping, got rect height {rect_height}"
        );

        let long_line = "a".repeat(200_000);
        let single_md = format!("```\n{long_line}\n```\n");
        let single_svg = render_svg(&single_md, "Long Line", None);
        assert!(single_svg.at_limit());
        assert!(single_svg.elements.matches("<text").count() < 600);
    }

    #[test]
    fn wide_inline_math_scales_to_fit_png_canvas() {
        let math = MathRenderer::start();
        let terms: Vec<String> = (1..=30).map(|i| format!("x_{{{i}}}")).collect();
        let right_edge = OUTER_PAD + INNER_PAD + CONTENT_WIDTH;

        // Flat paragraph with trailing punctuation AND deeply nested blockquote.
        for (is_quote, md) in [
            (false, format!("Formula: ${} = 0$.\n", terms.join(" + "))),
            (
                true,
                format!("{}Formula: ${} = 0$.\n", "> ".repeat(40), terms.join(" + ")),
            ),
        ] {
            let svg = render_svg(&md, "Wide Math", Some(&math));
            let inner_svg = svg
                .elements
                .split("<svg ")
                .nth(1)
                .expect("embedded inline math <svg>");
            let math_x: f32 = inner_svg
                .split("x=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .and_then(|v| v.parse().ok())
                .expect("inline math svg x");
            let math_y: f32 = inner_svg
                .split("y=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .and_then(|v| v.parse().ok())
                .expect("inline math svg y");
            let width: f32 = inner_svg
                .split("width=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .and_then(|w| w.parse().ok())
                .expect("inline math svg width");
            assert!(
                math_x + width <= right_edge + 0.5,
                "wide inline math right edge ({math_x} + {width}) exceeded {right_edge}"
            );
            if is_quote {
                let quote_rect = svg
                    .elements
                    .rsplit("<rect ")
                    .next()
                    .expect("blockquote rule <rect>");
                let bar_x: f32 = quote_rect
                    .split("x=\"")
                    .nth(1)
                    .and_then(|rest| rest.split('"').next())
                    .and_then(|v| v.parse().ok())
                    .expect("quote bar x");
                assert!(
                    bar_x + 3.0 < math_x,
                    "blockquote rule ({bar_x} + 3) overlapped formula at x={math_x}"
                );
            }
            // Trailing period after the full-width formula must be present and wrapped below it.
            let after_math = svg
                .elements
                .split("</svg>")
                .nth(1)
                .expect("elements after inline math");
            let mut found_period = false;
            for text_el in after_math.split("<text ").skip(1) {
                let text_x: f32 = text_el
                    .split("x=\"")
                    .nth(1)
                    .and_then(|rest| rest.split('"').next())
                    .and_then(|v| v.parse().ok())
                    .expect("trailing text x");
                let text_y: f32 = text_el
                    .split("y=\"")
                    .nth(1)
                    .and_then(|rest| rest.split('"').next())
                    .and_then(|v| v.parse().ok())
                    .expect("trailing text y");
                assert!(
                    text_x < right_edge,
                    "trailing text started past right edge: {text_x} >= {right_edge}"
                );
                if text_el.contains(">.</text>") {
                    found_period = true;
                    assert!(
                        text_y > math_y,
                        "trailing period baseline {text_y} did not wrap below formula y={math_y}"
                    );
                }
            }
            assert!(
                found_period,
                "expected trailing '.' <text> after wide inline math"
            );
        }
    }
}
