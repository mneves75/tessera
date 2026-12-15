//! Notepad++'s Function List: the parse rules of `functionList/*.xml` and `overrideMap.xml`, the
//! three parsers that run them, and the tree the panel shows (07-panels, FL-*). Sources are
//! `PowerEditor/src/WinControls/FunctionList/functionParser.cpp` (`fp:`) and
//! `functionListPanel.cpp` (`panel:`) at v8.9.9.
//!
//! Every search is Notepad++'s regex wrapper (`npp_regex`) with `SCFIND_REGEXP | SCFIND_POSIX |
//! SCFIND_REGEXP_DOTMATCHESNL` and no `SCFIND_MATCHCASE` (fp:397, :476, :540, :591, :636): case
//! does not matter, `.` matches a line end, and an empty match is never a match.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use npp_regex::{FindFlags, SearchDocument};

use crate::formats::langs::LangType;

/// `L_JS_EMBEDDED` and `L_JAVASCRIPT` (`Notepad_plus_msgs.h`); the panel parses embedded
/// JavaScript with JavaScript's rules (panel:276-277).
const L_JS_EMBEDDED: usize = 19;
const L_JAVASCRIPT: usize = 58;
/// `L_USER` (`Notepad_plus_msgs.h:28`).
pub const L_USER: usize = 15;
/// `L_EXTERNAL` (`Notepad_plus_msgs.h:27-44`): the number of `LangType`s, 97 after `L_STTXT`.
/// UDL parsers take the slots after it.
const L_EXTERNAL: usize = LangType::ALL.len();
/// `std::size(_parsers)`: `L_EXTERNAL + nbMaxUserDefined` (`functionParser.h:136`, `:161`), 25.
const PARSER_SLOTS: usize = L_EXTERNAL + 25;

/// `overrideMap.xml`'s `<association>` list (fp:253-304).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OverrideMap {
    /// A rule file for a `LangType` (`langID`).
    pub by_lang: BTreeMap<usize, String>,
    /// UDL name and rule file, in file order (each takes the next slot after `L_EXTERNAL`).
    pub udl: Vec<(String, String)>,
}

impl OverrideMap {
    /// The rule file Notepad++ loads for a language (fp:151-180, :306-380): the map's entry, else
    /// `<lexer name>.xml`, the `_langName` of `_langNameInfoArray` (`ScintillaEditView.cpp:99-202`,
    /// [`LangType::lang_name`]); for a UDL only its entry. `None` when there is no parser.
    pub fn rule_file(&self, lang: usize, udl_name: Option<&str>) -> Option<String> {
        let lang = if lang == L_JS_EMBEDDED {
            L_JAVASCRIPT
        } else {
            lang
        };
        if lang == L_USER {
            let name = udl_name.filter(|name| !name.is_empty())?;
            return self
                .udl
                .iter()
                .find(|(udl, _)| udl == name)
                .map(|(_, id)| id.clone());
        }
        // `assoInfo._langID != -1 && != L_USER` (fp:317); index 0 ("normal") reads normal.xml.
        if lang >= PARSER_SLOTS {
            return None;
        }
        Some(match self.by_lang.get(&lang) {
            Some(id) => id.clone(),
            None => format!("{}.xml", LangType::ALL.get(lang)?.lang_name()),
        })
    }
}

/// Parses `overrideMap.xml`. `None` when the file is not `NotepadPlus/functionList` (fp:264-270),
/// in which case Notepad++ tries the installed folder and then has no map.
pub fn parse_override_map(xml: &str) -> Option<OverrideMap> {
    parse_override_map_with_cancel(xml, None)
}

/// Parses the override map, abandoning a superseded request between XML events.
pub fn parse_override_map_with_cancel(
    xml: &str,
    cancel: Option<&AtomicBool>,
) -> Option<OverrideMap> {
    let doc = xml::parse(xml, cancel)?;
    let root = doc.child("NotepadPlus")?.child("functionList")?;
    let mut map = OverrideMap::default();
    let Some(assoc) = root.child("associationMap") else {
        return Some(map);
    };
    let mut udl_slots = L_EXTERNAL;
    for node in assoc.children("association") {
        let Some(id) = node.attr("id").filter(|id| !id.is_empty()) else {
            continue;
        };
        // `intAttribute(…, -1)` (fp:283): pugixml reads a leading integer, anything else is 0.
        let lang = node.attr("langID").map_or(-1, int_attribute);
        if lang >= 0 && (lang as usize) < PARSER_SLOTS {
            map.by_lang.insert(lang as usize, id.to_owned());
        } else if let Some(udl) = node.attr("userDefinedLangName").filter(|n| !n.is_empty()) {
            udl_slots += 1;
            if udl_slots < PARSER_SLOTS {
                map.udl.push((udl.to_owned(), id.to_owned()));
            }
        }
    }
    Some(map)
}

/// pugixml's `as_int`: optional spaces and sign, then decimal (or `0x` hex) digits; no digits
/// read as 0 (`pugixml.cpp`, `string_to_integer`).
fn int_attribute(text: &str) -> i64 {
    let text = text.trim_start();
    let (negative, rest) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let (radix, digits) = match rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        Some(hex) => (16, hex),
        None => (10, rest),
    };
    let end = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    let value = i64::from_str_radix(&digits[..end], radix).unwrap_or(0);
    if negative { -value } else { value }
}

/// A `<function>` rule: `mainExpr` and the `functionName` and `className` expression chains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionRule {
    pub main_expr: String,
    pub function_name: Vec<String>,
    pub class_name: Vec<String>,
}

