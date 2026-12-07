//! Cross-platform HTML-to-Markdown converter for Apple Notes HTML bodies.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use sha2::{Digest as _, Sha256};

const MAX_NESTING_DEPTH: usize = 256;
/// Maximum decoded size of an embedded `data:image/...;base64,...` image extracted to `i/` (16 MiB).
const MAX_EXTRACTED_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// An image extracted from a `data:image/...;base64,...` URI during conversion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractedImage {
    /// Vault-relative path under `i/`, e.g. `i/0123456789abcdef.png`.
    pub rel_path: String,
    pub bytes: Vec<u8>,
}

/// The Markdown output and any extracted embedded images for one note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConvertedNote {
    pub markdown: String,
    pub images: Vec<ExtractedImage>,
}

/// Converts an Apple Notes HTML body into GFM Markdown, extracting embedded base64 images.
///
/// `folder` is the sanitized vault-relative folder path (empty for root) and is used to compute
/// relative image references (`i/...` at root, `../i/...` in a subfolder, etc.).
pub fn html_to_markdown(html: &str, folder: &str) -> ConvertedNote {
    let tokens = tokenize(html);
    let root = build_tree(&tokens);

    let depth = if folder.is_empty() {
        0
    } else {
        folder.split('/').filter(|part| !part.is_empty()).count()
    };
    let mut image_prefix = String::new();
    for _ in 0..depth {
        image_prefix.push_str("../");
    }
    image_prefix.push('i');

    let mut ctx = RenderCtx {
        image_prefix,
        images: BTreeMap::new(),
        list_depth: 0,
        in_pre: false,
        in_code: false,
    };

    let raw = render_children(&root, &mut ctx, 0);
    let markdown = normalize_markdown(&raw);
    ConvertedNote {
        markdown,
        images: ctx.images.into_values().collect(),
    }
}

#[derive(Debug, Clone)]
enum Token {
    StartTag {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    EndTag {
        name: String,
    },
    Text(String),
}

fn tokenize(input: &str) -> Vec<Token> {
    tokenize_counting(input, &mut 0)
}

/// [`tokenize`], adding to `steps` each byte a tag-end scan looks at.
fn tokenize_counting(input: &str, steps: &mut usize) -> Vec<Token> {
    let mut tokens = Vec::new();
    let bytes = input.as_bytes();
    let mut seen = vec![0u8; bytes.len()];
    let mut i = 0;
    let mut skip_until: Option<&'static str> = None;

    while i < bytes.len() {
        if let Some(end_tag) = skip_until {
            if let Some(pos) = find_end_tag(input, i, end_tag) {
                i = pos;
                skip_until = None;
            } else {
                break;
            }
            continue;
        }

        if bytes[i] == b'<' {
            if input[i..].starts_with("<!--") {
                if let Some(end) = input[i + 4..].find("-->") {
                    i += 4 + end + 3;
                } else {
                    break;
                }
                continue;
            }
            if input[i..].starts_with("<!") || input[i..].starts_with("<?") {
                if let Some(end) = find_tag_end(bytes, i + 2, &mut seen, steps) {
                    i = end + 1;
                } else {
                    break;
                }
                continue;
            }

            // HTML5 tag open state: `<` opens a tag only when followed immediately by an ASCII
            // letter, or `/` followed by an ASCII letter. Otherwise `<` (e.g. `1 < 2 <script>`)
            // is literal text and must not swallow a following tag opener.
            let opens_tag = bytes.get(i + 1).is_some_and(|&b| {
                b.is_ascii_alphabetic()
                    || (b == b'/' && bytes.get(i + 2).is_some_and(u8::is_ascii_alphabetic))
            });
            if opens_tag && let Some(tag_end) = find_tag_end(bytes, i + 1, &mut seen, steps) {
                let raw_tag = input[i + 1..tag_end].trim();
                i = tag_end + 1;
                if let Some(rest) = raw_tag.strip_prefix('/') {
                    let name = rest
                        .split(|c: char| c.is_ascii_whitespace())
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if !name.is_empty() {
                        tokens.push(Token::EndTag { name });
                    }
                } else if !raw_tag.is_empty() {
                    let (name, attrs, self_closing) = parse_start_tag(raw_tag);
                    if !name.is_empty() {
                        if !self_closing {
                            skip_until = match name.as_str() {
                                "script" => Some("</script>"),
                                "style" => Some("</style>"),
                                "head" => Some("</head>"),
                                "noscript" => Some("</noscript>"),
                                _ => None,
                            };
                        }
                        if skip_until.is_none()
                            && !matches!(name.as_str(), "script" | "style" | "head" | "noscript")
                        {
                            tokens.push(Token::StartTag {
                                name,
                                attrs,
                                self_closing,
                            });
                        }
                    }
                }
                continue;
            }
        }

        // A `<` that opens no tag is literal text: the next tag is looked for past it.
        let from = if bytes[i] == b'<' { i + 1 } else { i };
        let next_lt = input[from..]
            .find('<')
            .map_or(input.len(), |off| from + off);
        let text = decode_entities(&input[i..next_lt]);
        if !text.is_empty() {
            if let Some(Token::Text(prev)) = tokens.last_mut() {
                prev.push_str(&text);
            } else {
                tokens.push(Token::Text(text));
            }
        }
        i = next_lt;
    }

    tokens
}

fn find_end_tag(input: &str, start: usize, end_tag: &str) -> Option<usize> {
    let lower_tag = end_tag;
    let bytes = input.as_bytes();
    let tag_len = lower_tag.len();
    let mut i = start;
    while i + tag_len <= bytes.len() {
        if bytes[i] == b'<'
            && input
                .get(i..i + tag_len)
                .is_some_and(|slice| slice.eq_ignore_ascii_case(lower_tag))
        {
            return Some(i + tag_len);
        }
        i += 1;
        while i < bytes.len() && !input.is_char_boundary(i) {
            i += 1;
        }
    }
    None
}

/// The `>` that closes the tag opened before `i`, outside quoted values.
///
/// `seen` holds, for each byte, the quote states a scan of this input already met it in. Once a
/// scan finds its `>`, the tokenizer goes on past it, so no later scan reaches what that one
/// looked at: a byte met again in the same state lies on a scan that failed, and the rest of
/// this one is the same scan, so it fails too. Each byte is looked at once per state, at most
/// three times in all, and malformed input stays linear.
fn find_tag_end(bytes: &[u8], mut i: usize, seen: &mut [u8], steps: &mut usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let state = match quote {
            None => 1,
            Some(b'"') => 2,
            Some(_) => 4,
        };
        if seen[i] & state != 0 {
            return None;
        }
        seen[i] |= state;
        *steps += 1;
        match (quote, bytes[i]) {
            (Some(q), b) if q == b => quote = None,
            (Some(_), _) => {}
            (None, b'"') => quote = Some(b'"'),
            (None, b'\'') => quote = Some(b'\''),
            (None, b'>') => return Some(i),
            (None, _) => {}
        }
        i += 1;
    }
    None
}

