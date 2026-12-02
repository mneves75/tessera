//! Pure Markdown parsing and safe asset helpers for the MiaoYan-parity note preview (plan U16).

use std::{
    path::{Component, Path, PathBuf},
    sync::{Arc, OnceLock},
};

use pulldown_cmark::{
    BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, LinkType, Parser, Tag, TagEnd,
};

use crate::preview::math::Rendered;

/// Maximum local image size read from a vault (16 MiB, matching `NotesFs`).
const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
/// What a raster image may take once GPUI decodes it to RGBA: every frame of a GIF together, or
/// the buffers a PNG, JPEG or WebP decode allocates.
const MAX_DECODED_BYTES: u64 = 128 * 1024 * 1024;
/// The longer side of the bitmap a vault SVG is drawn into.
const MAX_SVG_PREVIEW_PX: f32 = 2048.0;

/// Maximum rasterized math bitmap edge in pixels to prevent OOM on malformed TeX dimensions.
const MAX_MATH_BITMAP_PX: f32 = 4096.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocEntry {
    pub level: u8,
    pub title: String,
    /// 0-indexed buffer line.
    pub line: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl AlertKind {
    pub fn title(self) -> &'static str {
        match self {
            AlertKind::Note => "Nota",
            AlertKind::Tip => "Dica",
            AlertKind::Important => "Importante",
            AlertKind::Warning => "Aviso",
            AlertKind::Caution => "Cuidado",
        }
    }

    fn from_blockquote_kind(kind: BlockQuoteKind) -> Self {
        match kind {
            BlockQuoteKind::Note => AlertKind::Note,
            BlockQuoteKind::Tip => AlertKind::Tip,
            BlockQuoteKind::Important => AlertKind::Important,
            BlockQuoteKind::Warning => AlertKind::Warning,
            BlockQuoteKind::Caution => AlertKind::Caution,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskBox {
    pub checked: bool,
    /// Byte offset of `[` in the source Markdown.
    pub byte_offset: usize,
    /// 0-indexed buffer line.
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
    pub text: String,
    pub runs: Vec<Inline>,
    pub task: Option<TaskBox>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::enum_variant_names,
    reason = "InlineMath distinguishes inline TeX from DisplayMath"
)]
pub enum Inline {
    Text(String),
    Strong(String),
    Emphasis(String),
    Strike(String),
    Code(String),
    InlineMath(String),
    Link {
        text: String,
        url: String,
    },
    WikiLink {
        target: String,
        alias: Option<String>,
    },
    FootnoteRef(String),
}

impl Inline {
    pub fn display_text(&self) -> String {
        match self {
            Inline::Text(s)
            | Inline::Strong(s)
            | Inline::Emphasis(s)
            | Inline::Strike(s)
            | Inline::Code(s) => s.clone(),
            Inline::InlineMath(tex) => format!("${tex}$"),
            Inline::Link { text, url } => {
                if text.is_empty() {
                    url.clone()
                } else {
                    text.clone()
                }
            }
            Inline::WikiLink { target, alias } => alias.clone().unwrap_or_else(|| target.clone()),
            Inline::FootnoteRef(label) => format!("[^{label}]"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::enum_variant_names,
    reason = "CodeBlock is the standard Markdown block name"
)]
pub enum Block {
    Heading {
        level: u8,
        text: String,
        line: usize,
    },
    Paragraph {
        runs: Vec<Inline>,
        line: usize,
    },
    CodeBlock {
        lang: Option<String>,
        code: String,
        line: usize,
    },
    DisplayMath {
        tex: String,
        line: usize,
    },
    Alert {
        kind: AlertKind,
        body: String,
        line: usize,
    },
    Quote {
        text: String,
        line: usize,
    },
    List {
        items: Vec<ListItem>,
        ordered: bool,
        line: usize,
    },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
        line: usize,
    },
    Image {
        alt: String,
        src: String,
        line: usize,
    },
    Rule {
        line: usize,
    },
}

impl Block {
    pub fn line(&self) -> usize {
        match self {
            Block::Heading { line, .. }
            | Block::Paragraph { line, .. }
            | Block::CodeBlock { line, .. }
            | Block::DisplayMath { line, .. }
            | Block::Alert { line, .. }
            | Block::Quote { line, .. }
            | Block::List { line, .. }
            | Block::Table { line, .. }
            | Block::Image { line, .. }
            | Block::Rule { line } => *line,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewDoc {
    pub blocks: Vec<Block>,
    pub footnotes: Vec<(String, String)>,
    pub toc: Vec<TocEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BacklinkEntry {
    pub path: String,
    pub title: String,
}

struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    fn new(source: &str) -> Self {
        let mut starts = vec![0];
        for (ix, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(ix + 1);
            }
        }
        Self { starts }
    }

    fn line_of(&self, byte_offset: usize) -> usize {
        match self.starts.binary_search(&byte_offset) {
            Ok(line) => line,
            Err(next) => next.saturating_sub(1),
        }
    }
}

enum ActiveLink {
    Standard {
        url: String,
        text: String,
    },
    WikiLink {
        target: String,
        has_pothole: bool,
        text: String,
    },
    Image {
        src: String,
        alt: String,
        line: usize,
    },
}

struct ActiveItem {
    runs: Vec<Inline>,
    task: Option<TaskBox>,
}

struct ActiveList {
    ordered: bool,
    line: usize,
    items: Vec<ListItem>,
    current_item: Option<ActiveItem>,
}

struct ActiveTable {
    line: usize,
    in_head: bool,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    current_row: Vec<String>,
    current_cell: Option<String>,
}

struct ActiveBlockQuote {
    line: usize,
    kind: Option<AlertKind>,
    depth: usize,
    body: String,
}

fn push_inline(runs: &mut Vec<Inline>, inline: Inline) {
    if let Inline::Text(text) = inline {
        if text.is_empty() {
            return;
        }
        if let Some(Inline::Text(prev)) = runs.last_mut() {
            prev.push_str(&text);
        } else {
            runs.push(Inline::Text(text));
        }
    } else {
        runs.push(inline);
    }
}

fn runs_to_plain_text(runs: &[Inline]) -> String {
    let mut out = String::new();
    for run in runs {
        out.push_str(&run.display_text());
    }
    out
}

fn heading_level_u8(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn parse_alert_prefix(text: &str) -> Option<(AlertKind, String)> {
    let trimmed = text.trim_start();
    let tags = [
        ("[!NOTE]", AlertKind::Note),
        ("[!TIP]", AlertKind::Tip),
        ("[!IMPORTANT]", AlertKind::Important),
        ("[!WARNING]", AlertKind::Warning),
        ("[!CAUTION]", AlertKind::Caution),
    ];
    for (tag, kind) in tags {
        if trimmed
            .get(..tag.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(tag))
        {
            let rest = &trimmed[tag.len()..];
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                return Some((kind, rest.trim().to_owned()));
            }
        }
    }
    None
}

/// Parses a note's Markdown into structured blocks, footnotes, and TOC entries.
pub fn parse_markdown(source: &str) -> PreviewDoc {
    let lines = LineIndex::new(source);
    let mut doc = PreviewDoc::default();

    let mut heading: Option<(u8, String, usize)> = None;
    let mut paragraph_runs: Option<(Vec<Inline>, usize)> = None;
    let mut code_block: Option<(Option<String>, String, usize)> = None;
    let mut blockquote: Option<ActiveBlockQuote> = None;
    let mut list_stack: Vec<ActiveList> = Vec::new();
    let mut table: Option<ActiveTable> = None;
    let mut footnote: Option<(String, String)> = None;

    let mut strong_depth = 0usize;
    let mut emphasis_depth = 0usize;
    let mut strike_depth = 0usize;
    let mut active_link: Option<ActiveLink> = None;

    for (event, range) in
        Parser::new_ext(source, run_workspace::markdown_options()).into_offset_iter()
    {
        let line = lines.line_of(range.start);

        if let Some((label, body)) = footnote.as_mut() {
            match event {
                Event::End(TagEnd::FootnoteDefinition) => {
                    let label = std::mem::take(label);
                    let text = body.trim().to_owned();
                    footnote = None;
                    doc.footnotes.push((label, text));
                }
                Event::Start(Tag::Paragraph) => {
                    if !body.is_empty() && !body.ends_with('\n') {
                        body.push_str("\n\n");
                    }
                }
                Event::Text(t) | Event::Code(t) => body.push_str(&t),
                Event::InlineMath(tex) => {
                    body.push('$');
                    body.push_str(&tex);
                    body.push('$');
                }
                Event::DisplayMath(tex) => {
                    if !body.is_empty() && !body.ends_with('\n') {
                        body.push('\n');
                    }
                    body.push_str("$$");
                    body.push_str(&tex);
                    body.push_str("$$");
                }
                Event::SoftBreak => body.push(' '),
                Event::HardBreak => body.push('\n'),
                _ => {}
            }
            continue;
        }

        if let Some((_, code, _)) = code_block.as_mut() {
            match event {
                Event::End(TagEnd::CodeBlock) => {
                    if let Some((lang, code, block_line)) = code_block.take() {
                        let trimmed_code = code.trim_end_matches('\n').to_owned();
                        doc.blocks.push(Block::CodeBlock {
                            lang,
                            code: trimmed_code,
                            line: block_line,
                        });
                    }
                }
                Event::Text(t) => code.push_str(&t),
                Event::SoftBreak | Event::HardBreak => code.push('\n'),
                _ => {}
            }
            continue;
        }

        if let Some(bq) = blockquote.as_mut() {
            match event {
                Event::Start(Tag::BlockQuote(_)) => {
                    bq.depth += 1;
                }
                Event::End(TagEnd::BlockQuote(_)) => {
                    if bq.depth > 1 {
                        bq.depth -= 1;
                    } else if let Some(finished) = blockquote.take() {
                        let body = finished.body.trim().to_owned();
                        if let Some(kind) = finished.kind {
                            doc.blocks.push(Block::Alert {
                                kind,
                                body,
                                line: finished.line,
                            });
                        } else if let Some((kind, alert_body)) = parse_alert_prefix(&body) {
                            doc.blocks.push(Block::Alert {
                                kind,
                                body: alert_body,
                                line: finished.line,
                            });
                        } else {
                            doc.blocks.push(Block::Quote {
                                text: body,
                                line: finished.line,
                            });
                        }
                    }
                }
                Event::Start(Tag::Paragraph) => {
                    if !bq.body.is_empty() && !bq.body.ends_with("\n\n") {
                        bq.body.push_str("\n\n");
                    }
                }
                Event::Start(Tag::Item) => {
                    if !bq.body.is_empty() && !bq.body.ends_with('\n') {
                        bq.body.push('\n');
                    }
                    bq.body.push_str("- ");
                }
                Event::TaskListMarker(checked) => {
                    bq.body.push_str(if checked { "[x] " } else { "[ ] " });
                }
                Event::Text(t) | Event::Code(t) => bq.body.push_str(&t),
                Event::InlineMath(tex) => {
                    bq.body.push('$');
                    bq.body.push_str(&tex);
                    bq.body.push('$');
                }
                Event::FootnoteReference(label) => {
                    bq.body.push_str(&format!("[^{label}]"));
                }
                Event::SoftBreak => bq.body.push('\n'),
                Event::HardBreak => bq.body.push('\n'),
                _ => {}
            }
            continue;
        }

        if let Some(tbl) = table.as_mut() {
            match event {
                Event::End(TagEnd::Table) => {
                    if let Some(finished) = table.take() {
                        doc.blocks.push(Block::Table {
                            headers: finished.headers,
                            rows: finished.rows,
                            line: finished.line,
                        });
                    }
                }
                Event::Start(Tag::TableHead) => {
                    tbl.in_head = true;
                    tbl.current_row.clear();
                }
                Event::End(TagEnd::TableHead) => {
                    tbl.headers = std::mem::take(&mut tbl.current_row);
                    tbl.in_head = false;
                }
                Event::Start(Tag::TableRow) => {
                    tbl.current_row.clear();
                }
                Event::End(TagEnd::TableRow) => {
                    if !tbl.in_head {
                        tbl.rows.push(std::mem::take(&mut tbl.current_row));
                    }
                }
                Event::Start(Tag::TableCell) => {
                    tbl.current_cell = Some(String::new());
                }
                Event::End(TagEnd::TableCell) => {
                    let cell = tbl.current_cell.take().unwrap_or_default();
                    tbl.current_row.push(cell.trim().to_owned());
                }
                Event::Text(t) | Event::Code(t) => {
                    if let Some(cell) = tbl.current_cell.as_mut() {
                        cell.push_str(&t);
                    }
                }
                Event::InlineMath(tex) => {
                    if let Some(cell) = tbl.current_cell.as_mut() {
                        cell.push('$');
                        cell.push_str(&tex);
                        cell.push('$');
                    }
                }
                Event::SoftBreak | Event::HardBreak => {
                    if let Some(cell) = tbl.current_cell.as_mut() {
                        cell.push(' ');
                    }
                }
                _ => {}
            }
            continue;
        }

        match event {
            Event::Start(Tag::FootnoteDefinition(label)) => {
                footnote = Some((label.into_string(), String::new()));
            }
            Event::Start(Tag::Heading { level, .. }) => {
                heading = Some((heading_level_u8(level), String::new(), line));
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, text, heading_line)) = heading.take() {
                    let clean = text.trim().to_owned();
                    doc.toc.push(TocEntry {
                        level,
                        title: clean.clone(),
                        line: heading_line,
                    });
                    doc.blocks.push(Block::Heading {
                        level,
                        text: clean,
                        line: heading_line,
                    });
                }
            }
            Event::Start(Tag::Paragraph) => {
                if let Some(list) = list_stack.last_mut() {
                    if let Some(item) = list.current_item.as_mut()
                        && !item.runs.is_empty()
                    {
                        push_inline(&mut item.runs, Inline::Text(" ".to_owned()));
                    }
                } else {
                    paragraph_runs = Some((Vec::new(), line));
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if list_stack.is_empty()
                    && let Some((runs, para_line)) = paragraph_runs.take()
                    && !runs.is_empty()
                {
                    doc.blocks.push(Block::Paragraph {
                        runs,
                        line: para_line,
                    });
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let trimmed = info.split_whitespace().next().unwrap_or("").trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_owned())
                    }
                    CodeBlockKind::Indented => None,
                };
                code_block = Some((lang, String::new(), line));
            }
            Event::Start(Tag::BlockQuote(kind)) => {
                blockquote = Some(ActiveBlockQuote {
                    line,
                    kind: kind.map(AlertKind::from_blockquote_kind),
                    depth: 1,
                    body: String::new(),
                });
            }
            Event::Start(Tag::Table(_)) => {
                table = Some(ActiveTable {
                    line,
                    in_head: false,
                    headers: Vec::new(),
                    rows: Vec::new(),
                    current_row: Vec::new(),
                    current_cell: None,
                });
            }
            Event::Start(Tag::List(first)) => {
                if let Some(parent) = list_stack.last_mut()
                    && let Some(item) = parent.current_item.take()
                {
                    let text = runs_to_plain_text(&item.runs);
                    parent.items.push(ListItem {
                        text,
                        runs: item.runs,
                        task: item.task,
                    });
                }
                list_stack.push(ActiveList {
                    ordered: first.is_some(),
                    line,
                    items: Vec::new(),
                    current_item: None,
                });
            }
            Event::End(TagEnd::List(_)) => {
                if let Some(mut finished) = list_stack.pop() {
                    if let Some(item) = finished.current_item.take() {
                        let text = runs_to_plain_text(&item.runs);
                        finished.items.push(ListItem {
                            text,
                            runs: item.runs,
                            task: item.task,
                        });
                    }
                    if let Some(parent) = list_stack.last_mut() {
                        parent.items.extend(finished.items);
                    } else {
                        doc.blocks.push(Block::List {
                            items: finished.items,
                            ordered: finished.ordered,
                            line: finished.line,
                        });
                    }
                }
            }
            Event::Start(Tag::Item) => {
                if let Some(list) = list_stack.last_mut() {
                    list.current_item = Some(ActiveItem {
                        runs: Vec::new(),
                        task: None,
                    });
                }
            }
            Event::End(TagEnd::Item) => {
                if let Some(list) = list_stack.last_mut()
                    && let Some(item) = list.current_item.take()
                {
                    let text = runs_to_plain_text(&item.runs);
                    list.items.push(ListItem {
                        text,
                        runs: item.runs,
                        task: item.task,
                    });
                }
            }
            Event::TaskListMarker(checked) => {
                if let Some(list) = list_stack.last_mut()
                    && let Some(item) = list.current_item.as_mut()
                {
                    let bracket_offset = source
                        .get(range.clone())
                        .and_then(|slice| slice.find('['))
                        .map_or(range.start, |rel| range.start + rel);
                    item.task = Some(TaskBox {
                        checked,
                        byte_offset: bracket_offset,
                        line,
                    });
                }
            }
            Event::Start(Tag::Strong) => strong_depth += 1,
            Event::End(TagEnd::Strong) => strong_depth = strong_depth.saturating_sub(1),
            Event::Start(Tag::Emphasis) => emphasis_depth += 1,
            Event::End(TagEnd::Emphasis) => emphasis_depth = emphasis_depth.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => strike_depth += 1,
            Event::End(TagEnd::Strikethrough) => strike_depth = strike_depth.saturating_sub(1),
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                active_link = Some(match link_type {
                    LinkType::WikiLink { has_pothole } => ActiveLink::WikiLink {
                        target: dest_url.into_string(),
                        has_pothole,
                        text: String::new(),
                    },
                    _ => ActiveLink::Standard {
                        url: dest_url.into_string(),
                        text: String::new(),
                    },
                });
            }
            Event::End(TagEnd::Link) => {
                if let Some(link) = active_link.take() {
                    let inline = match link {
                        ActiveLink::Standard { url, text } => Inline::Link { text, url },
                        ActiveLink::WikiLink {
                            target,
                            has_pothole,
                            text,
                        } => {
                            let clean_target = target
                                .split('#')
                                .next()
                                .filter(|head| !head.trim().is_empty())
                                .unwrap_or(&target)
                                .trim()
                                .to_owned();
                            let alias = if has_pothole {
                                let trimmed = text.trim();
                                (!trimmed.is_empty()).then(|| trimmed.to_owned())
                            } else {
                                None
                            };
                            Inline::WikiLink {
                                target: clean_target,
                                alias,
                            }
                        }
                        ActiveLink::Image { .. } => continue,
                    };
                    if let Some(list) = list_stack.last_mut()
                        && let Some(item) = list.current_item.as_mut()
                    {
                        push_inline(&mut item.runs, inline);
                    } else if let Some((runs, _)) = paragraph_runs.as_mut() {
                        push_inline(runs, inline);
                    } else if let Some((_, htext, _)) = heading.as_mut() {
                        htext.push_str(&inline.display_text());
                    }
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                active_link = Some(ActiveLink::Image {
                    src: dest_url.into_string(),
                    alt: String::new(),
                    line,
                });
            }
            Event::End(TagEnd::Image) => {
                if let Some(ActiveLink::Image {
                    src,
                    alt,
                    line: img_line,
                }) = active_link.take()
                {
                    if let Some((runs, para_line)) = paragraph_runs.as_mut()
                        && !runs.is_empty()
                    {
                        let flushed = std::mem::take(runs);
                        let flushed_line = *para_line;
                        *para_line = img_line;
                        doc.blocks.push(Block::Paragraph {
                            runs: flushed,
                            line: flushed_line,
                        });
                    }
                    doc.blocks.push(Block::Image {
                        alt: alt.trim().to_owned(),
                        src,
                        line: img_line,
                    });
                }
            }
            Event::Rule => {
                doc.blocks.push(Block::Rule { line });
            }
            Event::DisplayMath(tex) => {
                if let Some((runs, para_line)) = paragraph_runs.as_mut()
                    && !runs.is_empty()
                {
                    let flushed = std::mem::take(runs);
                    let flushed_line = *para_line;
                    *para_line = line;
                    doc.blocks.push(Block::Paragraph {
                        runs: flushed,
                        line: flushed_line,
                    });
                }
                doc.blocks.push(Block::DisplayMath {
                    tex: tex.trim().to_owned(),
                    line,
                });
            }
            Event::InlineMath(tex) => {
                let inline = Inline::InlineMath(tex.into_string());
                if let Some(list) = list_stack.last_mut()
                    && let Some(item) = list.current_item.as_mut()
                {
                    push_inline(&mut item.runs, inline);
                } else if let Some((runs, _)) = paragraph_runs.as_mut() {
                    push_inline(runs, inline);
                } else if let Some((_, htext, _)) = heading.as_mut() {
                    htext.push_str(&inline.display_text());
                }
            }
            Event::FootnoteReference(label) => {
                let inline = Inline::FootnoteRef(label.into_string());
                if let Some(list) = list_stack.last_mut()
                    && let Some(item) = list.current_item.as_mut()
                {
                    push_inline(&mut item.runs, inline);
                } else if let Some((runs, _)) = paragraph_runs.as_mut() {
                    push_inline(runs, inline);
                } else if let Some((_, htext, _)) = heading.as_mut() {
                    htext.push_str(&inline.display_text());
                }
            }
            Event::Code(code) => {
                if let Some(link) = active_link.as_mut() {
                    match link {
                        ActiveLink::Standard { text, .. } | ActiveLink::WikiLink { text, .. } => {
                            text.push_str(&code)
                        }
                        ActiveLink::Image { alt, .. } => alt.push_str(&code),
                    }
                } else if let Some((_, htext, _)) = heading.as_mut() {
                    htext.push_str(&code);
                } else if let Some(list) = list_stack.last_mut()
                    && let Some(item) = list.current_item.as_mut()
                {
                    push_inline(&mut item.runs, Inline::Code(code.into_string()));
                } else if let Some((runs, _)) = paragraph_runs.as_mut() {
                    push_inline(runs, Inline::Code(code.into_string()));
                }
            }
            Event::Text(text) => {
                if let Some(link) = active_link.as_mut() {
                    match link {
                        ActiveLink::Standard { text: buf, .. }
                        | ActiveLink::WikiLink { text: buf, .. } => buf.push_str(&text),
                        ActiveLink::Image { alt, .. } => alt.push_str(&text),
                    }
                    continue;
                }
                if let Some((_, htext, _)) = heading.as_mut() {
                    htext.push_str(&text);
                    continue;
                }
                let s = text.into_string();
                let inline = if strike_depth > 0 {
                    Inline::Strike(s)
                } else if strong_depth > 0 {
                    Inline::Strong(s)
                } else if emphasis_depth > 0 {
                    Inline::Emphasis(s)
                } else {
                    Inline::Text(s)
                };
                if let Some(list) = list_stack.last_mut()
                    && let Some(item) = list.current_item.as_mut()
                {
                    push_inline(&mut item.runs, inline);
                } else if let Some((runs, _)) = paragraph_runs.as_mut() {
                    push_inline(runs, inline);
                }
            }
            Event::SoftBreak => {
                if let Some(link) = active_link.as_mut() {
                    match link {
                        ActiveLink::Standard { text, .. } | ActiveLink::WikiLink { text, .. } => {
                            text.push(' ')
                        }
                        ActiveLink::Image { alt, .. } => alt.push(' '),
                    }
                } else if let Some((_, htext, _)) = heading.as_mut() {
                    htext.push(' ');
                } else if let Some(list) = list_stack.last_mut()
                    && let Some(item) = list.current_item.as_mut()
                {
                    push_inline(&mut item.runs, Inline::Text(" ".to_owned()));
                } else if let Some((runs, _)) = paragraph_runs.as_mut() {
                    push_inline(runs, Inline::Text(" ".to_owned()));
                }
            }
            Event::HardBreak => {
                if let Some(list) = list_stack.last_mut()
                    && let Some(item) = list.current_item.as_mut()
                {
                    push_inline(&mut item.runs, Inline::Text("\n".to_owned()));
                } else if let Some((runs, _)) = paragraph_runs.as_mut() {
                    push_inline(runs, Inline::Text("\n".to_owned()));
                }
            }
            _ => {}
        }
    }

    doc
}

/// Flips the rendered task checkbox whose `[` sits at `byte_offset` in `source`, but only while
/// it still shows `checked`. Markers the preview never draws (in quotes, code or tables) are
/// never touched.
pub fn toggle_task_at(source: &str, byte_offset: usize, checked: bool) -> Option<String> {
    let shown = parse_markdown(source)
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::List { items, .. } => Some(items.as_slice()),
            _ => None,
        })
        .flatten()
        .filter_map(|item| item.task.as_ref())
        .find(|task| task.byte_offset == byte_offset)?
        .checked;
    if shown != checked {
        return None;
    }
    let marker = source.get(byte_offset..byte_offset + 3)?;
    if !marker.starts_with('[') || !marker.ends_with(']') {
        return None;
    }
    let replacement = if checked { "[ ]" } else { "[x]" };
    let mut updated = String::with_capacity(source.len());
    updated.push_str(&source[..byte_offset]);
    updated.push_str(replacement);
    updated.push_str(&source[byte_offset + 3..]);
    Some(updated)
}