/// A `<classRange>` rule (fp:50-109).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassRule {
    pub main_expr: String,
    pub open_symbol: String,
    pub close_symbol: String,
    pub class_name: Vec<String>,
    /// The `<function>` inside the class range.
    pub function: FunctionRule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParserKind {
    /// `<function>` alone: `FunctionUnitParser`.
    Unit(FunctionRule),
    /// `<classRange>` alone: `FunctionZoneParser`.
    Zone(ClassRule),
    /// Both: `FunctionMixParser`.
    Mix(ClassRule, FunctionRule),
}

/// One `functionList/<file>.xml` (fp:188-250).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    pub id: String,
    pub display_name: String,
    pub comment_expr: String,
    /// `None` when the parser has neither element: Notepad++ then shows an empty tree.
    pub kind: Option<ParserKind>,
}

/// Parses a rule file. `None` where Notepad++'s loader fails (fp:191-208): not XML, no
/// `NotepadPlus/functionList/parser`, or no `id`.
pub fn parse_rules(xml: &str) -> Option<Rules> {
    parse_rules_with_cancel(xml, None)
}

/// Parses the rule file, abandoning a superseded request between XML events.
pub fn parse_rules_with_cancel(xml: &str, cancel: Option<&AtomicBool>) -> Option<Rules> {
    let doc = xml::parse(xml, cancel)?;
    let parser = doc
        .child("NotepadPlus")?
        .child("functionList")?
        .child("parser")?;
    let id = parser.attr("id").filter(|id| !id.is_empty())?.to_owned();
    let comment_expr = parser.attr("commentExpr").unwrap_or("").to_owned();
    let display_name = parser
        .attr("displayName")
        .filter(|name| !name.is_empty())
        .unwrap_or(&id)
        .to_owned();
    let class = parser.child("classRange").map(|node| zone_rule(&node));
    let function = parser.child("function").map(|node| unit_rule(&node));
    let kind = match (class, function) {
        (Some(class), Some(function)) => Some(ParserKind::Mix(class, function)),
        (Some(class), None) => Some(ParserKind::Zone(class)),
        (None, Some(function)) => Some(ParserKind::Unit(function)),
        (None, None) => None,
    };
    Some(Rules {
        id,
        display_name,
        comment_expr,
        kind,
    })
}

fn exprs(node: Option<xml::Node<'_>>, child: &str) -> Vec<String> {
    node.map(|node| {
        node.children(child)
            .filter_map(|expr| {
                expr.attr("expr")
                    .filter(|e| !e.is_empty())
                    .map(str::to_owned)
            })
            .collect()
    })
    .unwrap_or_default()
}

/// `getUnitPaserParameters` (fp:111-149): `functionName/nameExpr` and `className/nameExpr`.
fn unit_rule(node: &xml::Node<'_>) -> FunctionRule {
    FunctionRule {
        main_expr: node.attr("mainExpr").unwrap_or("").to_owned(),
        function_name: exprs(node.child("functionName"), "nameExpr"),
        class_name: exprs(node.child("className"), "nameExpr"),
    }
}

/// `getZonePaserParameters` (fp:50-109): the class range's `function` names its functions with
/// `functionName/funcNameExpr`, and has no `className` of its own.
fn zone_rule(node: &xml::Node<'_>) -> ClassRule {
    let function = node.child("function");
    ClassRule {
        main_expr: node.attr("mainExpr").unwrap_or("").to_owned(),
        open_symbol: node.attr("openSymbole").unwrap_or("").to_owned(),
        close_symbol: node.attr("closeSymbole").unwrap_or("").to_owned(),
        class_name: exprs(node.child("className"), "nameExpr"),
        function: FunctionRule {
            main_expr: function
                .as_ref()
                .and_then(|f| f.attr("mainExpr"))
                .unwrap_or("")
                .to_owned(),
            function_name: exprs(
                function.and_then(|f| f.child("functionName")),
                "funcNameExpr",
            ),
            class_name: Vec::new(),
        },
    }
}

/// One `foundInfo` (`functionParser.h:30-36`): a function name and its class, each with the
/// byte offset it was found at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub pos: Option<usize>,
    pub class: String,
    pub class_pos: Option<usize>,
}

type Zones = Vec<(usize, usize)>;

/// The bytes one parse may search in all, summed over every search (07-panels, FL-RUN-6).
/// Notepad++ sets no limit; Boost bounds each match, not the parse.
pub const WORK_BYTES: u64 = 512 << 20;

/// The most entries one parse may find (FL-RUN-6), so the panel never lays out more rows.
pub const MAX_ENTRIES: usize = 10_000;

/// What one parse may do: `bytes` searched in all, `entries` found, and a flag that stops it
/// early when set (the panel sets it when a newer parse replaces this one).
pub struct Budget<'a> {
    pub bytes: u64,
    pub entries: usize,
    pub cancel: Option<&'a AtomicBool>,
}

impl Default for Budget<'_> {
    fn default() -> Self {
        Self {
            bytes: WORK_BYTES,
            entries: MAX_ENTRIES,
            cancel: None,
        }
    }
}

/// Why a parse found nothing it reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// The parse needed more than its [`Budget`] allows.
    OverBudget,
    /// The budget's cancel flag was set.
    Cancelled,
}

struct Search<'a> {
    doc: SearchDocument,
    text: &'a str,
    bytes_left: u64,
    entries: usize,
    cancel: Option<&'a AtomicBool>,
    stopped: Option<Stopped>,
}