fn parse_start_tag(raw: &str) -> (String, Vec<(String, String)>, bool) {
    let trimmed = raw.trim();
    let (body, self_closing) = match trimmed.strip_suffix('/') {
        Some(rest) => (rest.trim_end(), true),
        None => (trimmed, false),
    };

    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let name = body[..i].to_ascii_lowercase();
    let mut attrs = Vec::new();

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let key = body[key_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let val_start = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                let val = decode_entities(&body[val_start..i]);
                if i < bytes.len() {
                    i += 1;
                }
                val
            } else {
                let val_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                decode_entities(&body[val_start..i])
            }
        } else {
            String::new()
        };
        if !key.is_empty() {
            attrs.push((key, value));
        }
    }

    (name, attrs, self_closing)
}

#[derive(Debug)]
enum Node {
    Element {
        tag: String,
        attrs: Vec<(String, String)>,
        children: Vec<Node>,
    },
    Text(String),
}

struct OpenElement {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}

fn is_void_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn is_p_breaker(tag: &str) -> bool {
    matches!(
        tag,
        "p" | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "ul"
            | "ol"
            | "table"
            | "blockquote"
            | "pre"
            | "hr"
    )
}

fn build_tree(tokens: &[Token]) -> Vec<Node> {
    let mut stack: Vec<OpenElement> = vec![OpenElement {
        tag: String::new(),
        attrs: Vec::new(),
        children: Vec::new(),
    }];

    for token in tokens {
        match token {
            Token::Text(text) => {
                if let Some(top) = stack.last_mut() {
                    top.children.push(Node::Text(text.clone()));
                }
            }
            Token::StartTag {
                name,
                attrs,
                self_closing,
            } => {
                auto_close_before(&mut stack, name);
                if *self_closing || is_void_tag(name) {
                    if let Some(top) = stack.last_mut() {
                        top.children.push(Node::Element {
                            tag: name.clone(),
                            attrs: attrs.clone(),
                            children: Vec::new(),
                        });
                    }
                } else if stack.len() < MAX_NESTING_DEPTH {
                    stack.push(OpenElement {
                        tag: name.clone(),
                        attrs: attrs.clone(),
                        children: Vec::new(),
                    });
                }
            }
            Token::EndTag { name } => {
                if let Some(idx) = stack.iter().rposition(|open| open.tag == *name)
                    && idx > 0
                {
                    while stack.len() > idx {
                        pop_top(&mut stack);
                    }
                }
            }
        }
    }

    while stack.len() > 1 {
        pop_top(&mut stack);
    }
    stack.pop().map_or_else(Vec::new, |root| root.children)
}