/// Finds every indexed note linking to `current_rel_path` by stem or relative path using
/// `notes_core::Index` + `notes_core::parse_wikilinks`.
pub fn find_backlinks(index: &notes_core::Index, current_rel_path: &str) -> Vec<BacklinkEntry> {
    let normalized = current_rel_path
        .trim()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_owned();
    if normalized.is_empty() {
        return Vec::new();
    }

    let target_path = if let Some(note) = index.note(&normalized) {
        note.path.clone()
    } else {
        let no_ext = strip_note_extension(&normalized);
        let stem = no_ext.rsplit('/').next().unwrap_or(no_ext);
        let mut matched = index
            .notes()
            .find(|note| {
                note.path.eq_ignore_ascii_case(&normalized)
                    || strip_note_extension(&note.path).eq_ignore_ascii_case(no_ext)
            })
            .or_else(|| index.resolve(stem));
        if matched.is_none() {
            // Check explicit stem equality case-insensitively as a last fallback.
            matched = index
                .notes()
                .find(|note| note.title.eq_ignore_ascii_case(stem));
        }
        match matched {
            Some(note) => note.path.clone(),
            None => return Vec::new(),
        }
    };

    let target_stem = strip_note_extension(
        target_path
            .rsplit('/')
            .next()
            .unwrap_or(target_path.as_str()),
    );
    let target_no_ext = strip_note_extension(&target_path);

    let mut entries: Vec<BacklinkEntry> = index
        .backlinks(&target_path)
        .into_iter()
        .filter(|note| note.path != target_path)
        .map(|note| BacklinkEntry {
            path: note.path.clone(),
            title: note.title.clone(),
        })
        .collect();

    // Also detect path-qualified wikilinks like `[[folder/Note]]` via `notes_core::parse_wikilinks`
    // when the vault root is not passed, if any note's title matches or if already indexed.
    for note in index.notes() {
        if note.path == target_path || entries.iter().any(|e| e.path == note.path) {
            continue;
        }
        let links = notes_core::parse_wikilinks(&note.title);
        if links.iter().any(|link| {
            let clean = strip_note_extension(link.target.trim());
            clean.eq_ignore_ascii_case(target_no_ext) || clean.eq_ignore_ascii_case(target_stem)
        }) {
            entries.push(BacklinkEntry {
                path: note.path.clone(),
                title: note.title.clone(),
            });
        }
    }

    entries.sort_by(|a, b| a.path.cmp(&b.path));
    entries
}