impl Search<'_> {
    /// `searchInTarget` with the function list's flags. A pattern Boost refuses finds nothing:
    /// the negative return ends every loop that reads it (fp:403, :481, :548, :596, :641).
    ///
    /// The budget is checked before the search runs: a search whose range (and at least one
    /// byte) is more than the bytes left never runs, so no search can read past the budget, and
    /// a spent budget searches nothing. A search that runs spends the bytes it covered, from
    /// `from` to the match's end or to `to`, and at least one, so the bytes also bound how many
    /// searches run; Boost's own state limit bounds the steps of each. Once the budget is spent
    /// or cancelled every search finds nothing, which ends every loop, and the parse reports
    /// [`Stopped`].
    fn find(&mut self, pattern: &str, from: usize, to: usize) -> Option<Range<usize>> {
        if self.stopped.is_some() {
            return None;
        }
        if self
            .cancel
            .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
        {
            self.stopped = Some(Stopped::Cancelled);
            return None;
        }
        let span = |end: usize| {
            u64::try_from(end.saturating_sub(from))
                .unwrap_or(u64::MAX)
                .max(1)
        };
        // A narrower target would change what the regex sees (`$`, lookahead), so a range the
        // budget cannot cover is not searched at all.
        if span(to) > self.bytes_left {
            self.bytes_left = 0;
            self.stopped = Some(Stopped::OverBudget);
            return None;
        }
        let flags = FindFlags {
            dot_matches_newline: true,
            ..FindFlags::default()
        };
        let hit = self
            .doc
            .find(pattern, from as isize, to as isize, flags)
            .ok()
            .flatten();
        self.bytes_left -= span(hit.as_ref().map_or(to, |hit| hit.end));
        hit
    }

    /// Keeps an entry, or stops the parse once it would hold more than its budget allows.
    fn push(&mut self, found: &mut Vec<Found>, entry: Found) {
        if found.len() >= self.entries {
            self.stopped = Some(Stopped::OverBudget);
            return;
        }
        found.push(entry);
    }

    /// `getGenericText` into a 1024-byte buffer (`ScintillaEditView.cpp:2733-2738`,
    /// fp:420-421, :495-496): `strncpy_s(…, _TRUNCATE)` keeps 1023 bytes, up to the first NUL.
    fn text(&self, range: Range<usize>) -> String {
        let bytes = &self.text.as_bytes()[range];
        let bytes = &bytes[..bytes.len().min(1023)];
        let bytes = bytes.split(|b| *b == 0).next().unwrap_or_default();
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// `parseSubLevel` (fp:465-500): each expression searches inside the previous one's match.
    /// An empty chain leaves `found` as it was.
    fn sub_level(
        &mut self,
        begin: usize,
        end: usize,
        exprs: &[String],
        found: &mut Option<usize>,
    ) -> String {
        if begin >= end {
            *found = None;
            return String::new();
        }
        let Some((first, rest)) = exprs.split_first() else {
            return String::new();
        };
        let Some(hit) = self.find(first, begin, end) else {
            *found = None;
            return String::new();
        };
        if !rest.is_empty() {
            return self.sub_level(hit.start, hit.end, rest, found);
        }
        *found = Some(hit.start);
        self.text(hit)
    }

    /// `getCommentZones` (fp:631-657).
    fn comment_zones(&mut self, comment: &str, mut begin: usize, end: usize) -> Zones {
        let mut zones = Vec::new();
        if begin >= end || comment.is_empty() {
            return zones;
        }
        while let Some(hit) = self.find(comment, begin, end) {
            if hit.end > end {
                break;
            }
            zones.push((hit.start, hit.end));
            if hit.end == end {
                break;
            }
            begin = hit.end;
        }
        zones
    }

    /// `funcParse` (fp:382-462).
    fn func_parse(
        &mut self,
        found: &mut Vec<Found>,
        rule: &FunctionRule,
        mut begin: usize,
        end: usize,
        class: &str,
        comments: Option<&Zones>,
    ) {
        if begin >= end || rule.main_expr.is_empty() {
            return;
        }
        while let Some(hit) = self.find(&rule.main_expr, begin, end) {
            // Past the range, or ending exactly at its end (fp:407-413).
            if hit.end >= end {
                break;
            }
            let mut fi = Found::default();
            if rule.function_name.is_empty() && rule.class_name.is_empty() {
                fi.name = self.text(hit.clone());
                fi.pos = Some(hit.start);
            } else {
                let mut at = None;
                if !rule.function_name.is_empty() {
                    fi.name = self.sub_level(hit.start, hit.end, &rule.function_name, &mut at);
                    fi.pos = at;
                }
                if !class.is_empty() {
                    // `_pos2 = -1` with the class name kept (fp:436-440).
                    fi.class = class.to_owned();
                    fi.class_pos = None;
                } else if !rule.class_name.is_empty() {
                    fi.class = self.sub_level(hit.start, hit.end, &rule.class_name, &mut at);
                    fi.class_pos = at;
                }
            }
            if fi.pos.is_some() || fi.class_pos.is_some() {
                let commented = comments
                    .is_some_and(|zones| in_zones(fi.pos, zones) || in_zones(fi.class_pos, zones));
                if !commented {
                    self.push(found, fi);
                }
            }
            begin = hit.end;
        }
    }

    /// `getBodyClosePos` (fp:518-578): the end of the symbol that balances the one before
    /// `begin`, skipping symbols inside comments; the document's end when none does.
    fn body_close(&mut self, begin: usize, open: &str, close: &str, comments: &Zones) -> usize {
        let len = self.text.len();
        if begin >= len {
            return len;
        }
        let either = format!("({open}|{close})");
        let mut depth = 1usize;
        let mut next = self.find(&either, begin, len);
        loop {
            let end = match next {
                Some(hit) => {
                    if !in_zones(Some(hit.start), comments) {
                        if self.find(open, hit.start, hit.end).is_some() {
                            depth += 1;
                        } else {
                            depth -= 1;
                        }
                    }
                    hit.end
                }
                None => {
                    depth = 0;
                    begin
                }
            };
            if depth == 0 {
                return end;
            }
            next = self.find(&either, end, len);
        }
    }

    /// `FunctionZoneParser::classParse` (fp:580-628).
    fn class_parse(
        &mut self,
        found: &mut Vec<Found>,
        scanned: &mut Zones,
        comments: &Zones,
        rule: &ClassRule,
        mut begin: usize,
        end: usize,
    ) {
        if begin >= end {
            return;
        }
        while let Some(hit) = self.find(&rule.main_expr, begin, end) {
            let mut at = Some(0);
            let class = self.sub_level(hit.start, hit.end, &rule.class_name, &mut at);
            let mut zone_end = hit.end;
            if !rule.open_symbol.is_empty() && !rule.close_symbol.is_empty() {
                zone_end =
                    self.body_close(zone_end, &rule.open_symbol, &rule.close_symbol, comments);
            }
            if zone_end > end {
                break;
            }
            scanned.push((hit.start, zone_end));
            if zone_end == end {
                break;
            }
            if !in_zones(Some(hit.start), comments) {
                self.func_parse(
                    found,
                    &rule.function,
                    hit.start,
                    zone_end,
                    &class,
                    Some(comments),
                );
            }
            begin = zone_end;
        }
    }
}