fn auto_close_before(stack: &mut Vec<OpenElement>, incoming: &str) {
    let top_tag = stack.last().map_or("", |el| el.tag.as_str());
    match incoming {
        "li" if top_tag == "li" => pop_top(stack),
        "td" | "th" if matches!(top_tag, "td" | "th") => pop_top(stack),
        "tr" if matches!(top_tag, "td" | "th") => {
            pop_top(stack);
            if stack.last().is_some_and(|el| el.tag == "tr") {
                pop_top(stack);
            }
        }
        "tr" if top_tag == "tr" => pop_top(stack),
        tag if is_p_breaker(tag) && top_tag == "p" => pop_top(stack),
        _ => {}
    }
}

fn pop_top(stack: &mut Vec<OpenElement>) {
    if let Some(finished) = stack.pop()
        && let Some(parent) = stack.last_mut()
    {
        parent.children.push(Node::Element {
            tag: finished.tag,
            attrs: finished.attrs,
            children: finished.children,
        });
    }
}

struct RenderCtx {
    image_prefix: String,
    images: BTreeMap<String, ExtractedImage>,
    list_depth: usize,
    in_pre: bool,
    in_code: bool,
}

fn render_children(nodes: &[Node], ctx: &mut RenderCtx, depth: usize) -> String {
    let mut out = String::new();
    for node in nodes {
        out.push_str(&render_node(node, ctx, depth));
    }
    out
}

fn render_node(node: &Node, ctx: &mut RenderCtx, depth: usize) -> String {
    if depth >= MAX_NESTING_DEPTH {
        return String::new();
    }
    match node {
        Node::Text(text) => {
            if ctx.in_pre {
                text.clone()
            } else if ctx.in_code {
                collapse_inline_ws(text)
            } else {
                escape_text(&collapse_inline_ws(text))
            }
        }
        Node::Element {
            tag,
            attrs,
            children,
        } => render_element(tag, attrs, children, ctx, depth),
    }
}

fn render_element(
    tag: &str,
    attrs: &[(String, String)],
    children: &[Node],
    ctx: &mut RenderCtx,
    depth: usize,
) -> String {
    match tag {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = tag[1..].parse::<usize>().unwrap_or(1);
            let inner = render_children(children, ctx, depth + 1);
            let single = collapse_to_single_line(&inner);
            if single.is_empty() {
                String::new()
            } else {
                format!("\n\n{} {single}\n\n", "#".repeat(level))
            }
        }
        "p" | "div" | "section" | "article" | "header" | "footer" => {
            if is_br_only(children) {
                return "\n\n".to_owned();
            }
            let inner = render_children(children, ctx, depth + 1);
            let trimmed = inner.trim();
            if trimmed.is_empty() {
                String::new()
            } else {
                format!("\n\n{trimmed}\n\n")
            }
        }
        "br" => "\n".to_owned(),
        "hr" => "\n\n---\n\n".to_owned(),
        "b" | "strong" if !ctx.in_pre => {
            wrap_emphasis(&render_children(children, ctx, depth + 1), "**")
        }
        "i" | "em" if !ctx.in_pre => wrap_emphasis(&render_children(children, ctx, depth + 1), "*"),
        "s" | "del" | "strike" if !ctx.in_pre => {
            wrap_emphasis(&render_children(children, ctx, depth + 1), "~~")
        }
        "span" if !ctx.in_pre => render_span(attrs, children, ctx, depth),
        "code" | "tt" if !ctx.in_pre => {
            let was_in_code = ctx.in_code;
            ctx.in_code = true;
            let inner = render_children(children, ctx, depth + 1);
            ctx.in_code = was_in_code;
            format_inline_code(&inner)
        }
        "pre" => render_pre(attrs, children, ctx, depth),
        "blockquote" => {
            let inner = render_children(children, ctx, depth + 1);
            let trimmed = normalize_markdown(&inner);
            let trimmed = trimmed.trim();
            if trimmed.is_empty() {
                return String::new();
            }
            let mut out = String::from("\n\n");
            for line in trimmed.lines() {
                if line.is_empty() {
                    out.push_str(">\n");
                } else {
                    let _ = writeln!(out, "> {line}");
                }
            }
            out.push('\n');
            out
        }
        "ul" => render_list(false, attrs, children, ctx, depth),
        "ol" => render_list(true, attrs, children, ctx, depth),
        "a" => render_link(attrs, children, ctx, depth),
        "img" => render_image(attrs, ctx),
        "table" => render_table(children, ctx, depth),
        _ => render_children(children, ctx, depth + 1),
    }
}

fn render_span(
    attrs: &[(String, String)],
    children: &[Node],
    ctx: &mut RenderCtx,
    depth: usize,
) -> String {
    let mut out = render_children(children, ctx, depth + 1);
    if let Some(style) = attr_value(attrs, "style") {
        let lower = style.to_ascii_lowercase();
        if lower.contains("font-weight:bold")
            || lower.contains("font-weight: bold")
            || lower.contains("font-weight:700")
            || lower.contains("font-weight: 700")
        {
            out = wrap_emphasis(&out, "**");
        }
        if lower.contains("font-style:italic") || lower.contains("font-style: italic") {
            out = wrap_emphasis(&out, "*");
        }
        if lower.contains("line-through") {
            out = wrap_emphasis(&out, "~~");
        }
    }
    out
}