/// Resolves a wikilink `target` to an existing note path strictly inside `vault`.
pub fn resolve_wikilink_path(
    index: &notes_core::Index,
    vault: &Path,
    target: &str,
) -> Option<PathBuf> {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let clean = trimmed
        .split('#')
        .next()
        .unwrap_or(trimmed)
        .trim()
        .replace('\\', "/");
    if clean.is_empty() {
        return None;
    }

    if let Some(note) = index.resolve(&clean) {
        return confine_vault_file(vault, &vault.join(&note.path));
    }

    let clean_no_ext = strip_note_extension(&clean);
    if let Some(note) = index.notes().find(|note| {
        note.path.eq_ignore_ascii_case(&clean)
            || strip_note_extension(&note.path).eq_ignore_ascii_case(clean_no_ext)
    }) {
        return confine_vault_file(vault, &vault.join(&note.path));
    }

    // Try direct relative candidates inside the vault.
    for candidate in [
        clean.clone(),
        format!("{clean_no_ext}.md"),
        format!("{clean_no_ext}.markdown"),
        format!("{clean_no_ext}.txt"),
    ] {
        if let Some(path) = confine_vault_file(vault, &vault.join(&candidate)) {
            return Some(path);
        }
    }

    None
}

/// Resolves the destination of a Markdown link clicked in a note whose folder is `note_dir`:
/// first as the snapshot and the image preview read it (from the note's folder, percent-decoded,
/// in NFC, [`run_workspace::resolve_link`]), adding `.md` when it names no extension; then, as
/// before, as a wikilink from the vault root. Either way only a regular file strictly inside
/// `vault`, reached through no link, opens.
pub fn resolve_markdown_link_path(
    index: &notes_core::Index,
    vault: &Path,
    note_dir: &Path,
    destination: &str,
) -> Option<PathBuf> {
    let vault_real = vault.canonicalize().ok()?;
    let relative = note_dir
        .canonicalize()
        .ok()
        .and_then(|dir| vault_link_candidate(&vault_real, &dir, destination))
        .and_then(|candidate| {
            let note = candidate
                .extension()
                .is_none()
                .then(|| candidate.with_extension("md"));
            [Some(candidate), note]
                .into_iter()
                .flatten()
                .find_map(|path| confine_vault_file(&vault_real, &path))
        });
    relative.or_else(|| resolve_wikilink_path(index, vault, destination))
}

/// Rasterizes a MathJax SVG `Rendered` output to PNG bytes using `resvg` + `tiny_skia`.
pub fn rasterize_math_png(
    rendered: &Rendered,
    rgb: [u8; 3],
    em_px: f32,
) -> Option<(Vec<u8>, u32, u32)> {
    if !em_px.is_finite()
        || em_px <= 0.0
        || !rendered.width_em.is_finite()
        || !rendered.height_em.is_finite()
        || rendered.width_em <= 0.0
        || rendered.height_em <= 0.0
    {
        return None;
    }

    let svg = rendered.colored(rgb);
    let tree = resvg::usvg::Tree::from_str(&svg, &Default::default()).ok()?;
    let size = tree.size().to_int_size();
    if size.width() == 0 || size.height() == 0 {
        return None;
    }

    let desired_scale = (em_px * rendered.width_em) / size.width() as f32;
    if !desired_scale.is_finite() || desired_scale <= 0.0 {
        return None;
    }

    let max_scale_w = MAX_MATH_BITMAP_PX / size.width() as f32;
    let max_scale_h = MAX_MATH_BITMAP_PX / size.height() as f32;
    let scale = desired_scale.min(max_scale_w).min(max_scale_h);

    let width = ((size.width() as f32 * scale).ceil() as u32).clamp(1, MAX_MATH_BITMAP_PX as u32);
    let height = ((size.height() as f32 * scale).ceil() as u32).clamp(1, MAX_MATH_BITMAP_PX as u32);

    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let png = pixmap.encode_png().ok()?;
    Some((png, width, height))
}