/// `isInZones` (fp:660-668). A position of −1 is `SIZE_MAX` there, so it is in no zone.
fn in_zones(pos: Option<usize>, zones: &Zones) -> bool {
    pos.is_some_and(|pos| zones.iter().any(|&(start, end)| pos >= start && pos < end))
}

/// `getInvertZones` (fp:671-697), with its one byte lost on each side of every zone.
fn invert_zones(zones: &Zones, begin: usize, end: usize) -> Zones {
    let Some(&(first_start, _)) = zones.first() else {
        return vec![(begin, end)];
    };
    let mut out = Vec::new();
    if begin < first_start {
        out.push((begin, first_start - 1));
    }
    for pair in zones.windows(2) {
        let new_begin = pair[0].1 + 1;
        let new_end = pair[1].0.saturating_sub(1);
        if new_begin < new_end {
            out.push((new_begin, new_end));
        }
    }
    let last_begin = zones[zones.len() - 1].1 + 1;
    if last_begin < end {
        out.push((last_begin, end));
    }
    out
}

/// Runs a parser over a whole document (`FunctionParsersManager::parse`, fp:503-515, and each
/// parser's `parse`, fp:700-746). The result is in the order Notepad++ finds it, or
/// [`Stopped`] when the parse ran out of its `budget` or was cancelled: a parse cut short reports
/// nothing rather than a partial list.
pub fn parse(rules: &Rules, text: &str, budget: &Budget<'_>) -> Result<Vec<Found>, Stopped> {
    let mut found = Vec::new();
    let Some(kind) = &rules.kind else {
        return Ok(found);
    };
    let mut search = Search {
        doc: SearchDocument::new(text),
        text,
        bytes_left: budget.bytes,
        entries: budget.entries,
        cancel: budget.cancel,
        stopped: None,
    };
    let end = text.len();
    let comments = search.comment_zones(&rules.comment_expr, 0, end);
    match kind {
        ParserKind::Unit(rule) => {
            for (b, e) in invert_zones(&comments, 0, end) {
                search.func_parse(&mut found, rule, b, e, "", None);
            }
        }
        ParserKind::Zone(rule) => {
            let mut scanned = Vec::new();
            for (b, e) in invert_zones(&comments, 0, end) {
                search.class_parse(&mut found, &mut scanned, &comments, rule, b, e);
            }
        }
        ParserKind::Mix(class, function) => {
            let mut scanned = Vec::new();
            search.class_parse(&mut found, &mut scanned, &comments, class, 0, end);
            for &(b, e) in &scanned {
                search.class_parse(&mut found, &mut Vec::new(), &comments, class, b, e);
            }
            for (b, e) in invert_zones(&scanned, 0, end) {
                search.func_parse(&mut found, function, b, e, "", Some(&comments));
            }
        }
    }
    match search.stopped {
        Some(stopped) => Err(stopped),
        None => Ok(found),
    }
}

/// A tree item: a class node (with children) or a function leaf. `pos` is the byte offset the
/// panel jumps to; a node keeps the offset of the entry that created it (panel:55-82).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub pos: Option<usize>,
    pub children: Vec<Item>,
    pub leaf: bool,
}

