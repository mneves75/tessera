//! Pure Markdown parsing and safe asset helpers for the MiaoYan-parity note preview (plan U16).

use std::{
    path::{Component, Path, PathBuf},
    sync::{Arc, OnceLock},
};

use pulldown_cmark::{
    BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd,
};

use crate::preview::math::Rendered;

/// Maximum local image size read from a vault (16 MiB, matching `NotesFs`).
const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
/// What every frame of a GIF may take once GPUI decodes it to RGBA, all frames together.
const MAX_GIF_DECODED_BYTES: u64 = 128 * 1024 * 1024;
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

fn preview_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS
        | Options::ENABLE_GFM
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

    for (event, range) in Parser::new_ext(source, preview_options()).into_offset_iter() {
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

/// Loads a local image referenced by `src` strictly inside `vault`.
/// Rejects remote URLs, absolute paths, `..` escapes outside `vault`, symlinks at any segment,
/// unsupported formats, and files exceeding 16 MiB (using `safe_save::read_bound_at_most`).
/// An SVG comes back drawn as a PNG, with no image it names, so GPUI never reads files for it;
/// a gzip-compressed SVG, and a GIF whose frames would decode past [`MAX_GIF_DECODED_BYTES`],
/// are refused.
pub fn load_vault_image(
    vault: &Path,
    note_dir: &Path,
    src: &str,
) -> Option<(gpui::ImageFormat, Vec<u8>)> {
    let cleaned = clean_image_src(src)?;
    if is_remote_or_uri(&cleaned) || cleaned.starts_with('/') || cleaned.starts_with('\\') {
        return None;
    }
    let rel_path = Path::new(&cleaned);
    if rel_path.is_absolute() {
        return None;
    }

    let vault_real = vault.canonicalize().ok()?;
    let note_dir_real = note_dir.canonicalize().ok()?;
    if !note_dir_real.starts_with(&vault_real) {
        return None;
    }

    // Lexically resolve `rel_path` relative to `note_dir_real`, rejecting any `..` escape above `vault_real`.
    let candidate = note_dir_real.join(rel_path);
    let normalized = normalize_lexical(&candidate)?;
    let vault_rel = normalized.strip_prefix(&vault_real).ok()?;
    if vault_rel.as_os_str().is_empty() {
        return None;
    }

    // Walk every component from `vault_real` downward, refusing hidden entries and symlinks.
    let mut current = vault_real.clone();
    let mut last_meta = None;
    for component in vault_rel.components() {
        let Component::Normal(part) = component else {
            return None;
        };
        if part.as_encoded_bytes().starts_with(b".") {
            return None;
        }
        current.push(part);
        let meta = std::fs::symlink_metadata(&current).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
        last_meta = Some(meta);
    }

    if !last_meta?.is_file() {
        return None;
    }
    if current.canonicalize().ok()? != current {
        return None;
    }

    let format = image_format_for_path(&current)?;
    let (bytes, _) = safe_save::read_bound_at_most(&current, MAX_IMAGE_BYTES).ok()?;
    match format {
        // usvg inflates gzip input, found by these bytes whatever the name, to the end and
        // before any size check, so a small file could expand without bound.
        gpui::ImageFormat::Svg if bytes.starts_with(&[0x1f, 0x8b]) => None,
        gpui::ImageFormat::Svg => Some((gpui::ImageFormat::Png, rasterize_vault_svg(&bytes)?)),
        gpui::ImageFormat::Gif if gif_decoded_bytes(&bytes)? > MAX_GIF_DECODED_BYTES => None,
        _ => Some((format, bytes)),
    }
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
/// of the canvas and itself, read from the block structure without decoding any pixels. `None`
/// when it is not a well-formed GIF.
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
    let mut total = 0u64;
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
    let mut current = vault_real;
    let mut last_meta = None;
    for component in rel.components() {
        let Component::Normal(part) = component else {
            return None;
        };
        current.push(part);
        let meta = std::fs::symlink_metadata(&current).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
        last_meta = Some(meta);
    }
    if last_meta?.is_file() {
        Some(current)
    } else {
        None
    }
}

fn clean_image_src(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if s.starts_with('<') && s.ends_with('>') && s.len() >= 2 {
        s = &s[1..s.len() - 1];
    }
    let s = s.split('#').next().unwrap_or(s);
    let s = s.split('?').next().unwrap_or(s).trim();
    if s.is_empty() || s.contains('\0') {
        return None;
    }
    Some(percent_decode(s))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut ix = 0;
    while ix < bytes.len() {
        if bytes[ix] == b'%'
            && ix + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[ix + 1]), hex_val(bytes[ix + 2]))
        {
            out.push((hi << 4) | lo);
            ix += 3;
            continue;
        }
        out.push(bytes[ix]);
        ix += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn is_remote_or_uri(src: &str) -> bool {
    let lower = src.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || lower.starts_with("file:")
        || lower.starts_with("ftp://")
        || lower.contains("://")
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

    /// The snapshot (`local_path` in run_workspace) decodes a link as this does, so the file an
    /// excluded note's image opens here is the one it leaves out.
    #[test]
    fn an_odd_escape_decodes_as_the_snapshot_decodes_it() {
        assert_eq!(
            clean_image_src("i/a%FF.png").as_deref(),
            Some("i/a\u{FFFD}.png")
        );
        assert_eq!(clean_image_src("i/b%+1.png").as_deref(), Some("i/b%+1.png"));
        assert_eq!(
            clean_image_src("i/foto%201.png").as_deref(),
            Some("i/foto 1.png")
        );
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

        let png_bytes = b"\x89PNG\r\n\x1a\nfake".to_vec();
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

        let png_bytes = b"\x89PNG\r\n\x1a\nfake".to_vec();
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