/// The vault file a local image `src` names from the note's folder, by the rule the vault
/// snapshot marks an excluded note's attachments with (`run_workspace::resolve_link`), so the
/// image the preview opens is the one a run leaves out. `None` for a URL, a `/`-led path, a
/// path out of the vault, or a note folder outside it or not UTF-8.
fn vault_link_candidate(vault_real: &Path, note_dir_real: &Path, src: &str) -> Option<PathBuf> {
    let folder = note_dir_real
        .strip_prefix(vault_real)
        .ok()?
        .components()
        .map(|component| match component {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(vault_real.join(run_workspace::resolve_link(&folder, src)?))
}

/// Loads a local image referenced by `src` strictly inside `vault`.
/// Rejects remote URLs, absolute paths, `..` escapes outside `vault`, symlinks at any segment,
/// unsupported formats, and files exceeding 16 MiB (using `safe_save::read_bound_at_most`).
/// An SVG comes back drawn as a PNG, with no image it names, so GPUI never reads files for it;
/// a gzip-compressed SVG, and a raster image (GIF, PNG, JPEG, WebP, BMP, TIFF, ICO or PNM) whose
/// header says it would decode past [`MAX_DECODED_BYTES`] (or whose header cannot be read), are
/// refused before anything decodes.
pub fn load_vault_image(
    vault: &Path,
    note_dir: &Path,
    src: &str,
) -> Option<(gpui::ImageFormat, Vec<u8>)> {
    let vault_real = vault.canonicalize().ok()?;
    let note_dir_real = note_dir.canonicalize().ok()?;
    let candidate = vault_link_candidate(&vault_real, &note_dir_real, src)?;
    let vault_rel = candidate.strip_prefix(&vault_real).ok()?;

    let (current, last_meta) = walk_without_links(vault_real, vault_rel, true)?;
    if !last_meta.is_file() {
        return None;
    }
    if current.canonicalize().ok()? != current {
        return None;
    }

    let format = image_format_for_path(&current)?;
    let (bytes, _) = safe_save::read_bound_at_most(&current, MAX_IMAGE_BYTES).ok()?;
    // Every raster format is counted: a format GPUI gains fails to compile here until it is.
    let decoded = match format {
        // usvg inflates gzip input, found by these bytes whatever the name, to the end and
        // before any size check, so a small file could expand without bound.
        gpui::ImageFormat::Svg if bytes.starts_with(&[0x1f, 0x8b]) => return None,
        gpui::ImageFormat::Svg => {
            return Some((gpui::ImageFormat::Png, rasterize_vault_svg(&bytes)?));
        }
        gpui::ImageFormat::Gif => gif_decoded_bytes(&bytes)?,
        gpui::ImageFormat::Png => png_decoded_bytes(&bytes)?,
        gpui::ImageFormat::Jpeg => jpeg_decoded_bytes(&bytes)?,
        gpui::ImageFormat::Webp => webp_decoded_bytes(&bytes)?,
        gpui::ImageFormat::Bmp => header_decoded_bytes(&bytes, image::ImageFormat::Bmp)?,
        gpui::ImageFormat::Tiff => header_decoded_bytes(&bytes, image::ImageFormat::Tiff)?,
        gpui::ImageFormat::Ico => header_decoded_bytes(&bytes, image::ImageFormat::Ico)?,
        gpui::ImageFormat::Pnm => header_decoded_bytes(&bytes, image::ImageFormat::Pnm)?,
    };
    (decoded <= MAX_DECODED_BYTES).then_some((format, bytes))
}

/// The bytes GPUI's static decode of a BMP, TIFF, ICO or PNM `bytes` takes, as `image`'s own
/// decoder reads them from the header, before any pixel: the decoded image in its own sample
/// type (16-bit samples at 2 bytes), or the 4 bytes a pixel of the RGBA copy GPUI keeps when
/// that is more. `None` when the header cannot be read.
fn header_decoded_bytes(bytes: &[u8], format: image::ImageFormat) -> Option<u64> {
    use image::ImageDecoder as _;
    let decoder = image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
        .into_decoder()
        .ok()?;
    let (width, height) = decoder.dimensions();
    Some(
        decoder.total_bytes().max(
            u64::from(width)
                .saturating_mul(u64::from(height))
                .saturating_mul(4),
        ),
    )
}

/// Draws a vault SVG into a PNG. Every `<image>` is dropped, whether it names a file, a URL or
/// embeds `data:`: the first would read outside the vault, the last is an undecoded bitmap.
fn rasterize_vault_svg(bytes: &[u8]) -> Option<Vec<u8>> {
    static FONTS: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    let fontdb = FONTS.get_or_init(|| {
        let mut fonts = resvg::usvg::fontdb::Database::new();
        fonts.load_system_fonts();
        Arc::new(fonts)
    });
    let options = resvg::usvg::Options {
        resources_dir: None,
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        fontdb: Arc::clone(fontdb),
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_data(bytes, &options).ok()?;
    let size = tree.size();
    let scale = (MAX_SVG_PREVIEW_PX / size.width().max(size.height())).min(2.0);
    let width = (size.width() * scale).ceil().max(1.0) as u32;
    let height = (size.height() * scale).ceil().max(1.0) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().ok()
}

/// The RGBA bytes all frames of the GIF `bytes` take decoded, each frame the size of the larger
/// of the canvas and itself, plus the canvas buffer `image`'s iterator allocates before it reads
/// any frame, read from the block structure without decoding any pixels. `None` when it is not a
/// well-formed GIF.
fn gif_decoded_bytes(bytes: &[u8]) -> Option<u64> {
    let le16 = |at: usize| -> Option<u64> {
        Some(u64::from(u16::from_le_bytes([
            *bytes.get(at)?,
            *bytes.get(at + 1)?,
        ])))
    };
    // Skips the sub-blocks starting at `at`, returning where the terminator ends.
    let skip_sub_blocks = |mut at: usize| -> Option<usize> {
        loop {
            let len = usize::from(*bytes.get(at)?);
            at += 1;
            if len == 0 {
                return Some(at);
            }
            at += len;
        }
    };
    let color_table = |packed: u8| {
        if packed & 0x80 != 0 {
            3usize << ((packed & 7) + 1)
        } else {
            0
        }
    };
    if !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return None;
    }
    let (canvas_w, canvas_h) = (le16(6)?, le16(8)?);
    let mut at = 13 + color_table(*bytes.get(10)?);
    // `image::codecs::gif::GifFrameIterator::next` allocates this canvas buffer before it looks
    // at the first frame, so a GIF with no frames at all still takes it. Counting it here keeps a
    // 65535 × 65535 header from passing the cap on the way to a ~17 GB allocation.
    let mut total = canvas_w * canvas_h * 4;
    loop {
        match *bytes.get(at)? {
            0x21 => at = skip_sub_blocks(at + 2)?,
            0x2C => {
                let (frame_w, frame_h) = (le16(at + 5)?, le16(at + 7)?);
                let frame = canvas_w.max(frame_w) * canvas_h.max(frame_h) * 4;
                total = total.saturating_add(frame);
                at = skip_sub_blocks(at + 10 + color_table(*bytes.get(at + 9)?) + 1)?;
            }
            0x3B => return Some(total),
            _ => return None,
        }
    }
}

/// The bytes GPUI's static decode of the PNG `bytes` takes, read from its `IHDR`: the decoded
/// default image (8 bytes a pixel at 16-bit depth, else at most 4). `None` when there is no
/// `IHDR` first.
fn png_decoded_bytes(bytes: &[u8]) -> Option<u64> {
    let be32 = |at: usize| -> Option<u64> {
        Some(u64::from(u32::from_be_bytes(
            bytes.get(at..at + 4)?.try_into().ok()?,
        )))
    };
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let per_pixel = if *bytes.get(24)? == 16 { 8 } else { 4 };
    Some(
        be32(16)?
            .saturating_mul(be32(20)?)
            .saturating_mul(per_pixel),
    )
}

/// The RGBA bytes the JPEG `bytes` takes decoded, read from its first frame header (SOFn)
/// without touching the entropy-coded data. `None` when no frame header comes before the scan.
fn jpeg_decoded_bytes(bytes: &[u8]) -> Option<u64> {
    let be16 = |at: usize| -> Option<u64> {
        Some(u64::from(u16::from_be_bytes([
            *bytes.get(at)?,
            *bytes.get(at + 1)?,
        ])))
    };
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xFF {
            return None;
        }
        // Any number of 0xFF fill bytes may precede a marker.
        while *bytes.get(at)? == 0xFF {
            at += 1;
        }
        let marker = bytes[at];
        at += 1;
        match marker {
            0x01 | 0xD0..=0xD7 => {}
            // A scan or the end before any frame header: nothing says how large it is.
            0xD9 | 0xDA => return None,
            // SOF0–SOF15 except DHT (C4), JPG (C8) and DAC (CC): length, precision, height, width.
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                return Some(be16(at + 3)? * be16(at + 5)? * 4);
            }
            _ => {
                let len = usize::try_from(be16(at)?).ok()?;
                if len < 2 {
                    return None;
                }
                at += len;
            }
        }
    }
}