/// `-export=functionList`'s JSON (`FunctionListPanel::serialize`, panel:174-238): `root` is the
/// document's file name, `leaves` the functions without a class and `nodes` one `{leaves, name}`
/// per class in the order first found, each list made only when it gets an entry. nlohmann's
/// default object sorts its keys and `file << j` writes it compactly, as here; names are UTF-8,
/// where Notepad++ converts them to the ANSI code page.
pub fn export_json(root: &str, found: &[Found]) -> String {
    // nlohmann's `dump` escapes `"`, `\`, `\b \f \n \r \t` and the other C0 controls as `\u00xx`
    // (json.hpp `serializer::dump_escaped`), the rest as is.
    let string = |text: &str| {
        let mut out = String::with_capacity(text.len() + 2);
        out.push('"');
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    };
    let list = |names: &[&str]| {
        let names: Vec<String> = names.iter().map(|name| string(name)).collect();
        format!("[{}]", names.join(","))
    };
    let mut leaves: Vec<&str> = Vec::new();
    let mut nodes: Vec<(&str, Vec<&str>)> = Vec::new();
    for entry in found {
        if entry.class.is_empty() {
            leaves.push(&entry.name);
        } else if let Some((_, names)) = nodes.iter_mut().find(|(class, _)| *class == entry.class) {
            names.push(&entry.name);
        } else {
            nodes.push((&entry.class, vec![&entry.name]));
        }
    }
    let mut fields = Vec::new();
    if !leaves.is_empty() {
        fields.push(format!("\"leaves\":{}", list(&leaves)));
    }
    if !nodes.is_empty() {
        let nodes: Vec<String> = nodes
            .iter()
            .map(|(class, names)| {
                format!("{{\"leaves\":{},\"name\":{}}}", list(names), string(class))
            })
            .collect();
        fields.push(format!("\"nodes\":[{}]", nodes.join(",")));
    }
    fields.push(format!("\"root\":{}", string(root)));
    format!("{{{}}}", fields.join(","))
}

/// `TVITEM.cchTextMax = MAX_PATH` (`TreeView.cpp:284-305`): a class name is compared with at most
/// 259 UTF-16 units of the node's label, so a longer one never finds its node again.
const MAX_PATH_UNITS: usize = 259;

/// `addEntry` for each found entry (panel:55-82, :302-305): a function with a class goes under the
/// root's first node of that exact name, made when missing; the rest go on the root.
pub fn build_tree(found: &[Found]) -> Vec<Item> {
    let mut root: Vec<Item> = Vec::new();
    for fi in found {
        let leaf = Item {
            label: fi.name.clone(),
            pos: fi.pos,
            children: Vec::new(),
            leaf: true,
        };
        if fi.class.is_empty() {
            root.push(leaf);
            continue;
        }
        let fits = fi.class.encode_utf16().count() <= MAX_PATH_UNITS;
        match root
            .iter_mut()
            .find(|item| fits && !item.leaf && item.label == fi.class)
        {
            Some(node) => node.children.push(leaf),
            None => root.push(Item {
                label: fi.class.clone(),
                pos: fi.pos,
                children: vec![leaf],
                leaf: false,
            }),
        }
    }
    root
}

/// The unsorted order, `categorySortFunc` (panel:161-172): by position at every level. A missing
/// position is `SIZE_MAX` there, so it sorts last.
pub fn sort_by_position(items: &mut [Item]) {
    items.sort_by_key(|item| item.pos.unwrap_or(usize::MAX));
    for item in items {
        sort_by_position(&mut item.children);
    }
}

/// The Sort button, `TreeView::sort` (`TreeView.cpp:820-828`): `TVM_SORTCHILDREN` at every level,
/// alphabetical without regard to case (macOS: Unicode lowercase, not the Windows locale).
pub fn sort_by_name(items: &mut [Item]) {
    items.sort_by_cached_key(|item| item.label.to_lowercase());
    for item in items {
        sort_by_name(&mut item.children);
    }
}

/// The search box, `searchLeafAndBuildTree` (`TreeView.cpp:713-756`, panel:582-628): every leaf
/// whose label contains the text, ignoring case, flat and in tree order.
pub fn filter(items: &[Item], text: &str) -> Vec<Item> {
    fn walk(items: &[Item], needle: &str, out: &mut Vec<Item>) {
        for item in items {
            if item.leaf && item.label.to_uppercase().contains(needle) {
                out.push(item.clone());
            }
            walk(&item.children, needle, out);
        }
    }
    let mut out = Vec::new();
    walk(items, &text.to_uppercase(), &mut out);
    out
}

mod xml {
    //! The part of pugixml's load that the function list reads: elements and attributes, with
    //! `parse_escapes | parse_eol` and without `parse_wconv_attribute` (`NppXml.h:89-91`), so an
    //! attribute keeps its line breaks and tabs.

    use super::{AtomicBool, Ordering};
    use quick_xml::events::Event;

    /// Matches `formats::xml::MAX_DEPTH` and `Limits::FORMATS.nodes`.
    const MAX_DEPTH: usize = 64;
    const MAX_NODES: usize = 1_000_000;

    #[derive(Debug, Default)]
    pub struct Element {
        name: String,
        attrs: Vec<(String, String)>,
        children: Vec<Element>,
    }

    impl Drop for Element {
        fn drop(&mut self) {
            let mut stack = std::mem::take(&mut self.children);
            while let Some(mut node) = stack.pop() {
                stack.append(&mut node.children);
            }
        }
    }