fn render_pre(
    attrs: &[(String, String)],
    children: &[Node],
    ctx: &mut RenderCtx,
    depth: usize,
) -> String {
    let lang = find_code_language(attrs, children);
    let was_in_pre = ctx.in_pre;
    ctx.in_pre = true;
    let body = render_children(children, ctx, depth + 1);
    ctx.in_pre = was_in_pre;

    let body = body.strip_prefix('\n').unwrap_or(&body);
    let body = body.trim_end_matches('\n');
    let fence_len = max_backtick_run(body).max(2) + 1;
    let fence = "`".repeat(fence_len);
    format!("\n\n{fence}{lang}\n{body}\n{fence}\n\n")
}

fn find_code_language(attrs: &[(String, String)], children: &[Node]) -> String {
    if let Some(lang) = language_from_attrs(attrs) {
        return lang;
    }
    for child in children {
        if let Node::Element {
            tag,
            attrs: child_attrs,
            ..
        } = child
            && tag == "code"
            && let Some(lang) = language_from_attrs(child_attrs)
        {
            return lang;
        }
    }
    String::new()
}

fn language_from_attrs(attrs: &[(String, String)]) -> Option<String> {
    let class = attr_value(attrs, "class")?;
    for token in class.split_whitespace() {
        if let Some(lang) = token
            .strip_prefix("language-")
            .or_else(|| token.strip_prefix("lang-"))
        {
            let clean: String = lang
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+'))
                .collect();
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    None
}

fn render_list(
    ordered: bool,
    attrs: &[(String, String)],
    children: &[Node],
    ctx: &mut RenderCtx,
    depth: usize,
) -> String {
    let is_todo_list = attr_value(attrs, "class").is_some_and(|class| {
        let lower = class.to_ascii_lowercase();
        lower.contains("apple-todo-list") || lower.contains("todo") || lower.contains("checklist")
    });
    let start = if ordered {
        attr_value(attrs, "start")
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(1)
    } else {
        1
    };

    let indent = "  ".repeat(ctx.list_depth);
    let mut out = if ctx.list_depth == 0 {
        String::from("\n\n")
    } else {
        String::from("\n")
    };

    let mut index = start;
    ctx.list_depth += 1;
    for child in children {
        if let Node::Element {
            tag,
            attrs: li_attrs,
            children: li_children,
        } = child
            && tag == "li"
        {
            let checkbox = detect_checkbox(li_attrs, li_children, is_todo_list);
            let marker = match checkbox {
                Some(true) => "- [x] ".to_owned(),
                Some(false) => "- [ ] ".to_owned(),
                None if ordered => {
                    let m = format!("{index}. ");
                    index += 1;
                    m
                }
                None => "- ".to_owned(),
            };

            let item_raw = render_li_children(li_children, ctx, depth + 1, checkbox.is_some());
            let item_clean = collapse_blank_runs(&item_raw);
            let item_trimmed = item_clean.trim_matches('\n');
            if item_trimmed.trim().is_empty() {
                continue;
            }
            let cont_indent = format!("{indent}{}", " ".repeat(marker.len()));
            let mut lines = item_trimmed.lines();
            if let Some(first) = lines.next() {
                let first_clean = if first.starts_with("  ") {
                    first
                } else {
                    first.trim_start()
                };
                let _ = writeln!(out, "{indent}{marker}{first_clean}");
                for rest in lines {
                    if rest.is_empty() {
                        out.push('\n');
                    } else if rest.starts_with("  ") {
                        let _ = writeln!(out, "{rest}");
                    } else {
                        let _ = writeln!(out, "{cont_indent}{rest}");
                    }
                }
            }
        }
    }
    ctx.list_depth -= 1;

    if ctx.list_depth == 0 {
        out.push('\n');
    }
    out
}

fn render_li_children(
    children: &[Node],
    ctx: &mut RenderCtx,
    depth: usize,
    skip_first_checkbox: bool,
) -> String {
    let mut skipped = !skip_first_checkbox;
    let mut out = String::new();
    for child in children {
        if !skipped && is_checkbox_input(child).is_some() {
            skipped = true;
            continue;
        }
        match child {
            Node::Element { tag, .. } if matches!(tag.as_str(), "ul" | "ol") => {
                let nested = render_node(child, ctx, depth + 1);
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(nested.trim_start_matches('\n'));
            }
            _ => out.push_str(&render_node(child, ctx, depth + 1)),
        }
    }
    out
}

fn detect_checkbox(
    li_attrs: &[(String, String)],
    li_children: &[Node],
    in_todo_list: bool,
) -> Option<bool> {
    for child in li_children {
        if let Some(checked) = is_checkbox_input(child) {
            return Some(checked);
        }
        if let Node::Element {
            tag,
            children: grand_children,
            ..
        } = child
            && matches!(tag.as_str(), "p" | "div" | "span" | "label")
        {
            for grand in grand_children {
                if let Some(checked) = is_checkbox_input(grand) {
                    return Some(checked);
                }
            }
        }
    }

    if let Some(val) =
        attr_value(li_attrs, "data-checked").or_else(|| attr_value(li_attrs, "aria-checked"))
    {
        return Some(val.eq_ignore_ascii_case("true") || val == "1");
    }

    if let Some(class) = attr_value(li_attrs, "class") {
        let words: Vec<String> = class
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        if words.iter().any(|w| w == "checked") {
            return Some(true);
        }
        if words.iter().any(|w| w == "unchecked") {
            return Some(false);
        }
    }

    if in_todo_list { Some(false) } else { None }
}

fn is_checkbox_input(node: &Node) -> Option<bool> {
    if let Node::Element { tag, attrs, .. } = node
        && tag == "input"
        && attr_value(attrs, "type").is_some_and(|t| t.eq_ignore_ascii_case("checkbox"))
    {
        return Some(has_attr(attrs, "checked"));
    }
    None
}

fn render_link(
    attrs: &[(String, String)],
    children: &[Node],
    ctx: &mut RenderCtx,
    depth: usize,
) -> String {
    let inner = render_children(children, ctx, depth + 1);
    let label = collapse_to_single_line(&inner);
    let Some(href) = attr_value(attrs, "href").map(str::trim) else {
        return label;
    };
    if href.is_empty() || is_unsafe_uri(href) {
        return label;
    }
    // The label is rendered text, already escaped; a bare href is not.
    let display = if label.is_empty() {
        href.replace('[', "\\[").replace(']', "\\]")
    } else {
        label
    };
    let safe_href = href
        .replace(' ', "%20")
        .replace(')', "%29")
        .replace('<', "%3C")
        .replace('>', "%3E");
    format!("[{display}]({safe_href})")
}

fn is_unsafe_uri(uri: &str) -> bool {
    // Strip ASCII control characters, leading whitespace/CommonMark `<` destination delimiters,
    // and Markdown backslash escapes so `java\tscript:`, `<javascript:...>`, `java\script:`, or
    // HTML entity-obfuscated schemes cannot survive into Markdown links and be decoded later.
    let normalized: String = uri
        .bytes()
        .filter(|b| !b.is_ascii_control() && *b != b'\\')
        .map(|b| (b as char).to_ascii_lowercase())
        .collect();
    let trimmed = normalized.trim_start().trim_start_matches('<').trim_start();
    let scheme_prefix = trimmed.split(['/', '?']).next().unwrap_or(trimmed);
    if scheme_prefix.contains("&#")
        || scheme_prefix.contains("&colon;")
        || scheme_prefix
            .split_once(':')
            .is_some_and(|(scheme, _)| scheme.contains('&'))
    {
        return true;
    }
    trimmed.starts_with("javascript:")
        || trimmed.starts_with("vbscript:")
        || trimmed.starts_with("file:")
        || trimmed.starts_with("data:")
}

fn render_image(attrs: &[(String, String)], ctx: &mut RenderCtx) -> String {
    let alt = attr_value(attrs, "alt")
        .map(collapse_to_single_line)
        .unwrap_or_default()
        .replace('[', "\\[")
        .replace(']', "\\]");
    let Some(src) = attr_value(attrs, "src").map(str::trim) else {
        return String::new();
    };
    if src.is_empty() {
        return String::new();
    }

    if let Some((ext, bytes)) = parse_data_image_uri(src) {
        let hash = hex::encode(Sha256::digest(&bytes));
        let filename = format!("{}.{ext}", &hash[..16]);
        let rel_path = format!("i/{filename}");
        ctx.images
            .entry(rel_path.clone())
            .or_insert(ExtractedImage { rel_path, bytes });
        let md_path = format!("{}/{filename}", ctx.image_prefix);
        return format!("![{alt}]({md_path})");
    }

    if is_unsafe_uri(src) || src.to_ascii_lowercase().starts_with("data:") {
        return String::new();
    }

    let safe_src = src
        .replace(' ', "%20")
        .replace(')', "%29")
        .replace('<', "%3C")
        .replace('>', "%3E");
    format!("![{alt}]({safe_src})")
}

fn parse_data_image_uri(src: &str) -> Option<(&'static str, Vec<u8>)> {
    let rest = src.strip_prefix("data:").or_else(|| {
        src.get(..5)
            .filter(|p| p.eq_ignore_ascii_case("data:"))
            .map(|_| &src[5..])
    })?;
    let (meta, payload) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next()?.trim().to_ascii_lowercase();
    let is_base64 = parts.any(|part| part.trim().eq_ignore_ascii_case("base64"));
    if !is_base64 {
        return None;
    }
    let ext = match mime.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/heic" | "image/heif" => "heic",
        _ => return None,
    };
    let bytes = decode_base64(payload)?;
    if bytes.is_empty() {
        return None;
    }
    Some((ext, bytes))
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    // Bound encoded length before allocating so an oversized `data:image/...;base64,...` payload
    // cannot OOM or write files exceeding MAX_EXTRACTED_IMAGE_BYTES.
    let max_encoded = (MAX_EXTRACTED_IMAGE_BYTES / 3) * 4 + 4;
    let non_ws = input.bytes().filter(|b| !b.is_ascii_whitespace()).count();
    if non_ws == 0 || non_ws > max_encoded || non_ws % 4 == 1 {
        return None;
    }
    let mut clean: Vec<u8> = Vec::with_capacity(non_ws + 3);
    let mut saw_pad = false;
    for byte in input.bytes() {
        if !byte.is_ascii_whitespace() {
            if byte == b'=' {
                saw_pad = true;
            }
            clean.push(byte);
        }
    }
    if saw_pad && !clean.len().is_multiple_of(4) {
        return None;
    }
    while !clean.len().is_multiple_of(4) {
        clean.push(b'=');
    }

    let (chunks, _) = clean.as_chunks::<4>();
    let mut out = Vec::with_capacity(chunks.len() * 3);
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_last = idx + 1 == chunks.len();
        let a = b64_val(chunk[0])?;
        let b = b64_val(chunk[1])?;
        let c = if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' {
                return None;
            }
            None
        } else {
            Some(b64_val(chunk[2])?)
        };
        let d = if chunk[3] == b'=' {
            if !is_last {
                return None;
            }
            None
        } else {
            Some(b64_val(chunk[3])?)
        };

        out.push((a << 2) | (b >> 4));
        if let Some(c_val) = c {
            out.push((b << 4) | (c_val >> 2));
            if let Some(d_val) = d {
                out.push((c_val << 6) | d_val);
            }
        }
    }
    if out.len() > MAX_EXTRACTED_IMAGE_BYTES {
        return None;
    }
    Some(out)
}