/// The bytes the WebP `bytes` takes in GPUI's static decode, which decodes the first frame only.
/// A simple (`VP8 `/`VP8L`) file decodes to its bitstream's size. An extended (`VP8X`) file
/// decodes into its canvas; an animated one also allocates a second canvas to composite into and
/// the frame itself, which lies inside the canvas, so three canvases. To either goes the largest
/// `VP8 `/`VP8L` bitstream it holds, top level or inside an `ANMF` frame, because `image-webp`
/// decodes a bitstream at its own declared size before it compares that size with the canvas.
/// Every size is counted at 4 bytes a pixel. `None` when the RIFF structure cannot be read.
fn webp_decoded_bytes(bytes: &[u8]) -> Option<u64> {
    let le = |at: usize, len: usize| -> Option<u64> {
        let mut value = 0u64;
        for (shift, byte) in bytes.get(at..at + len)?.iter().enumerate() {
            value |= u64::from(*byte) << (8 * shift);
        }
        Some(value)
    };
    // The pixels of the `VP8 `/`VP8L` bitstream whose payload starts at `at`.
    let bitstream = |fourcc: &[u8], at: usize| -> Option<u64> {
        match fourcc {
            b"VP8 " if bytes.get(at + 3..at + 6)? == [0x9D, 0x01, 0x2A] => {
                Some((le(at + 6, 2)? & 0x3FFF) * (le(at + 8, 2)? & 0x3FFF))
            }
            b"VP8L" if *bytes.get(at)? == 0x2F => {
                let bits = le(at + 1, 4)?;
                Some(((bits & 0x3FFF) + 1) * (((bits >> 14) & 0x3FFF) + 1))
            }
            _ => None,
        }
    };
    if bytes.get(0..4)? != b"RIFF" || bytes.get(8..12)? != b"WEBP" {
        return None;
    }
    let first = bytes.get(12..16)?;
    if first != b"VP8X" {
        return Some(bitstream(first, 20)? * 4);
    }
    let canvas = (le(24, 3)? + 1) * (le(27, 3)? + 1);
    let canvases = if *bytes.get(20)? & 0x02 != 0 { 3 } else { 1 };
    // Walks the chunks in `start..end`, entering each `ANMF` frame's own chunks once.
    let mut largest = 0u64;
    let mut ranges = vec![(12usize, bytes.len())];
    while let Some((mut at, end)) = ranges.pop() {
        while at + 8 <= end {
            let fourcc = bytes.get(at..at + 4)?;
            let size = usize::try_from(le(at + 4, 4)?).ok()?;
            let payload = at + 8;
            let payload_end = payload.checked_add(size).filter(|&e| e <= end)?;
            match fourcc {
                b"VP8 " | b"VP8L" => largest = largest.max(bitstream(fourcc, payload)?),
                b"ANMF" if size >= 16 => ranges.push((payload + 16, payload_end)),
                _ => {}
            }
            at = payload_end + (size & 1);
        }
    }
    Some((canvas * canvases + largest) * 4)
}

fn strip_note_extension(path: &str) -> &str {
    for ext in [".md", ".markdown", ".txt"] {
        // `get` is `None` when the cut would split a character, as in "lá!!".
        let cut = path.len().saturating_sub(ext.len());
        if cut > 0
            && let (Some(stem), Some(tail)) = (path.get(..cut), path.get(cut..))
            && tail.eq_ignore_ascii_case(ext)
        {
            return stem;
        }
    }
    path
}

fn confine_vault_file(vault: &Path, candidate: &Path) -> Option<PathBuf> {
    let vault_real = vault.canonicalize().ok()?;
    let normalized = normalize_lexical(candidate)?;
    let rel = normalized.strip_prefix(&vault_real).ok()?;
    let (current, last_meta) = walk_without_links(vault_real, rel, false)?;
    last_meta.is_file().then_some(current)
}

/// `root` with each component of `rel` pushed in turn, every step looked up without following a
/// link: the path reached and its own metadata. `None` for an empty `rel`, a component that is
/// not a plain name, an entry that cannot be looked up, a link at any step, or, with
/// `refuse_hidden`, a name that starts with a dot.
fn walk_without_links(
    mut current: PathBuf,
    rel: &Path,
    refuse_hidden: bool,
) -> Option<(PathBuf, std::fs::Metadata)> {
    let mut last_meta = None;
    for component in rel.components() {
        let Component::Normal(part) = component else {
            return None;
        };
        if refuse_hidden && part.as_encoded_bytes().starts_with(b".") {
            return None;
        }
        current.push(part);
        let meta = std::fs::symlink_metadata(&current).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
        last_meta = Some(meta);
    }
    Some((current, last_meta?))
}

fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Normal(p) => out.push(p),
        }
    }
    Some(out)
}