    #[derive(Clone, Copy)]
    pub struct Node<'a>(&'a Element);

    impl<'a> Node<'a> {
        pub fn child(&self, name: &str) -> Option<Node<'a>> {
            self.0.children.iter().find(|c| c.name == name).map(Node)
        }
        pub fn children(&self, name: &'a str) -> impl Iterator<Item = Node<'a>> + 'a {
            self.0
                .children
                .iter()
                .filter(move |c| c.name == name)
                .map(Node)
        }
        pub fn attr(&self, name: &str) -> Option<&'a str> {
            self.0
                .attrs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        }
    }

    pub struct Document(Element);

    impl Document {
        pub fn child(&self, name: &str) -> Option<Node<'_>> {
            Node(&self.0).child(name)
        }
    }

    /// `None` when the text is not well-formed XML or exceeds depth/node limits.
    pub fn parse(text: &str, cancel: Option<&AtomicBool>) -> Option<Document> {
        let cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
        if cancelled() {
            return None;
        }
        crate::formats::xml::check_bounds(text, MAX_DEPTH).ok()?;
        // parse_eol: CR LF and lone CR become LF everywhere, attributes included.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut reader = quick_xml::Reader::from_str(&text);
        let mut stack = vec![Element::default()];
        let mut nodes = 0usize;
        loop {
            if cancelled() {
                return None;
            }
            match reader.read_event().ok()? {
                Event::Start(start) => {
                    if stack.len() > MAX_DEPTH || nodes >= MAX_NODES {
                        return None;
                    }
                    nodes += 1;
                    stack.push(element(&start)?);
                }
                Event::Empty(start) => {
                    if stack.len() > MAX_DEPTH || nodes >= MAX_NODES {
                        return None;
                    }
                    nodes += 1;
                    let element = element(&start)?;
                    stack.last_mut()?.children.push(element);
                }
                Event::End(_) => {
                    let done = stack.pop()?;
                    stack.last_mut()?.children.push(done);
                }
                Event::Eof => break,
                _ => {}
            }
        }
        (stack.len() == 1).then(|| Document(stack.pop().unwrap_or_default()))
    }

    fn element(start: &quick_xml::events::BytesStart<'_>) -> Option<Element> {
        let name = String::from_utf8(start.name().as_ref().to_vec()).ok()?;
        let mut attrs = Vec::new();
        for attr in start.attributes() {
            let attr = attr.ok()?;
            let key = String::from_utf8(attr.key.as_ref().to_vec()).ok()?;
            let raw = std::str::from_utf8(&attr.value).ok()?;
            let value = quick_xml::escape::unescape(raw).ok()?.into_owned();
            attrs.push((key, value));
        }
        Some(Element {
            name,
            attrs,
            children: Vec::new(),
        })
    }
}