fn b64_val(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

fn render_table(children: &[Node], ctx: &mut RenderCtx, depth: usize) -> String {
    let mut rows: Vec<Vec<String>> = Vec::new();
    collect_table_rows(children, &mut rows, ctx, depth + 1);
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if rows.is_empty() || cols == 0 {
        return String::new();
    }

    let mut out = String::from("\n\n");
    for (row_idx, row) in rows.iter().enumerate() {
        out.push('|');
        for col in 0..cols {
            let cell = row.get(col).map_or("", String::as_str);
            let _ = write!(out, " {cell} |");
        }
        out.push('\n');
        if row_idx == 0 {
            out.push('|');
            for _ in 0..cols {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out.push('\n');
    out
}

fn collect_table_rows(
    nodes: &[Node],
    rows: &mut Vec<Vec<String>>,
    ctx: &mut RenderCtx,
    depth: usize,
) {
    for node in nodes {
        if let Node::Element { tag, children, .. } = node {
            match tag.as_str() {
                "tr" => {
                    let mut cells = Vec::new();
                    for cell in children {
                        if let Node::Element {
                            tag: cell_tag,
                            children: cell_children,
                            ..
                        } = cell
                            && matches!(cell_tag.as_str(), "th" | "td")
                        {
                            let raw = render_children(cell_children, ctx, depth + 1);
                            let formatted = format_table_cell(&raw);
                            cells.push(formatted);
                        }
                    }
                    if !cells.is_empty() {
                        rows.push(cells);
                    }
                }
                "thead" | "tbody" | "tfoot" => {
                    collect_table_rows(children, rows, ctx, depth + 1);
                }
                _ => {}
            }
        }
    }
}

fn format_table_cell(raw: &str) -> String {
    let collapsed = collapse_blank_runs(raw);
    let parts: Vec<&str> = collapsed
        .trim()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    parts.join("<br>").replace('|', "\\|")
}

fn is_br_only(children: &[Node]) -> bool {
    let mut saw_br = false;
    for child in children {
        match child {
            Node::Text(text) if text.trim().is_empty() => {}
            Node::Element { tag, .. } if tag == "br" => saw_br = true,
            _ => return false,
        }
    }
    saw_br
}

fn wrap_emphasis(inner: &str, marker: &str) -> String {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return inner.to_owned();
    }
    let lead = inner.starts_with(char::is_whitespace);
    let trail = inner.ends_with(char::is_whitespace);
    let mut out = String::new();
    if lead {
        out.push(' ');
    }
    out.push_str(marker);
    out.push_str(trimmed);
    out.push_str(marker);
    if trail {
        out.push(' ');
    }
    out
}

fn format_inline_code(inner: &str) -> String {
    let single = collapse_to_single_line(inner);
    let fence_len = max_backtick_run(&single) + 1;
    let fence = "`".repeat(fence_len);
    if single.starts_with('`') || single.ends_with('`') {
        format!("{fence} {single} {fence}")
    } else {
        format!("{fence}{single}{fence}")
    }
}

fn max_backtick_run(text: &str) -> usize {
    let mut max_run = 0;
    let mut run = 0;
    for byte in text.bytes() {
        if byte == b'`' {
            run += 1;
            max_run = max_run.max(run);
        } else {
            run = 0;
        }
    }
    max_run
}

/// Note text as Markdown that reads back as the same text. Characters that open inline markup
/// (code, emphasis, strikethrough, links, raw HTML, entity references, math, escapes) are escaped
/// wherever they would act; those that open a block (headings, quotes, lists, setext underlines)
/// only at the start of the text, where a line may begin.
fn escape_text(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let start = chars.iter().position(|c| !c.is_whitespace());
    let mut out = String::with_capacity(text.len() + 8);
    for (at, &c) in chars.iter().enumerate() {
        let prev = at.checked_sub(1).map(|before| chars[before]);
        let next = chars.get(at + 1).copied();
        let escape = match c {
            '\\' | '`' | '*' | '[' | ']' | '~' | '$' => true,
            '_' => {
                !(prev.is_some_and(char::is_alphanumeric)
                    && next.is_some_and(char::is_alphanumeric))
            }
            '<' => next.is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!' | '?')),
            '&' => opens_entity(&chars[at + 1..]),
            '#' | '>' | '-' | '+' | '=' => Some(at) == start,
            '.' | ')' => start.is_some_and(|first| {
                first < at
                    && at - first <= 9
                    && chars[first..at].iter().all(char::is_ascii_digit)
                    && next.is_none_or(char::is_whitespace)
            }),
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Whether the text after a `&` reads as an entity reference: `#`, then letters or digits, then `;`.
fn opens_entity(rest: &[char]) -> bool {
    let body = rest.strip_prefix(&['#']).unwrap_or(rest);
    let name = body
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric())
        .count();
    name > 0 && body.get(name) == Some(&';')
}

/// `markdown` with its backslash escapes undone: the text a reader sees, for the secret scan.
pub(crate) fn unescape(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut chars = markdown.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(&escaped) if c == '\\' && escaped.is_ascii_punctuation() => {
                out.push(escaped);
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

fn collapse_inline_ws(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_ws = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

fn collapse_to_single_line(text: &str) -> String {
    collapse_inline_ws(text).trim().to_owned()
}

fn collapse_blank_runs(text: &str) -> String {
    let mut out = String::new();
    let mut blank_run = 0usize;
    for line in text.lines() {
        let trimmed_end = line.trim_end();
        if trimmed_end.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            out.push_str(trimmed_end);
            out.push('\n');
        }
    }
    out
}

fn normalize_markdown(raw: &str) -> String {
    let mut out = String::new();
    let mut in_fence = false;
    let mut fence_marker = String::new();
    let mut blank_run = 0usize;

    for line in raw.lines() {
        let trimmed = line.trim_end();
        if !in_fence {
            let trimmed_start = trimmed.trim_start();
            if trimmed_start.starts_with("```") {
                let tick_count = trimmed_start.bytes().take_while(|&b| b == b'`').count();
                in_fence = true;
                fence_marker = "`".repeat(tick_count);
                blank_run = 0;
                out.push_str(trimmed);
                out.push('\n');
                continue;
            }
            if trimmed.is_empty() {
                blank_run += 1;
                if blank_run <= 1 && !out.is_empty() {
                    out.push('\n');
                }
            } else {
                blank_run = 0;
                out.push_str(trimmed);
                out.push('\n');
            }
        } else {
            out.push_str(line);
            out.push('\n');
            if trimmed.trim_start() == fence_marker {
                in_fence = false;
                fence_marker.clear();
            }
        }
    }

    let trimmed = out.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}\n")
    }
}

fn attr_value<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn has_attr(attrs: &[(String, String)], key: &str) -> bool {
    attrs.iter().any(|(k, _)| k == key)
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        if let Some(semi) = rest[1..].find(';').filter(|&pos| pos <= 16) {
            let entity = &rest[1..1 + semi];
            if let Some(decoded) = decode_entity(entity) {
                out.push_str(&decoded);
                rest = &rest[1 + semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &rest[1..];
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<String> {
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        let code = u32::from_str_radix(hex, 16).ok()?;
        return (code != 0)
            .then(|| char::from_u32(code))
            .flatten()
            .map(String::from);
    }
    if let Some(dec) = entity.strip_prefix('#') {
        let code = dec.parse::<u32>().ok()?;
        return (code != 0)
            .then(|| char::from_u32(code))
            .flatten()
            .map(String::from);
    }
    let replacement = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "laquo" => "«",
        "raquo" => "»",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "times" => "×",
        "divide" => "÷",
        "plusmn" => "±",
        "bull" => "•",
        "middot" => "·",
        "euro" => "€",
        "pound" => "£",
        "yen" => "¥",
        "cent" => "¢",
        "sect" => "§",
        "para" => "¶",
        "deg" => "°",
        "rarr" => "→",
        "larr" => "←",
        "uarr" => "↑",
        "darr" => "↓",
        "harr" => "↔",
        "check" => "✓",
        _ => return None,
    };
    Some(replacement.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_dollar_signs_stay_text_and_never_open_math() {
        let md = html_to_markdown(
            "<p>Custa $5 e $10, ou $x$.</p><p><code>$PATH</code></p>",
            "",
        )
        .markdown;
        assert!(md.contains("Custa \\$5 e \\$10, ou \\$x\\$."), "{md}");
        assert!(md.contains("`$PATH`"), "code stays verbatim: {md}");
        assert_eq!(unescape(&md).matches('$').count(), 5, "{md}");
    }

    /// Malformed runs an Apple Notes body can hold: `<` that opens no tag, and quotes that keep
    /// every later `>` inside an attribute value.
    #[test]
    fn unmatched_angle_brackets_scan_each_byte_a_bounded_number_of_times() {
        let runs = 5_000;
        for input in [
            "<".repeat(runs),
            format!("{}\">", "<\"\"".repeat(runs)),
            format!("{}\">", "<a\"\"".repeat(runs)),
            format!("{}'>", "<b ''".repeat(runs)),
        ] {
            let mut steps = 0;
            tokenize_counting(&input, &mut steps);
            assert!(
                steps <= 4 * input.len(),
                "{steps} scan steps for {} bytes",
                input.len()
            );
        }
    }

    #[test]
    fn literal_less_than_before_script_never_swallows_the_script_tag() {
        let md =
            html_to_markdown("1 < 2 <script>console.log('LEAK_SCRIPT')</script> fim", "").markdown;
        assert!(md.contains("1 < 2"), "literal comparison kept: {md}");
        assert!(md.contains("fim"), "trailing text kept: {md}");
        assert!(!md.contains("LEAK_SCRIPT"), "script body leaked: {md}");
        assert!(!md.contains("</script>"), "closing script tag leaked: {md}");
    }

    #[test]
    fn unsafe_uri_strips_control_chars_and_blocks_file_and_svg_data_links() {
        let html = concat!(
            "<p><a href=\"java&#x09;script:alert(1)\">tabjs</a> ",
            "<a href=\"java&#x0a;script:alert(2)\">nljs</a> ",
            "<a href=\"file:///etc/passwd\">local</a> ",
            "<a href=\"data:image/svg+xml;base64,PHN2Zz4=\">svgdata</a> ",
            "<a href=\"https://example.com/ok\">ok</a></p>",
        );
        let md = html_to_markdown(html, "").markdown;
        assert!(!md.contains("script:"), "obfuscated js href leaked: {md}");
        assert!(!md.contains("file://"), "file:// href leaked: {md}");
        assert!(!md.contains("data:image/svg"), "svg data href leaked: {md}");
        assert!(md.contains("tabjs"), "link text preserved: {md}");
        assert!(
            md.contains("[ok](https://example.com/ok)"),
            "safe https kept: {md}"
        );
    }

    #[test]
    fn oversized_data_image_uri_is_rejected_without_extraction() {
        // Exact 16 MiB (22_369_622 unpadded chars = 16_777_216 bytes) is accepted, while
        // 16 MiB + 1 byte (22_369_623 unpadded chars = 16_777_217 bytes) and 16 MiB + 2 bytes
        // (22_369_624 chars) are both refused.
        let mut src_exact = String::from("data:image/png;base64,");
        src_exact.extend(std::iter::repeat_n('A', 22_369_622));
        let (_, exact_bytes) =
            parse_data_image_uri(&src_exact).expect("exact 16 MiB image must be accepted");
        assert_eq!(exact_bytes.len(), MAX_EXTRACTED_IMAGE_BYTES);

        let mut src_plus_one = String::from("data:image/png;base64,");
        src_plus_one.extend(std::iter::repeat_n('A', 22_369_623));
        assert!(
            parse_data_image_uri(&src_plus_one).is_none(),
            "decoded image at 16 MiB + 1 byte must be refused"
        );
        let mut src_plus_two = String::from("data:image/png;base64,");
        src_plus_two.extend(std::iter::repeat_n('A', 22_369_624));
        assert!(
            parse_data_image_uri(&src_plus_two).is_none(),
            "decoded image at 16 MiB + 2 bytes must be refused"
        );
        // Partial non-4-aligned padding is refused.
        assert!(decode_base64("QQ=").is_none());
        // Backslash-escaped and entity-obfuscated unsafe schemes are refused while normal
        // query strings with `&` remain allowed.
        assert!(is_unsafe_uri("java\\script:alert(1)"));
        assert!(is_unsafe_uri("<javascript:alert(1)>"));
        assert!(is_unsafe_uri("&#106;avascript:alert(1)"));
        assert!(is_unsafe_uri("java&#x73;cript:alert(1)"));
        assert!(is_unsafe_uri("javascript&#58;alert(1)"));
        assert!(is_unsafe_uri("javascript&#x3a;alert(1)"));
        assert!(is_unsafe_uri("javascript&colon;alert(1)"));
        assert!(!is_unsafe_uri("https://example.com/search?a=1&b=2"));
        assert!(!is_unsafe_uri("https://example.com/docs?q=a&colon;b"));
    }
}