fn image_format_for_path(path: &Path) -> Option<gpui::ImageFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some(gpui::ImageFormat::Png),
        "jpg" | "jpeg" => Some(gpui::ImageFormat::Jpeg),
        "webp" => Some(gpui::ImageFormat::Webp),
        "gif" => Some(gpui::ImageFormat::Gif),
        "svg" => Some(gpui::ImageFormat::Svg),
        "bmp" => Some(gpui::ImageFormat::Bmp),
        "tif" | "tiff" => Some(gpui::ImageFormat::Tiff),
        "ico" => Some(gpui::ImageFormat::Ico),
        "pbm" | "pgm" | "ppm" | "pnm" => Some(gpui::ImageFormat::Pnm),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::math::MathRenderer;

    /// A destination built from the pieces where the preview and the snapshot used to part:
    /// a colon before or after the first slash, `scheme:` forms, percent escapes (also of bytes
    /// that are not UTF-8, and malformed ones), NFC and NFD spellings of one name, `./`, `../`,
    /// a query or fragment, and a very long run of segments.
    fn link_destination() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::prelude::*;
        // Pieces split on `|`; an empty piece is a destination with no lead or tail.
        let pieces = |all: &'static str| prop::sample::select(all.split('|').collect::<Vec<_>>());
        let lead = pieces(
            "||./|../|a/../|a:|x:|http:|https://h/|mailto:|c:/|C:|1:|\u{e9}:|a+b:|//|/|%2F|data:|\
             file:|a/./|#",
        );
        let segment = pieces(
            "i|files|foto.png|o\u{302}nibus.png|\u{f4}nibus.png|%C3%B4.png|o%CC%82.png|a%FF.png|\
             %E2%82|%|%+1|%zz|a:b.png|:|.|..|x y|Foto.PNG|a?b|%3A|%2E%2E|&amp;",
        );
        let tail = pieces("||?v=2|#frag|?a#b|#|/");
        let short = (lead, prop::collection::vec(segment, 0..6), tail)
            .prop_map(|(lead, parts, tail)| format!("{lead}{}{tail}", parts.join("/")));
        let long = (1usize..400).prop_map(|n| format!("i/{}a.png", "seg/".repeat(n)));
        let free = "[^<>\\n\\r\\\\]{0,40}";
        prop_oneof![6 => short, 1 => long, 2 => free]
    }

    fn preview_image_srcs(markdown: &str) -> Vec<String> {
        parse_markdown(markdown)
            .blocks
            .into_iter()
            .filter_map(|block| match block {
                Block::Image { src, .. } => Some(src),
                _ => None,
            })
            .collect()
    }

    /// The Markdown forms a note can name a destination by: a standard image, a wikilink embed
    /// with and without a size, and an image or a link only a footnote definition holds.
    fn link_form(destination: &str, form: usize) -> String {
        match form {
            0 => format!("![](<{destination}>)"),
            1 => format!("![[{destination}]]"),
            2 => format!("![[{destination}|200]]"),
            3 => format!("x[^1]\n\n[^1]: ![R](<{destination}>)\n"),
            _ => format!("x[^1]\n\n[^1]: [R](<{destination}>)\n"),
        }
    }

    /// `name` respelled: in another case, in NFD, and with the characters `mask` picks
    /// percent-escaped byte by byte (hex digits in upper or lower case).
    fn respell(name: &str, case: usize, nfd: bool, mask: u64, upper_hex: bool) -> String {
        use unicode_normalization::UnicodeNormalization as _;
        let cased: String = match case {
            0 => name.to_owned(),
            1 => name.to_uppercase(),
            _ => name
                .chars()
                .enumerate()
                .map(|(at, c)| {
                    if at % 2 == 0 {
                        c.to_uppercase().collect()
                    } else {
                        c.to_string()
                    }
                })
                .collect(),
        };
        let normal: String = if nfd { cased.nfd().collect() } else { cased };
        let mut out = String::new();
        for (at, c) in normal.chars().enumerate() {
            if mask >> (at % 64) & 1 == 0 {
                out.push(c);
                continue;
            }
            for byte in c.to_string().bytes() {
                out.push_str(&if upper_hex {
                    format!("%{byte:02X}")
                } else {
                    format!("%{byte:02x}")
                });
            }
        }
        out
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config {
            cases: 512,
            failure_persistence: None,
            ..proptest::test_runner::Config::default()
        })]

        /// SECURITY.md residual 27: for any image link, in any Markdown form, every path the
        /// preview's image loader would try is one the vault snapshot's exclusion marking also
        /// marks, both read by their own Markdown parser and resolved from the note's folder.
        /// Clicked links (`resolve_markdown_link_path`, with its vault-root wikilink fallback)
        /// open a confined regular file in the editor window, never a snapshot, and are
        /// outside this property. Guards `load_vault_image` (cyclomatic 13),
        /// `run_workspace::resolve_link` (cognitive 6) and
        /// `run_workspace::link_targets_in_folder`.
        #[test]
        fn the_snapshot_marks_every_image_the_preview_opens(
            depth in 0usize..3,
            destination in link_destination(),
            form in 0usize..5,
        ) {
            let vault = tempfile::tempdir().expect("vault");
            let vault_real = vault.path().canonicalize().expect("canonical vault");
            let folder = ["Pasta", "sub", "fundo"][..depth].to_vec();
            let note_dir = folder.iter().fold(vault_real.clone(), |dir, part| dir.join(part));
            std::fs::create_dir_all(&note_dir).expect("note folder");
            let markdown = link_form(&destination, form);

            let opened = preview_image_srcs(&markdown)
                .iter()
                .filter_map(|src| vault_link_candidate(&vault_real, &note_dir, src))
                .collect::<std::collections::BTreeSet<_>>();
            let marked = run_workspace::link_targets_in_folder(&markdown, &folder)
                .into_iter()
                .map(|rel| vault_real.join(rel))
                .collect::<std::collections::BTreeSet<_>>();
            proptest::prop_assert!(opened.is_subset(&marked), "{:?}: {:?} vs {:?}", markdown, opened, marked);
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config {
            cases: 96,
            failure_persistence: None,
            ..proptest::test_runner::Config::default()
        })]

        /// F-01 (KTD5): an attachment only an excluded note names never reaches the agent,
        /// whether the preview would open it (a link or embed in any case, normalization or
        /// percent spelling) or the note only mentions it (HTML, prose). A superset of what the
        /// preview opens, through the real snapshot.
        #[test]
        fn an_attachment_only_an_excluded_note_names_stays_out_of_the_snapshot(
            name in proptest::sample::select(vec!["relat\u{f3}rio.png", "foto 1.png", "\u{d4}nibus.PNG", "a.pdf"]),
            nfd_on_disk in proptest::bool::ANY,
            case in 0usize..3,
            nfd in proptest::bool::ANY,
            mask in proptest::num::u64::ANY,
            escape in proptest::bool::ANY,
            upper_hex in proptest::bool::ANY,
            form in 0usize..7,
        ) {
            use unicode_normalization::UnicodeNormalization as _;
            let root = tempfile::tempdir().expect("root");
            let root = root.path().canonicalize().expect("canonical root");
            let (data, vault) = (root.join("data"), root.join("vault"));
            std::fs::create_dir_all(&data).expect("data");
            std::fs::create_dir_all(vault.join("i")).expect("i/");
            let disk_name: String = if nfd_on_disk { name.nfd().collect() } else { name.to_owned() };
            let attachment = vault.join("i").join(&disk_name);
            std::fs::write(&attachment, b"SECRET").expect("attachment");
            let spelled = respell(name, case, nfd, if escape { mask } else { 0 }, upper_hex);
            let destination = format!("i/{spelled}");
            let markdown = match form {
                5 => format!("<img src=\"{destination}\">\n"),
                6 => format!("veja {destination}\n"),
                form => link_form(&destination, form),
            };
            std::fs::write(vault.join("Segredo.md"), &markdown).expect("excluded note");
            std::fs::write(vault.join("Aberta.md"), "nada\n").expect("open note");

            let opens = preview_image_srcs(&markdown)
                .iter()
                .filter_map(|src| vault_link_candidate(&vault, &vault, src))
                .any(|path| std::fs::metadata(path).is_ok_and(|meta| {
                    std::fs::metadata(&attachment).is_ok_and(|disk| {
                        use std::os::unix::fs::MetadataExt as _;
                        meta.ino() == disk.ino()
                    })
                }));
            let exclude = run_workspace::ExcludeSet::new([
                run_workspace::RelPath::new("Segredo.md").expect("rel"),
            ]);
            let (run, _) = run_workspace::RunWorkspace::from_vault(
                &data, "f01", &vault, &run_workspace::Scope::Vault, &exclude,
            ).expect("snapshot");
            let leaked = run.snapshot_dir().join("i").join(&disk_name).exists();
            proptest::prop_assert!(!leaked, "{:?} (preview opens it: {})", markdown, opens);
        }
    }

    #[test]
    fn parses_headings_toc_tables_footnotes_math_and_wikilinks() {
        let md = "\
# Título Principal

Parágrafo com **negrito**, *itálico*, ~~riscado~~, `código`, $x^2$, [[Outra Nota|apelido]] e ref[^1].

## Seção de Tabela

| Coluna A | Coluna B |
| --- | --- |
| Um | Dois |
| Três | Quatro |

$$
\\frac{a}{b}
$$

---

![Legenda](i/foto.png)

[^1]: Texto da nota de rodapé.
";
        let doc = parse_markdown(md);
        assert_eq!(
            doc.toc,
            vec![
                TocEntry {
                    level: 1,
                    title: "Título Principal".to_owned(),
                    line: 0,
                },
                TocEntry {
                    level: 2,
                    title: "Seção de Tabela".to_owned(),
                    line: 4,
                },
            ]
        );
        assert_eq!(
            doc.footnotes,
            vec![("1".to_owned(), "Texto da nota de rodapé.".to_owned())]
        );

        assert!(matches!(
            &doc.blocks[0],
            Block::Heading { level: 1, text, line: 0 } if text == "Título Principal"
        ));

        let Block::Paragraph { runs, .. } = &doc.blocks[1] else {
            panic!("expected paragraph");
        };
        assert!(runs.contains(&Inline::Strong("negrito".to_owned())));
        assert!(runs.contains(&Inline::Emphasis("itálico".to_owned())));
        assert!(runs.contains(&Inline::Strike("riscado".to_owned())));
        assert!(runs.contains(&Inline::Code("código".to_owned())));
        assert!(runs.contains(&Inline::InlineMath("x^2".to_owned())));
        assert!(runs.contains(&Inline::WikiLink {
            target: "Outra Nota".to_owned(),
            alias: Some("apelido".to_owned()),
        }));
        assert!(runs.contains(&Inline::FootnoteRef("1".to_owned())));

        assert!(doc.blocks.iter().any(|b| matches!(
            b,
            Block::Table { headers, rows, .. }
                if headers == &["Coluna A", "Coluna B"]
                    && rows == &[vec!["Um".to_owned(), "Dois".to_owned()], vec!["Três".to_owned(), "Quatro".to_owned()]]
        )));
        assert!(doc.blocks.iter().any(|b| matches!(
            b,
            Block::DisplayMath { tex, .. } if tex == r"\frac{a}{b}"
        )));
        assert!(doc.blocks.iter().any(|b| matches!(b, Block::Rule { .. })));
        assert!(doc.blocks.iter().any(|b| matches!(
            b,
            Block::Image { alt, src, .. } if alt == "Legenda" && src == "i/foto.png"
        )));
    }

    #[test]
    fn parses_all_five_github_callout_alerts() {
        let md = "\
> [!NOTE]
> Nota importante.

> [!TIP]
> Dica útil.

> [!IMPORTANT]
> Informação essencial.

> [!WARNING]
> Atenção ao limite.

> [!CAUTION]
> Ação irreversível.

> Citação comum.
";
        let doc = parse_markdown(md);
        let alerts: Vec<(AlertKind, &str, &str)> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Alert { kind, body, .. } => Some((*kind, kind.title(), body.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            alerts,
            vec![
                (AlertKind::Note, "Nota", "Nota importante."),
                (AlertKind::Tip, "Dica", "Dica útil."),
                (AlertKind::Important, "Importante", "Informação essencial."),
                (AlertKind::Warning, "Aviso", "Atenção ao limite."),
                (AlertKind::Caution, "Cuidado", "Ação irreversível."),
            ]
        );
        assert!(doc.blocks.iter().any(|b| matches!(
            b,
            Block::Quote { text, .. } if text == "Citação comum."
        )));
    }

    #[test]
    fn toggles_tasks_and_skips_fenced_code_blocks() {
        let md = "\
```markdown
- [ ] tarefa falsa no bloco
* [x] outra falsa
```

- [ ] primeira tarefa
* [x] segunda tarefa
1. [ ] terceira tarefa
";
        let at = |text: &str| md.find(text).expect("task");
        let fenced = md.find("[ ] tarefa falsa").expect("fenced");
        assert_eq!(toggle_task_at(md, fenced, false), None);

        let once = toggle_task_at(md, at("[ ] primeira"), false).expect("toggle 0");
        assert!(once.contains("- [ ] tarefa falsa no bloco"));
        assert!(once.contains("- [x] primeira tarefa"));
        assert!(once.contains("* [x] segunda tarefa"));

        let twice = toggle_task_at(&once, at("[x] segunda"), true).expect("toggle 1");
        assert!(twice.contains("* [ ] segunda tarefa"));

        let third = toggle_task_at(&twice, at("[ ] terceira"), false).expect("toggle 2");
        assert!(third.contains("1. [x] terceira tarefa"));

        assert_eq!(toggle_task_at(&third, md.len(), false), None);

        let doc = parse_markdown(&third);
        // CommonMark starts a distinct list block when the marker changes (`-` vs `*` vs `1.`).
        let tasks: Vec<bool> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::List { items, .. } => Some(items.as_slice()),
                _ => None,
            })
            .flatten()
            .filter_map(|item| item.task.as_ref().map(|t| t.checked))
            .collect();
        assert_eq!(tasks, vec![true, false, true]);
    }

    #[test]
    fn finds_backlinks_from_index() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("Alvo.md"), "# Alvo\n").expect("write Alvo");
        std::fs::write(root.join("Origem.md"), "Veja [[Alvo|aqui]].\n").expect("write Origem");
        std::fs::create_dir_all(root.join("sub")).expect("mkdir sub");
        std::fs::write(root.join("sub/Outra.md"), "Ligado a [[alvo#topo]].\n")
            .expect("write Outra");
        std::fs::write(root.join("SemLink.md"), "Nada aqui.\n").expect("write SemLink");

        let vault = notes_core::Vault::open(root).expect("open vault");
        let index = notes_core::Index::build(&vault).expect("build index");
        let backlinks = find_backlinks(&index, "Alvo.md");
        assert_eq!(
            backlinks,
            vec![
                BacklinkEntry {
                    path: "Origem.md".to_owned(),
                    title: "Origem".to_owned(),
                },
                BacklinkEntry {
                    path: "sub/Outra.md".to_owned(),
                    title: "Outra".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn loads_vault_image_with_strict_confinement() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        let vault = root.join("vault");
        let outside = root.join("outside");
        std::fs::create_dir_all(vault.join("sub/i")).expect("mkdir vault/sub/i");
        std::fs::create_dir_all(&outside).expect("mkdir outside");

        let png_bytes = tiny_png();
        std::fs::write(vault.join("sub/i/foto.png"), &png_bytes).expect("write png");
        std::fs::write(outside.join("segredo.png"), &png_bytes).expect("write secret");

        // Valid relative image inside vault.
        let loaded = load_vault_image(&vault, &vault.join("sub"), "i/foto.png").expect("valid");
        assert_eq!(loaded.0, gpui::ImageFormat::Png);
        assert_eq!(loaded.1, png_bytes);

        // Rejects `..` escaping vault.
        assert!(
            load_vault_image(&vault, &vault.join("sub"), "../../outside/segredo.png").is_none()
        );
        assert!(load_vault_image(&vault, &vault, "../outside/segredo.png").is_none());

        // Rejects remote URLs and absolute paths.
        assert!(load_vault_image(&vault, &vault, "https://example.com/a.png").is_none());
        assert!(load_vault_image(&vault, &vault, "http://example.com/a.png").is_none());
        assert!(
            load_vault_image(
                &vault,
                &vault,
                outside.join("segredo.png").to_string_lossy().as_ref()
            )
            .is_none()
        );

        // Rejects symlinks pointing outside or inside vault.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("segredo.png"), vault.join("link.png"))
                .expect("symlink");
            assert!(load_vault_image(&vault, &vault, "link.png").is_none());
        }
    }

    #[test]
    fn loads_vault_image_rejects_hidden_folders_and_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        let vault = root.join("vault");
        std::fs::create_dir_all(vault.join(".secret")).expect("mkdir .secret");
        std::fs::create_dir_all(vault.join("media")).expect("mkdir media");
        std::fs::create_dir_all(vault.join("sub")).expect("mkdir sub");

        let png_bytes = tiny_png();
        std::fs::write(vault.join(".secret/privado.png"), &png_bytes)
            .expect("write hidden dir img");
        std::fs::write(vault.join(".oculto.png"), &png_bytes).expect("write hidden file img");
        std::fs::write(vault.join("media/visivel.png"), &png_bytes).expect("write visible img");

        assert!(load_vault_image(&vault, &vault, ".secret/privado.png").is_none());
        assert!(load_vault_image(&vault, &vault.join("sub"), "../.secret/privado.png").is_none());
        assert!(load_vault_image(&vault, &vault, ".oculto.png").is_none());

        let visible = load_vault_image(&vault, &vault, "media/visivel.png").expect("visible image");
        assert_eq!(visible.0, gpui::ImageFormat::Png);
        assert_eq!(visible.1, png_bytes);
    }

    #[test]
    fn a_markdown_link_opens_the_note_it_names_from_the_current_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical root");
        std::fs::create_dir_all(root.join("sub/pasta b")).expect("mkdir");
        for (path, text) in [
            ("Raiz.md", "# Raiz\n"),
            ("Outra.md", "# Outra\n"),
            ("sub/Atual.md", "# Atual\n"),
            ("sub/pasta b/nota c.md", "# Nota c\n"),
        ] {
            std::fs::write(root.join(path), text).expect("write note");
        }
        let vault = notes_core::Vault::open(&root).expect("open vault");
        let index = notes_core::Index::build(&vault).expect("build index");
        let note_dir = root.join("sub");
        let open =
            |destination: &str| resolve_markdown_link_path(&index, &root, &note_dir, destination);

        // From the note's own folder, percent-decoded, with or without the extension.
        assert_eq!(
            open("pasta%20b/nota%20c.md"),
            Some(root.join("sub/pasta b/nota c.md"))
        );
        assert_eq!(
            open("pasta%20b/nota%20c"),
            Some(root.join("sub/pasta b/nota c.md"))
        );
        assert_eq!(open("../Outra.md#topo"), Some(root.join("Outra.md")));
        // A link written from the vault root still opens, as before.
        assert_eq!(open("Raiz.md"), Some(root.join("Raiz.md")));
        // Nothing outside the vault, and no URL, opens.
        assert_eq!(open("../../fora.md"), None);
        assert_eq!(open("mailto:alguem@example.com"), None);
    }

    #[test]
    fn unicode_wikilink_targets_strip_extensions_without_panicking() {
        // "lá!!" is 5 bytes: its last 3 start inside "á".
        assert_eq!(strip_note_extension("lá!!"), "lá!!");
        assert_eq!(strip_note_extension("éab"), "éab");
        assert_eq!(strip_note_extension("Ação.MD"), "Ação");
        assert_eq!(strip_note_extension("Reunião.txt"), "Reunião");
    }

    fn rendered_tasks(doc: &PreviewDoc) -> Vec<TaskBox> {
        doc.blocks
            .iter()
            .filter_map(|b| match b {
                Block::List { items, .. } => Some(items.as_slice()),
                _ => None,
            })
            .flatten()
            .filter_map(|item| item.task.clone())
            .collect()
    }

    #[test]
    fn a_rendered_checkbox_toggles_its_own_task() {
        let md = "> - [ ] citada\n\n- [ ] visível\n";
        let tasks = rendered_tasks(&parse_markdown(md));
        assert_eq!(tasks.len(), 1, "the quoted task renders as quote text");
        let task = &tasks[0];
        assert_eq!(
            toggle_task_at(md, task.byte_offset, task.checked).as_deref(),
            Some("> - [ ] citada\n\n- [x] visível\n")
        );
        assert_eq!(
            toggle_task_at(md, task.byte_offset, !task.checked),
            None,
            "a marker whose state changed since the render is left alone"
        );
        assert_eq!(
            toggle_task_at("- texto sem tarefa\n", task.byte_offset, false),
            None
        );
    }

    fn red_png(size: u32) -> Vec<u8> {
        let mut red = resvg::tiny_skia::Pixmap::new(size, size).expect("pixmap");
        red.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        red.encode_png().expect("png")
    }

    #[test]
    fn a_vault_svg_never_draws_files_from_outside_the_vault() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        let (vault, outside) = (root.join("vault"), root.join("outside"));
        std::fs::create_dir_all(&vault).expect("vault");
        std::fs::create_dir_all(&outside).expect("outside");
        let secret = outside.join("segredo.png");
        std::fs::write(&secret, red_png(16)).expect("secret");
        let embedded = html_base64(&red_png(16));
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="16" height="16">
<rect x="0" y="0" width="16" height="16" fill="#0000ff"/>
<image x="0" y="0" width="16" height="8" href="{0}" xlink:href="{0}"/>
<image x="0" y="8" width="16" height="8" href="data:image/png;base64,{1}"/>
</svg>"##,
            secret.display(),
            embedded
        );
        std::fs::write(vault.join("desenho.svg"), svg).expect("svg");

        let (format, bytes) =
            load_vault_image(&vault, &vault, "desenho.svg").expect("a vault SVG still previews");
        // Decode the result the way GPUI's image loader would.
        let pixmap = match format {
            gpui::ImageFormat::Svg => {
                let tree = resvg::usvg::Tree::from_data(&bytes, &Default::default()).expect("svg");
                let mut pixmap = resvg::tiny_skia::Pixmap::new(16, 16).expect("pixmap");
                resvg::render(
                    &tree,
                    resvg::tiny_skia::Transform::default(),
                    &mut pixmap.as_mut(),
                );
                pixmap
            }
            gpui::ImageFormat::Png => resvg::tiny_skia::Pixmap::decode_png(&bytes).expect("a PNG"),
            _ => panic!("an SVG previews as SVG or PNG"),
        };
        let pixels = pixmap.pixels();
        let red = pixels
            .iter()
            .filter(|p| p.red() > 200 && p.blue() < 50 && p.alpha() > 200)
            .count();
        let blue = pixels
            .iter()
            .filter(|p| p.blue() > 200 && p.red() < 50)
            .count();
        assert_eq!(red, 0, "no image the SVG names may be drawn");
        assert!(blue > 0, "the SVG's own shapes are drawn");
    }

    fn html_base64(bytes: &[u8]) -> String {
        crate::export::html::encode_base64(bytes)
    }

    /// A GIF of `frames` 1×1 frames on a `width`×`height` canvas.
    fn gif(width: u16, height: u16, frames: usize) -> Vec<u8> {
        let mut gif = b"GIF89a".to_vec();
        gif.extend(width.to_le_bytes());
        gif.extend(height.to_le_bytes());
        gif.extend([0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        for _ in 0..frames {
            gif.extend([0x21, 0xF9, 4, 0, 1, 0, 0, 0]);
            gif.push(0x2C);
            gif.extend([0, 0, 0, 0, 1, 0, 1, 0, 0]);
            gif.extend([2, 2, 0x44, 0x01, 0]);
        }
        gif.push(0x3B);
        gif
    }

    #[test]
    fn a_gif_that_decodes_too_large_is_not_previewed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = dir.path().canonicalize().expect("canonical");
        std::fs::write(vault.join("pequeno.gif"), gif(16, 16, 3)).expect("small");
        // 4000 × 4000 × 4 bytes × 20 frames: 1.28 GB once decoded, from a file of a few hundred.
        std::fs::write(vault.join("bomba.gif"), gif(4000, 4000, 20)).expect("bomb");
        let small = load_vault_image(&vault, &vault, "pequeno.gif");
        assert!(
            small.is_some_and(|(format, _)| format == gpui::ImageFormat::Gif),
            "a small GIF still previews"
        );
        assert!(
            load_vault_image(&vault, &vault, "bomba.gif").is_none(),
            "a GIF past the decoded-size cap is refused"
        );
        // A zero-frame GIF: the canvas alone is 8192 × 8192 × 4 bytes (256 MiB), and `image`
        // allocates it before it reads the trailer, so the file must be refused as well.
        let zero_frame = [
            0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x00, 0x20, 0x00, 0x20, 0x00, 0x00, 0x00, 0x21,
            0xFE, 0x00, 0x3B,
        ];
        std::fs::write(vault.join("sem-frames.gif"), zero_frame).expect("zero frame");
        assert!(
            load_vault_image(&vault, &vault, "sem-frames.gif").is_none(),
            "a zero-frame GIF still allocates its canvas and is refused"
        );
    }

    /// A real 2×2 PNG.
    fn tiny_png() -> Vec<u8> {
        resvg::tiny_skia::Pixmap::new(2, 2)
            .expect("pixmap")
            .encode_png()
            .expect("encode png")
    }

    /// A PNG signature and `IHDR` declaring `width`×`height` at `depth` bits, and nothing else.
    fn png_header(width: u32, height: u32, depth: u8) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(width.to_be_bytes());
        png.extend(height.to_be_bytes());
        png.extend([depth, 6, 0, 0, 0, 0, 0, 0, 0]);
        png
    }

    /// A JPEG with an APP0 segment, padding, and a baseline frame header of `width`×`height`.
    fn jpeg_header(width: u16, height: u16) -> Vec<u8> {
        let mut jpeg = vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0, 4, b'J', b'F', 0xFF, 0xFF, 0xC0, 0, 11, 8,
        ];
        jpeg.extend(height.to_be_bytes());
        jpeg.extend(width.to_be_bytes());
        jpeg.extend([1, 1, 0x11, 0, 0xFF, 0xDA]);
        jpeg
    }

    /// A RIFF/WEBP file holding `chunks`, each `(fourcc, payload)`.
    fn webp(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut body = b"WEBP".to_vec();
        for (fourcc, payload) in chunks {
            body.extend(*fourcc);
            body.extend(u32::try_from(payload.len()).expect("small").to_le_bytes());
            body.extend(payload);
            if payload.len() % 2 == 1 {
                body.push(0);
            }
        }
        let mut file = b"RIFF".to_vec();
        file.extend(u32::try_from(body.len()).expect("small").to_le_bytes());
        file.extend(body);
        file
    }

    /// A `VP8L` payload header declaring `width`×`height`.
    fn vp8l(width: u32, height: u32) -> Vec<u8> {
        let bits = (width - 1) | ((height - 1) << 14);
        let mut payload = vec![0x2F];
        payload.extend(bits.to_le_bytes());
        payload
    }

    /// A lossy `VP8 ` payload header declaring `width`×`height`.
    fn vp8(width: u16, height: u16) -> Vec<u8> {
        let mut payload = vec![0, 0, 0, 0x9D, 0x01, 0x2A];
        payload.extend(width.to_le_bytes());
        payload.extend(height.to_le_bytes());
        payload
    }

    /// A `VP8X` payload: `flags` and a `width`×`height` canvas.
    fn vp8x(flags: u8, width: u32, height: u32) -> Vec<u8> {
        let mut payload = vec![flags, 0, 0, 0];
        payload.extend(&(width - 1).to_le_bytes()[..3]);
        payload.extend(&(height - 1).to_le_bytes()[..3]);
        payload
    }

    /// An `ANMF` payload: a 16-byte frame header (a 1×1 frame) and one inner chunk.
    fn anmf(fourcc: &[u8; 4], inner: Vec<u8>) -> Vec<u8> {
        let mut payload = vec![0; 16];
        payload.extend(*fourcc);
        payload.extend(u32::try_from(inner.len()).expect("small").to_le_bytes());
        payload.extend(inner);
        payload
    }

    #[test]
    fn a_png_jpeg_or_webp_whose_header_decodes_too_large_is_not_previewed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = dir.path().canonicalize().expect("canonical");
        let cases: Vec<(&str, Vec<u8>, bool)> = vec![
            ("real.png", tiny_png(), true),
            ("ok.png", png_header(4000, 3000, 8), true),
            // 100000 × 100000 × 4 bytes: 40 GB from a 33-byte file.
            ("huge.png", png_header(100_000, 100_000, 8), false),
            // 4000 × 3000 at 16 bits is 96 MB decoded; 5000 × 4000 at 16 bits is 160 MB.
            ("deep-ok.png", png_header(4000, 3000, 16), true),
            ("deep.png", png_header(5000, 4000, 16), false),
            ("no-ihdr.png", b"\x89PNG\r\n\x1a\nfake".to_vec(), false),
            ("ok.jpg", jpeg_header(4000, 3000), true),
            ("huge.jpg", jpeg_header(65535, 65535), false),
            ("no-frame.jpg", vec![0xFF, 0xD8, 0xFF, 0xDA], false),
            ("ok.webp", webp(&[(b"VP8L", vp8l(4000, 3000))]), true),
            ("huge.webp", webp(&[(b"VP8L", vp8l(16384, 16384))]), false),
            (
                "huge-lossy.webp",
                webp(&[(b"VP8 ", vp8(16383, 16383))]),
                false,
            ),
            (
                "huge-canvas.webp",
                webp(&[(b"VP8X", vp8x(0, 1 << 24, 1 << 24)), (b"VP8L", vp8l(1, 1))]),
                false,
            ),
            // A small canvas wrapping a bitstream that declares itself huge.
            (
                "huge-inner.webp",
                webp(&[(b"VP8X", vp8x(0, 16, 16)), (b"VP8 ", vp8(16383, 16383))]),
                false,
            ),
            (
                "huge-frame.webp",
                webp(&[
                    (b"VP8X", vp8x(0x02, 16, 16)),
                    (b"ANIM", vec![0; 6]),
                    (b"ANMF", anmf(b"VP8L", vp8l(16384, 16384))),
                ]),
                false,
            ),
            // 3000 × 3000 animated: three canvases of 36 MB each, 108 MB, under the budget;
            // 3500 × 3500 animated: 147 MB, over it, though one canvas alone would pass.
            (
                "anim-ok.webp",
                webp(&[
                    (b"VP8X", vp8x(0x02, 3000, 3000)),
                    (b"ANMF", anmf(b"VP8L", vp8l(1, 1))),
                ]),
                true,
            ),
            (
                "anim.webp",
                webp(&[
                    (b"VP8X", vp8x(0x02, 3500, 3500)),
                    (b"ANMF", anmf(b"VP8L", vp8l(1, 1))),
                ]),
                false,
            ),
            ("not-riff.webp", b"RIFX\0\0\0\0WEBPVP8L".to_vec(), false),
        ];
        for (name, bytes, previews) in cases {
            std::fs::write(vault.join(name), bytes).expect("write");
            assert_eq!(
                load_vault_image(&vault, &vault, name).is_some(),
                previews,
                "{name} previews: {previews}"
            );
        }
        let (_, real) = load_vault_image(&vault, &vault, "real.png").expect("real");
        resvg::tiny_skia::Pixmap::decode_png(&real).expect("a real PNG still decodes");
    }

    /// A BMP header (file header and `BITMAPINFOHEADER`, 24 bits a pixel), with no pixels.
    fn bmp_header(width: i32, height: i32) -> Vec<u8> {
        let mut bmp = b"BM".to_vec();
        bmp.extend(54u32.to_le_bytes()); // file size, as far as the header goes
        bmp.extend([0; 4]);
        bmp.extend(54u32.to_le_bytes()); // pixel data offset
        bmp.extend(40u32.to_le_bytes());
        bmp.extend(width.to_le_bytes());
        bmp.extend(height.to_le_bytes());
        bmp.extend(1u16.to_le_bytes());
        bmp.extend(24u16.to_le_bytes());
        bmp.extend([0; 24]); // no compression, sizes and palette left to the defaults
        bmp
    }

    /// A little-endian baseline RGB TIFF whose first directory declares `width` × `height`, with
    /// no pixels behind it.
    fn tiff_header(width: u32, height: u32) -> Vec<u8> {
        let entries: [(u16, u16, u32); 9] = [
            (256, 4, width),
            (257, 4, height),
            (258, 3, 8),
            (259, 3, 1),
            (262, 3, 2),
            (273, 4, 8),
            (277, 3, 3),
            (278, 4, height),
            (279, 4, width.saturating_mul(height).saturating_mul(3)),
        ];
        let mut tiff = b"II*\0".to_vec();
        tiff.extend(8u32.to_le_bytes());
        tiff.extend(u16::try_from(entries.len()).expect("few").to_le_bytes());
        for (tag, kind, value) in entries {
            tiff.extend(tag.to_le_bytes());
            tiff.extend(kind.to_le_bytes());
            tiff.extend(1u32.to_le_bytes());
            if kind == 3 {
                tiff.extend(u16::try_from(value).expect("short").to_le_bytes());
                tiff.extend([0; 2]);
            } else {
                tiff.extend(value.to_le_bytes());
            }
        }
        tiff.extend(0u32.to_le_bytes());
        tiff
    }

    /// `image` encodes a real 2 × 2 picture in `format`.
    fn encoded(format: image::ImageFormat) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(2, 2)
            .write_to(&mut bytes, format)
            .expect("encode");
        bytes.into_inner()
    }

    /// Every raster format the preview accepts is held to the same decoded-size budget from its
    /// header, BMP, TIFF, ICO and PNM included, which GPUI hands to `image` undecoded.
    #[test]
    fn a_bmp_tiff_ico_or_pnm_whose_header_decodes_too_large_is_not_previewed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = dir.path().canonicalize().expect("canonical");
        let cases: Vec<(&str, Vec<u8>, bool)> = vec![
            ("real.bmp", encoded(image::ImageFormat::Bmp), true),
            ("real.tiff", encoded(image::ImageFormat::Tiff), true),
            ("real.ico", encoded(image::ImageFormat::Ico), true),
            ("real.ppm", encoded(image::ImageFormat::Pnm), true),
            // 4000 × 3000 at 4 bytes a pixel is 48 MB; 20000 × 20000 is 1.6 GB.
            ("ok.bmp", bmp_header(4000, 3000), true),
            ("huge.bmp", bmp_header(20_000, 20_000), false),
            ("ok.tif", tiff_header(4000, 3000), true),
            ("huge.tif", tiff_header(30_000, 30_000), false),
            ("ok.ppm", b"P6\n4000 3000\n255\n".to_vec(), true),
            ("huge.ppm", b"P6\n20000 20000\n255\n".to_vec(), false),
            // 16-bit samples count at their own size: 6000 × 4000 × 6 is 144 MB, past the
            // budget, though its RGBA copy alone (96 MB) would pass.
            ("deep.ppm", b"P6\n6000 4000\n65535\n".to_vec(), false),
            ("not.bmp", b"BMnot a bitmap".to_vec(), false),
        ];
        for (name, bytes, previews) in cases {
            std::fs::write(vault.join(name), bytes).expect("write");
            assert_eq!(
                load_vault_image(&vault, &vault, name).is_some(),
                previews,
                "{name} previews: {previews}"
            );
        }
    }

    /// `bytes` as a gzip member holding one stored (uncompressed) deflate block.
    fn gzip_stored(bytes: &[u8]) -> Vec<u8> {
        let crc = !bytes.iter().fold(!0u32, |crc, &byte| {
            (0..8).fold(crc ^ u32::from(byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
            })
        });
        let len = u16::try_from(bytes.len()).expect("one stored block");
        let mut gz = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff, 1];
        gz.extend(len.to_le_bytes());
        gz.extend((!len).to_le_bytes());
        gz.extend(bytes);
        gz.extend(crc.to_le_bytes());
        gz.extend(u32::from(len).to_le_bytes());
        gz
    }

    /// usvg inflates a gzip SVG whatever it is named, with no bound, before any size check runs;
    /// the preview refuses one instead of handing it over.
    #[test]
    fn a_compressed_svg_is_not_previewed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = dir.path().canonicalize().expect("canonical");
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="blue"/></svg>"#;
        std::fs::write(vault.join("plano.svg"), svg).expect("plain");
        std::fs::write(vault.join("comprimido.svg"), gzip_stored(svg)).expect("gzip");
        assert!(
            load_vault_image(&vault, &vault, "plano.svg").is_some(),
            "a plain SVG still previews"
        );
        assert!(
            load_vault_image(&vault, &vault, "comprimido.svg").is_none(),
            "a gzip-compressed SVG is refused"
        );
    }

    #[test]
    fn rasterizes_math_svg_to_non_empty_png() {
        let math = MathRenderer::start();
        let rendered = math.render(r"\frac{a^2 + b^2}{c}", true).expect("math");
        let (png, w, h) = rasterize_math_png(&rendered, [24, 24, 24], 16.0).expect("rasterize");
        assert!(w > 0 && h > 0);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}