/// The rule files Notepad++ v8.9.9 ships (`PowerEditor/installer/functionList/`, copied unchanged
/// into `crates/npp_core/data/functionList/`), by file name. They are the installed folder that
/// Notepad++ falls back to when the user's own has no such file (fp:35-48, :334-338).
pub const SHIPPED: &[(&str, &str)] = &[
    ("ada.xml", include_str!("../data/functionList/ada.xml")),
    ("asm.xml", include_str!("../data/functionList/asm.xml")),
    (
        "autoit.xml",
        include_str!("../data/functionList/autoit.xml"),
    ),
    ("baanc.xml", include_str!("../data/functionList/baanc.xml")),
    ("bash.xml", include_str!("../data/functionList/bash.xml")),
    ("batch.xml", include_str!("../data/functionList/batch.xml")),
    ("c.xml", include_str!("../data/functionList/c.xml")),
    (
        "cobol-free.xml",
        include_str!("../data/functionList/cobol-free.xml"),
    ),
    ("cobol.xml", include_str!("../data/functionList/cobol.xml")),
    ("cpp.xml", include_str!("../data/functionList/cpp.xml")),
    ("cs.xml", include_str!("../data/functionList/cs.xml")),
    ("css.xml", include_str!("../data/functionList/css.xml")),
    ("d.xml", include_str!("../data/functionList/d.xml")),
    (
        "fortran.xml",
        include_str!("../data/functionList/fortran.xml"),
    ),
    (
        "fortran77.xml",
        include_str!("../data/functionList/fortran77.xml"),
    ),
    (
        "gdscript.xml",
        include_str!("../data/functionList/gdscript.xml"),
    ),
    (
        "haskell.xml",
        include_str!("../data/functionList/haskell.xml"),
    ),
    (
        "hollywood.xml",
        include_str!("../data/functionList/hollywood.xml"),
    ),
    ("ini.xml", include_str!("../data/functionList/ini.xml")),
    ("inno.xml", include_str!("../data/functionList/inno.xml")),
    ("java.xml", include_str!("../data/functionList/java.xml")),
    (
        "javascript.js.xml",
        include_str!("../data/functionList/javascript.js.xml"),
    ),
    ("krl.xml", include_str!("../data/functionList/krl.xml")),
    ("latex.xml", include_str!("../data/functionList/latex.xml")),
    ("lua.xml", include_str!("../data/functionList/lua.xml")),
    (
        "makefile.xml",
        include_str!("../data/functionList/makefile.xml"),
    ),
    ("nim.xml", include_str!("../data/functionList/nim.xml")),
    (
        "nppexec.xml",
        include_str!("../data/functionList/nppexec.xml"),
    ),
    ("nsis.xml", include_str!("../data/functionList/nsis.xml")),
    (
        "overrideMap.xml",
        include_str!("../data/functionList/overrideMap.xml"),
    ),
    (
        "pascal.xml",
        include_str!("../data/functionList/pascal.xml"),
    ),
    ("perl.xml", include_str!("../data/functionList/perl.xml")),
    ("php.xml", include_str!("../data/functionList/php.xml")),
    (
        "powershell.xml",
        include_str!("../data/functionList/powershell.xml"),
    ),
    (
        "python.xml",
        include_str!("../data/functionList/python.xml"),
    ),
    ("raku.xml", include_str!("../data/functionList/raku.xml")),
    ("ruby.xml", include_str!("../data/functionList/ruby.xml")),
    ("rust.xml", include_str!("../data/functionList/rust.xml")),
    ("sas.xml", include_str!("../data/functionList/sas.xml")),
    (
        "sinumerik.xml",
        include_str!("../data/functionList/sinumerik.xml"),
    ),
    ("sql.xml", include_str!("../data/functionList/sql.xml")),
    ("tex.xml", include_str!("../data/functionList/tex.xml")),
    ("toml.xml", include_str!("../data/functionList/toml.xml")),
    (
        "typescript.xml",
        include_str!("../data/functionList/typescript.xml"),
    ),
    (
        "universe_basic.xml",
        include_str!("../data/functionList/universe_basic.xml"),
    ),
    ("vb.xml", include_str!("../data/functionList/vb.xml")),
    ("vhdl.xml", include_str!("../data/functionList/vhdl.xml")),
    ("xml.xml", include_str!("../data/functionList/xml.xml")),
];
/// Each language's `ext` list, in `langs.model.xml` order (v8.9.9, the cited line), for
/// [`lang_from_extension`].
const EXTENSIONS: &[(&str, &str)] = &[
    ("normal", "txt"),                                       // :8
    ("actionscript", "as mx"),                               // :9
    ("ada", "ada ads adb"),                                  // :21
    ("asm", "asm"),                                          // :24
    ("asn1", "mib"),                                         // :36
    ("asp", "asp aspx"),                                     // :42
    ("autoit", "au3"),                                       // :53
    ("avs", "avs avsi"),                                     // :62
    ("baanc", "bc cln"),                                     // :70
    ("bash", "bash sh bsh csh bash_profile bashrc profile"), // :90
    ("batch", "bat cmd nt"),                                 // :101
    ("blitzbasic", "bb"),                                    // :104
    ("c", "c lex"),                                          // :110
    ("caml", "ml mli sml thy"),                              // :122
    ("cmake", "cmake"),                                      // :127
    ("cobol", "cbl cbd cdb cdc cob cpy copy lst"),           // :132
    ("csound", "orc sco csd"),                               // :140
    ("coffeescript", "coffee litcoffee"),                    // :145
    ("cpp", "cpp cxx cc h hh hpp hxx ino"),                  // :150
    ("cs", "cs"),                                            // :163
    ("css", "css"),                                          // :175
    ("d", "d"),                                              // :181
    ("diff", "diff patch"),                                  // :185
    ("erlang", "erl hrl"),                                   // :186
    ("errorlist", "err"),                                    // :194
    ("escseq", "ans"),                                       // :195
    ("escript", "src em"),                                   // :196
    ("forth", "forth"),                                      // :201
    ("fortran", "f for f90 f95 f2k f23"),                    // :209
    ("fortran77", "f77"),                                    // :214
    ("freebasic", "bas bi"),                                 // :219
    ("go", "go"),                                            // :225
    ("gui4cli", "gui"),                                      // :238
    ("haskell", "hs lhs las"),                               // :245
    ("hollywood", "hws"),                                    // :248
    ("html", "html htm shtml shtm xhtml xht hta"),           // :254
    ("ini", "ini inf url wer"),                              // :266
    ("inno", "iss"),                                         // :267
    ("ihex", "hex"),                                         // :275
    ("java", "java"),                                        // :276
    ("javascript", ""),                                      // :289
    ("javascript.js", "js jsm jsx mjs vue"),                 // :300
    ("json", "json"),                                        // :313
    ("json5", "json5 jsonc"),                                // :317
    ("jsp", "jsp"),                                          // :318
    ("kix", "kix"),                                          // :328
    ("lisp", "lsp lisp"),                                    // :333
    ("latex", "tex sty"),                                    // :337
    ("makefile", "mak mk"),                                  // :352
    ("matlab", "m"),                                         // :353
    ("mssql", "tsql"),                                       // :356
    ("mmixal", "mms"),                                       // :364
    ("nim", "nim"),                                          // :369
    ("nncrontab", "tab spf"),                                // :372
    ("nfo", "nfo"),                                          // :377
    ("nsis", "nsi nsh"),                                     // :378
    ("oscript", "osx"),                                      // :384
    ("objc", "mm"),                                          // :392
    ("pascal", "pas pp p inc lpr dpr"),                      // :398
    ("perl", "pl pm plx t"),                                 // :401
    ("php", "php php3 php4 php5 phps phpt phtml"),           // :404
    ("postscript", "ps"),                                    // :440
    ("powershell", "ps1 psm1 psd1"),                         // :446
    (
        "props",
        "properties conf cf cfg gitattributes gitconfig gitmodules editorconfig",
    ), // :454
    ("purebasic", "pb"),                                     // :455
    ("python", "py pyw pyx pxd pxi pyi"),                    // :461
    ("gdscript", "gd"),                                      // :473
    ("r", "r s splus"),                                      // :485
    ("raku", "raku rakumod rakudoc rakutest p6 pm6 pod6 t6"), // :490
    ("rebol", "r2 r3 reb"),                                  // :500
    ("registry", "reg"),                                     // :509
    ("rc", "rc"),                                            // :510
    ("ruby", "rb rbw"),                                      // :521
    ("rust", "rs"),                                          // :524
    ("sas", "sas"),                                          // :533
    ("scheme", "scm smd ss"),                                // :539
    ("smalltalk", "st"),                                     // :543
    ("fcST", "stx"),                                         // :546
    ("spice", "scp out"),                                    // :554
    ("sql", "sql"),                                          // :559
    ("srec", "mot srec"),                                    // :564
    ("swift", "swift"),                                      // :565
    ("tcl", "tcl itcl"),                                     // :578
    ("tehex", "tek"),                                        // :589
    ("tex", "tex"),                                          // :590
    ("toml", "toml"),                                        // :591
    ("vb", "vb vba vbs"),                                    // :594
    ("txt2tags", "t2t"),                                     // :597
    ("typescript", "ts tsx"),                                // :598
    ("verilog", "v sv vh svh"),                              // :610
    ("vhdl", "vhd vhdl"),                                    // :614
    ("visualprolog", "pro cl i pack ph"),                    // :622
    (
        "xml",
        "xml xaml xsl xslt xsd xul kml svg mxml xsml wsdl xlf xliff xbl sxbl sitemap gml gpx plist slnx targets vcproj vcxproj csproj csxproj vbproj dbproj dproj wxs wixproj ilproj",
    ), // :628
    ("yaml", "yml yaml"),                                    // :639
    ("searchResult", ""),                                    // :642
];

/// The `LangType` Notepad++ gives a file with this extension (no dot): the first language whose
/// `ext` list has it, ignoring ASCII case (`Notepad_plus::getLangFromExt`, `Notepad_plus.cpp`).
pub fn lang_from_extension(ext: &str) -> Option<usize> {
    if ext.is_empty() {
        return None;
    }
    let (name, _) = EXTENSIONS.iter().find(|(_, list)| {
        list.split_ascii_whitespace()
            .any(|candidate| candidate.eq_ignore_ascii_case(ext))
    })?;
    LangType::ALL
        .iter()
        .position(|lang| lang.lang_name() == *name)
}

/// `markEntry` (panel:374-436): the leaf the caret is in, as the index path from the root. Each
/// leaf's line is `line_of(pos)`; the first leaf (in tree order) with the greatest line on the
/// caret's line or above wins.
pub fn mark(
    items: &[Item],
    caret_line: usize,
    line_of: impl Fn(usize) -> usize,
) -> Option<Vec<usize>> {
    fn walk(
        items: &[Item],
        caret: usize,
        line_of: &dyn Fn(usize) -> usize,
        path: &mut Vec<usize>,
        best: &mut Option<(usize, Vec<usize>)>,
    ) {
        for (ix, item) in items.iter().enumerate() {
            path.push(ix);
            if !item.children.is_empty() {
                walk(&item.children, caret, line_of, path, best);
            } else if let Some(pos) = item.pos {
                let line = line_of(pos);
                if caret >= line && best.as_ref().is_none_or(|(found, _)| line > *found) {
                    *best = Some((line, path.clone()));
                }
            }
            path.pop();
        }
    }
    let mut best = None;
    walk(items, caret_line, &line_of, &mut Vec::new(), &mut best);
    best.map(|(_, path)| path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// panel:174-238: sorted keys, compact, a class node per name in first-found order, and no
    /// list that would be empty.
    #[test]
    fn the_export_is_notepad_plus_plus_json() {
        let found = |name: &str, class: &str| Found {
            name: name.into(),
            class: class.into(),
            ..Found::default()
        };
        assert_eq!(
            export_json(
                "a \"b\".py",
                &[
                    found("move", "Point"),
                    found("zeta", ""),
                    found("grow", "Box"),
                    found("scale", "Point"),
                    found("é\t", ""),
                ]
            ),
            r#"{"leaves":["zeta","é\t"],"nodes":[{"leaves":["move","scale"],"name":"Point"},{"leaves":["grow"],"name":"Box"}],"root":"a \"b\".py"}"#
        );
        assert_eq!(export_json("x.txt", &[]), r#"{"root":"x.txt"}"#);
        assert_eq!(
            export_json("x", &[found("f", "")]),
            r#"{"leaves":["f"],"root":"x"}"#
        );
    }

    fn search(text: &str, bytes_left: u64) -> Search<'_> {
        Search {
            doc: SearchDocument::new(text),
            text,
            bytes_left,
            entries: MAX_ENTRIES,
            cancel: None,
            stopped: None,
        }
    }

    /// FL-RUN-6: the budget is checked before a search runs. A zero budget, or one smaller than
    /// the search's range, runs no search at all: Boost never matched, so formatting fails.
    #[test]
    fn a_search_past_the_remaining_budget_never_runs() {
        let text = format!("{}def a", " ".repeat(100));
        for left in [0, 50] {
            let mut search = search(&text, left);
            assert_eq!(search.find("def", 0, text.len()), None);
            assert_eq!(search.stopped, Some(Stopped::OverBudget));
            assert!(
                search.doc.format_all("$0").is_err(),
                "searched with {left} left"
            );
        }
        let mut search = search(&text, text.len() as u64);
        assert_eq!(search.find("def", 0, text.len()), Some(100..103));
        assert_eq!(search.bytes_left, (text.len() - 103) as u64);
    }

    #[test]
    fn xml_enforces_depth_limit_without_stack_overflow() {
        let depth = 128;
        let mut deeply_nested = String::new();
        for _ in 0..depth {
            deeply_nested.push_str("<a>");
        }
        for _ in 0..depth {
            deeply_nested.push_str("</a>");
        }
        assert!(
            xml::parse(&deeply_nested, None).is_none(),
            "depth {depth} must be rejected"
        );
    }

    #[test]
    fn body_close_stops_without_extra_search_at_depth_zero() {
        // Class body closes at offset 1, followed by 100 bytes of trailing text.
        // body_close should only consume the search up to '}' (2 bytes), not scan the 100-byte tail.
        let text = format!("{{}}{}", " ".repeat(100));
        let mut s = search(&text, 200);
        let close = s.body_close(1, r"\{", r"\}", &Vec::new());
        assert_eq!(close, 2);
        assert!(
            s.bytes_left >= 190,
            "body_close wasted budget scanning after depth 0: bytes_left={}",
            s.bytes_left
        );
    }
}
