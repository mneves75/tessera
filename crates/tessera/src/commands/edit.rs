//! Tessera's handlers for the Edit menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.
//!
//! A text command reads the active document into a [`Doc`] (Zed's buffers hold LF line ends, so
//! a line is a run between `\n`s), computes Notepad++'s result as a [`Change`], and applies it in
//! one transaction, so one Undo reverts it as Notepad++'s `SCI_BEGINUNDOACTION` group does.

use std::ffi::{CStr, CString, c_char};
use std::ops::Range;
use std::path::{Path, PathBuf};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

use editor::{Editor, MultiBufferOffset};
use gpui::{App, AppContext as _, ClipboardItem, Context, Entity, PromptLevel, Window};
use language::Capability;
use language::language_settings::LanguageSettings;
use workspace::Workspace;

use npp_core::char_class::{Class, WordChars, class_in};

use crate::autocomplete;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_EDIT_BEGINENDSELECT",
    "IDM_EDIT_BEGINENDSELECT_COLUMNMODE",
    "IDM_EDIT_COLUMNMODETIP",
    "IDM_EDIT_INS_TAB",
    "IDM_EDIT_RMV_TAB",
    "IDM_EDIT_JOIN_LINES",
    "IDM_EDIT_SPLIT_LINES",
    "IDM_EDIT_DUP_LINE",
    "IDM_EDIT_LINE_UP",
    "IDM_EDIT_LINE_DOWN",
    "IDM_EDIT_BLANKLINEABOVECURRENT",
    "IDM_EDIT_BLANKLINEBELOWCURRENT",
    "IDM_EDIT_REMOVE_ANY_DUP_LINES",
    "IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES",
    "IDM_EDIT_REMOVEEMPTYLINES",
    "IDM_EDIT_REMOVEEMPTYLINESWITHBLANK",
    "IDM_EDIT_SORTLINES_REVERSE_ORDER",
    "IDM_EDIT_SORTLINES_RANDOMLY",
    "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
    "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING",
    "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_ASCENDING",
    "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_DESCENDING",
    "IDM_EDIT_SORTLINES_LENGTH_ASCENDING",
    "IDM_EDIT_SORTLINES_LENGTH_DESCENDING",
    "IDM_EDIT_SORTLINES_INTEGER_ASCENDING",
    "IDM_EDIT_SORTLINES_INTEGER_DESCENDING",
    "IDM_EDIT_SORTLINES_DECIMALCOMMA_ASCENDING",
    "IDM_EDIT_SORTLINES_DECIMALCOMMA_DESCENDING",
    "IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING",
    "IDM_EDIT_SORTLINES_DECIMALDOT_DESCENDING",
    "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
    "IDM_EDIT_SORTLINES_LOCALE_DESCENDING",
    "IDM_EDIT_TRIMTRAILING",
    "IDM_EDIT_TRIMLINEHEAD",
    "IDM_EDIT_TRIM_BOTH",
    "IDM_EDIT_EOL2WS",
    "IDM_EDIT_TRIMALL",
    "IDM_EDIT_TAB2SW",
    "IDM_EDIT_SW2TAB_ALL",
    "IDM_EDIT_SW2TAB_LEADING",
    "IDM_EDIT_UPPERCASE",
    "IDM_EDIT_LOWERCASE",
    "IDM_EDIT_INVERTCASE",
    "IDM_EDIT_PROPERCASE_FORCE",
    "IDM_EDIT_PROPERCASE_BLEND",
    "IDM_EDIT_SENTENCECASE_FORCE",
    "IDM_EDIT_SENTENCECASE_BLEND",
    "IDM_EDIT_RANDOMCASE",
    "IDM_EDIT_REDACT_SELECTION",
    "IDM_EDIT_MULTISELECTALL",
    "IDM_EDIT_MULTISELECTALLMATCHCASE",
    "IDM_EDIT_MULTISELECTALLWHOLEWORD",
    "IDM_EDIT_MULTISELECTALLMATCHCASEWHOLEWORD",
    "IDM_EDIT_MULTISELECTNEXT",
    "IDM_EDIT_MULTISELECTNEXTMATCHCASE",
    "IDM_EDIT_MULTISELECTNEXTWHOLEWORD",
    "IDM_EDIT_MULTISELECTNEXTMATCHCASEWHOLEWORD",
    "IDM_EDIT_MULTISELECTSSKIP",
    "IDM_EDIT_SETREADONLYFORALLDOCS",
    "IDM_EDIT_CLEARREADONLYFORALLDOCS",
    "IDM_EDIT_INSERT_DATETIME_SHORT",
    "IDM_EDIT_INSERT_DATETIME_LONG",
    "IDM_EDIT_INSERT_DATETIME_CUSTOMIZED",
    "IDM_EDIT_AUTOCOMPLETE",
    "IDM_EDIT_FUNCCALLTIP",
    "IDM_EDIT_FUNCCALLTIP_PREVIOUS",
    "IDM_EDIT_FUNCCALLTIP_NEXT",
    "IDM_EDIT_CHAR_PANEL",
    "IDM_EDIT_CLIPBOARDHISTORY_PANEL",
];

/// The commands here whose handler reaches past the editor: clipboard, a URL, Finder (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_EDIT_CURRENTDIRTOCLIP",
    "IDM_EDIT_COPY_ALL_NAMES",
    "IDM_EDIT_COPY_ALL_PATHS",
    "IDM_EDIT_SEARCHONINTERNET",
    "IDM_EDIT_OPENSELECTEDFILEFOLDERINEXPLORER",
    "IDM_EDIT_OPENSELECTEDFILETOEDIT",
    "IDM_EDIT_PASTE_AS_HTML",
    "IDM_EDIT_PASTE_AS_RTF",
];

/// Performs `name`. Each is done when it returns, but a numeric sort that fails waits for its
/// prompt's answer.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    let mut answered = None;
    perform(name, workspace, window, cx, &mut answered);
    answered.unwrap_or_else(super::done)
}

fn perform(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
    answered: &mut Option<super::Done>,
) {
    use crate::panels::{char_panel::CharacterPanel, clipboard_history::ClipboardHistoryPanel};
    match name {
        // NppCommands.cpp:1096-1111
        "IDM_EDIT_CHAR_PANEL" => {
            return crate::panels::toggle::<CharacterPanel>(workspace, window, cx);
        }
        // NppCommands.cpp:1113-1128
        "IDM_EDIT_CLIPBOARDHISTORY_PANEL" => {
            return crate::panels::toggle::<ClipboardHistoryPanel>(workspace, window, cx);
        }
        "IDM_EDIT_COPY_ALL_NAMES" => return copy_all_names(workspace, false, cx),
        "IDM_EDIT_COPY_ALL_PATHS" => return copy_all_names(workspace, true, cx),
        "IDM_EDIT_SETREADONLYFORALLDOCS" => return set_read_only_for_all(workspace, true, cx),
        "IDM_EDIT_CLEARREADONLYFORALLDOCS" => return set_read_only_for_all(workspace, false, cx),
        "IDM_EDIT_COLUMNMODETIP" => return column_mode_tip(window, cx),
        _ => {}
    }
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    // Edit > Auto-Completion (`NppCommands.cpp:3874-3896`), on the active editor.
    match name {
        "IDM_EDIT_AUTOCOMPLETE" => {
            return editor.update(cx, |editor, cx| {
                autocomplete::function_completion(editor, window, cx)
            });
        }
        "IDM_EDIT_FUNCCALLTIP" => {
            return editor.update(cx, autocomplete::function_parameters_hint);
        }
        "IDM_EDIT_FUNCCALLTIP_PREVIOUS" => {
            return editor.update(cx, |editor, cx| {
                autocomplete::other_overload(editor, false, cx)
            });
        }
        "IDM_EDIT_FUNCCALLTIP_NEXT" => {
            return editor.update(cx, |editor, cx| {
                autocomplete::other_overload(editor, true, cx)
            });
        }
        _ => {}
    }
    let path = editor
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
        .and_then(|buffer| {
            let file = buffer.read(cx).file()?.as_local()?;
            Some(file.abs_path(cx))
        });
    if name == "IDM_EDIT_CURRENTDIRTOCLIP" {
        // NppCommands.cpp:1511: the full path without its file name; an untitled tab has none.
        if let Some(dir) = path.as_deref().and_then(Path::parent) {
            cx.write_to_clipboard(ClipboardItem::new_string(
                dir.to_string_lossy().into_owned(),
            ));
        }
        return;
    }
    let Some(doc) = Doc::read(&editor, cx) else {
        return;
    };
    if let Some((flags, each)) = multi_select_flags(name) {
        cx.set_global(flags);
        let multiple = !cx.has_global::<editor::NoMultipleSelection>();
        if let Some(change) = multi_select(&doc, flags, each, multiple) {
            apply(&editor, change, window, cx);
        }
        return;
    }
    let change = match name {
        "IDM_EDIT_BEGINENDSELECT" | "IDM_EDIT_BEGINENDSELECT_COLUMNMODE" => {
            let change = begin_or_end_select(
                &editor,
                &doc,
                name == "IDM_EDIT_BEGINENDSELECT_COLUMNMODE",
                cx,
            );
            // The started item is checked and its sibling disabled (NppCommands.cpp:929-932).
            crate::menus::refresh(cx);
            change
        }
        "IDM_EDIT_MULTISELECTSSKIP" => skip(
            &doc,
            cx.try_global::<MultiSelectFlags>()
                .copied()
                .unwrap_or_default(),
            !cx.has_global::<editor::NoMultipleSelection>(),
        ),
        name if name.starts_with("IDM_EDIT_SORTLINES_DECIMAL") => {
            let (change, failed) = sort(name, &doc, 0);
            if let Some(line) = failed {
                // NppCommands.cpp:1044-1055: the line, one-based in the document; the text stays.
                let (title, detail) = crate::localization::message(
                    cx,
                    "SortingError",
                    "Sorting Error",
                    "Unable to perform numeric sorting due to line $INT_REPLACE$.",
                    i64::try_from(line).unwrap_or(i64::MAX),
                    None,
                );
                let answer =
                    window.prompt(gpui::PromptLevel::Info, &title, Some(&detail), &["OK"], cx);
                *answered = Some(cx.background_executor().spawn(async move {
                    answer.await.ok();
                    Ok(())
                }));
            }
            change
        }
        name if name.starts_with("IDM_EDIT_SORTLINES_LOCALE") => {
            match locale_sort(&doc, name == "IDM_EDIT_SORTLINES_LOCALE_DESCENDING") {
                Ok(change) => change,
                Err(message) => {
                    // `SortLocaleMultiple` (NppCommands.cpp:1075-1080), a warning.
                    let (title, text) = crate::localization::message(
                        cx,
                        "SortLocaleMultiple",
                        "Sort not performed",
                        message,
                        0,
                        None,
                    );
                    let answer =
                        window.prompt(gpui::PromptLevel::Warning, &title, Some(&text), &["OK"], cx);
                    *answered = Some(cx.background_executor().spawn(async move {
                        answer.await.ok();
                        Ok(())
                    }));
                    None
                }
            }
        }
        // NppCommands.cpp:2104-2131: with an edge, `SCI_LINESSPLIT` at the last edge column
        // plus one (`npp_core::split::edge_width`); with EDGE_NONE at the text area's width, here
        // the columns Zed lays the editor's text out in, which its own soft wrap uses
        // (Z/editor/src/element.rs:8654). Zed knows them only once the editor has been laid out.
        "IDM_EDIT_SPLIT_LINES" => {
            let edge = cx
                .try_global::<crate::preferences::Preferences>()
                .and_then(|p| {
                    let background =
                        p.config.value("ScintillaPrimaryView", Some("isEdgeBgMode")) == Some("yes");
                    npp_core::split::edge_width(
                        &crate::preferences::edge_columns(&p.config),
                        background,
                    )
                });
            match edge.or_else(|| editor.read(cx).visible_column_count()) {
                Some(width) => {
                    // The lexer's styles, where the document has a Notepad++ lexer
                    // (PositionCache.cxx:373).
                    let (first, last) = doc.selection_lines();
                    let range = doc.start(first)..doc.end(last);
                    let buffer = editor.read(cx).buffer().read(cx).as_singleton();
                    let styles = buffer
                        .and_then(|buffer| crate::highlight::styles(&buffer, range, cx))
                        .unwrap_or_default();
                    split_lines(&doc, &styles, width)
                }
                None => None,
            }
        }
        "IDM_EDIT_REDACT_SELECTION" => redact(&doc, window.modifiers().shift),
        "IDM_EDIT_INSERT_DATETIME_SHORT" | "IDM_EDIT_INSERT_DATETIME_LONG" => {
            // NppCommands.cpp:182-194: `reverseDefaultOrder` puts the date first.
            let reverse = cx
                .try_global::<crate::preferences::Preferences>()
                .and_then(|p| {
                    p.config
                        .value("insertDateTime", Some("reverseDefaultOrder"))
                })
                == Some("yes");
            let long = name == "IDM_EDIT_INSERT_DATETIME_LONG";
            replace_selection(&doc, date_time(long, reverse, None))
        }
        "IDM_EDIT_INSERT_DATETIME_CUSTOMIZED" => {
            // NppCommands.cpp:205-220: config.xml's customizedFormat, in the region's names.
            let format = cx
                .try_global::<crate::preferences::Preferences>()
                .and_then(|p| p.config.value("insertDateTime", Some("customizedFormat")))
                .unwrap_or("yyyy-MM-dd HH:mm:ss")
                .to_string();
            replace_selection(&doc, custom_date_time(&format))
        }
        "IDM_EDIT_PASTE_AS_HTML" => {
            pasteboard_text("public.html").and_then(|text| replace_selection(&doc, text))
        }
        "IDM_EDIT_PASTE_AS_RTF" => {
            pasteboard_text("public.rtf").and_then(|text| replace_selection(&doc, text))
        }
        "IDM_EDIT_SEARCHONINTERNET" => return search_on_internet(&doc, workspace, cx),
        "IDM_EDIT_OPENSELECTEDFILEFOLDERINEXPLORER" => {
            return reveal_selected_path(&doc, path.as_deref(), window, cx);
        }
        "IDM_EDIT_OPENSELECTEDFILETOEDIT" => {
            return open_selected_path(&doc, path.as_deref(), window, cx);
        }
        _ => text_change(name, &doc),
    };
    if let Some(mut change) = change {
        // A command that sets no selection leaves each where Scintilla moves it.
        if change.sels.is_none() && !change.edits.is_empty() {
            change.sels = Some(in_creation_order(&moved_by(&doc.sels, &change.edits), &doc));
        }
        apply(&editor, change, window, cx);
        if name == "IDM_EDIT_BEGINENDSELECT_COLUMNMODE" {
            // Match Zed's native column-selection marker so macro Cancel preserves these
            // ranges too (selections_collection.rs:453). Ordinary aligned carets have no marker.
            editor.update(cx, |editor, cx| {
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.move_with(&mut |_, selection| {
                        selection.goal = language::SelectionGoal::HorizontalRange {
                            start: 0.0,
                            end: 0.0,
                        };
                    });
                });
            });
        }
    }
}

/// Column Mode... (NppCommands.cpp:1917-1931): Notepad++'s tip, with the ways Tessera has. Zed's
/// column selection is ⇧⌘-drag, or ⌥⇧-click from the selection (`Editor::columnar_selection_mode`,
/// `Z/editor/src/editor.rs:4219-4233`, with the default `multi_cursor_modifier`); Notepad++'s
/// second way, Alt+Shift+arrows, has no Tessera key (CMD-KEY-1 keeps macOS's ⌥⇧ arrows).
const COLUMN_MODE_TIP: &str = "There are 2 ways to switch to column-select mode:\n\n\
    1. (Keyboard and Mouse)  Hold Shift+Command while dragging, or Option+Shift-click to extend \
    the selection as a column\n\n\
    2. (Keyboard or Mouse)\n      Put caret at desired start of column block position, then\n       \
    execute \"Begin/End Select in Column Mode\" command;\n      Move caret to desired end of \
    column block position, then\n       execute \"Begin/End Select in Column Mode\" command again";

fn column_mode_tip(window: &mut Window, cx: &mut Context<Workspace>) {
    // `ColumnModeTip` (NppCommands.cpp:1919-1925): its title; the text stays Tessera's, since the
    // translations name Windows keys.
    let (title, _) = crate::localization::message(
        cx,
        "ColumnModeTip",
        "Column Mode Tip",
        COLUMN_MODE_TIP,
        0,
        None,
    );
    let answer = window.prompt(
        gpui::PromptLevel::Info,
        &title,
        Some(COLUMN_MODE_TIP),
        &["OK"],
        cx,
    );
    cx.background_executor().spawn(answer).detach();
}

/// Begin/End Select's start, per editor: the caret offset and whether the column command started
/// it (`ScintillaEditView::beginOrEndSelect`, ScintillaEditView.cpp:3025-3039). Notepad++ keeps
/// one start per view, whatever document it shows next; Tessera keeps one per editor, so switching
/// tabs never ends a selection begun in another document (deviation).
#[derive(Default)]
struct BeginSelect(std::collections::HashMap<gpui::EntityId, (usize, bool)>);

impl gpui::Global for BeginSelect {}

/// Whether Begin/End Select is started in `editor`, and by the column command.
pub(crate) fn begin_select_mode(editor: gpui::EntityId, cx: &gpui::App) -> Option<bool> {
    let started = cx.try_global::<BeginSelect>()?.0.get(&editor)?;
    Some(started.1)
}

/// The first press stores the caret; the second selects from it to the caret, as a stream or, for
/// the column command, a rectangle (`SCI_CHANGESELECTIONMODE`, then `SCI_SETSEL` or
/// `SCI_SETANCHOR`).
fn begin_or_end_select(
    editor: &Entity<Editor>,
    doc: &Doc,
    column: bool,
    cx: &mut Context<Workspace>,
) -> Option<Change> {
    let key = editor.entity_id();
    let caret = doc.sels.get(doc.main)?.1;
    let started = cx.default_global::<BeginSelect>().0.get(&key).copied();
    // Notepad++ disables the other variant while one is started (NppCommands.cpp:929-932); GPUI
    // still sends a disabled item's action, so that variant does nothing here.
    if started.is_some_and(|(_, started_column)| started_column != column) {
        return None;
    }
    cx.default_global::<BeginSelect>().0.remove(&key);
    let Some((begin, _)) = started else {
        cx.default_global::<BeginSelect>()
            .0
            .insert(key, (caret, column));
        return None;
    };
    // The stored offset may lie past the end or inside a character after later edits.
    let mut begin = begin.min(doc.text.len());
    while !doc.text.is_char_boundary(begin) {
        begin -= 1;
    }
    let sels = if column {
        rectangle_between(doc, begin, caret)
    } else {
        vec![(begin, caret)]
    };
    Some(Change {
        edits: Vec::new(),
        sels: Some(sels),
    })
}

/// A rectangle from `anchor` to `caret` as Zed holds one, a selection per line (the shape
/// `rectangle` reads back): on each line from the anchor's display column to the caret's, a tab
/// counting to its next stop; a line too short for a column gets the line's end. The caret's line
/// comes last, so its selection is the main one.
fn rectangle_between(doc: &Doc, anchor: usize, caret: usize) -> Vec<(usize, usize)> {
    let column =
        |pos: usize| npp_core::run::column(&doc.text[doc.start(doc.line_of(pos))..pos], doc.tab);
    let at = |line: usize, target: usize| {
        let (start, end) = (doc.start(line), doc.end(line));
        doc.text[start..end]
            .char_indices()
            .map(|(i, _)| start + i)
            .chain(std::iter::once(end))
            .find(|&pos| column(pos) >= target)
            .unwrap_or(end)
    };
    let (from, to) = (column(anchor), column(caret));
    let (first, last) = (doc.line_of(anchor), doc.line_of(caret));
    let lines: Vec<usize> = if first <= last {
        (first..=last).collect()
    } else {
        (last..=first).rev().collect()
    };
    lines
        .into_iter()
        .map(|line| (at(line, from), at(line, to)))
        .collect()
}

/// `sels` moved across `edits` (sorted, disjoint, in the old text's offsets) as Scintilla moves
/// them when each edit is made in turn as one target: a deletion, then an insertion
/// (`Editor::ReplaceTarget`, scintilla/src/Editor.cxx:5916-5962; `SelectionPosition` and
/// `SelectionRange::MoveForInsertDelete`, Selection.cxx:54-82, 131-143). An endpoint inside a
/// deletion goes to its start; an insertion moves the endpoints after it, and one at it only when
/// it starts a selection.
pub(super) fn moved_by(
    sels: &[(usize, usize)],
    edits: &[(Range<usize>, String)],
) -> Vec<(usize, usize)> {
    let mut sels = sels.to_vec();
    let mut delta = 0isize;
    for (range, text) in edits {
        let at = (range.start as isize + delta) as usize;
        for sel in &mut sels {
            let (anchor, caret) = *sel;
            let deleted = (
                move_for_delete(anchor, at, range.len()),
                move_for_delete(caret, at, range.len()),
            );
            *sel = move_for_insert(deleted, at, text.len());
        }
        delta += text.len() as isize - range.len() as isize;
    }
    sels
}

/// `text` with `edits` (sorted, disjoint, in its offsets) made.
fn edited(text: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut kept = 0;
    for (range, new) in edits {
        out.push_str(&text[kept..range.start]);
        out.push_str(new);
        kept = range.end;
    }
    out.push_str(&text[kept..]);
    out
}

/// `SCI_REPLACESEL`: `text` over the main selection, the caret after it.
fn replace_selection(doc: &Doc, text: String) -> Option<Change> {
    let (start, end) = doc.main_range();
    let caret = start + text.len();
    Some(Change {
        edits: vec![(start..end, text)],
        sels: Some(vec![(caret, caret)]),
    })
}

fn ns_string(text: &str) -> Option<Retained<AnyObject>> {
    let text = CString::new(text).ok()?;
    // SAFETY: a NUL-terminated UTF-8 string, copied by NSString.
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

fn rust_string(text: &AnyObject) -> String {
    // SAFETY: `text` is an NSString; UTF8String is valid while the autorelease pool lives.
    unsafe {
        let utf8: *const c_char = msg_send![text, UTF8String];
        if utf8.is_null() {
            return String::new();
        }
        CStr::from_ptr(utf8).to_string_lossy().into_owned()
    }
}

/// `Buffer::getTimeString` (`Buffer.cpp:633-651`): the date, a space, then the time, each in the
/// user's locale's default form (`GetDateFormat`/`GetTimeFormat` with no flags: the short date and
/// the time with seconds), here `NSDateFormatter`'s short date and medium time.
pub(super) fn file_time(time: std::time::SystemTime) -> String {
    const SHORT: usize = 1;
    const MEDIUM: usize = 2;
    let seconds = match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(since) => since.as_secs_f64(),
        Err(before) => -before.duration().as_secs_f64(),
    };
    autoreleasepool(|_| {
        // SAFETY: Foundation calls with the argument types their selectors declare.
        unsafe {
            let date: Retained<AnyObject> =
                msg_send![class!(NSDate), dateWithTimeIntervalSince1970: seconds];
            let format = |date_style: usize, time_style: usize| -> String {
                let formatter: Retained<AnyObject> = msg_send![class!(NSDateFormatter), new];
                let _: () = msg_send![&*formatter, setDateStyle: date_style];
                let _: () = msg_send![&*formatter, setTimeStyle: time_style];
                let text: Retained<AnyObject> = msg_send![&*formatter, stringFromDate: &*date];
                rust_string(&text)
            };
            format!("{} {}", format(SHORT, 0), format(0, MEDIUM))
        }
    })
}

/// `commafyInt` (`Common.cpp:72-78`): `n` with the user's locale's digit grouping.
pub(super) fn commafy(n: usize) -> String {
    const DECIMAL: usize = 1;
    autoreleasepool(|_| {
        // SAFETY: Foundation calls with the argument types their selectors declare.
        unsafe {
            let number: Retained<AnyObject> =
                msg_send![class!(NSNumber), numberWithUnsignedLongLong: n as u64];
            let text: Retained<AnyObject> = msg_send![
                class!(NSNumberFormatter),
                localizedStringFromNumber: &*number,
                numberStyle: DECIMAL
            ];
            rust_string(&text)
        }
    })
}

/// The user's region format, macOS's counterpart of Windows' `LOCALE_NAME_USER_DEFAULT`, which
/// Notepad++ formats dates in (NppCommands.cpp:168-204) whatever its interface language. It is
/// the `AppleLocale` default (System Settings > Language & Region > Region), not
/// `NSLocale.currentLocale`: in a bundle localized only in English that is `en_<region>`, so a
/// pt_BR user got "16/11/26" where Windows writes "16/11/2026".
fn region_format_locale() -> Option<String> {
    autoreleasepool(|_| {
        let key = ns_string("AppleLocale")?;
        // SAFETY: Foundation calls with the argument types their selectors declare.
        unsafe {
            let defaults: Retained<AnyObject> =
                msg_send![class!(NSUserDefaults), standardUserDefaults];
            let value: Option<Retained<AnyObject>> = msg_send![&*defaults, stringForKey: &*key];
            value
                .map(|value| rust_string(&value))
                .filter(|id| !id.is_empty())
        }
    })
}

/// IDM_EDIT_INSERT_DATETIME_SHORT and _LONG (NppCommands.cpp:168): the time without seconds, a
/// space, then the short or long date, in the user's region format ([`region_format_locale`];
/// Notepad++'s default order, time first; `reverse`, date first). macOS's `NSDateFormatter` styles stand for Windows'
/// `GetTimeFormatEx` / `GetDateFormatEx`. `fixed` (seconds since 1970 in UTC, a locale) is for
/// tests.
fn date_time(long: bool, reverse: bool, fixed: Option<(f64, &str)>) -> String {
    let region = fixed.is_none().then(region_format_locale).flatten();
    let locale = fixed.map(|(_, locale)| locale).or(region.as_deref());
    const SHORT: usize = 1;
    const LONG: usize = 3;
    autoreleasepool(|_| {
        // SAFETY: Foundation calls with the argument types their selectors declare.
        unsafe {
            let date: Retained<AnyObject> = match fixed {
                Some((seconds, _)) => {
                    msg_send![class!(NSDate), dateWithTimeIntervalSince1970: seconds]
                }
                None => msg_send![class!(NSDate), date],
            };
            let format = |date_style, time_style| {
                styled_date(&date, date_style, time_style, locale, fixed.is_some())
            };
            let time = format(0, SHORT);
            let day = format(if long { LONG } else { SHORT }, 0);
            if reverse {
                format!("{day} {time}")
            } else {
                format!("{time} {day}")
            }
        }
    })
}

/// `date` in `NSDateFormatter`'s date and time styles (0 none, 1 short, 3 full), in `locale`
/// (the current one without), in UTC with `utc`.
///
/// # Safety
///
/// Main thread, inside an autorelease pool; `date` is an `NSDate`.
unsafe fn styled_date(
    date: &AnyObject,
    date_style: usize,
    time_style: usize,
    locale: Option<&str>,
    utc: bool,
) -> String {
    // SAFETY: Foundation calls with the argument types their selectors declare.
    unsafe {
        let formatter: Retained<AnyObject> = msg_send![class!(NSDateFormatter), new];
        let _: () = msg_send![&*formatter, setDateStyle: date_style];
        let _: () = msg_send![&*formatter, setTimeStyle: time_style];
        if let Some(id) = locale.and_then(ns_string) {
            let locale: Retained<AnyObject> =
                msg_send![class!(NSLocale), localeWithLocaleIdentifier: &*id];
            let _: () = msg_send![&*formatter, setLocale: &*locale];
        }
        if utc {
            let utc: Retained<AnyObject> =
                msg_send![class!(NSTimeZone), timeZoneForSecondsFromGMT: 0isize];
            let _: () = msg_send![&*formatter, setTimeZone: &*utc];
        }
        let text: Retained<AnyObject> = msg_send![&*formatter, stringFromDate: date];
        rust_string(&text)
    }
}

/// What the print header and footer's `$(SHORT_DATE)`, `$(LONG_DATE)` and `$(TIME)` stand for
/// now, in the user's region format (`Printer.cpp:254-258`, FILE-PRINT-2): the short and full
/// date styles and the short time style, as for Insert Date Time.
pub(super) fn print_moment() -> npp_core::print::Moment {
    let region = region_format_locale();
    autoreleasepool(|_| {
        // SAFETY: Foundation calls with the argument types their selectors declare.
        unsafe {
            let date: Retained<AnyObject> = msg_send![class!(NSDate), date];
            let format = |date_style, time_style| {
                styled_date(&date, date_style, time_style, region.as_deref(), false)
            };
            npp_core::print::Moment {
                short_date: format(1, 0),
                long_date: format(3, 0),
                time: format(0, 1),
            }
        }
    })
}

/// `getDateTimeStrFrom` (EDIT-DATE-1) at the local time now, with the month, day, AM/PM and era
/// names of the user's region format ([`region_format_locale`]), as Windows' `GetDateFormatEx`
/// takes them from `LOCALE_NAME_USER_DEFAULT`.
fn custom_date_time(format: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as libc::time_t);
    // SAFETY: localtime_r fills the zeroed tm from a valid time_t.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    };
    let moment = npp_core::date_time::Moment {
        year: tm.tm_year + 1900,
        month: (tm.tm_mon + 1) as u32,
        day: tm.tm_mday as u32,
        weekday: tm.tm_wday as u32,
        hour: tm.tm_hour as u32,
        minute: tm.tm_min as u32,
        second: tm.tm_sec as u32,
    };
    npp_core::date_time::format(
        format,
        &moment,
        &locale_names(region_format_locale().as_deref()),
    )
}

/// `NSDateFormatter`'s symbols in `locale` (the current one without), English where one is
/// missing.
fn locale_names(locale: Option<&str>) -> npp_core::date_time::Names {
    let fallback = npp_core::date_time::Names {
        months: [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ]
        .map(String::from),
        short_months: [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ]
        .map(String::from),
        days: [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ]
        .map(String::from),
        short_days: ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].map(String::from),
        am: "AM".into(),
        pm: "PM".into(),
        era: "A.D.".into(),
    };
    autoreleasepool(|_| {
        // SAFETY: Foundation calls with the argument types their selectors declare.
        unsafe {
            let formatter: Retained<AnyObject> = msg_send![class!(NSDateFormatter), new];
            if let Some(id) = locale.and_then(ns_string) {
                let locale: Retained<AnyObject> =
                    msg_send![class!(NSLocale), localeWithLocaleIdentifier: &*id];
                let _: () = msg_send![&*formatter, setLocale: &*locale];
            }
            let list = |array: Option<Retained<AnyObject>>| -> Vec<String> {
                let Some(array) = array else {
                    return Vec::new();
                };
                let count: usize = msg_send![&*array, count];
                (0..count)
                    .map(|i| {
                        let item: Retained<AnyObject> = msg_send![&*array, objectAtIndex: i];
                        rust_string(&item)
                    })
                    .collect()
            };
            let one = |text: Option<Retained<AnyObject>>, or: &str| {
                text.map(|text| rust_string(&text))
                    .unwrap_or_else(|| or.to_string())
            };
            let mut names = fallback.clone();
            if let Ok(months) = list(msg_send![&*formatter, monthSymbols]).try_into() {
                names.months = months;
            }
            if let Ok(months) = list(msg_send![&*formatter, shortMonthSymbols]).try_into() {
                names.short_months = months;
            }
            if let Ok(days) = list(msg_send![&*formatter, weekdaySymbols]).try_into() {
                names.days = days;
            }
            if let Ok(days) = list(msg_send![&*formatter, shortWeekdaySymbols]).try_into() {
                names.short_days = days;
            }
            names.am = one(msg_send![&*formatter, AMSymbol], "AM");
            names.pm = one(msg_send![&*formatter, PMSymbol], "PM");
            if let Some(era) = list(msg_send![&*formatter, eraSymbols]).get(1) {
                names.era = era.clone();
            }
            names
        }
    })
}

#[cfg(test)]
thread_local! {
    /// A private pasteboard's name the paste tests read instead of the general one.
    static TEST_PASTEBOARD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// IDM_EDIT_PASTE_AS_HTML and IDM_EDIT_PASTE_AS_RTF (NppCommands.cpp:895): the clipboard's HTML or
/// RTF content as raw text (Windows' "HTML Format" and "Rich Text Format" are macOS's
/// `public.html` and `public.rtf`); nothing when the clipboard has none.
fn pasteboard_text(kind: &str) -> Option<String> {
    autoreleasepool(|_| {
        // SAFETY: AppKit pasteboard calls with the argument types their selectors declare; the
        // data's bytes are copied before the pool drains.
        unsafe {
            #[cfg(test)]
            let name = TEST_PASTEBOARD.with(|name| name.borrow().clone());
            #[cfg(not(test))]
            let name: Option<String> = None;
            let pasteboard: Option<Retained<AnyObject>> = match name {
                Some(name) => {
                    msg_send![class!(NSPasteboard), pasteboardWithName: &*ns_string(&name)?]
                }
                None => msg_send![class!(NSPasteboard), generalPasteboard],
            };
            let data: Option<Retained<AnyObject>> =
                msg_send![&*pasteboard?, dataForType: &*ns_string(kind)?];
            let data = data?;
            let length: usize = msg_send![&*data, length];
            let bytes: *const std::ffi::c_void = msg_send![&*data, bytes];
            if bytes.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(bytes.cast::<u8>(), length);
            Some(String::from_utf8_lossy(bytes).into_owned())
        }
    })
}

/// IDM_EDIT_COPY_ALL_NAMES and IDM_EDIT_COPY_ALL_PATHS (NppCommands.cpp:1532, `buf2Clipboard` in
/// MISC/Common/Common.cpp:1061): every open document once, in tab order, its file name or full
/// path (an untitled tab's name for both), each followed by CRLF.
fn copy_all_names(workspace: &Workspace, full_path: bool, cx: &mut Context<Workspace>) {
    let mut seen = std::collections::HashSet::new();
    let mut text = String::new();
    for pane in workspace.panes() {
        for item in pane.read(cx).items() {
            let Some(editor) = item.act_as::<Editor>(cx) else {
                continue;
            };
            let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                continue;
            };
            if !seen.insert(buffer.entity_id()) {
                continue;
            }
            let path = buffer
                .read(cx)
                .file()
                .and_then(|file| file.as_local())
                .map(|file| file.abs_path(cx));
            let name = match &path {
                Some(path) if full_path => path.to_string_lossy().into_owned(),
                Some(path) => path
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
                None => item.tab_content_text(0, cx).to_string(),
            };
            text.push_str(&name);
            if !text.is_empty() && !text.ends_with("\r\n") {
                text.push_str("\r\n");
            }
        }
    }
    if !text.is_empty() {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

/// IDM_EDIT_SETREADONLYFORALLDOCS and IDM_EDIT_CLEARREADONLYFORALLDOCS (NppCommands.cpp:2289,
/// `changeReadOnlyUserModeForAllOpenedTabs`, Notepad_plus.cpp:9558): every open document's user
/// read-only flag, Zed's `Capability::Read` (what Toggle Read-Only sets). A file the system makes
/// read-only (`Capability::ReadOnly`) is left as it is.
fn set_read_only_for_all(workspace: &Workspace, read_only: bool, cx: &mut Context<Workspace>) {
    let buffers: Vec<_> = workspace
        .panes()
        .iter()
        .flat_map(|pane| pane.read(cx).items().cloned().collect::<Vec<_>>())
        .filter_map(|item| item.act_as::<Editor>(cx))
        .filter_map(|editor| editor.read(cx).buffer().read(cx).as_singleton())
        .collect();
    let (from, to) = if read_only {
        (Capability::ReadWrite, Capability::Read)
    } else {
        (Capability::Read, Capability::ReadWrite)
    };
    for buffer in buffers {
        buffer.update(cx, |buffer, cx| {
            if buffer.capability() == from {
                buffer.set_capability(to, cx);
            }
        });
    }
}

/// `NPPM_GETCURRENTWORD` (NppBigSwitch.cpp:1108): the selected text, or the word at the caret.
fn current_word(doc: &Doc) -> &str {
    let (mut start, mut end) = doc.main_range();
    if start == end {
        (start, end) = word_at(&doc.text, doc.main().1, doc.words);
    }
    &doc.text[start..end]
}

/// What Run's variables read from the active editor (RUN-EXEC-1, `NppBigSwitch.cpp:1071-1243`),
/// all but `app_path`. The text keeps the document's line ending, as Scintilla's does.
pub(super) fn run_values(
    workspace: &Workspace,
    cx: &mut Context<Workspace>,
) -> npp_core::run::Values {
    let mut values = npp_core::run::Values::default();
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return values;
    };
    let buffer = editor.read(cx).buffer().read(cx).as_singleton();
    let eol = buffer
        .as_ref()
        .map_or("\n", |buffer| super::document_eol(buffer, cx));
    values.path = buffer
        .as_ref()
        .and_then(|buffer| {
            let file = buffer.read(cx).file()?.as_local()?;
            Some(file.abs_path(cx).to_string_lossy().into_owned())
        })
        .or_else(|| {
            let item = workspace.active_item(cx)?;
            Some(item.tab_content_text(0, cx).to_string())
        })
        .unwrap_or_default();
    let Some(doc) = Doc::read(&editor, cx) else {
        return values;
    };
    values.word = current_word(&doc).replace('\n', eol);
    let caret = doc.main().1;
    values.line = doc.line_of(caret);
    let start = doc.start(values.line);
    values.column = npp_core::run::column(&doc.text[start..caret], doc.tab);
    let end = doc
        .starts
        .get(values.line + 1)
        .copied()
        .unwrap_or(doc.text.len());
    values.line_text = doc.text[start..end].replace('\n', eol);
    values
}

/// IDM_EDIT_SEARCHONINTERNET (NppCommands.cpp:845-885): config.xml's search engine
/// (`npp_core::preferences::search_engine_url`) with the Run variables filled in, the current word
/// URL-encoded, opened on the user's click. One selection only.
fn search_on_internet(doc: &Doc, workspace: &Workspace, cx: &mut Context<Workspace>) {
    if doc.sels.len() != 1 {
        return;
    }
    let (choice, custom) = cx
        .try_global::<crate::preferences::Preferences>()
        .map(|preferences| {
            let value = |attr| {
                preferences
                    .config
                    .value("searchEngine", Some(attr))
                    .unwrap_or_default()
                    .to_owned()
            };
            (value("searchEngineChoice"), value("searchEngineCustom"))
        })
        .unwrap_or_default();
    let url = npp_core::preferences::search_engine_url(&choice, &custom);
    let values = run_values(workspace, cx);
    let word = urlencoding::encode(current_word(doc)).into_owned();
    let url = npp_core::run::expand_vars(&url, usize::MAX, |var| match var {
        npp_core::run::Var::CurrentWord => word.clone(),
        var => values.get(var),
    });
    cx.open_url(&url);
}

/// `NPPM_GETFILENAMEATCURSOR` (NppBigSwitch.cpp:1150): the current word; when it holds no slash,
/// the run around the caret between Notepad++'s file-name delimiters. A collapsed selection is
/// first expanded to the word, which leaves the caret at its end
/// (`getSelectedTextToWChar`, `ScintillaEditView.cpp:2868-2872`), and the run is scanned from
/// there.
fn file_name_at_cursor(doc: &Doc) -> String {
    let word = current_word(doc);
    if word.contains(['/', '\\']) {
        return word.to_string();
    }
    let (start, end) = doc.main_range();
    let caret = if start == end {
        word_at(&doc.text, doc.main().1, doc.words).1
    } else {
        doc.main().1
    };
    let line_number = doc.line_of(caret);
    let line: Vec<char> = doc.line(line_number).chars().collect();
    let at = |i: usize| line.get(i).copied().unwrap_or('\0');
    let column = doc.text[doc.start(line_number)..caret].chars().count();
    let mut start = column;
    while start > 0 && !" \t[(\"<>".contains(at(start)) {
        start -= 1;
    }
    if " \t[(\"<>".contains(at(start)) && at(start) != '\0' {
        start += 1;
    }
    let mut end = column;
    while end < line.len() && !" \t:()[]<>\"".contains(at(end)) {
        end += 1;
    }
    line.get(start..end.max(start))
        .map_or_else(String::new, |chars| chars.iter().collect())
}

/// IDM_EDIT_OPENSELECTEDFILEFOLDERINEXPLORER (NppCommands.cpp:761): the file name at the cursor,
/// taken relative to the document's folder when it does not exist as it is, shown in Finder
/// (windows-mapping: Explorer is Finder). A path that does not exist is said so.
fn reveal_selected_path(
    doc: &Doc,
    document: Option<&Path>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if doc.sels.len() != 1 {
        return;
    }
    let name = file_name_at_cursor(doc);
    if name.is_empty() {
        return warn_missing_path(window, cx);
    }
    let document = document.map(Path::to_path_buf);
    let executor = cx.background_executor().clone();
    cx.spawn_in(window, async move |_, cx| {
        let target = executor
            .spawn(async move { resolve(&name, document.as_deref(), Want::Any) })
            .await;
        let _ = cx.update(|window, cx| match target {
            Some(path) => cx.reveal_path(&path),
            None => warn_missing_path(window, cx),
        });
    })
    .detach();
}

/// IDM_EDIT_OPENSELECTEDFILETOEDIT (`NppCommands.cpp:762-846`): the file name at the cursor,
/// taken relative to the document's folder when it does not exist as it is, opened as a document.
/// Notepad++ launches a second instance with the file (`:836-843`); Tessera opens it in the window
/// it has. A path that is not an existing file is said so (`doesFileExist`, `:824-833`): a folder
/// is refused here, though Explorer's sibling command opens it (`doesPathExist`, `:806-812`).
fn open_selected_path(
    doc: &Doc,
    document: Option<&Path>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if doc.sels.len() != 1 {
        return;
    }
    let name = file_name_at_cursor(doc);
    if name.is_empty() {
        return warn_missing_path(window, cx);
    }
    let document = document.map(Path::to_path_buf);
    let executor = cx.background_executor().clone();
    cx.spawn_in(window, async move |workspace, cx| {
        let target = executor
            .spawn(async move { resolve(&name, document.as_deref(), Want::File) })
            .await;
        let _ = workspace.update_in(cx, |workspace, window, cx| match target {
            Some(path) => {
                workspace
                    .open_abs_path(path, Default::default(), window, cx)
                    .detach();
            }
            None => warn_missing_path(window, cx),
        });
    })
    .detach();
}

/// `FilePathNotFoundWarning` (`NppCommands.cpp:806-812, 824-833`), title and text as Notepad++
/// shows them.
fn warn_missing_path(window: &mut Window, cx: &mut App) {
    let (title, text) = crate::localization::message(
        cx,
        "FilePathNotFoundWarning",
        "Open Path",
        "The path you're trying to open doesn't exist.",
        0,
        None,
    );
    let answer = window.prompt(PromptLevel::Info, &title, Some(&text), &["OK"], cx);
    cx.background_spawn(answer).detach();
}

/// What a resolved path must be: Open File opens a document, so only a file; Open Containing
/// Folder shows a path, so a file or a folder (`doesFileExist` against `doesPathExist`,
/// `NppCommands.cpp:806-833`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    Any,
    File,
}

impl Want {
    fn holds(self, path: &Path) -> bool {
        match self {
            Self::Any => path.exists(),
            Self::File => path.is_file(),
        }
    }
}

/// The path `name` names (`NppCommands.cpp:775-800`): its `%VAR%`s expanded, as Notepad++ expands
/// environment strings for the first probe, else the same text in the document's folder, made
/// absolute before it is opened. The file system is asked here, off the UI thread, so a volume
/// that does not answer leaves the editor responsive.
fn resolve(name: &str, document: Option<&Path>, want: Want) -> Option<PathBuf> {
    let expanded = npp_core::doc::expand_environment(name, |variable| std::env::var(variable).ok());
    let first = PathBuf::from(&expanded);
    let found = if first.exists() {
        first
    } else {
        let joined = document.and_then(Path::parent)?.join(name);
        if !joined.exists() {
            return None;
        }
        joined
    };
    if !want.holds(&found) {
        return None;
    }
    std::path::absolute(found).ok()
}

/// The active document as a text command sees it.
struct Doc {
    text: String,
    /// Each selection as (anchor, caret) byte offsets, in document order.
    sels: Vec<(usize, usize)>,
    /// The main selection (Zed's newest), the one `SCI_GETSELECTIONSTART` reads.
    main: usize,
    /// `sels`' indices in creation order (Zed's ids, allocated in order,
    /// selections_collection.rs:683), the order Scintilla keeps them in (Selection.cxx:490);
    /// the main one is last.
    order: Vec<usize>,
    /// The start offset of each line.
    starts: Vec<usize>,
    /// Zed's tab width for the buffer, Notepad++'s `SCI_GETTABWIDTH`.
    tab: usize,
    /// Zed's `hard_tabs`, Notepad++'s `SCI_GETUSETABS`.
    hard_tabs: bool,
    /// The view's word characters (`wordCharList`, `ScintillaEditView::setWordChars`).
    words: WordChars,
}

/// A command's edits, in the document's offsets, and the selections afterwards, in the new text's
/// offsets, when Notepad++ sets them, in creation order: Zed gives each a fresh id in that order
/// (selections_collection.rs:948), so the next command sees the same order, and the last becomes
/// the main one (the newest, :301). A command that keeps several lists them with
/// [`in_creation_order`].
#[derive(Default)]
struct Change {
    edits: Vec<(Range<usize>, String)>,
    sels: Option<Vec<(usize, usize)>>,
}

/// `sels`, one per selection of `doc` in document order, listed in creation order, so each
/// keeps its place and the main one stays last (Scintilla keeps `mainRange`, Selection.cxx:449).
fn in_creation_order(sels: &[(usize, usize)], doc: &Doc) -> Vec<(usize, usize)> {
    doc.order.iter().map(|&i| sels[i]).collect()
}

impl Doc {
    fn new(text: String, sels: Vec<(usize, usize)>, main: usize, tab: usize) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let mut order: Vec<usize> = (0..sels.len()).filter(|&i| i != main).collect();
        order.extend((main < sels.len()).then_some(main));
        Self {
            text,
            sels,
            main,
            order,
            starts,
            tab: tab.max(1),
            hard_tabs: false,
            words: WordChars::default(),
        }
    }

    fn read(editor: &Entity<Editor>, cx: &mut App) -> Option<Self> {
        editor.update(cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton()?;
            let settings = LanguageSettings::for_buffer(buffer.read(cx), cx);
            let text = buffer.read(cx).text();
            let snapshot = editor.display_snapshot(cx);
            let newest = editor.selections.newest_anchor().id;
            let all = editor.selections.all::<MultiBufferOffset>(&snapshot);
            let main = all.iter().position(|s| s.id == newest).unwrap_or(0);
            let sels = all
                .iter()
                .map(|s| {
                    let (start, end) = (s.start.0, s.end.0);
                    if s.reversed {
                        (end, start)
                    } else {
                        (start, end)
                    }
                })
                .collect();
            let mut doc = Self::new(text, sels, main, settings.tab_size.get() as usize);
            doc.order = (0..all.len()).collect();
            doc.order.sort_by_key(|&i| all[i].id);
            doc.hard_tabs = settings.hard_tabs;
            doc.words = crate::preferences::word_chars(cx);
            Some(doc)
        })
    }

    fn main(&self) -> (usize, usize) {
        self.sels[self.main]
    }

    /// `SCI_GETSELECTIONSTART` and `SCI_GETSELECTIONEND`.
    fn main_range(&self) -> (usize, usize) {
        let (anchor, caret) = self.main();
        (anchor.min(caret), anchor.max(caret))
    }

    fn last_line(&self) -> usize {
        self.starts.len() - 1
    }

    /// `SCI_LINEFROMPOSITION`.
    fn line_of(&self, pos: usize) -> usize {
        self.starts.partition_point(|&start| start <= pos) - 1
    }

    /// `SCI_POSITIONFROMLINE`.
    fn start(&self, line: usize) -> usize {
        self.starts[line]
    }

    /// `SCI_GETLINEENDPOSITION`: the line's end before its EOL.
    fn end(&self, line: usize) -> usize {
        self.starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next - 1)
    }

    fn line(&self, line: usize) -> &str {
        &self.text[self.start(line)..self.end(line)]
    }

    /// `ScintillaEditView::getSelectionLinesRange` (ScintillaEditView.cpp:3644) for the main
    /// selection: a selection ending at a line's start does not take that line.
    fn selection_lines(&self) -> (usize, usize) {
        let (start, end) = self.main_range();
        let (first, mut last) = (self.line_of(start), self.line_of(end));
        if first != last && self.start(last) == end {
            last -= 1;
        }
        (first, last)
    }
}

fn apply(editor: &Entity<Editor>, change: Change, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        // A read-only document refuses edits, not selections (Multi-select still selects).
        if !change.edits.is_empty() && editor.read_only(cx) {
            return;
        }
        let buffer = editor.buffer().clone();
        // Notepad++'s undo group is the command alone, never merged with typing around it.
        buffer.update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
        editor.transact(window, cx, |editor, window, cx| {
            let edits = change.edits.into_iter().map(|(range, text)| {
                (
                    MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                    text,
                )
            });
            editor
                .buffer()
                .update(cx, |buffer, cx| buffer.edit(edits, None, cx));
            if let Some(sels) = change.sels {
                let sels = merge_overlapping(sels);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges(
                        sels.into_iter().map(|(anchor, caret)| {
                            MultiBufferOffset(anchor)..MultiBufferOffset(caret)
                        }),
                    )
                });
            }
        });
        buffer.update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
    });
}

/// Selections in creation order, with those that overlap merged as Zed would merge them
/// (`should_merge`, selections_collection.rs:1398), but each merged range taking the place of its
/// latest member, so a range holding the main selection stays main; Zed itself keeps the earlier
/// range's id (:888). The merged range keeps the direction of its latest member.
///
/// A recorded difference, not parity: Scintilla keeps overlapping selections separate
/// (`Editor::Indent`, Editor.cxx:4259, keeps `mainRange`, Selection.cxx:449), and Zed cannot hold
/// them, so this is the nearest Zed allows (docs/specs/command-wave/map.md, the indent rows).
fn merge_overlapping(sels: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    // (start, end, reversed, place in creation order), by position.
    let mut ranges: Vec<(usize, usize, bool, usize)> = sels
        .into_iter()
        .enumerate()
        .map(|(place, (anchor, caret))| {
            (anchor.min(caret), anchor.max(caret), caret < anchor, place)
        })
        .collect();
    ranges.sort_by_key(|range| range.0);
    let mut merged: Vec<(usize, usize, bool, usize)> = Vec::with_capacity(ranges.len());
    for range in ranges {
        let Some(last) = merged.last_mut() else {
            merged.push(range);
            continue;
        };
        let (a_start, a_end, b_start, b_end) = (last.0, last.1, range.0, range.1);
        let cursor_at_boundary = (a_start == a_end && (a_start == b_start || a_end == b_end))
            || (b_start == b_end && (b_start == a_start || b_end == a_end));
        if b_start < a_end || a_start == b_start || cursor_at_boundary {
            last.1 = a_end.max(b_end);
            if range.3 > last.3 {
                (last.2, last.3) = (range.2, range.3);
            }
        } else {
            merged.push(range);
        }
    }
    merged.sort_by_key(|range| range.3);
    merged
        .into_iter()
        .map(|(start, end, reversed, _)| if reversed { (end, start) } else { (start, end) })
        .collect()
}

fn text_change(name: &str, doc: &Doc) -> Option<Change> {
    match name {
        "IDM_EDIT_INS_TAB" => increase_indent(doc),
        "IDM_EDIT_RMV_TAB" => decrease_indent(doc),
        "IDM_EDIT_JOIN_LINES" => join_lines(doc),
        "IDM_EDIT_DUP_LINE" => duplicate_line(doc),
        "IDM_EDIT_LINE_UP" => move_lines(doc, false),
        "IDM_EDIT_LINE_DOWN" => move_lines(doc, true),
        "IDM_EDIT_BLANKLINEABOVECURRENT" => blank_line(doc, true),
        "IDM_EDIT_BLANKLINEBELOWCURRENT" => blank_line(doc, false),
        "IDM_EDIT_REMOVE_ANY_DUP_LINES" => remove_any_duplicates(doc),
        "IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES" => remove_consecutive_duplicates(doc),
        "IDM_EDIT_REMOVEEMPTYLINES" => remove_empty_lines(doc, false),
        "IDM_EDIT_REMOVEEMPTYLINESWITHBLANK" => remove_empty_lines(doc, true),
        "IDM_EDIT_TRIMTRAILING" => trim(doc, Trim::Tail),
        "IDM_EDIT_TRIMLINEHEAD" => trim(doc, Trim::Head),
        "IDM_EDIT_TRIM_BOTH" => trim(doc, Trim::Both),
        "IDM_EDIT_EOL2WS" => eol_to_space(doc),
        "IDM_EDIT_TRIMALL" => trim_all(doc),
        "IDM_EDIT_TAB2SW" => convert_blanks(doc, Blanks::TabsToSpaces),
        "IDM_EDIT_SW2TAB_ALL" => convert_blanks(doc, Blanks::SpacesToTabs),
        "IDM_EDIT_SW2TAB_LEADING" => convert_blanks(doc, Blanks::LeadingSpacesToTabs),
        "IDM_EDIT_UPPERCASE" => convert_case(doc, Case::Upper),
        "IDM_EDIT_LOWERCASE" => convert_case(doc, Case::Lower),
        "IDM_EDIT_INVERTCASE" => convert_case(doc, Case::Invert),
        "IDM_EDIT_PROPERCASE_FORCE" => convert_case(doc, Case::ProperForce),
        "IDM_EDIT_PROPERCASE_BLEND" => convert_case(doc, Case::ProperBlend),
        "IDM_EDIT_SENTENCECASE_FORCE" => convert_case(doc, Case::SentenceForce),
        "IDM_EDIT_SENTENCECASE_BLEND" => convert_case(doc, Case::SentenceBlend),
        "IDM_EDIT_RANDOMCASE" => convert_case(doc, Case::Random),
        // Notepad++ seeds Sort Randomly with the time (Sorters.h:651); Tessera with random bits.
        _ => sort(name, doc, random_bits()()).0,
    }
}

/// The word around `pos` (`Document::ExtendWordSelect` with only word characters).
fn word_at(text: &str, pos: usize, words: WordChars) -> (usize, usize) {
    let is_word = |c: char| class_in(c, words) == Class::Word;
    let start = text[..pos]
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_word(c))
        .last()
        .map_or(pos, |(i, _)| i);
    let end = text[pos..]
        .char_indices()
        .find(|&(_, c)| !is_word(c))
        .map_or(text.len(), |(i, _)| pos + i);
    (start, end)
}

/// `Document::IsWordAt` (scintilla/src/Document.cxx:2282): `IsWordStartAt` and `IsWordEndAt`
/// (:2248, :2265), each an edge from a word or punctuation character to another class, the
/// document's ends counting as a space.
fn is_word_at(text: &str, start: usize, end: usize, words: WordChars) -> bool {
    let char_class = |c| class_in(c, words);
    let edge = |inside: Class, outside: Class| {
        inside != outside && matches!(inside, Class::Word | Class::Punctuation)
    };
    let after = |pos: usize| text[pos..].chars().next().map(char_class);
    let before = |pos: usize| text[..pos].chars().next_back().map(char_class);
    let word_start = after(start).is_some_and(|at| edge(at, before(start).unwrap_or(Class::Space)));
    let word_end = before(end).is_some_and(|prev| edge(prev, after(end).unwrap_or(Class::Space)));
    start < end && word_start && word_end
}

/// `Document::FindText` for a plain string (scintilla/src/Document.cxx): the first match in
/// `from..to`, its byte range. Without Match Case the needle is folded whole and the document
/// character by character, each folded character matching the needle's next bytes, and the match
/// ends where the folded needle does (Document.cxx:2428-2478), so `Straße` matches `STRASSE`.
fn find_text(
    text: &str,
    needle: &str,
    from: usize,
    to: usize,
    match_case: bool,
    whole_word: bool,
    words: WordChars,
) -> Option<(usize, usize)> {
    // Scintilla's fold (`CaseFolderUnicode::Fold`), npp_core's port of `CaseConvert.cxx`.
    let push_folded = |c: char, out: &mut String| match npp_core::search::folded(c) {
        Some(fold) => out.push_str(fold),
        None => out.push(c),
    };
    let needle = if match_case {
        needle.to_string()
    } else {
        let mut folded = String::with_capacity(needle.len());
        needle.chars().for_each(|c| push_folded(c, &mut folded));
        folded
    };
    let mut folded = String::new();
    text[from..to].char_indices().find_map(|(i, _)| {
        let start = from + i;
        let mut rest = needle.as_str();
        let mut end = start;
        for (at, c) in text[start..to].char_indices() {
            if rest.is_empty() {
                break;
            }
            folded.clear();
            if match_case {
                folded.push(c);
            } else {
                push_folded(c, &mut folded);
            }
            rest = rest.strip_prefix(folded.as_str())?;
            end = start + at + c.len_utf8();
        }
        (rest.is_empty() && (!whole_word || is_word_at(text, start, end, words)))
            .then_some((start, end))
    })
}

/// `Notepad_plus::_multiSelectFlag` (Notepad_plus.h:462, 0 at start): the search flags of the
/// last Multi-select All or Next, which Skip searches with.
#[derive(Clone, Copy, Default)]
struct MultiSelectFlags {
    match_case: bool,
    whole_word: bool,
}

impl gpui::Global for MultiSelectFlags {}

/// The search flags of a Multi-select All or Next item (NppCommands.cpp:2333, 2357), and
/// whether it adds each match (All) or one (Next).
fn multi_select_flags(name: &str) -> Option<(MultiSelectFlags, bool)> {
    let (match_case, whole_word, each) = match name {
        "IDM_EDIT_MULTISELECTALL" => (false, false, true),
        "IDM_EDIT_MULTISELECTALLMATCHCASE" => (true, false, true),
        "IDM_EDIT_MULTISELECTALLWHOLEWORD" => (false, true, true),
        "IDM_EDIT_MULTISELECTALLMATCHCASEWHOLEWORD" => (true, true, true),
        "IDM_EDIT_MULTISELECTNEXT" => (false, false, false),
        "IDM_EDIT_MULTISELECTNEXTMATCHCASE" => (true, false, false),
        "IDM_EDIT_MULTISELECTNEXTWHOLEWORD" => (false, true, false),
        "IDM_EDIT_MULTISELECTNEXTMATCHCASEWHOLEWORD" => (true, true, false),
        _ => return None,
    };
    let flags = MultiSelectFlags {
        match_case,
        whole_word,
    };
    Some((flags, each))
}

/// IDM_EDIT_MULTISELECTSSKIP (NppCommands.cpp:2375-2384): Add Next with the last flags, then
/// the selection made before the newest is dropped (`SCI_DROPSELECTIONN`, n - 2), even when
/// Add Next found nothing.
fn skip(doc: &Doc, flags: MultiSelectFlags, multiple: bool) -> Option<Change> {
    let mut change = multi_select(doc, flags, false, multiple)?;
    if let Some(sels) = change.sels.as_mut()
        && sels.len() > 1
    {
        sels.remove(sels.len() - 2);
    }
    Some(change)
}

/// `SelectionRange::Trim` (scintilla/src/Selection.cxx:213): `sel` loses its part inside
/// `range`, whose edges count; true when that leaves it empty, as it does a caret touching
/// `range`.
fn trim_range(sel: &mut (usize, usize), (start_range, end_range): (usize, usize)) -> bool {
    let (anchor, caret) = *sel;
    let (mut start, mut end) = (anchor.min(caret), anchor.max(caret));
    if start_range > end || end_range < start {
        return false;
    }
    if (start > start_range && end < end_range) || (start < start_range && end > end_range) {
        end = start;
    } else if start <= start_range {
        end = start_range;
    } else {
        start = end_range;
    }
    *sel = if anchor > caret {
        (end, start)
    } else {
        (start, end)
    };
    start == end
}

/// `Selection::TrimSelection` (Selection.cxx:458): every selection but the main one (the last)
/// is trimmed by `range`, and one trimmed to empty goes.
fn trim_others(sels: &mut Vec<(usize, usize)>, range: (usize, usize)) {
    let main = sels.len() - 1;
    let mut i = 0;
    sels.retain_mut(|sel| {
        let keep = i == main || !trim_range(sel, range);
        i += 1;
        keep
    });
}

/// IDM_EDIT_MULTISELECTALL… and IDM_EDIT_MULTISELECTNEXT… (NppCommands.cpp:2328, 2352):
/// `SCI_MULTIPLESELECTADDEACH` / `ADDNEXT` (`Editor::MultipleSelectAdd`,
/// scintilla/src/Editor.cxx:740) over the whole document with the command's search flags, on the
/// selections in creation order, the main one last. All first sets an empty main selection to
/// its word (`expandWordSelection`, NppCommands.cpp:2341, ScintillaEditView.cpp:3899, which
/// moves the main selection only). When every selection is empty, the main one becomes its word
/// (`TrimAndSetSelection`, Editor.cxx:4731) and nothing is searched.
fn multi_select(doc: &Doc, flags: MultiSelectFlags, each: bool, multiple: bool) -> Option<Change> {
    let MultiSelectFlags {
        match_case,
        whole_word,
    } = flags;
    let done = |sels| {
        Some(Change {
            edits: Vec::new(),
            sels: Some(sels),
        })
    };
    let mut sels = in_creation_order(&doc.sels, doc);
    let main = sels.len() - 1;
    if each && sels[main].0 == sels[main].1 {
        let word = word_at(&doc.text, sels[main].1, doc.words);
        if word.0 != word.1 {
            sels[main] = word;
        }
    }
    // With `multiSelection` off (EDIT-SEL-2), only the word at the main caret is selected
    // (`if (SelectionEmpty() || !multipleSelection)`, Editor.cxx:741).
    if !multiple || sels.iter().all(|(anchor, caret)| anchor == caret) {
        let word = word_at(&doc.text, sels[main].1, doc.words);
        trim_others(&mut sels, word);
        *sels.last_mut()? = word;
        return done(sels);
    }
    let (anchor, caret) = *sels.last()?;
    let (start, end) = (anchor.min(caret), anchor.max(caret));
    let needle = &doc.text[start..end];
    // The ranges searched: after the main selection, then wrapped before it, each only when
    // not empty (Editor.cxx:759-779).
    let ranges = [(end, doc.text.len()), (0, start)];
    // An empty main selection beside other selections: `FindText` matches an empty needle at
    // the start of the first range searched (Document.cxx:2354): the main one's end, or 0 at
    // the end of the text. Add Each would add it forever in Scintilla, and adds it once here.
    if needle.is_empty() {
        if let Some(&(at, _)) = ranges.iter().find(|(from, to)| from < to) {
            trim_others(&mut sels, (at, at));
            sels.push((at, at));
        }
        return done(sels);
    }
    // Each match is added as `Selection::AddSelection` adds it (Selection.cxx:490): it trims the
    // other selections first, so none overlaps it and `apply` has nothing to merge.
    for (from, to) in ranges {
        let mut from = from;
        while let Some((at, found)) = find_text(
            &doc.text, needle, from, to, match_case, whole_word, doc.words,
        ) {
            trim_others(&mut sels, (at, found));
            sels.push((at, found));
            if !each {
                return done(sels);
            }
            from = found;
        }
    }
    done(sels)
}

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Upper,
    Lower,
    Invert,
    ProperForce,
    ProperBlend,
    SentenceForce,
    SentenceBlend,
    Random,
}

/// `CharUpperW` and `CharLowerW` map one character to one; a character whose mapping is longer
/// (ß) stays.
fn one_char(mut mapped: impl Iterator<Item = char>, c: char) -> char {
    match (mapped.next(), mapped.next()) {
        (Some(single), None) => single,
        _ => c,
    }
}

fn upper(c: char) -> char {
    one_char(c.to_uppercase(), c)
}

fn lower(c: char) -> char {
    one_char(c.to_lowercase(), c)
}

/// `ScintillaEditView::changeCase` (ScintillaEditView.cpp:3726), which walks UTF-16 units
/// (`MultiByteToWideChar`, :3704). A supplementary character is two surrogates that the Win32
/// calls neither classify as letters nor convert, so it stands here as two private-use units
/// (not letters, no case) and comes back unchanged.
fn change_case(text: &str, case: Case, mut coin: impl FnMut() -> bool) -> String {
    const SURROGATE: char = '\u{e000}';
    let mut s: Vec<char> = Vec::with_capacity(text.len());
    let mut wide = Vec::new();
    for c in text.chars() {
        if c > '\u{ffff}' {
            wide.push((s.len(), c));
            s.extend([SURROGATE, SURROGATE]);
        } else {
            s.push(c);
        }
    }
    let n = s.len();
    let force = matches!(case, Case::ProperForce | Case::SentenceForce);
    match case {
        Case::Upper => s.iter_mut().for_each(|c| *c = upper(*c)),
        Case::Lower => s.iter_mut().for_each(|c| *c = lower(*c)),
        // `IsCharLowerW`: a lowercase letter goes up, every other character down.
        Case::Invert => s.iter_mut().for_each(|c| {
            *c = if c.is_lowercase() {
                upper(*c)
            } else {
                lower(*c)
            }
        }),
        Case::ProperForce | Case::ProperBlend => {
            let quote = |c: char| matches!(c, '\'' | '\u{2019}' | '\u{2018}');
            for i in 0..n {
                if !s[i].is_alphabetic() {
                    continue;
                }
                if i >= 2 && quote(s[i - 1]) && s[i - 2].is_alphanumeric() {
                    if force {
                        s[i] = lower(s[i]);
                    }
                } else if i < 1 || !s[i - 1].is_alphanumeric() {
                    s[i] = upper(s[i]);
                } else if force {
                    s[i] = lower(s[i]);
                }
            }
        }
        Case::SentenceForce | Case::SentenceBlend => {
            let (mut new_sentence, mut was_cr, mut was_lf) = (true, false, false);
            for i in 0..n {
                let c = s[i];
                if c.is_alphabetic() {
                    if new_sentence {
                        s[i] = upper(c);
                        new_sentence = false;
                    } else if force {
                        s[i] = lower(c);
                    }
                    was_cr = false;
                    was_lf = false;
                    // "i" alone is "I".
                    if s[i] == 'i'
                        && i >= 1
                        && (s[i - 1].is_whitespace() || s[i - 1] == '(' || s[i - 1] == '"')
                        && i + 1 < n
                        && (s[i + 1].is_whitespace() || s[i + 1] == '\'')
                    {
                        s[i] = 'I';
                    }
                } else if matches!(c, '.' | '!' | '?') {
                    new_sentence = !(i + 1 == n || s[i + 1].is_alphanumeric());
                } else if c == '\r' {
                    if was_cr {
                        new_sentence = true;
                    } else {
                        was_cr = true;
                    }
                } else if c == '\n' {
                    if was_lf {
                        new_sentence = true;
                    } else {
                        was_lf = true;
                    }
                }
            }
        }
        Case::Random => {
            for c in s.iter_mut().filter(|c| c.is_alphabetic()) {
                *c = if coin() { upper(*c) } else { lower(*c) };
            }
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut wide = wide.into_iter().peekable();
    let mut i = 0;
    while i < n {
        match wide.next_if(|(at, _)| *at == i) {
            Some((_, c)) => {
                out.push(c);
                i += 2;
            }
            None => {
                out.push(s[i]);
                i += 1;
            }
        }
    }
    out
}

/// `ScintillaEditView::convertSelectedTextTo` (ScintillaEditView.cpp:3852): each selection
/// converted and kept over its converted text; a caret converts nothing.
fn convert_case(doc: &Doc, case: Case) -> Option<Change> {
    let mut bits = random_bits();
    let mut edits = Vec::new();
    for &(anchor, caret) in &doc.sels {
        let (start, end) = (anchor.min(caret), anchor.max(caret));
        if start < end {
            let text = change_case(&doc.text[start..end], case, || bits() & 1 == 1);
            edits.push((start..end, text));
        }
    }
    // One selection: converted and set forwards with SCI_SETSEL (:3880-3886); a caret is left.
    // Several, carets alone included: sorted and written back below even when nothing converts
    // (caseConvertRange returns 0 for a caret, :3689-3692).
    let single = doc.sels.len() == 1;
    if edits.is_empty() && single {
        return None;
    }
    let sels: Vec<_> = doc
        .sels
        .iter()
        .map(|&(anchor, caret)| {
            let start = anchor.min(caret);
            let new_start = map_pos(&edits, start);
            let len = edits
                .iter()
                .find(|(range, _)| range.start == start && anchor != caret)
                .map_or(0, |(_, text)| text.len());
            if single || anchor <= caret {
                (new_start, new_start + len)
            } else {
                (new_start + len, new_start)
            }
        })
        .collect::<Vec<_>>();
    // Notepad++ sorts the selections by position to convert them and writes them back by index,
    // reversed when the last one made starts before the first (ScintillaEditView.cpp:3858-3876):
    // the creation order becomes the position order, and the main index (the last) follows.
    let left = |i: usize| doc.sels[i].0.min(doc.sels[i].1);
    let reversed = match (doc.order.first(), doc.order.last()) {
        (Some(&first), Some(&last)) => left(last) < left(first),
        _ => false,
    };
    let mut sels = sels;
    if reversed {
        sels.reverse();
    }
    Some(Change {
        edits,
        sels: Some(sels),
    })
}

/// IDM_EDIT_REDACT_SELECTION (NppCommands.cpp:711): every character of each selection but an EOL
/// becomes █, or ● with Shift held.
fn redact(doc: &Doc, bullet: bool) -> Option<Change> {
    let mask = if bullet { '●' } else { '█' };
    let edits: Vec<_> = doc
        .sels
        .iter()
        .map(|&(anchor, caret)| anchor.min(caret)..anchor.max(caret))
        .filter(|range| !range.is_empty())
        .map(|range| {
            let text = doc.text[range.clone()]
                .chars()
                .map(|c| if c == '\n' { c } else { mask })
                .collect();
            (range, text)
        })
        .collect();
    (!edits.is_empty()).then_some(Change { edits, sels: None })
}

#[derive(Clone, Copy)]
enum Trim {
    Head,
    Tail,
    Both,
}

impl Trim {
    /// `^[\t ]+`, `[\t ]+$` or both, replaced by nothing (Notepad_plus.cpp:1713).
    fn apply(self, line: &str) -> &str {
        let blank: &[char] = &[' ', '\t'];
        match self {
            Trim::Head => line.trim_start_matches(blank),
            Trim::Tail => line.trim_end_matches(blank),
            Trim::Both => line.trim_matches(blank),
        }
    }
}

/// The scope of `doTrim` and `wsTabConvert` (Notepad_plus.cpp:1713, 1428): every line with a
/// caret; otherwise the selection widened to whole lines, a last line selected only at its start
/// left out. Returns the lines and, for a selection, the widened (start, end) offsets.
fn blank_scope(doc: &Doc) -> (usize, usize, Option<(usize, usize)>) {
    let (anchor, caret) = doc.main();
    if anchor == caret {
        return (0, doc.last_line(), None);
    }
    let (start, end) = doc.main_range();
    let (first, end_line) = (doc.line_of(start), doc.line_of(end));
    let at_line_start = end == doc.start(end_line);
    let last = if at_line_start && end_line > first {
        end_line - 1
    } else {
        end_line
    };
    let end = if at_line_start {
        end
    } else {
        doc.end(end_line)
    };
    (first, last, Some((doc.start(first), end)))
}

/// IDM_EDIT_TRIMTRAILING, IDM_EDIT_TRIMLINEHEAD, IDM_EDIT_TRIM_BOTH (NppCommands.cpp:2221–2249):
/// a selection is widened to its lines and stays over them.
fn trim(doc: &Doc, part: Trim) -> Option<Change> {
    let (first, last, widened) = blank_scope(doc);
    // The regex replacement deletes only the blanks, so a caret elsewhere stays where it was.
    let mut edits = Vec::new();
    for line in first..=last {
        let (start, text) = (doc.start(line), doc.line(line));
        let kept = part.apply(text);
        if kept.is_empty() {
            if !text.is_empty() {
                edits.push((start..start + text.len(), String::new()));
            }
            continue;
        }
        let head = kept.as_ptr() as usize - text.as_ptr() as usize;
        let tail = head + kept.len();
        if head > 0 {
            edits.push((start..start + head, String::new()));
        }
        if tail < text.len() {
            edits.push((start + tail..start + text.len(), String::new()));
        }
    }
    if edits.is_empty() {
        return None;
    }
    let sels = widened.map(|(start, end)| vec![(map_pos(&edits, start), map_pos(&edits, end))]);
    Some(Change { edits, sels })
}

/// `Editor::LinesJoin` (scintilla/src/Editor.cxx:1778-1793) over `start..end` of `text`, as the
/// edits it makes in turn: each EOL deleted, and a space inserted in its place unless the
/// character now before it is one (none before the document counts as not a space).
fn join_edits(text: &str, start: usize, end: usize) -> Vec<(Range<usize>, String)> {
    let mut before = text[..start].chars().next_back();
    let mut edits = Vec::new();
    for (i, c) in text[start..end].char_indices() {
        if c != '\n' {
            before = Some(c);
            continue;
        }
        let space = before != Some(' ');
        edits.push((
            start + i..start + i + 1,
            if space { " " } else { "" }.into(),
        ));
        if space {
            before = Some(' ');
        }
    }
    edits
}

/// `Notepad_plus::eol2ws` (Notepad_plus.cpp:1769): `SCI_LINESJOIN` over the selection as it is,
/// or over the whole document with a caret.
fn eol_to_space(doc: &Doc) -> Option<Change> {
    let (anchor, caret) = doc.main();
    let (start, end) = if anchor == caret {
        (0, doc.text.len())
    } else {
        doc.main_range()
    };
    let edits = join_edits(&doc.text, start, end);
    (!edits.is_empty()).then_some(Change { edits, sels: None })
}

/// IDM_EDIT_TRIMALL (NppCommands.cpp:2257-2266): `doTrim(lineBoth)`, then `eol2ws` over the whole
/// document, or over the selection doTrim leaves when it is not empty: its lines, set forwards
/// when something was trimmed (FindReplaceDlg.cpp:3437), else the original selection
/// (Notepad_plus.cpp:1757).
fn trim_all(doc: &Doc) -> Option<Change> {
    let (anchor, caret) = doc.main();
    let entire = anchor == caret;
    let trimmed = trim(doc, Trim::Both);
    let trims = trimmed
        .as_ref()
        .map_or(Vec::new(), |change| change.edits.clone());
    let text = edited(&doc.text, &trims);
    let sels = match trimmed.and_then(|change| change.sels) {
        _ if entire => moved_by(&doc.sels, &trims),
        Some(sels) => sels,
        None => vec![doc.main()],
    };
    let main = if entire { doc.main } else { 0 };
    let (anchor, caret) = sels[main];
    let joins = if entire {
        join_edits(&text, 0, text.len())
    } else if anchor != caret {
        join_edits(&text, anchor.min(caret), anchor.max(caret))
    } else {
        Vec::new()
    };
    let sels = moved_by(&sels, &joins);
    // Trimming never removes an EOL, so each joined EOL is the same EOL of the document.
    let eols: Vec<usize> = doc.text.match_indices('\n').map(|(i, _)| i).collect();
    let mut new_eols = text.match_indices('\n').map(|(i, _)| i).enumerate();
    let mut edits = trims;
    for (range, space) in joins {
        let (k, _) = new_eols.find(|&(_, at)| at == range.start)?;
        edits.push((eols[k]..eols[k] + 1, space));
    }
    edits.sort_by_key(|(range, _)| range.start);
    if edits.is_empty() {
        return None;
    }
    let sels = if entire {
        in_creation_order(&sels, doc)
    } else {
        sels
    };
    Some(Change {
        edits,
        sels: Some(sels),
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Blanks {
    TabsToSpaces,
    SpacesToTabs,
    LeadingSpacesToTabs,
}

/// `Notepad_plus::wsTabConvert` (Notepad_plus.cpp:1428), line by line; a selection is put back
/// over its widened lines when something changed.
fn convert_blanks(doc: &Doc, way: Blanks) -> Option<Change> {
    let (first, last, widened) = blank_scope(doc);
    let mut scratch = Vec::new();
    let mut edits = Vec::new();
    for line in first..=last {
        let text = doc.line(line);
        let changed = match way {
            Blanks::TabsToSpaces => text
                .contains('\t')
                .then(|| tabs_to_spaces(text, doc.tab, 0).0),
            Blanks::SpacesToTabs => spaces_to_tabs_changed(text, doc.tab, false, &mut scratch),
            Blanks::LeadingSpacesToTabs => {
                spaces_to_tabs_changed(text, doc.tab, true, &mut scratch)
            }
        };
        if let Some(new) = changed
            && new != text
        {
            edits.push((doc.start(line)..doc.end(line), new));
        }
    }
    if edits.is_empty() {
        return None;
    }
    let sels = match widened {
        Some((start, end)) => vec![(map_pos(&edits, start), map_pos(&edits, end))],
        None => {
            // `SCI_GOTOPOS` on the caret's line at `newCurrentPos` (Notepad_plus.cpp:1700).
            let caret = doc.main().1;
            let line = doc.line_of(caret);
            let column = doc.text[doc.start(line)..caret].chars().count();
            let offset = match way {
                Blanks::TabsToSpaces => tabs_to_spaces(doc.line(line), doc.tab, column).1,
                _ => {
                    spaces_to_tabs(
                        doc.line(line),
                        doc.tab,
                        way == Blanks::LeadingSpacesToTabs,
                        column,
                    )
                    .1
                }
            };
            let at = map_pos(&edits, doc.start(line)) + offset;
            vec![(at, at)]
        }
    };
    Some(Change {
        edits,
        sels: Some(sels),
    })
}

/// The `tab2Space` case of `wsTabConvert` (Notepad_plus.cpp:1531): each tab becomes the spaces
/// to the next tab stop. Also the bytes before the `caret`-th character; a line without a tab is
/// skipped there before counting, so its count stays 0, as in Notepad++.
fn tabs_to_spaces(line: &str, tab: usize, caret: usize) -> (String, usize) {
    if !line.contains('\t') {
        return (line.to_string(), 0);
    }
    let mut out = String::with_capacity(line.len());
    let (mut column, mut before) = (0, 0);
    for (i, c) in line.chars().enumerate() {
        if c == '\t' {
            let spaces = tab - column % tab;
            out.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
            if i < caret {
                before += spaces;
            }
        } else {
            out.push(c);
            column += 1;
            if i < caret {
                before += c.len_utf8();
            }
        }
    }
    (out, before)
}

fn spaces_to_tabs_changed(
    line: &str,
    tab: usize,
    only_leading: bool,
    scratch: &mut Vec<char>,
) -> Option<String> {
    if only_leading {
        if !line.starts_with(' ') {
            return None;
        }
    } else if !line.contains(' ') {
        return None;
    }
    Some(spaces_to_tabs_with_scratch(line, tab, only_leading, 0, scratch).0)
}

/// The `space2TabAll` and `space2TabLeading` cases of `wsTabConvert` (Notepad_plus.cpp:1566),
/// ported statement for statement: a run of spaces reaching a tab stop becomes a tab, a single
/// space only when a blank follows it, and spaces before a tab are absorbed by it. Also
/// `newCurrentPos` for a caret before the `caret`-th character, counted where Notepad++ counts it.
fn spaces_to_tabs(line: &str, tab: usize, only_leading: bool, caret: usize) -> (String, usize) {
    let mut scratch = Vec::new();
    spaces_to_tabs_with_scratch(line, tab, only_leading, caret, &mut scratch)
}

trait BlankUnit: Copy {
    fn is_space(self) -> bool;
    fn is_tab(self) -> bool;
    fn push_to(self, out: &mut String);
    fn utf8_len(self) -> usize;
}

impl BlankUnit for u8 {
    #[inline]
    fn is_space(self) -> bool {
        self == b' '
    }
    #[inline]
    fn is_tab(self) -> bool {
        self == b'\t'
    }
    #[inline]
    fn push_to(self, out: &mut String) {
        out.push(self as char);
    }
    #[inline]
    fn utf8_len(self) -> usize {
        1
    }
}

impl BlankUnit for char {
    #[inline]
    fn is_space(self) -> bool {
        self == ' '
    }
    #[inline]
    fn is_tab(self) -> bool {
        self == '\t'
    }
    #[inline]
    fn push_to(self, out: &mut String) {
        out.push(self);
    }
    #[inline]
    fn utf8_len(self) -> usize {
        self.len_utf8()
    }
}

fn spaces_to_tabs_with_scratch(
    line: &str,
    tab: usize,
    only_leading: bool,
    caret: usize,
    scratch: &mut Vec<char>,
) -> (String, usize) {
    if line.is_ascii() {
        return spaces_to_tabs_slice(line.as_bytes(), tab, only_leading, caret, line.len());
    }
    scratch.clear();
    scratch.extend(line.chars());
    spaces_to_tabs_slice(scratch.as_slice(), tab, only_leading, caret, line.len())
}

fn spaces_to_tabs_slice<U: BlankUnit>(
    source: &[U],
    tab: usize,
    only_leading: bool,
    caret: usize,
    cap: usize,
) -> (String, usize) {
    let is_space = |i: usize| source.get(i).is_some_and(|u| u.is_space());
    let is_tab = |i: usize| source.get(i).is_some_and(|u| u.is_tab());
    let mut out = String::with_capacity(cap);
    let (mut column, mut tab_stop) = (0usize, tab - 1);
    let (mut counter, mut next_char, mut non_space_found) = (0usize, false, false);
    let mut before = 0;
    let mut i = 0;
    while i < source.len() {
        if !non_space_found {
            while is_space(i + counter) {
                if column + counter == tab_stop {
                    tab_stop += tab;
                    if counter >= 1 {
                        out.push('\t');
                        i += counter;
                        column += counter + 1;
                        counter = 0;
                        next_char = true;
                        if i <= caret {
                            before += 1;
                        }
                        break;
                    } else if is_space(i + 1) || is_tab(i + 1) {
                        out.push('\t');
                        i += 1;
                        column += 1;
                        counter = 0;
                        if i <= caret {
                            before += 1;
                        }
                    } else {
                        source[i].push_to(&mut out);
                        column += 1;
                        counter = 0;
                        next_char = true;
                        if i <= caret {
                            before += 1;
                        }
                        break;
                    }
                } else {
                    counter += 1;
                }
            }
            if next_char {
                next_char = false;
                i += 1;
                continue;
            }
            if is_space(i) && is_tab(i + counter) {
                out.push('\t');
                i += counter;
                column = tab_stop + 1;
                tab_stop += tab;
                counter = 0;
                if i <= caret {
                    before += 1;
                }
                i += 1;
                continue;
            }
        }
        if only_leading && !non_space_found {
            non_space_found = true;
        }
        let c = source[i];
        c.push_to(&mut out);
        counter = 0;
        if c.is_tab() {
            column = tab_stop + 1;
            tab_stop += tab;
        } else {
            column += 1;
            if column % tab == 0 {
                tab_stop += tab;
            }
        }
        if i < caret {
            before += c.utf8_len();
        }
        i += 1;
    }
    (out, before)
}

/// The lines Notepad++'s sort and Remove Duplicate Lines act on (NppCommands.cpp:950,
/// ScintillaEditView.cpp:4823): the main selection's lines, refused for one line; the whole
/// document with no selection. Also whether there was a selection.
fn sort_scope(doc: &Doc) -> Option<(usize, usize, bool)> {
    let (start, end) = doc.main_range();
    if start == end {
        return Some((0, doc.last_line(), false));
    }
    let (first, last) = doc.selection_lines();
    (first != last).then_some((first, last, true))
}

/// `ScintillaEditView::sortLines` (ScintillaEditView.cpp, after `isTextDirectionRTL`): the lines
/// split at EOLs, `f` applied, joined again. Over the whole document the empty string after a
/// final EOL is one of the lines, as in Notepad++.
fn rewrite_lines(
    doc: &Doc,
    first: usize,
    last: usize,
    f: impl FnOnce(&mut Vec<&str>),
) -> Option<(Range<usize>, String)> {
    let entire = last == doc.last_line();
    let start = doc.start(first);
    let end = if entire {
        doc.text.len()
    } else {
        doc.start(last + 1)
    };
    let text = &doc.text[start..end];
    let mut lines: Vec<&str> = text.split('\n').collect();
    if !entire {
        lines.pop();
    }
    f(&mut lines);
    // Inside the document every line keeps its EOL, so dropping all of them leaves nothing.
    let joined = if entire {
        lines.join("\n")
    } else {
        lines.iter().map(|line| format!("{line}\n")).collect()
    };
    (joined != text).then_some((start..end, joined))
}

/// NppCommands.cpp:936–1064: the sorts that need no number parsing or collation, through
/// `npp_core::sort` (docs/spec/03-editing.md, EDIT-SORT-1). `seed` drives Sort Randomly.
/// Sort Lines; a decimal sort that cannot read a key gives the line it stopped at, one-based in
/// the document (`NppCommands.cpp:1044-1055`), and leaves the text as it was.
fn sort(name: &str, doc: &Doc, seed: u64) -> (Option<Change>, Option<usize>) {
    use npp_core::sort::{Columns, SortKind, sort_order};
    let (kind, descending) = match name {
        "IDM_EDIT_SORTLINES_REVERSE_ORDER" => (SortKind::Reverse, false),
        "IDM_EDIT_SORTLINES_RANDOMLY" => (SortKind::Random { seed }, false),
        "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING" => (SortKind::Lexicographic, false),
        "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING" => (SortKind::Lexicographic, true),
        "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_ASCENDING" => {
            (SortKind::LexicographicIgnoreCase, false)
        }
        "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_DESCENDING" => {
            (SortKind::LexicographicIgnoreCase, true)
        }
        "IDM_EDIT_SORTLINES_LENGTH_ASCENDING" => (SortKind::Length, false),
        "IDM_EDIT_SORTLINES_LENGTH_DESCENDING" => (SortKind::Length, true),
        "IDM_EDIT_SORTLINES_INTEGER_ASCENDING" => (SortKind::Integer, false),
        "IDM_EDIT_SORTLINES_INTEGER_DESCENDING" => (SortKind::Integer, true),
        "IDM_EDIT_SORTLINES_DECIMALCOMMA_ASCENDING" => (SortKind::DecimalComma, false),
        "IDM_EDIT_SORTLINES_DECIMALCOMMA_DESCENDING" => (SortKind::DecimalComma, true),
        "IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING" => (SortKind::DecimalDot, false),
        "IDM_EDIT_SORTLINES_DECIMALDOT_DESCENDING" => (SortKind::DecimalDot, true),
        _ => return (None, None),
    };
    // Several selections sort only as a rectangle or thin selection, by its columns, and leave
    // the selections where the edit puts them (NppCommands.cpp:956-970, 1059).
    let scope = if doc.sels.len() > 1 {
        rectangle(doc).map(|(first, last, columns)| (first, last, false, columns))
    } else {
        sort_scope(doc).map(|(first, last, selected)| (first, last, selected, Columns::default()))
    };
    let Some((first, last, selected, columns)) = scope else {
        return (None, None);
    };
    let mut failed = None;
    let edit = rewrite_lines(doc, first, last, |lines| {
        // Only the decimal sorters can fail; a failure leaves the lines as they are.
        match sort_order(lines, kind, descending, columns) {
            Ok(order) => {
                let sorted: Vec<&str> = order.into_iter().map(|index| lines[index]).collect();
                *lines = sorted;
            }
            Err(npp_core::sort::NotANumber(index)) => failed = Some(first + index + 1),
        }
    });
    let edits: Vec<_> = edit.filter(|_| failed.is_none()).into_iter().collect();
    // A sort keeps the line count; Notepad++ reselects the whole lines after any sort of one
    // selection, also one that failed or changed nothing (NppCommands.cpp:1059-1065).
    let sels = selected.then(|| vec![(doc.start(first), doc.end(last))]);
    let change = (!edits.is_empty() || sels.is_some()).then_some(Change { edits, sels });
    (change, failed)
}

/// `SortLocale::sort` (MISC/Common/SortLocale.cpp:28-317): Sort Lines in Locale Order, which
/// picks its lines its own way. Several selections sort only as a block, each line by its own
/// selected span (to the line end when all are empty); any other set is refused with the
/// returned message. One selection takes its lines whole, and none takes the whole document
/// except an empty last line. Under two lines nothing happens and nothing is said. A last line
/// without EOL gets one for the sort, and the result's last EOL goes. Afterwards a selection
/// covers the sorted lines in its direction and a caret follows its line; a block's selections
/// stay where the edit leaves them (Zed has no rectangle to restore, docs/spec/03-editing.md).
fn locale_sort(doc: &Doc, descending: bool) -> Result<Option<Change>, &'static str> {
    let len = doc.text.len();
    let (anchor, caret) = doc.main();
    let block = doc.sels.len() > 1;
    // The first line, the line count, the replaced range, each line's key, and whether the
    // range ends in a last line without EOL (SortLocale.cpp:72-80, 93-94, 110-114).
    let (top, count, start, end, keys, missing_eol): (
        usize,
        usize,
        usize,
        usize,
        Vec<Range<usize>>,
        bool,
    ) = if block {
        let (first, last, _) =
            rectangle(doc).ok_or("Sorting multiple selections is not supported.")?;
        let mut sels: Vec<(usize, usize)> = doc
            .sels
            .iter()
            .map(|&(a, c)| (a.min(c), a.max(c)))
            .collect();
        sels.sort_unstable();
        let empty = sels.iter().all(|&(s, e)| s == e);
        let keys = sels
            .iter()
            .enumerate()
            .map(|(n, &(s, e))| s..if empty { doc.end(first + n) } else { e })
            .collect();
        let missing = last == doc.last_line();
        let end = if missing { len } else { doc.start(last + 1) };
        (
            first,
            last - first + 1,
            doc.start(first),
            end,
            keys,
            missing,
        )
    } else {
        let (top, bottom, end, missing) = if anchor == caret {
            // An empty last line is not sorted (SortLocale.cpp:91-92).
            let last = doc.last_line();
            if doc.start(last) == len {
                (0, last.checked_sub(1), len, false)
            } else {
                (0, Some(last), len, true)
            }
        } else {
            let (low, high) = (anchor.min(caret), anchor.max(caret));
            let top = doc.line_of(low);
            let bottom = doc.line_of(high);
            if doc.start(bottom) == high {
                (top, Some(bottom - 1), high, false)
            } else if bottom == doc.last_line() {
                (top, Some(bottom), len, true)
            } else {
                (top, Some(bottom), doc.start(bottom + 1), false)
            }
        };
        let Some(bottom) = bottom else {
            return Ok(None);
        };
        let keys = (top..=bottom)
            .map(|line| doc.start(line)..doc.end(line))
            .collect();
        (top, bottom + 1 - top, doc.start(top), end, keys, missing)
    };
    if count < 2 {
        return Ok(None);
    }
    // Each line with its EOL; the last one gets an EOL it lacks (SortLocale.cpp:146, 214-217).
    let contents: Vec<String> = (0..count)
        .map(|n| {
            let next = if n + 1 < count {
                doc.start(top + n + 1)
            } else {
                end
            };
            let mut line = doc.text[doc.start(top + n)..next].to_string();
            if n + 1 == count && missing_eol {
                line.push('\n');
            }
            line
        })
        .collect();
    let keys: Vec<&str> = keys.iter().map(|range| &doc.text[range.clone()]).collect();
    let order = locale_order(&keys, descending);
    let mut sorted: String = order.iter().map(|&n| contents[n].as_str()).collect();
    if missing_eol {
        sorted.pop();
    }
    let sels = if block {
        None
    } else if anchor == caret {
        // The caret's line moves with the sort; a caret on the unsorted last line stays.
        let line = doc.line_of(caret);
        let column = caret - doc.start(line);
        let position = order
            .iter()
            .position(|&n| top + n == line)
            .map_or(caret, |index| {
                order[..index]
                    .iter()
                    .map(|&n| contents[n].len())
                    .sum::<usize>()
                    + column
            });
        Some(vec![(position, position)])
    } else if anchor < caret {
        Some(vec![(start, start + sorted.len())])
    } else {
        Some(vec![(start + sorted.len(), start)])
    };
    let edits = if sorted == doc.text[start..end] {
        Vec::new()
    } else {
        vec![(start..end, sorted)]
    };
    Ok(Some(Change { edits, sels }))
}

/// The stable order of `keys` under macOS's localized compare for the user's current locale
/// (`CFStringCompareWithOptionsAndLocale` with `CFLocaleCopyCurrent`), the counterpart of the
/// `LCMapStringEx` sort keys Notepad++ builds for `LOCALE_NAME_USER_DEFAULT` with ignore-case
/// and digits-as-numbers (SortLocale.cpp:31-36, 200-205).
fn locale_order(keys: &[&str], descending: bool) -> Vec<usize> {
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use core_foundation_sys::base::{CFRange, CFRelease};
    use core_foundation_sys::locale::CFLocaleCopyCurrent;
    use core_foundation_sys::string::{
        CFStringCompareWithOptionsAndLocale, kCFCompareCaseInsensitive, kCFCompareLocalized,
        kCFCompareNumerically,
    };
    // Windows' word sort passes over hyphens and apostrophes (LCMapStringEx without
    // SORT_STRINGSORT); CF does not, so each key is compared without them first and whole on a tie.
    let words: Vec<CFString> = keys
        .iter()
        .map(|key| CFString::new(&key.replace(['-', '\''], "")))
        .collect();
    let strings: Vec<CFString> = keys.iter().map(|key| CFString::new(key)).collect();
    let flags = kCFCompareCaseInsensitive | kCFCompareNumerically | kCFCompareLocalized;
    // SAFETY: CFLocaleCopyCurrent returns an owned (+1) locale, released below after its last use.
    let locale = unsafe { CFLocaleCopyCurrent() };
    let compare = |a: &CFString, b: &CFString| -> std::cmp::Ordering {
        // The range is the whole of the first string, as the function compares that range of it
        // with all of the second.
        let range = CFRange::init(0, a.char_len());
        // SAFETY: both strings and the locale are live CF objects for the whole call.
        unsafe {
            CFStringCompareWithOptionsAndLocale(
                a.as_concrete_TypeRef(),
                b.as_concrete_TypeRef(),
                range,
                flags,
                locale,
            )
        }
        .into()
    };
    let order = npp_core::sort::locale_order(keys.len(), descending, |a, b| {
        compare(&words[a], &words[b]).then_with(|| compare(&strings[a], &strings[b]))
    });
    // SAFETY: `locale` is the owned reference from CFLocaleCopyCurrent, not used after this.
    unsafe { CFRelease(locale.cast()) };
    order
}

/// Several selections read as Notepad++'s rectangular or thin selection: its lines and the key
/// columns (NppCommands.cpp:959-970). Zed's column selection (`Z/editor/src/editor.rs:4219-4260`)
/// leaves one selection per line and nothing that marks them as a block, so a block is
/// recognised by its shape: one selection on each of consecutive lines, none crossing a line end,
/// all starting at one column except on lines too short to reach it, where Zed leaves an empty
/// selection at the line's end. Carets on consecutive lines at one column therefore read as a
/// thin selection, as Zed's own column drag makes them. The shape is checked in display columns
/// (a tab to its next stop, `SCI_GETCOLUMN`), since Zed's column drag follows the screen. The key
/// columns are Notepad++'s: the offsets of the rectangle's anchor and caret within their lines,
/// plus their virtual space (NppCommands.cpp:966-969). Zed has no virtual space and no anchor
/// mark, so the anchor is the top selection's start and the caret the bottom one's end, and a
/// corner on a short line gets the display columns it lacks as virtual space. Offsets count
/// UTF-16 units, as the sorters index `std::wstring` (Notepad++ passes byte offsets there, which
/// agree for ASCII).
fn rectangle(doc: &Doc) -> Option<(usize, usize, npp_core::sort::Columns)> {
    let mut sels: Vec<(usize, usize)> = doc
        .sels
        .iter()
        .map(|&(anchor, caret)| (anchor.min(caret), anchor.max(caret)))
        .collect();
    sels.sort_unstable();
    let first = doc.line_of(sels.first()?.0);
    let before = |pos: usize| &doc.text[doc.start(doc.line_of(pos))..pos];
    let units = |pos: usize| before(pos).encode_utf16().count();
    let display = |pos: usize| npp_core::run::column(before(pos), doc.tab);
    for (i, &(start, end)) in sels.iter().enumerate() {
        let line = doc.line_of(start);
        if line != first + i || doc.line_of(end) != line {
            return None;
        }
    }
    let left = sels.iter().map(|&(start, _)| display(start)).max()?;
    let right = sels.iter().map(|&(_, end)| display(end)).max()?;
    let block = sels.iter().all(|&(start, end)| {
        display(start) == left || (start == end && end == doc.end(doc.line_of(end)))
    });
    let (top, bottom) = (sels.first()?.0, sels.last()?.1);
    let anchor = units(top) + left.saturating_sub(display(top));
    let caret = units(bottom) + right.saturating_sub(display(bottom));
    block.then_some((
        first,
        first + sels.len() - 1,
        npp_core::sort::Columns {
            from: anchor.min(caret),
            to: anchor.max(caret),
        },
    ))
}

/// Random numbers for Sort Randomly's seed and ranDOm CasE: xorshift64 seeded from the standard library's
/// random hasher keys (no dependency is added for them).
fn random_bits() -> impl FnMut() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut state = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
        | 1;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    }
}

/// `ScintillaEditView::removeAnyDuplicateLines` (ScintillaEditView.cpp:4823): every repeat of an
/// earlier line goes, the first stays.
fn remove_any_duplicates(doc: &Doc) -> Option<Change> {
    let (first, last, _) = sort_scope(doc)?;
    let edit = rewrite_lines(doc, first, last, |lines| {
        let mut seen = std::collections::HashSet::new();
        lines.retain(|line| seen.insert(*line));
    })?;
    Some(Change {
        edits: vec![edit],
        sels: None,
    })
}

/// `Notepad_plus::removeDuplicateLines` (Notepad_plus.cpp:1821-1892), ported loop for loop: a
/// run of lines equal to the one before it goes as one `SCI_DELETERANGE`. Lines are compared with
/// their EOLs, so an empty last line is never a repeat (an empty line restarts the comparison,
/// :1848), and a last line without an EOL that repeats the one above deletes the one above
/// (:1878-1890).
fn remove_consecutive_duplicates(doc: &Doc) -> Option<Change> {
    let (anchor, caret) = doc.main();
    let (start_line, mut end_line) = if anchor == caret {
        (0, doc.last_line() as isize)
    } else {
        let (start, end) = doc.main_range();
        let mut last = doc.line_of(end) as isize;
        if end == doc.start(last as usize) {
            last -= 1;
        }
        (doc.line_of(start), last)
    };
    if start_line as isize == end_line {
        return None;
    }
    // The document's lines still there, by their number in `doc`.
    let mut lines: Vec<usize> = (0..=doc.last_line()).collect();
    let with_eol = |line: usize| {
        let end = doc.starts.get(line + 1).copied().unwrap_or(doc.text.len());
        doc.start(line)..end
    };
    let get = |lines: &[usize], i: isize| &doc.text[with_eol(lines[i as usize])];
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let (mut first_nr, mut last_nr) = (0isize, 0isize);
    let mut first = "";
    let mut i = start_line as isize;
    while i <= end_line {
        if first.is_empty() {
            (first_nr, last_nr) = (i, i);
            first = get(&lines, i);
            i += 1;
            continue;
        }
        let last = get(&lines, i);
        if first == last {
            last_nr = i;
            if i != end_line {
                i += 1;
                continue;
            }
        }
        if first_nr != last_nr {
            let (from, to) = (first_nr as usize + 1, last_nr as usize);
            edits.push((
                with_eol(lines[from]).start..with_eol(lines[to]).end,
                String::new(),
            ));
            lines.drain(from..=to);
            let removed = last_nr - first_nr;
            i -= removed;
            end_line -= removed;
        }
        first = last;
        (first_nr, last_nr) = (i, i);
        i += 1;
    }
    let end = end_line as usize;
    if end + 1 == lines.len() && end > 0 {
        let (last, previous) = (doc.line(lines[end]), lines[end - 1]);
        if !last.is_empty() && doc.line(previous) == last {
            edits.push((with_eol(previous), String::new()));
        }
    }
    edits.sort_by_key(|(range, _)| range.start);
    (!edits.is_empty()).then_some(Change { edits, sels: None })
}

/// `Notepad_plus::removeEmptyLine` (Notepad_plus.cpp:1781), its two regex passes ported over the
/// main selection as it is, or the whole document with no selection.
///
/// 1. `^[\r\n]+` (or, with blanks, `^(?>[\t ]*[\r\n]+)+`) replaced by nothing, a match starting
///    at a document line start and never ending past the selection (FindReplaceDlg.cpp:3576).
/// 2. On the last two lines, or in a selection that reaches the document's end (otherwise it
///    returns, :1812), the first match of `[\r\n]+^$` (or `[\r\n]+^[\t ]*$|^[\t ]+$`) and
///    everything after it go: an empty or blank last line takes the EOL before it.
fn remove_empty_lines(doc: &Doc, with_blanks: bool) -> Option<Change> {
    let blank = |b: u8| b == b' ' || b == b'\t';
    let (sel_start, sel_end) = doc.main_range();
    let entire = sel_start == sel_end;
    let (from, to) = if entire {
        (0, doc.text.len())
    } else {
        (sel_start, sel_end)
    };
    let bytes = doc.text.as_bytes();
    let mut deleted: Vec<Range<usize>> = Vec::new();
    let mut p = from;
    while p < to {
        if p == 0 || bytes[p - 1] == b'\n' {
            let mut end = p;
            loop {
                let mut j = end;
                while with_blanks && j < to && blank(bytes[j]) {
                    j += 1;
                }
                if j == to || bytes[j] != b'\n' {
                    break;
                }
                while j < to && bytes[j] == b'\n' {
                    j += 1;
                }
                end = j;
            }
            if end > p {
                deleted.push(p..end);
                p = end;
                continue;
            }
        }
        p += 1;
    }
    let removed: usize = deleted.iter().map(Range::len).sum();
    let mut text = String::with_capacity(doc.text.len() - removed);
    let mut kept = 0;
    for range in &deleted {
        text.push_str(&doc.text[kept..range.start]);
        kept = range.end;
    }
    text.push_str(&doc.text[kept..]);

    let bytes = text.as_bytes();
    let len = text.len();
    let range = if entire {
        // `SCI_POSITIONFROMLINE(lastLine - 1)`; a one-line document has no line before.
        let last = text.matches('\n').count();
        let start = match last {
            0 | 1 => 0,
            _ => text
                .match_indices('\n')
                .nth(last - 2)
                .map_or(0, |(i, _)| i + 1),
        };
        Some((start, len))
    } else {
        (sel_end - removed == len).then_some((sel_start, len))
    };
    let line_end = |pos: usize| pos == len || bytes[pos] == b'\n';
    let blanks_end = |mut pos: usize| {
        while with_blanks && pos < len && blank(bytes[pos]) {
            pos += 1;
        }
        pos
    };
    let found = range.and_then(|(start, end)| {
        (start..end).find(|&p| {
            let after_eols = bytes[p] == b'\n' && {
                let mut q = p;
                while q < end && bytes[q] == b'\n' {
                    q += 1;
                }
                (p + 1..=q).rev().any(|k| line_end(blanks_end(k)))
            };
            let blank_line = with_blanks
                && (p == 0 || bytes[p - 1] == b'\n')
                && blank(bytes[p])
                && line_end(blanks_end(p));
            after_eols || blank_line
        })
    });
    // With a selection, Replace All sets it forwards over the result when it replaced something
    // (FindReplaceDlg.cpp:3434-3437); the last-line pass then moves it as any deletion does.
    let sels = (!entire).then(|| {
        let sels = if removed > 0 {
            vec![(sel_start, sel_end - removed)]
        } else {
            in_creation_order(&doc.sels, doc)
        };
        match found {
            Some(at) => moved_by(&sels, &[(at..len, String::new())]),
            None => sels,
        }
    });
    if let Some(at) = found {
        // Back to the document's offsets: past every deletion that starts at or before it.
        let mut old = at;
        for range in &deleted {
            if range.start <= old {
                old += range.len();
            }
        }
        deleted.push(old..doc.text.len());
    }
    deleted.sort_by_key(|range| range.start);
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for range in deleted {
        match edits.last_mut() {
            Some((last, _)) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => edits.push((range, String::new())),
        }
    }
    (!edits.is_empty()).then_some(Change { edits, sels })
}

/// IDM_EDIT_SPLIT_LINES (NppCommands.cpp:2104-2131): with one selection, its whole lines are
/// selected, caret at the end (`SCI_SETSELECTION(caretPos, anchorPos)`), and `SCI_LINESSPLIT`
/// puts an EOL where each line wraps at `width` columns, `styles` being the lines' lexer styles
/// (`npp_core::split`, EDIT-SPLIT-1). The
/// EOLs go before the caret, so it moves on; the anchor stays at the first line's start.
fn split_lines(doc: &Doc, styles: &[u8], width: f64) -> Option<Change> {
    if doc.sels.len() != 1 {
        return None;
    }
    let (first, last) = doc.selection_lines();
    let (start, end) = (doc.start(first), doc.end(last));
    let points = npp_core::split::split_points(&doc.text[start..end], styles, width, doc.tab);
    let edits: Vec<_> = points
        .iter()
        .map(|&at| (start + at..start + at, "\n".to_string()))
        .collect();
    let caret = end + edits.len();
    Some(Change {
        edits,
        sels: Some(vec![(start, caret)]),
    })
}

/// IDM_EDIT_JOIN_LINES (NppCommands.cpp:2135): `SCI_LINESJOIN` over the selection's lines.
fn join_lines(doc: &Doc) -> Option<Change> {
    let (first, last) = doc.selection_lines();
    if first == last {
        return None;
    }
    let (start, end) = (doc.start(first), doc.end(last));
    let joined = lines_join(&doc.text[start..end], None);
    let new_end = start + joined.len();
    Some(Change {
        edits: vec![(start..end, joined)],
        sels: Some(vec![(start, new_end)]),
    })
}

/// `Editor::LinesJoin` (scintilla/src/Editor.cxx:1778): each EOL goes, and a space takes its
/// place unless the character before it is one. `before` is the character ahead of `text`.
fn lines_join(text: &str, before: Option<char>) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\n' {
            if out.chars().next_back().or(before) != Some(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `SelectionRange::MoveForInsertDelete` (scintilla/src/Selection.cxx:131) for `len` bytes
/// inserted at `at`: an endpoint after it moves, one at it only when it starts a selection.
fn move_for_insert(sel: (usize, usize), at: usize, len: usize) -> (usize, usize) {
    let (anchor, caret) = sel;
    let moved = |pos: usize, starts: bool| {
        if pos > at || (pos == at && starts) {
            pos + len
        } else {
            pos
        }
    };
    (moved(anchor, anchor < caret), moved(caret, caret < anchor))
}

/// IDM_EDIT_DUP_LINE (NppCommands.cpp:2088): `SCI_LINEDUPLICATE`, `Editor::Duplicate(true)`
/// (scintilla/src/Editor.cxx:3284). Selection by selection in creation order, the caret's line is copied after its
/// end, behind an EOL; the selections move as Scintilla moves them.
fn duplicate_line(doc: &Doc) -> Option<Change> {
    let mut text = doc.text.clone();
    let mut sels = doc.sels.clone();
    // Each copy as (start, length) in the current text, and its offset in the document.
    let mut copies: Vec<(usize, usize, usize)> = Vec::new();
    for &r in &doc.order {
        let caret = sels[r].1;
        let start = text[..caret].rfind('\n').map_or(0, |i| i + 1);
        let end = text[caret..].find('\n').map_or(text.len(), |i| caret + i);
        let copy = format!("\n{}", &text[start..end]);
        // `end` is a document line's end or a copy's end, never inside a copy.
        let old = end
            - copies
                .iter()
                .filter(|(at, len, _)| at + len <= end)
                .map(|(_, len, _)| len)
                .sum::<usize>();
        for (at, _, _) in &mut copies {
            if *at >= end {
                *at += copy.len();
            }
        }
        for sel in &mut sels {
            *sel = move_for_insert(*sel, end, copy.len());
        }
        copies.push((end, copy.len(), old));
        text.insert_str(end, &copy);
    }
    copies.sort_by_key(|(at, _, _)| *at);
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for (at, len, old) in copies {
        let copy = &text[at..at + len];
        match edits.last_mut() {
            Some((range, inserted)) if range.start == old => inserted.push_str(copy),
            _ => edits.push((old..old, copy.to_string())),
        }
    }
    Some(Change {
        edits,
        sels: Some(in_creation_order(&sels, doc)),
    })
}

/// `old` turned into `new` as one edit: the bytes between their common prefix and suffix.
fn one_edit(old: &str, new: &str) -> (Range<usize>, String) {
    let mut prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let most = old.len().min(new.len()) - prefix;
    let mut suffix = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - suffix) {
        suffix -= 1;
    }
    (
        prefix..old.len() - suffix,
        new[prefix..new.len() - suffix].to_string(),
    )
}

/// IDM_EDIT_LINE_UP and IDM_EDIT_LINE_DOWN (NppCommands.cpp:2149, 2153): `SCI_MOVESELECTEDLINESUP`
/// and `DOWN`, `Editor::MoveSelectedLines` (scintilla/src/Editor.cxx:1044) ported step by step on
/// the main selection. The moved lines end selected with the caret at their start
/// (`SetSelection(currentPos_, anchor_)`, Editor.cxx:679, 1112); other selections go.
fn move_lines(doc: &Doc, down: bool) -> Option<Change> {
    let mut text = doc.text.clone();
    let lines_total = |t: &str| t.matches('\n').count() + 1;
    let line_start = |t: &str, line: usize| {
        std::iter::once(0)
            .chain(t.match_indices('\n').map(|(i, _)| i + 1))
            .nth(line)
            .unwrap_or(t.len())
    };
    let line_of = |t: &str, pos: usize| t[..pos].matches('\n').count();
    let (start, end) = doc.main_range();
    let sel_start = line_start(&text, line_of(&text, start));
    let mut sel_end = end;
    let mut end_line = line_of(&text, sel_end);
    let mut append_eol = false;
    if sel_end > line_start(&text, end_line) || sel_start == sel_end {
        sel_end = line_start(&text, end_line + 1);
        append_eol = sel_end == text.len() && line_of(&text, sel_end) == end_line;
        end_line = line_of(&text, sel_end);
    }
    let len = text.len();
    let end_line_empty = line_start(&text, end_line) == len;
    if (sel_start == 0 && !down)
        || (sel_end == len && down && !end_line_empty)
        || (sel_start == sel_end && !(!down && end_line_empty && sel_end == len))
    {
        return None;
    }
    // Moving down onto the last line: the EOL before it goes first.
    if down && sel_end == line_start(&text, lines_total(&text) - 1) {
        text.remove(sel_end - 1);
        sel_end -= 1;
    }
    let selected = text[sel_start..sel_end].to_string();
    let current = line_of(&text, sel_start);
    // With `appendEol` the EOL before the lines goes with them.
    let cut = if append_eol { sel_start - 1 } else { sel_start };
    text.replace_range(cut..sel_end, "");
    // Going up, `sel_start` is a line start after the first line, so `current` is at least 1.
    let target = if down { current + 1 } else { current - 1 };
    if target >= lines_total(&text) {
        text.push('\n');
    }
    let at = line_start(&text, target.min(lines_total(&text)));
    text.insert_str(at, &selected);
    let mut moved = selected.len();
    if append_eol {
        text.insert(at + moved, '\n');
        moved += 1;
    }
    Some(Change {
        edits: vec![one_edit(&doc.text, &text)],
        sels: Some(vec![(at + moved, at)]),
    })
}

/// `insertNewLineAboveCurrentLine` and `insertNewLineBelowCurrentLine`
/// (ScintillaEditView.cpp:4453, 4472): an EOL above or below the caret's line, and a lone caret at
/// the start of the new line.
fn blank_line(doc: &Doc, above: bool) -> Option<Change> {
    let line = doc.line_of(doc.main().1);
    let (at, caret) = if above {
        let start = doc.start(line);
        (start.saturating_sub(1), start)
    } else if line == doc.last_line() {
        (doc.text.len(), doc.text.len() + 1)
    } else {
        (doc.start(line + 1), doc.start(line + 1))
    };
    Some(Change {
        edits: vec![(at..at, "\n".into())],
        sels: Some(vec![(caret, caret)]),
    })
}

/// The columns a line's leading blanks take (`Document::GetLineIndentation`), and their bytes.
fn indentation(line: &str, tab: usize) -> (usize, usize) {
    let mut columns = 0;
    for (i, c) in line.char_indices() {
        match c {
            ' ' => columns += 1,
            '\t' => columns = (columns / tab + 1) * tab,
            _ => return (columns, i),
        }
    }
    (columns, line.len())
}

/// `CreateIndentation` (scintilla/src/Document.cxx): tabs first when the buffer uses them.
fn create_indentation(columns: usize, doc: &Doc) -> String {
    if doc.hard_tabs {
        "\t".repeat(columns / doc.tab) + &" ".repeat(columns % doc.tab)
    } else {
        " ".repeat(columns)
    }
}

/// Moves `pos` across `edits` (sorted, in the old text's offsets) into the new text's offsets.
fn map_pos(edits: &[(Range<usize>, String)], pos: usize) -> usize {
    let mut delta = 0isize;
    for (range, text) in edits {
        if range.end <= pos && range.start < pos {
            delta += text.len() as isize - range.len() as isize;
        } else if range.start < pos {
            return (range.start as isize + delta) as usize + (pos - range.start).min(text.len());
        }
    }
    (pos as isize + delta) as usize
}

/// `ScintillaEditView::setLineIndent` (ScintillaEditView.cpp:3482) with one selection: the line
/// gets `columns` of indentation (`SetLineIndentation`, nothing when it has them already), and the
/// selection, set forward, moves on when the indentation grew in bytes (:3493) or back when it
/// shrank (:3505), a position inside the old indentation going to the new one's end. Columns and
/// bytes can move opposite ways (two tabs become four spaces).
fn set_line_indent(doc: &Doc, line: usize, columns: usize) -> Change {
    let (old, bytes) = indentation(doc.line(line), doc.tab);
    let start = doc.start(line);
    let before = start + bytes;
    let edit = (old != columns).then(|| (start..before, create_indentation(columns, doc)));
    let after = edit
        .as_ref()
        .map_or(before, |(range, text)| range.start + text.len());
    let moved = |pos: usize| {
        if pos < before.min(after) || (after > before && pos < before) {
            pos
        } else if pos >= before {
            pos + after - before
        } else {
            after
        }
    };
    let (low, high) = doc.main_range();
    Change {
        edits: edit.into_iter().collect(),
        sels: Some(vec![(moved(low), moved(high))]),
    }
}

/// IDM_EDIT_INS_TAB (NppCommands.cpp:2062): one caret or a one-line selection takes one tab width
/// more indentation (`setLineIndent`); otherwise `SCI_TAB` ([`indent_each`]).
fn increase_indent(doc: &Doc) -> Option<Change> {
    let (anchor, caret) = doc.main();
    if doc.sels.len() == 1 && doc.line_of(anchor) == doc.line_of(caret) {
        let line = doc.line_of(caret);
        let (columns, _) = indentation(doc.line(line), doc.tab);
        return Some(set_line_indent(doc, line, columns + doc.tab));
    }
    Some(indent_each(doc, true))
}

/// IDM_EDIT_RMV_TAB (NppCommands.cpp:2063): one caret or a one-line selection loses one tab width
/// of indentation, plainly subtracted and floored at 0 (`setLineIndent`); otherwise `SCI_BACKTAB`
/// ([`indent_each`]).
fn decrease_indent(doc: &Doc) -> Option<Change> {
    let (anchor, caret) = doc.main();
    if doc.sels.len() == 1 && doc.line_of(anchor) == doc.line_of(caret) {
        let line = doc.line_of(caret);
        let (columns, _) = indentation(doc.line(line), doc.tab);
        return Some(set_line_indent(doc, line, columns.saturating_sub(doc.tab)));
    }
    Some(indent_each(doc, false))
}

/// `Document::GetColumn` (scintilla/src/Document.cxx:1831): the column of `pos`, a tab reaching
/// the next tab stop and any other character taking one.
fn column_at(doc: &Doc, pos: usize) -> usize {
    let start = doc.start(doc.line_of(pos));
    doc.text[start..pos].chars().fold(0, |column, c| {
        if c == '\t' {
            (column / doc.tab + 1) * doc.tab
        } else {
            column + 1
        }
    })
}

/// `SelectionPosition::MoveForInsertDelete` for `len` bytes deleted at `at`
/// (scintilla/src/Selection.cxx:68): a position after the deletion moves back, one inside it goes
/// to its start.
fn move_for_delete(pos: usize, at: usize, len: usize) -> usize {
    if pos <= at {
        pos
    } else if pos > at + len {
        pos - len
    } else {
        at
    }
}

impl Doc {
    fn reline(&mut self) {
        self.starts = std::iter::once(0)
            .chain(self.text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
    }

    fn shift_starts_after(&mut self, line: usize, delta: isize) {
        if delta != 0 {
            for start in &mut self.starts[line + 1..] {
                *start = (*start as isize + delta) as usize;
            }
        }
    }

    /// `Document::DeleteChars`, every selection moving as Scintilla moves it.
    fn delete(&mut self, at: usize, len: usize) {
        if len == 0 {
            return;
        }
        let inline = !self.text[at..at + len].contains('\n');
        let line = if inline { self.line_of(at) } else { 0 };
        self.text.replace_range(at..at + len, "");
        for (anchor, caret) in &mut self.sels {
            (*anchor, *caret) = (
                move_for_delete(*anchor, at, len),
                move_for_delete(*caret, at, len),
            );
        }
        if inline {
            self.shift_starts_after(line, -(len as isize));
        } else {
            self.reline();
        }
    }

    /// `Document::InsertString`, every selection moving as Scintilla moves it; the length
    /// inserted.
    fn insert(&mut self, at: usize, text: &str) -> usize {
        if text.is_empty() {
            return 0;
        }
        let inline = !text.contains('\n');
        let line = if inline { self.line_of(at) } else { 0 };
        self.text.insert_str(at, text);
        for sel in &mut self.sels {
            *sel = move_for_insert(*sel, at, text.len());
        }
        if inline {
            self.shift_starts_after(line, text.len() as isize);
        } else {
            self.reline();
        }
        text.len()
    }

    /// `Document::SetLineIndentation` (scintilla/src/Document.cxx:1806): the indentation becomes
    /// `columns` unless it already is; the position after it.
    fn set_line_indentation(&mut self, line: usize, columns: usize) -> usize {
        let (old, bytes) = indentation(self.line(line), self.tab);
        let start = self.start(line);
        if old == columns {
            return start + bytes;
        }
        let indent = create_indentation(columns, self);
        self.text.replace_range(start..start + bytes, &indent);
        for sel in &mut self.sels {
            let (a, c) = (
                move_for_delete(sel.0, start, bytes),
                move_for_delete(sel.1, start, bytes),
            );
            *sel = move_for_insert((a, c), start, indent.len());
        }
        self.shift_starts_after(line, indent.len() as isize - bytes as isize);
        start + indent.len()
    }

    /// Applies multi-line indentation for `top..=bottom` in a single linear pass, keeping
    /// `self.sels` and `self.starts` identical to running `set_line_indentation` from bottom to
    /// top.
    fn indent_range(&mut self, top: usize, bottom: usize, forwards: bool) {
        let step = self.tab;
        let range_end = self.end(bottom);
        let mut rebuilt = String::new();
        let mut replace_start: Option<usize> = None;
        struct LineChange {
            old_start: usize,
            old_bytes: usize,
            new_bytes: usize,
            cum_delta_before: isize,
        }
        let mut changes: Vec<LineChange> = Vec::new();
        let mut total_delta: isize = 0;

        for line in top..=bottom {
            let line_start = self.starts[line];
            let line_end = self.end(line);
            let line_text = &self.text[line_start..line_end];
            if !changes.is_empty() {
                self.starts[line] = (line_start as isize + total_delta) as usize;
                rebuilt.push('\n');
            }
            let (old_cols, old_bytes) = indentation(line_text, step);
            let new_cols = if forwards {
                if line_text.is_empty() {
                    continue;
                }
                old_cols + step
            } else {
                old_cols.saturating_sub(step)
            };
            if new_cols == old_cols {
                if !changes.is_empty() {
                    rebuilt.push_str(line_text);
                }
                continue;
            }
            if replace_start.is_none() {
                replace_start = Some(line_start);
                // Do not pre-reserve `lines * step` on unindent (which only shrinks or no-ops).
                let extra = if forwards {
                    (bottom - line + 1).saturating_mul(step)
                } else {
                    0
                };
                rebuilt.reserve((range_end - line_start).saturating_add(extra));
            }
            let indent = create_indentation(new_cols, self);
            changes.push(LineChange {
                old_start: line_start,
                old_bytes,
                new_bytes: indent.len(),
                cum_delta_before: total_delta,
            });
            total_delta += indent.len() as isize - old_bytes as isize;
            rebuilt.push_str(&indent);
            rebuilt.push_str(&line_text[old_bytes..]);
        }

        let Some(replace_start) = replace_start else {
            return;
        };
        self.text.replace_range(replace_start..range_end, &rebuilt);
        self.shift_starts_after(bottom, total_delta);

        let map_single = |pos: usize, other: usize| -> usize {
            let idx = changes.partition_point(|c| c.old_start <= pos);
            if idx == 0 {
                return pos;
            }
            let last = &changes[idx - 1];
            if pos > last.old_start + last.old_bytes {
                return (pos as isize
                    + last.cum_delta_before
                    + (last.new_bytes as isize - last.old_bytes as isize))
                    as usize;
            }
            // `pos` is inside `last`'s deleted indentation `old_start..=old_start + old_bytes`.
            let starts = pos < other;
            let after_del = move_for_delete(pos, last.old_start, last.old_bytes);
            let other_after_del = move_for_delete(other, last.old_start, last.old_bytes);
            let moved = if after_del > last.old_start
                || (after_del == last.old_start && after_del < other_after_del && starts)
            {
                after_del + last.new_bytes
            } else {
                after_del
            };
            (moved as isize + last.cum_delta_before) as usize
        };

        for (anchor, caret) in &mut self.sels {
            (*anchor, *caret) = (map_single(*anchor, *caret), map_single(*caret, *anchor));
        }
    }
}

/// `SCI_TAB` and `SCI_BACKTAB`: `Editor::Indent` (scintilla/src/Editor.cxx:4197) ported loop for
/// loop, each selection in turn (creation order) on the document the earlier ones left (so two carets in one line's
fn line_selection_span(
    doc: &Doc,
    anchor: usize,
    caret: usize,
    anchor_line: usize,
    caret_line: usize,
) -> (usize, usize) {
    let top = anchor_line.min(caret_line);
    let mut bottom = anchor_line.max(caret_line);
    if doc.start(bottom) == anchor || doc.start(bottom) == caret {
        bottom -= 1;
    }
    (top, bottom)
}

fn reselect_whole_lines(
    anchor_line: usize,
    caret_line: usize,
    anchor_at_line_start: bool,
    caret_at_line_start: bool,
    start_at: impl Fn(usize) -> usize,
) -> (usize, usize) {
    if anchor_line < caret_line {
        let caret_to = if caret_at_line_start {
            caret_line
        } else {
            caret_line + 1
        };
        (start_at(caret_to), start_at(anchor_line))
    } else {
        let anchor_to = if anchor_at_line_start {
            anchor_line
        } else {
            anchor_line + 1
        };
        (start_at(caret_line), start_at(anchor_to))
    }
}

fn indent_single_multiline(
    doc: &Doc,
    anchor: usize,
    caret: usize,
    anchor_line: usize,
    caret_line: usize,
    forwards: bool,
) -> Change {
    let step = doc.tab;
    let anchor_at_line_start = anchor == doc.start(anchor_line);
    let caret_at_line_start = caret == doc.start(caret_line);
    let (top, bottom) = line_selection_span(doc, anchor, caret, anchor_line, caret_line);
    let mut edits = Vec::new();
    let mut total_delta: isize = 0;
    for line in top..=bottom {
        let line_text = doc.line(line);
        if forwards && line_text.is_empty() {
            continue;
        }
        let (old_cols, old_bytes) = indentation(line_text, step);
        let new_cols = if forwards {
            old_cols + step
        } else {
            old_cols.saturating_sub(step)
        };
        if new_cols == old_cols {
            continue;
        }
        let new_indent = create_indentation(new_cols, doc);
        let (range, text) = one_edit(&line_text[..old_bytes], &new_indent);
        let start = doc.start(line);
        edits.push((start + range.start..start + range.end, text));
        total_delta += new_indent.len() as isize - old_bytes as isize;
    }
    let doc_start_of = |line: usize| doc.starts.get(line).copied().unwrap_or(doc.text.len());
    let shifted = |line: usize| {
        if line <= top {
            doc_start_of(line)
        } else {
            (doc_start_of(line) as isize + total_delta) as usize
        }
    };
    let (new_caret, new_anchor) = reselect_whole_lines(
        anchor_line,
        caret_line,
        anchor_at_line_start,
        caret_at_line_start,
        shifted,
    );
    Change {
        edits,
        sels: Some(vec![(new_anchor, new_caret)]),
    }
}

fn indent_single_line_selection(live: &mut Doc, sel_idx: usize, step: usize, forwards: bool) {
    let (anchor, mut caret) = live.sels[sel_idx];
    let line = live.line_of(caret);
    if forwards {
        let start = anchor.min(caret);
        live.delete(start, anchor.max(caret) - start);
        caret = live.sels[sel_idx].1;
    }
    let (indent, _) = indentation(live.line(line), step);
    let column = column_at(live, caret);
    let at = if column <= indent {
        let columns = if forwards {
            indent + step - indent % step
        } else {
            indent.saturating_sub(step)
        };
        live.set_line_indentation(line, columns)
    } else if forwards {
        let spaces = if live.hard_tabs {
            "\t".to_string()
        } else {
            " ".repeat(live.tab - column % live.tab)
        };
        caret + live.insert(caret, &spaces)
    } else {
        let stop = ((column - 1) / live.tab) * live.tab;
        let mut pos = caret;
        while column_at(live, pos) > stop {
            pos = live.text[..pos]
                .char_indices()
                .next_back()
                .map_or(0, |(i, _)| i);
        }
        pos
    };
    live.sels[sel_idx] = (at, at);
}

/// indentation indent it twice). On one line, Tab replaces the selection and indents the line from
/// its indentation or inserts spaces to the next tab stop; Backtab dedents the line from its
/// indentation or moves the caret back to the previous tab stop. Several lines take
/// `Document::Indent` (Document.cxx:1908): Tab skips empty lines, a last line selected only at its
/// start is left out, and the lines end selected whole.
fn indent_each(doc: &Doc, forwards: bool) -> Change {
    let step = doc.tab;
    if doc.order.len() == 1 {
        let (anchor, caret) = doc.main();
        let (anchor_line, caret_line) = (doc.line_of(anchor), doc.line_of(caret));
        if anchor_line != caret_line {
            return indent_single_multiline(doc, anchor, caret, anchor_line, caret_line, forwards);
        }
    }

    let mut live = Doc::new(doc.text.clone(), doc.sels.clone(), doc.main, doc.tab);
    live.hard_tabs = doc.hard_tabs;
    for &r in &doc.order {
        let (anchor, caret) = live.sels[r];
        let (anchor_line, caret_line) = (live.line_of(anchor), live.line_of(caret));
        if anchor_line == caret_line {
            indent_single_line_selection(&mut live, r, step, forwards);
            continue;
        }
        let anchor_at_line_start = anchor == live.start(anchor_line);
        let caret_at_line_start = caret == live.start(caret_line);
        let (top, bottom) = line_selection_span(&live, anchor, caret, anchor_line, caret_line);
        live.indent_range(top, bottom, forwards);
        let start_of = |line: usize| live.starts.get(line).copied().unwrap_or(live.text.len());
        let (new_caret, new_anchor) = reselect_whole_lines(
            anchor_line,
            caret_line,
            anchor_at_line_start,
            caret_at_line_start,
            start_of,
        );
        live.sels[r] = (new_anchor, new_caret);
    }
    // The line count never changes, so each changed line is one edit.
    let edits = (0..=doc.last_line())
        .filter(|&line| doc.line(line) != live.line(line))
        .map(|line| {
            let (range, text) = one_edit(doc.line(line), live.line(line));
            let start = doc.start(line);
            (start + range.start..start + range.end, text)
        })
        .collect();
    Change {
        edits,
        sels: Some(in_creation_order(&live.sels, doc)),
    }
}

/// The Scintilla messages macro playback performs with Notepad++'s model of them rather than a Zed
/// action, because Zed's action would change other text (docs/spec/09-macros-run-tools.md,
/// MACRO-PLAY-1).
pub(super) const MODELLED: &[&str] =
    &["SCI_DELWORDLEFT", "SCI_DELWORDRIGHT", "SCI_DELWORDRIGHTEND"];

/// Performs the [`MODELLED`] message `name` on `editor`'s document.
pub(crate) fn play_message(name: &str, editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let Some(doc) = Doc::read(editor, cx) else {
        return;
    };
    let change = match name {
        "SCI_DELWORDLEFT" | "SCI_DELWORDRIGHT" | "SCI_DELWORDRIGHTEND" => {
            del_word(&doc, name, crate::preferences::word_chars(cx))
        }
        _ => return,
    };
    apply(editor, change, window, cx);
}

/// `SCI_DELWORDLEFT`, `SCI_DELWORDRIGHT`, `SCI_DELWORDRIGHTEND`: `Editor::DelWordOrLine`
/// (scintilla/src/Editor.cxx:3858-3925). Each selection in turn, in creation order, deletes from
/// its caret to `NextWordStart` back, `NextWordStart` forward or `NextWordEnd` forward, whatever
/// it selects, a rightward one collapsing its selection to the caret first; the other positions move as `DeleteChars` moves them. Notepad++ keeps additional
/// selections (`SCI_SETADDITIONALSELECTIONTYPING`, Notepad_plus.cpp:418), so all of them act.
fn del_word(doc: &Doc, name: &str, words: npp_core::char_class::WordChars) -> Change {
    use npp_core::char_class::{next_word_end, next_word_start};
    let mut live = Doc::new(doc.text.clone(), doc.sels.clone(), doc.main, doc.tab);
    live.hard_tabs = doc.hard_tabs;
    for &r in &doc.order {
        let caret = live.sels[r].1;
        // Rightwards, the selection becomes its caret first (`RealizeVirtualSpace`, :3874).
        if name != "SCI_DELWORDLEFT" {
            live.sels[r] = (caret, caret);
        }
        let (start, end) = match name {
            "SCI_DELWORDLEFT" => (next_word_start(&live.text, caret, false, words), caret),
            "SCI_DELWORDRIGHT" => (caret, next_word_start(&live.text, caret, true, words)),
            _ => (caret, next_word_end(&live.text, caret, true, words)),
        };
        live.delete(start, end - start);
    }
    let edits = (live.text != doc.text)
        .then(|| one_edit(&doc.text, &live.text))
        .into_iter()
        .collect();
    Change {
        edits,
        sels: Some(in_creation_order(&live.sels, doc)),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use editor::{Editor, MultiBufferOffset};
    use gpui::{Entity, Focusable as _, VisualTestContext};
    use workspace::{MultiWorkspace, NewFile, Workspace};

    /// A workspace window set up as `main` sets Tessera up, holding one untitled editor.
    pub(in crate::commands) async fn editor_window(
        cx: &mut gpui::TestAppContext,
    ) -> (
        gpui::WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Editor>,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        cx.update(crate::preferences::replace_tabs_by_spaces);
        let project = project::Project::test(app_state.fs.clone(), [], cx).await;
        let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &NewFile, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an untitled editor");
        (window, workspace, editor)
    }

    /// Sets the editor's text and selections from `marked` (`ˇ` a caret, `«…ˇ»` a selection).
    pub(in crate::commands) fn set_marked(
        editor: &Entity<Editor>,
        marked: &str,
        cx: &mut VisualTestContext,
    ) {
        let (text, ranges) = util::test::marked_text_ranges(marked, true);
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text(text, window, cx);
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges(
                    ranges
                        .into_iter()
                        .map(|range| MultiBufferOffset(range.start)..MultiBufferOffset(range.end)),
                )
            });
            window.focus(&editor.focus_handle(cx), cx);
        });
        cx.run_until_parked();
    }

    /// The editor's text with its selections marked, as `set_marked` reads them.
    pub(in crate::commands) fn marked(
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> String {
        editor.update(cx, |editor, cx| {
            let text = editor.text(cx);
            let snapshot = editor.display_snapshot(cx);
            let ranges: Vec<_> = editor
                .selections
                .all::<MultiBufferOffset>(&snapshot)
                .into_iter()
                .map(|s| {
                    if s.reversed {
                        s.end.0..s.start.0
                    } else {
                        s.start.0..s.end.0
                    }
                })
                .collect();
            util::test::generate_marked_text(&text, &ranges, true)
        })
    }

    /// Sends `idm` as the menu does: through `commands::run`, which only modules' lists reach.
    pub(in crate::commands) fn send(
        idm: &str,
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) {
        workspace.update_in(cx, |workspace, window, cx| {
            crate::commands::run(idm, workspace, window, cx)
                .unwrap_or_else(|| panic!("{idm} is not performed"))
                .detach()
        });
        cx.run_until_parked();
    }

    fn undo(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        editor.update_in(cx, |editor, window, cx| {
            editor.undo(&editor::actions::Undo, window, cx);
            editor.text(cx)
        })
    }

    /// Runs each (IDM, before, after) case. An `after` with markers is compared with the
    /// selections too; one without, as text only. One Undo restores the text before.
    pub(super) async fn check(cases: &[(&str, &str, &str)], cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (idm, before, after) in cases {
            set_marked(&editor, before, cx);
            editor.update(cx, |editor, cx| {
                editor
                    .buffer()
                    .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx))
            });
            send(idm, &workspace, cx);
            let result = marked(&editor, cx);
            if after.contains(['ˇ', '«', '»']) {
                assert_eq!(result, *after, "{idm} on {before:?}");
            } else {
                let text = editor.read_with(cx, |editor, cx| editor.text(cx));
                assert_eq!(text, *after, "{idm} on {before:?}");
            }
            let (unmarked, _) = util::test::marked_text_ranges(before, true);
            if unmarked != *after.replace(['ˇ', '«', '»'], "") {
                assert_eq!(
                    undo(&editor, cx),
                    unmarked,
                    "one Undo reverts {idm} on {before:?}"
                );
            }
        }
    }

    /// Line operations, each "after" written from the cited Notepad++ code. With no selection the
    /// whole document is the scope; a one-line selection is refused (NppCommands.cpp:950).
    const LINE_CASES: &[(&str, &str, &str)] = &[
        // Sorters.h: LexicographicSorter compares UTF-16 strings, uppercase before lowercase.
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
            "cˇ\nB\na",
            "B\na\nc",
        ),
        // Over the whole document the empty line after the final EOL is sorted too (sortLines).
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
            "bˇ\na\n",
            "\na\nb",
        ),
        // A selection sorts its lines and is put back over them (NppCommands.cpp:1056).
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
            "z\n«c\nbˇ»\na",
            "z\n«b\ncˇ»\na",
        ),
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
            "«bˇ»\na",
            "«bˇ»\na",
        ),
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING",
            "aˇ\nc\nb",
            "c\nb\na",
        ),
        (
            "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_ASCENDING",
            "cˇ\nB\na",
            "a\nB\nc",
        ),
        (
            "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_DESCENDING",
            "aˇ\nB\nc",
            "c\nB\na",
        ),
        // `_wcsicmp` in the C locale folds A-Z only: É (U+00C9) stays before é (U+00E9), so
        // "Éb" sorts first although "éa" < "éb" once both are lowercased.
        (
            "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_ASCENDING",
            "éaˇ\nÉb",
            "Éb\néa",
        ),
        (
            "IDM_EDIT_SORTLINES_LENGTH_ASCENDING",
            "cccˇ\na\nbb",
            "a\nbb\nccc",
        ),
        (
            "IDM_EDIT_SORTLINES_LENGTH_DESCENDING",
            "aˇ\nccc\nbb",
            "ccc\nbb\na",
        ),
        ("IDM_EDIT_SORTLINES_REVERSE_ORDER", "aˇ\nb\nc", "c\nb\na"),
        // IntegerSorter (Sorters.h:156-500): digit runs as numbers, negatives first.
        (
            "IDM_EDIT_SORTLINES_INTEGER_ASCENDING",
            "10ˇ\n9\n-1",
            "-1\n9\n10",
        ),
        (
            "IDM_EDIT_SORTLINES_INTEGER_DESCENDING",
            "9ˇ\n10\n-1",
            "10\n9\n-1",
        ),
        // DecimalDotSorter and DecimalCommaSorter (Sorters.h:603-633).
        (
            "IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING",
            "1.5ˇ\n1.25\n0.5",
            "0.5\n1.25\n1.5",
        ),
        (
            "IDM_EDIT_SORTLINES_DECIMALDOT_DESCENDING",
            "1.25ˇ\n1.5\n0.5",
            "1.5\n1.25\n0.5",
        ),
        (
            "IDM_EDIT_SORTLINES_DECIMALCOMMA_ASCENDING",
            "1,5ˇ\n1,25\n0,5",
            "0,5\n1,25\n1,5",
        ),
        (
            "IDM_EDIT_SORTLINES_DECIMALCOMMA_DESCENDING",
            "1,25ˇ\n1,5\n0,5",
            "1,5\n1,25\n0,5",
        ),
        // A key that does not parse stops the sort and changes nothing (NppCommands.cpp:1044);
        // with no selection nothing is reselected, so the caret stays.
        (
            "IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING",
            "2\n1ˇ\n-",
            "2\n1ˇ\n-",
        ),
        // removeAnyDuplicateLines: later repeats go; the trailing empty line is a line.
        ("IDM_EDIT_REMOVE_ANY_DUP_LINES", "aˇ\nb\na\nb\nc", "a\nb\nc"),
        ("IDM_EDIT_REMOVE_ANY_DUP_LINES", "aˇ\n\na\n", "a\n"),
        ("IDM_EDIT_REMOVE_ANY_DUP_LINES", "«aˇ»\na", "«aˇ»\na"),
        // removeDuplicateLines: only a line equal to the one above it goes.
        (
            "IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES",
            "aˇ\na\nb\na\na",
            "a\nb\na",
        ),
        (
            "IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES",
            "aˇ\n\n\nb",
            "a\n\nb",
        ),
        // An empty last line has no EOL, so it never equals the line above.
        ("IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES", "aˇ\n\n", "a\n\n"),
        // Inside a selection an empty line has its EOL, so it can repeat the one above.
        (
            "IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES",
            "«a\n\n\nˇ»b",
            "a\n\nb",
        ),
        // removeEmptyLine: `^[\r\n]+` goes, then an empty last line takes its EOL.
        ("IDM_EDIT_REMOVEEMPTYLINES", "aˇ\n\n\nb\n", "a\nb"),
        ("IDM_EDIT_REMOVEEMPTYLINES", "ˇ\n\na", "a"),
        ("IDM_EDIT_REMOVEEMPTYLINES", "aˇ\n  \n\nb", "a\n  \nb"),
        // In a selection `^[\r\n]+` takes the selected empty lines with their EOLs
        // (Notepad_plus.cpp:1791-1800); the selection ends at a line start, so the last-line
        // pass returns.
        ("IDM_EDIT_REMOVEEMPTYLINES", "a\n«\n\nˇ»b", "a\nb"),
        // The regex cannot match past the selection (FindReplaceDlg.cpp:3576), and the last-line
        // pass returns unless the selection reaches the end (Notepad_plus.cpp:1812): one selected
        // space of a blank line removes nothing; one selected EOL goes alone.
        (
            "IDM_EDIT_REMOVEEMPTYLINESWITHBLANK",
            "a\n« ˇ» \nb",
            "a\n« ˇ» \nb",
        ),
        (
            "IDM_EDIT_REMOVEEMPTYLINESWITHBLANK",
            "a\n«  \n\t\nˇ»b",
            "a\nb",
        ),
        ("IDM_EDIT_REMOVEEMPTYLINES", "a\n«\nˇ»\nb", "a\n\nb"),
        // A selection reaching the end takes the last-line pass: a trailing blank line goes with
        // the EOL before it.
        ("IDM_EDIT_REMOVEEMPTYLINESWITHBLANK", "x\n«a\n  ˇ»", "x\na"),
        (
            "IDM_EDIT_REMOVEEMPTYLINESWITHBLANK",
            "aˇ\n  \n\t\nb\n \t",
            "a\nb",
        ),
        // SCI_LINESJOIN: an EOL becomes a space unless a space precedes it; indentation stays.
        ("IDM_EDIT_JOIN_LINES", "«a\nb\ncˇ»", "«a b cˇ»"),
        ("IDM_EDIT_JOIN_LINES", "«a \n  bˇ»", "«a   bˇ»"),
        ("IDM_EDIT_JOIN_LINES", "aˇ\nb", "aˇ\nb"),
        // insertNewLineAboveCurrentLine / BelowCurrentLine: a bare EOL, the caret on it.
        ("IDM_EDIT_BLANKLINEABOVECURRENT", "a\nbˇc", "a\nˇ\nbc"),
        ("IDM_EDIT_BLANKLINEABOVECURRENT", "aˇb", "ˇ\nab"),
        ("IDM_EDIT_BLANKLINEBELOWCURRENT", "aˇb\nc", "ab\nˇ\nc"),
        ("IDM_EDIT_BLANKLINEBELOWCURRENT", "a\nbˇ", "a\nb\nˇ"),
        // NppCommands.cpp:2062: a caret's line takes one tab width (4, Tessera's) and the caret
        // moves with the text; a multi-line selection takes SCI_TAB, which skips empty lines
        // and a last line selected only at its start (Editor::Indent).
        ("IDM_EDIT_INS_TAB", "abˇc", "    abˇc"),
        ("IDM_EDIT_INS_TAB", "  «abˇ»", "      «abˇ»"),
        ("IDM_EDIT_INS_TAB", "«a\n\nbˇ»", "«    a\n\n    bˇ»"),
        ("IDM_EDIT_INS_TAB", "«a\nˇ»b", "«    a\nˇ»b"),
        // Several carets take SCI_TAB one by one: in the indentation, the next indent stop;
        // past it, spaces to the next tab stop.
        ("IDM_EDIT_INS_TAB", "  ˇa\nˇb", "    ˇa\n    ˇb"),
        ("IDM_EDIT_INS_TAB", "aˇb\ncˇd", "a   ˇb\nc   ˇd"),
        // Two carets in one line's indentation indent it twice; the first, moved to the line
        // start by the second's rewrite, stays there.
        ("IDM_EDIT_INS_TAB", "  ˇ  ˇabc", "ˇ            ˇabc"),
        // NppCommands.cpp:2088: SCI_LINEDUPLICATE (Editor::Duplicate, Editor.cxx:3297) copies
        // the line of each selection's caret below it; the selection stays, a start endpoint at
        // the insertion point moving with it (SelectionRange::MoveForInsertDelete).
        (
            "IDM_EDIT_DUP_LINE",
            "one\ntwˇo\nthree",
            "one\ntwˇo\ntwo\nthree",
        ),
        (
            "IDM_EDIT_DUP_LINE",
            "«one\ntwˇ»o\nthree",
            "«one\ntwˇ»o\ntwo\nthree",
        ),
        ("IDM_EDIT_DUP_LINE", "«a\nˇ»b", "«a\nˇ»b\nb"),
        ("IDM_EDIT_DUP_LINE", "twoˇ\nx", "twoˇ\ntwo\nx"),
        ("IDM_EDIT_DUP_LINE", "«twoˇ»\nx", "«twoˇ»\ntwo\nx"),
        // Two carets on one line copy it twice.
        ("IDM_EDIT_DUP_LINE", "aˇb ˇc", "aˇb ˇc\nab c\nab c"),
        // NppCommands.cpp:2063: a caret's line loses one tab width of indentation, plainly
        // subtracted (6 - 4 = 2), and the selection moves back with the text
        // (setLineIndent, ScintillaEditView.cpp:3505).
        ("IDM_EDIT_RMV_TAB", "      abˇc", "  abˇc"),
        ("IDM_EDIT_RMV_TAB", "        abˇc", "    abˇc"),
        ("IDM_EDIT_RMV_TAB", "  ˇ    abc", "  ˇabc"),
        ("IDM_EDIT_RMV_TAB", "  aˇ", "aˇ"),
        ("IDM_EDIT_RMV_TAB", "  «abˇ»", "«abˇ»"),
        // Two tabs (8 columns) become four spaces: fewer columns, more bytes, and the selection
        // moves on (setLineIndent, ScintillaEditView.cpp:3493).
        ("IDM_EDIT_RMV_TAB", "\t\tabˇc", "    abˇc"),
        ("IDM_EDIT_RMV_TAB", "\tˇ\tabc", " ˇ   abc"),
        // A multi-line selection takes SCI_BACKTAB (Editor::Indent, Document::Indent): every
        // line loses a tab width, an empty one has none to lose, a tab is a tab width.
        ("IDM_EDIT_RMV_TAB", "«    abc\n    defˇ»", "«abc\ndefˇ»"),
        ("IDM_EDIT_RMV_TAB", "«    abc\n\n\tdefˇ»", "«abc\n\ndefˇ»"),
        ("IDM_EDIT_RMV_TAB", "«ˇ    a\n      b»", "«ˇa\n  b»"),
        // Multi-selection combining a multi-line selection ending at line start with another caret.
        (
            "IDM_EDIT_RMV_TAB",
            "«    a\n    b\nˇ»c\nˇd",
            "«a\nb\nˇ»c\nˇd",
        ),
        (
            "IDM_EDIT_INS_TAB",
            "«a\nb\nˇ»c\nˇd",
            "«    a\n    b\nˇ»c\n    ˇd",
        ),
        // Several carets: in the indentation the line dedents; past it the caret only moves back
        // to the previous tab stop.
        ("IDM_EDIT_RMV_TAB", "    ˇa\n  ˇb", "ˇa\nˇb"),
        // Scintilla takes the selections in turn (Editor.cxx:4205, 4237): two carets in one
        // line's 8-space indentation each take an indent off, leaving none.
        ("IDM_EDIT_RMV_TAB", "    ˇ    ˇabc", "ˇabc"),
        ("IDM_EDIT_RMV_TAB", "abcdeˇf\nxˇy", "abcdˇef\nˇxy"),
        // NppCommands.cpp:2149, 2153: SCI_MOVESELECTEDLINESUP / DOWN (Editor::MoveSelectedLines,
        // Editor.cxx:1044): the main selection's lines move and end selected, the caret at their
        // start (SetSelection takes the caret first, Editor.cxx:679 and 1112).
        ("IDM_EDIT_LINE_UP", "one\ntwˇo\nthree", "«ˇtwo\n»one\nthree"),
        (
            "IDM_EDIT_LINE_DOWN",
            "one\ntwˇo\nthree",
            "one\nthree\n«ˇtwo»",
        ),
        (
            "IDM_EDIT_LINE_DOWN",
            "«one\ntwˇ»o\nthree",
            "three\n«ˇone\ntwo»",
        ),
        // The last line, without an EOL, takes one when it moves up (appendEol).
        ("IDM_EDIT_LINE_UP", "one\ntwˇo", "«ˇtwo\n»one"),
        ("IDM_EDIT_LINE_UP", "one\nˇ", "«ˇ\n»one"),
        // Nowhere to go: the first line up, the last line down.
        ("IDM_EDIT_LINE_UP", "onˇe\ntwo", "onˇe\ntwo"),
        ("IDM_EDIT_LINE_DOWN", "one\ntwˇo", "one\ntwˇo"),
        // Several selections are not rectangular: only the main one's lines move.
        ("IDM_EDIT_LINE_UP", "a\nbˇ\ncˇ", "a\n«ˇc\n»b"),
        // Several selections that are not a rectangle are not sorted (NppCommands.cpp:956): here
        // the carets skip a line.
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
            "ˇb\nx\nˇa",
            "ˇb\nx\nˇa",
        ),
        // A rectangle sorts its lines by the text between its columns (NppCommands.cpp:959-970,
        // getSortKey): by "3", "1", "2", where the whole lines are already in order.
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
            "a«3ˇ»\nb«1ˇ»\nc«2ˇ»",
            "b1\nc2\na3",
        ),
        // A thin selection (equal columns) keys on the rest of each line.
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING",
            "aˇ1x\nbˇ3x\ncˇ2x",
            "b3x\nc2x\na1x",
        ),
        // A line too short for the rectangle has an empty key and sorts first.
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
            "ab«2ˇ»\naˇ\ncd«1ˇ»",
            "a\ncd1\nab2",
        ),
        // A rectangle across a tab: display column 4 is after the tab on one line and after four
        // spaces on the other, so it is one block (tab width 4). Notepad++ keys on the offsets of
        // the rectangle's anchor and caret (NppCommands.cpp:966-969), here 1 and 5, so the keys
        // are "b" and "   a".
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
            "\t«bˇ»\n    «aˇ»",
            "    a\n\tb",
        ),
        // A short last line: its corner gets the missing columns as virtual space.
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING",
            "ab«1ˇ»\ncd«2ˇ»\naˇ",
            "cd2\nab1\na",
        ),
    ];

    /// Blank operations (NppCommands.cpp:2221–2278); with a caret the whole document, with a
    /// selection its lines, the selection widened over them.
    const BLANK_CASES: &[(&str, &str, &str)] = &[
        ("IDM_EDIT_TRIMTRAILING", "a  \nb\t\n c ˇ", "a\nb\n cˇ"),
        // Only the blanks go, so a caret elsewhere stays by its text.
        ("IDM_EDIT_TRIM_BOTH", "  abˇc  \nd", "abˇc\nd"),
        (
            "IDM_EDIT_TRIMTRAILING",
            "x  \n«a  \nbˇ» \nc  ",
            "x  \n«a\nbˇ»\nc  ",
        ),
        ("IDM_EDIT_TRIMLINEHEAD", "  aˇ\n\t b ", "aˇ\nb "),
        ("IDM_EDIT_TRIM_BOTH", " a ˇ\n\tb\t", "aˇ\nb"),
        // SCI_LINESJOIN: an empty line adds no second space.
        ("IDM_EDIT_EOL2WS", "aˇ\nb\n\nc", "a b c"),
        ("IDM_EDIT_EOL2WS", "x\n«a\nbˇ»\ny", "x\na b\ny"),
        ("IDM_EDIT_TRIMALL", " a \n b ˇ", "a b"),
        // Tab stops every 4 columns, Zed's default tab size.
        ("IDM_EDIT_TAB2SW", "a\tb\n\tcˇ", "a   b\n    cˇ"),
        // newCurrentPos is never counted on a caret line without a tab: the caret goes to its start.
        ("IDM_EDIT_TAB2SW", "a\tb\ncˇd", "a   b\nˇcd"),
        (
            "IDM_EDIT_TAB2SW",
            "x\n«\ta\n\tbˇ»\n\ty",
            "x\n«    a\n    bˇ»\n\ty",
        ),
        ("IDM_EDIT_SW2TAB_ALL", "a       bˇ", "a\t\tbˇ"),
        // A single space reaching a tab stop stays a space when no blank follows it.
        ("IDM_EDIT_SW2TAB_ALL", "abc dˇ", "abc d"),
        ("IDM_EDIT_SW2TAB_LEADING", "        aˇ  b", "\t\taˇ  b"),
        ("IDM_EDIT_SW2TAB_LEADING", "a       bˇ", "a       b"),
    ];

    /// changeCase (ScintillaEditView.cpp:3726) on each selection, which stays over the result.
    const CASE_CASES: &[(&str, &str, &str)] = &[
        // A letter after a non-alphanumeric starts a word; after a quote that follows an
        // alphanumeric it does not (it's). FORCE lowers the rest, BLEND keeps it.
        (
            "IDM_EDIT_PROPERCASE_FORCE",
            "«hELLO wORLD it's x-rayˇ»",
            "«Hello World It's X-Rayˇ»",
        ),
        (
            "IDM_EDIT_PROPERCASE_BLEND",
            "«hELLO wORLD it's x-rayˇ»",
            "«HELLO WORLD It's X-Rayˇ»",
        ),
        ("IDM_EDIT_PROPERCASE_FORCE", "abˇc", "abˇc"),
        // A sentence starts after . ! ? not followed by an alphanumeric; a lone i is I.
        (
            "IDM_EDIT_SENTENCECASE_FORCE",
            "«hELLO. wORLD! i AM 3.5 x i amˇ»",
            "«Hello. World! I am 3.5 x I amˇ»",
        ),
        (
            "IDM_EDIT_SENTENCECASE_BLEND",
            "«hELLO. wORLDˇ»",
            "«HELLO. WORLDˇ»",
        ),
        // NppCommands.cpp:2169, 2173, 2193: the selection only (convertSelectedTextTo,
        // ScintillaEditView.cpp:3883); a caret converts nothing.
        ("IDM_EDIT_UPPERCASE", "«helloˇ» world", "«HELLOˇ» world"),
        ("IDM_EDIT_UPPERCASE", "helˇlo", "helˇlo"),
        ("IDM_EDIT_LOWERCASE", "«HELLOˇ» World", "«helloˇ» World"),
        ("IDM_EDIT_LOWERCASE", "HELˇLO", "HELˇLO"),
        // CharUpperW maps one UTF-16 unit to one, so ß stays.
        ("IDM_EDIT_UPPERCASE", "«straßeˇ»", "«STRAßEˇ»"),
        // changeCase works on UTF-16 units (ScintillaEditView.cpp:3704, 3735): a supplementary
        // letter is two surrogates, neither a letter, so it stays and counts as a non-letter.
        ("IDM_EDIT_UPPERCASE", "«a\u{10428}bˇ»", "«A\u{10428}Bˇ»"),
        ("IDM_EDIT_LOWERCASE", "«A\u{10400}Bˇ»", "«a\u{10400}bˇ»"),
        (
            "IDM_EDIT_PROPERCASE_FORCE",
            "«\u{10428}xˇ»",
            "«\u{10428}Xˇ»",
        ),
        // INVERTCASE: a lowercase letter goes up, anything else down (ScintillaEditView.cpp:3824).
        (
            "IDM_EDIT_INVERTCASE",
            "«Hello, Worldˇ»!",
            "«hELLO, wORLDˇ»!",
        ),
        ("IDM_EDIT_INVERTCASE", "Helˇlo", "Helˇlo"),
        // Redaction keeps EOLs; without Shift each character becomes █.
        ("IDM_EDIT_REDACT_SELECTION", "«ab\ncˇ» d", "██\n█ d"),
    ];

    #[gpui::test]
    async fn case_conversions_and_redaction_edit_as_notepad_plus_plus_does(
        cx: &mut gpui::TestAppContext,
    ) {
        check(CASE_CASES, cx).await;
    }

    /// With Shift held, Redact Selection masks with ● (NppCommands.cpp:716).
    #[gpui::test]
    async fn redaction_with_shift_uses_bullets(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "«abˇ» c", cx);
        cx.simulate_modifiers_change(gpui::Modifiers::shift());
        send("IDM_EDIT_REDACT_SELECTION", &workspace, cx);
        let text = editor.read_with(cx, |editor, cx| editor.text(cx));
        assert_eq!(text, "●● c");
        assert_eq!(undo(&editor, cx), "ab c");
    }

    /// ranDOm CasE changes only the case of letters, at random (ScintillaEditView.cpp:3834).
    #[gpui::test]
    async fn random_case_changes_only_case(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let before = "abcdefghijklmnopqrstuvwxyz, 1 2 3";
        set_marked(&editor, &format!("«{before}ˇ»"), cx);
        send("IDM_EDIT_RANDOMCASE", &workspace, cx);
        let after = editor.read_with(cx, |editor, cx| editor.text(cx));
        assert_eq!(after.to_lowercase(), before);
        assert!(after.chars().any(|c| c.is_uppercase()), "{after}");
        assert_eq!(undo(&editor, cx), before);
    }

    /// Multi-select with search flags (NppCommands.cpp:2329, 2353; Editor::MultipleSelectAdd).
    const MULTI_SELECT_CASES: &[(&str, &str, &str)] = &[
        // Add Each: a caret takes its word, then every match after it, then before it.
        (
            "IDM_EDIT_MULTISELECTALLMATCHCASE",
            "ˇfoo Foo foo food",
            "«fooˇ» Foo «fooˇ» «fooˇ»d",
        ),
        (
            "IDM_EDIT_MULTISELECTALLWHOLEWORD",
            "ˇfoo Foo foo food",
            "«fooˇ» «Fooˇ» «fooˇ» food",
        ),
        (
            "IDM_EDIT_MULTISELECTALLMATCHCASEWHOLEWORD",
            "food Foo «fooˇ» foo",
            "food Foo «fooˇ» «fooˇ»",
        ),
        // Add Next: one more match, searching on from the main selection and wrapping.
        (
            "IDM_EDIT_MULTISELECTNEXTMATCHCASE",
            "«fooˇ» Foo foo",
            "«fooˇ» Foo «fooˇ»",
        ),
        (
            "IDM_EDIT_MULTISELECTNEXTMATCHCASE",
            "foˇo bar foo",
            "«fooˇ» bar foo",
        ),
        (
            "IDM_EDIT_MULTISELECTNEXTWHOLEWORD",
            "«fooˇ» food Foo",
            "«fooˇ» food «Fooˇ»",
        ),
        (
            "IDM_EDIT_MULTISELECTNEXTMATCHCASEWHOLEWORD",
            "foo Foo food «fooˇ»",
            "«fooˇ» Foo food «fooˇ»",
        ),
        // Without Match Case, text is compared folded as Scintilla folds it (Document.cxx:2428,
        // CaseConvert.cxx): ß is ss both ways, the ﬀ ligature is ff (a match longer than the
        // selection), the Kelvin sign is k.
        (
            "IDM_EDIT_MULTISELECTNEXTWHOLEWORD",
            "«Straßeˇ» STRASSE",
            "«Straßeˇ» «STRASSEˇ»",
        ),
        (
            "IDM_EDIT_MULTISELECTNEXTWHOLEWORD",
            "«STRASSEˇ» straße",
            "«STRASSEˇ» «straßeˇ»",
        ),
        (
            "IDM_EDIT_MULTISELECTALLWHOLEWORD",
            "«ffˇ» \u{fb00} FF",
            "«ffˇ» «\u{fb00}ˇ» «FFˇ»",
        ),
        (
            "IDM_EDIT_MULTISELECTNEXTWHOLEWORD",
            "«\u{fb00}ˇ» ff",
            "«\u{fb00}ˇ» «ffˇ»",
        ),
        (
            "IDM_EDIT_MULTISELECTNEXTWHOLEWORD",
            "«kˇ» \u{212a}",
            "«kˇ» «\u{212a}ˇ»",
        ),
        // Word edges use Scintilla's classes (Document::WordCharacterClass, Document.cxx:2049):
        // an em dash is punctuation, so `K` before it is a whole word; a combining mark is a
        // word character, so `k` before one is not.
        (
            "IDM_EDIT_MULTISELECTNEXTWHOLEWORD",
            "«kˇ» K\u{2014}",
            "«kˇ» «Kˇ»\u{2014}",
        ),
        (
            "IDM_EDIT_MULTISELECTNEXTWHOLEWORD",
            "«kˇ» k\u{301}",
            "«kˇ» k\u{301}",
        ),
        // Match Case compares the characters as they are.
        (
            "IDM_EDIT_MULTISELECTNEXTMATCHCASE",
            "«Straßeˇ» STRASSE",
            "«Straßeˇ» STRASSE",
        ),
        // With only carets, Next sets the main one to its word and keeps the others
        // (Selection::Empty, Selection.cxx:422; TrimAndSetSelection, Editor.cxx:4731).
        ("IDM_EDIT_MULTISELECTNEXT", "cˇat caˇt", "cˇat «catˇ»"),
        // A match trims the selections it overlaps, dropping those it empties
        // (AddSelection, Selection.cxx:490; SelectionRange::Trim, :213).
        (
            "IDM_EDIT_MULTISELECTNEXT",
            "«catalogˇ» «catˇ»",
            "«catˇ»alog «catˇ»",
        ),
        // All goes on from each match; every one trims the older selections the same way.
        (
            "IDM_EDIT_MULTISELECTALL",
            "«catcatˇ» «catˇ»",
            "«catˇ»«catˇ» «catˇ»",
        ),
        // An empty main selection off any word, beside a selection: an empty needle, which
        // Scintilla's Add Each would add forever; Tessera stops.
        ("IDM_EDIT_MULTISELECTALL", "«abˇ» ˇ cd", "«abˇ» ˇ cd"),
        // Ignore Case (flags 0): substrings, folded; Next from a caret only takes its word.
        (
            "IDM_EDIT_MULTISELECTALL",
            "caˇt Cat catalog concat",
            "«catˇ» «Catˇ» «catˇ»alog con«catˇ»",
        ),
        ("IDM_EDIT_MULTISELECTNEXT", "caˇt Cat", "«catˇ» Cat"),
        (
            "IDM_EDIT_MULTISELECTNEXT",
            "«ÄBˇ» äb äbc",
            "«ÄBˇ» «äbˇ» äbc",
        ),
    ];

    #[gpui::test]
    async fn multi_select_with_flags_selects_as_notepad_plus_plus_does(
        cx: &mut gpui::TestAppContext,
    ) {
        check(MULTI_SELECT_CASES, cx).await;
    }

    /// EDIT-SEL-2: with `multiSelection` off, Multi-select All, Next and Skip select the word at
    /// the main caret and add nothing (`MultipleSelectAdd`'s `!multipleSelection`,
    /// Editor.cxx:741-746).
    #[gpui::test]
    async fn multi_select_adds_nothing_while_multi_selection_is_off(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| crate::preferences::set_view_field("multiSelection", "no", cx));
        for (idm, before, after) in [
            ("IDM_EDIT_MULTISELECTALL", "ˇfoo foo foo", "«fooˇ» foo foo"),
            (
                "IDM_EDIT_MULTISELECTALL",
                "fo«o fˇ»oo foo",
                "foo «fooˇ» foo",
            ),
            (
                "IDM_EDIT_MULTISELECTNEXT",
                "«fooˇ» foo foo",
                "«fooˇ» foo foo",
            ),
            (
                "IDM_EDIT_MULTISELECTSSKIP",
                "«fooˇ» foo foo",
                "«fooˇ» foo foo",
            ),
        ] {
            set_marked(&editor, before, cx);
            send(idm, &workspace, cx);
            assert_eq!(marked(&editor, cx), after, "{idm} on {before:?}");
        }
    }

    /// Clicks the menu item of `idm`: dispatches the action `menus.rs` gives it.
    fn click(idm: &str, cx: &mut VisualTestContext) {
        let action = crate::menus::menu_action(idm);
        cx.update(|window, cx| window.dispatch_action(action, cx));
        cx.run_until_parked();
    }

    /// The "Ignore Case & Whole Word" items search with flags 0 (NppCommands.cpp:2333, 2357),
    /// despite their label: `FindText` matches substrings (Editor.cxx:740-792) and folds with
    /// Scintilla's Unicode folder (CaseFolder.cxx:54, CaseConvert.cxx). All selects the word at a
    /// caret first (expandWordSelection, NppCommands.cpp:2341); Next from a caret only selects
    /// its word (Editor.cxx:741-745). Each case: command, presses, before, text after typing Q.
    #[gpui::test]
    async fn multi_select_ignore_case_matches_folded_substrings(cx: &mut gpui::TestAppContext) {
        const CASES: &[(&str, usize, &str, &str)] = &[
            ("IDM_EDIT_MULTISELECTALL", 1, "«éˇ» É é", "Q Q Q"),
            ("IDM_EDIT_MULTISELECTALL", 1, "«ÄBˇ» äb äbc", "Q Q Qc"),
            ("IDM_EDIT_MULTISELECTNEXT", 1, "«ÄBˇ» äb äbc", "Q Q äbc"),
            (
                "IDM_EDIT_MULTISELECTALL",
                1,
                "aˇb AB abc xab\né É é\nab\n",
                "Q Q Qc xQ\né É é\nQ\n",
            ),
            (
                "IDM_EDIT_MULTISELECTNEXT",
                3,
                "caˇt Cat catalog concat",
                "Q Q Qalog concat",
            ),
        ];
        let (window, _, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (idm, presses, before, after) in CASES {
            set_marked(&editor, before, cx);
            for _ in 0..*presses {
                click(idm, cx);
            }
            editor.update_in(cx, |editor, window, cx| editor.insert("Q", window, cx));
            cx.run_until_parked();
            let text = editor.read_with(cx, |editor, cx| editor.text(cx));
            assert_eq!(text, *after, "{idm} ×{presses} on {before:?}");
        }
    }

    /// Each match Next adds trims the older selections it touches (SelectionRange::Trim,
    /// Selection.cxx:213: an overlapped end or start is cut, a selection inside the match or
    /// holding it goes, never split) and becomes the main one (AddSelection, :490). An empty
    /// needle at the end of the text searches the wrapped range and matches at 0
    /// (Editor.cxx:759-779, Document.cxx:2354). Each case: before, after, the main selection.
    #[gpui::test]
    async fn multi_select_next_trims_and_makes_the_match_main(cx: &mut gpui::TestAppContext) {
        const CASES: &[(&str, &str, std::ops::Range<usize>)] = &[
            ("«abˇ» ˇ", "ˇab ˇ", 0..0),
            // The match overlaps the older selection's start: it keeps its end.
            ("a«bcˇ»«abˇ»", "«abˇ»«cˇ»«abˇ»", 0..2),
            // The match overlaps the older selection's end: it keeps its start.
            ("«xaˇ»b «abˇ»", "«xˇ»«abˇ» «abˇ»", 1..3),
            // The older selection lies inside the match: it goes.
            ("a«bˇ»c «abcˇ»", "«abcˇ» «abcˇ»", 0..3),
            // The match lies inside the older selection: it goes, not split in two.
            ("«xabxˇ» «abˇ»", "x«abˇ»x «abˇ»", 1..3),
        ];
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (before, after, main) in CASES {
            set_marked(&editor, before, cx);
            send("IDM_EDIT_MULTISELECTNEXT", &workspace, cx);
            assert_eq!(marked(&editor, cx), *after, "Next on {before:?}");
            let newest = editor.update(cx, |editor, cx| {
                let snapshot = editor.display_snapshot(cx);
                let newest = editor.selections.newest::<MultiBufferOffset>(&snapshot);
                newest.start.0..newest.end.0
            });
            assert_eq!(newest, *main, "the main selection after Next on {before:?}");
        }
    }

    /// Skip adds the next match with the last Multi-select flags and drops the one before the
    /// newest (NppCommands.cpp:2375-2384); Undo drops the newest (:2367-2372). Each case: the
    /// items clicked in turn, before, text after typing Q.
    #[gpui::test]
    async fn multi_select_skip_and_undo_follow_next(cx: &mut gpui::TestAppContext) {
        const NEXT: &str = "IDM_EDIT_MULTISELECTNEXT";
        const CASES: &[(&[&str], &str, &str)] = &[
            (
                &[NEXT, NEXT, "IDM_EDIT_MULTISELECTSSKIP"],
                "«catˇ» Cat catalog concat",
                "Q Q catalog conQ",
            ),
            // At the end of the text Skip's empty needle matches at 0, which stays alone.
            (&["IDM_EDIT_MULTISELECTSSKIP"], "«abˇ» ˇ", "Qab "),
            (
                &[NEXT, NEXT, "IDM_EDIT_MULTISELECTUNDO"],
                "«catˇ» Cat catalog concat",
                "Q Q catalog concat",
            ),
        ];
        let (window, _, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (clicks, before, after) in CASES {
            set_marked(&editor, before, cx);
            for idm in *clicks {
                click(idm, cx);
            }
            editor.update_in(cx, |editor, window, cx| editor.insert("Q", window, cx));
            cx.run_until_parked();
            let text = editor.read_with(cx, |editor, cx| editor.text(cx));
            assert_eq!(text, *after, "{clicks:?} on {before:?}");
        }
    }

    /// A temporary folder holding a.txt and b.txt, both opened after the untitled editor;
    /// b.txt is active. The folder path is canonical, as the opened paths are.
    async fn two_files(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder.path().canonicalize().expect("canonical");
        for name in ["a.txt", "b.txt"] {
            std::fs::write(root.join(name), "text\n").expect("write");
            let open = workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(root.join(name), Default::default(), window, cx)
            });
            open.await.expect("open");
        }
        cx.run_until_parked();
        (folder, root)
    }

    fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    /// The Copy to Clipboard rows (NppCommands.cpp:1511, 1532; buf2Clipboard): every document's
    /// name or path once, each followed by CRLF; an untitled tab gives its name, "new N" as
    /// Notepad++ names it.
    #[gpui::test]
    async fn copy_to_clipboard_copies_names_and_paths(cx: &mut gpui::TestAppContext) {
        let (window, workspace, untitled) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        // Edited, so the files open beside it (VIEW-OPEN-1 rule 3 closes only a clean one).
        set_marked(&untitled, "draftˇ", cx);
        let (_folder, root) = two_files(&workspace, cx).await;
        send("IDM_EDIT_CURRENTDIRTOCLIP", &workspace, cx);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some(root.to_str().expect("utf-8"))
        );
        send("IDM_EDIT_COPY_ALL_NAMES", &workspace, cx);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("new 1\r\na.txt\r\nb.txt\r\n")
        );
        send("IDM_EDIT_COPY_ALL_PATHS", &workspace, cx);
        let paths = format!(
            "new 1\r\n{}\r\n{}\r\n",
            root.join("a.txt").display(),
            root.join("b.txt").display()
        );
        assert_eq!(clipboard(cx), Some(paths));
    }

    /// Read-Only for All Documents sets every open document read-only, so text commands no
    /// longer edit it; Clear Read-Only for All Documents lifts it (Notepad_plus.cpp:9558).
    #[gpui::test]
    async fn read_only_for_all_documents_sets_and_clears(cx: &mut gpui::TestAppContext) {
        let (window, workspace, untitled) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        // Edited before the files open, so they open beside it (VIEW-OPEN-1 rule 3).
        set_marked(&untitled, "foˇo foo", cx);
        let (_folder, _) = two_files(&workspace, cx).await;
        let read_only = |cx: &mut VisualTestContext| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .items(cx)
                    .filter_map(|item| item.act_as::<Editor>(cx))
                    .map(|editor| editor.read(cx).read_only(cx))
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(read_only(cx), [false, false, false]);
        send("IDM_EDIT_SETREADONLYFORALLDOCS", &workspace, cx);
        assert_eq!(read_only(cx), [true, true, true]);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.activate_item(&untitled, true, true, window, cx)
        });
        untitled.update_in(cx, |editor, window, cx| {
            window.focus(&editor.focus_handle(cx), cx)
        });
        send("IDM_EDIT_BLANKLINEBELOWCURRENT", &workspace, cx);
        assert_eq!(
            untitled.read_with(cx, |editor, cx| editor.text(cx)),
            "foo foo"
        );
        // Selecting is not editing: Multi-select still works.
        send("IDM_EDIT_MULTISELECTNEXTMATCHCASE", &workspace, cx);
        assert_eq!(marked(&untitled, cx), "«fooˇ» foo");
        send("IDM_EDIT_CLEARREADONLYFORALLDOCS", &workspace, cx);
        assert_eq!(read_only(cx), [false, false, false]);
    }

    /// Search on Internet opens Google with the current word (NppCommands.cpp:845).
    #[gpui::test]
    async fn search_on_internet_opens_the_current_word(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "hello woˇrld", cx);
        send("IDM_EDIT_SEARCHONINTERNET", &workspace, cx);
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://www.google.com/search?q=world")
        );
        set_marked(&editor, "«hello worldˇ»", cx);
        send("IDM_EDIT_SEARCHONINTERNET", &workspace, cx);
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://www.google.com/search?q=hello%20world")
        );
    }

    /// Change Search Engine... opens Preferences at Search Engine (NppCommands.cpp:888-893); a
    /// pick there is written to config.xml and Search on Internet uses it, and a custom URL typed
    /// into the box takes its variables.
    #[gpui::test]
    async fn change_search_engine_picks_the_engine_search_uses(cx: &mut gpui::TestAppContext) {
        use crate::preferences_dialog::PreferencesDialog;
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        send("IDM_EDIT_CHANGESEARCHENGINE", &workspace, cx);
        let dialog = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<PreferencesDialog>(cx)
            })
            .expect("Preferences opens");
        let page = npp_core::preferences::PAGES
            .iter()
            .find(|page| page.key == "SearchEngine")
            .expect("the page");
        let control = |id: u32| page.controls.iter().find(|c| c.id == id).expect("control");
        dialog.update(cx, |dialog, cx| dialog.click(control(6279), 0, cx));
        set_marked(&editor, "hello woˇrld", cx);
        send("IDM_EDIT_SEARCHONINTERNET", &workspace, cx);
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://stackoverflow.com/search?q=world")
        );
        dialog.update(cx, |dialog, cx| {
            dialog.click(control(6276), 0, cx);
            dialog.type_text(control(6277), "https://example.org/?q=$(CURRENT_WORD)", cx);
        });
        send("IDM_EDIT_SEARCHONINTERNET", &workspace, cx);
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://example.org/?q=world")
        );
        let config = cx.update(|_, cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .clone()
        });
        assert_eq!(
            config.value("searchEngine", Some("searchEngineChoice")),
            Some("0")
        );
    }

    /// Open Containing Folder in Finder takes the file name at the caret, relative to the
    /// document's folder when needed, and says so when it does not exist (NppCommands.cpp:761).
    #[gpui::test]
    async fn open_containing_folder_finds_the_path_or_says_so(cx: &mut gpui::TestAppContext) {
        let (window, workspace, _) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let (_folder, root) = two_files(&workspace, cx).await;
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("b.txt");
        let absolute = root.join("a.txt");
        let document = root.join("b.txt");
        // gpui's test platform cannot reveal a path, so the path is checked before it would be.
        for (text, expected) in [
            ("see (a.tˇxt) here".to_string(), Some(absolute.clone())),
            (
                format!("open {}ˇ", absolute.display()),
                Some(absolute.clone()),
            ),
            ("see missˇing.txt".to_string(), None),
        ] {
            let (unmarked, ranges) = util::test::marked_text_ranges(&text, true);
            let caret = ranges[0].start;
            let doc = super::Doc::new(unmarked, vec![(caret, caret)], 0, 4);
            assert_eq!(
                super::resolve(
                    &super::file_name_at_cursor(&doc),
                    Some(&document),
                    super::Want::Any
                ),
                expected,
                "{text}"
            );
        }
        set_marked(&editor, "see missˇing.txt", cx);
        send("IDM_EDIT_OPENSELECTEDFILEFOLDERINEXPLORER", &workspace, cx);
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "a missing path is said so");
        cx.simulate_prompt_answer("OK");
    }

    /// Open File resolves the name at the caret as Notepad++ does and opens it through the
    /// command funnel; a folder and a missing path are said so (`NppCommands.cpp:762-846`).
    #[gpui::test]
    async fn open_file_takes_the_path_at_the_caret_and_only_a_file(cx: &mut gpui::TestAppContext) {
        let (window, workspace, _) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let (_folder, root) = two_files(&workspace, cx).await;
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("b.txt");
        let document = root.join("b.txt");
        let target = root.join("target.txt");
        std::fs::write(&target, "t\n").expect("write");
        let doc_of = |text: &str| {
            let (unmarked, ranges) = util::test::marked_text_ranges(text, true);
            let caret = ranges[0].start;
            super::Doc::new(unmarked, vec![(caret, caret)], 0, 4)
        };
        let name = |text: &str| super::file_name_at_cursor(&doc_of(text));
        let resolve =
            |text: &str, want: super::Want| super::resolve(&name(text), Some(&document), want);
        // A name in the text, an absolute path, a folder, and a name that is not there.
        assert_eq!(
            resolve("see (targˇet.txt) here", super::Want::File),
            Some(target.clone())
        );
        assert_eq!(
            resolve(&format!("open {}ˇ", target.display()), super::Want::File),
            Some(target.clone())
        );
        assert_eq!(
            resolve(&format!("open {}ˇ", root.display()), super::Want::File),
            None,
            "a folder is not a file"
        );
        assert_eq!(
            resolve(&format!("open {}ˇ", root.display()), super::Want::Any),
            Some(root.clone()),
            "but Open Containing Folder takes it"
        );
        assert_eq!(resolve("see missˇing.txt", super::Want::File), None);
        // A collapsed selection is expanded to its word first, leaving the caret at the word's
        // end (`ScintillaEditView.cpp:2868-2872`), and the run is scanned from there: from inside
        // `foo`, `foo[bar.txt` names nothing, as Notepad++ reads it, where a scan from the caret
        // would have named `foo`.
        assert_eq!(name("see foˇo[bar.txt"), "");
        assert_eq!(name("see (targˇet.txt) here"), "target.txt");

        // Through the funnel, as the menu does: the command performs the open itself, so a map
        // back to Zed's finder — which EDIT-URL-1 turns off — fails here.
        set_marked(&editor, "open targˇet.txt", cx);
        run("IDM_EDIT_OPENSELECTEDFILETOEDIT", &workspace, cx);
        // Opening reads the file off the UI thread; wait for it as a real run does, not for one
        // executor turn.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut path = None;
        while std::time::Instant::now() < deadline {
            cx.run_until_parked();
            path = workspace
                .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
                .and_then(|opened| {
                    opened.read_with(cx, |editor, cx| {
                        let buffer = editor.buffer().read(cx).as_singleton()?;
                        Some(buffer.read(cx).file()?.as_local()?.abs_path(cx))
                    })
                });
            if path.as_deref() == Some(target.as_path()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(path, Some(target), "the file at the caret opened");

        set_marked(&editor, &format!("open {}ˇ", root.display()), cx);
        run("IDM_EDIT_OPENSELECTEDFILETOEDIT", &workspace, cx);
        assert!(cx.has_pending_prompt(), "a folder is said not to exist");
        cx.simulate_prompt_answer("OK");
    }

    /// Runs `idm` through the menu funnel (`menus::run`), which a Zed-mapped command would take
    /// to its action instead.
    fn run(idm: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        let id = npp_core::menu::commands()
            .into_iter()
            .map(|(_, _, id)| id)
            .find(|id| id.name == idm)
            .expect("a command");
        workspace.update_in(cx, |workspace, window, cx| {
            crate::menus::run(workspace, id, window, cx)
        });
        cx.run_until_parked();
    }

    /// The long date names the month and the full year; the time has hours and minutes
    /// (GetDateFormatEx DATE_LONGDATE, GetTimeFormatEx TIME_NOSECONDS); time comes first.
    #[test]
    fn date_time_is_time_then_date_in_the_locale() {
        let long = super::date_time(true, false, Some((0.0, "en_US_POSIX")));
        assert!(long.starts_with("12:00"), "{long}");
        assert!(long.contains("January") && long.ends_with("1970"), "{long}");
        let short = super::date_time(false, false, Some((0.0, "en_US_POSIX")));
        assert!(
            short.starts_with("12:00") && short.contains("1/1/"),
            "{short}"
        );
        assert!(!short.contains("January"), "{short}");
    }

    /// Verify 040c, criterion 2: Notepad++ formats in the user's region format
    /// (LOCALE_NAME_USER_DEFAULT, NppCommands.cpp:168-204); pt_BR's short date has a four-digit
    /// year and its long date the Portuguese month name.
    #[test]
    fn date_time_follows_the_region_format() {
        let short = super::date_time(false, false, Some((0.0, "pt_BR")));
        assert!(short.ends_with("01/01/1970"), "{short}");
        let long = super::date_time(true, false, Some((0.0, "pt_BR")));
        assert!(long.ends_with("1 de janeiro de 1970"), "{long}");
        let region = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleLocale"])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned());
        assert_eq!(super::region_format_locale(), region, "the Region setting");
    }

    /// Date Time (short/long) replaces the selection, the caret after it, one Undo.
    #[gpui::test]
    async fn insert_date_time_replaces_the_selection(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for idm in [
            "IDM_EDIT_INSERT_DATETIME_SHORT",
            "IDM_EDIT_INSERT_DATETIME_LONG",
        ] {
            set_marked(&editor, "a«xˇ»b", cx);
            send(idm, &workspace, cx);
            let after = marked(&editor, cx);
            assert!(after.starts_with('a') && after.ends_with("ˇb"), "{after}");
            assert!(after.contains(':') && !after.contains('x'), "{after}");
            assert_eq!(undo(&editor, cx), "axb");
        }
    }

    /// `reverseDefaultOrder` on: Date Time (short/long) is the date, a space, then the time
    /// (NppCommands.cpp:182-188).
    #[gpui::test]
    async fn insert_date_time_follows_reverse_default_order(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "insertDateTime",
                Some("reverseDefaultOrder"),
                "yes",
            )
        });
        set_marked(&editor, "ˇ", cx);
        send("IDM_EDIT_INSERT_DATETIME_LONG", &workspace, cx);
        let text = editor.update(cx, |editor, cx| editor.text(cx));
        // The default order starts with the time (`date_time_is_time_then_date_in_the_locale`).
        let first = text.split(' ').next().unwrap_or_default();
        assert!(
            text.contains(':') && !first.contains(':'),
            "the date, then the time: {text}"
        );
    }

    /// Date Time (customized) inserts config.xml's customizedFormat through
    /// `getDateTimeStrFrom` (NppCommands.cpp:205-220), replacing the selection, one Undo.
    #[gpui::test]
    async fn insert_date_time_customized_uses_the_config_format(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "insertDateTime",
                Some("customizedFormat"),
                "[yyyy]",
            )
        });
        set_marked(&editor, "a«xˇ»b", cx);
        send("IDM_EDIT_INSERT_DATETIME_CUSTOMIZED", &workspace, cx);
        // SAFETY: localtime_r fills the zeroed tm from a valid time_t.
        let year = unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&now, &mut tm);
            tm.tm_year + 1900
        };
        assert_eq!(marked(&editor, cx), format!("a[{year}]ˇb"));
        assert_eq!(undo(&editor, cx), "axb");
    }

    /// Paste HTML/RTF Content inserts the clipboard's raw markup (NppCommands.cpp:895), read
    /// here from a private pasteboard so the user's clipboard is never touched.
    #[gpui::test]
    async fn paste_html_and_rtf_insert_the_markup(cx: &mut gpui::TestAppContext) {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let html = "<b>bold</b>";
        let rtf = "{\\rtf1 hi}";
        // SAFETY: AppKit pasteboard calls with the types their selectors declare.
        let pasteboard: Retained<AnyObject> = unsafe {
            let pasteboard: Retained<AnyObject> =
                msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let name: Retained<AnyObject> = msg_send![&*pasteboard, name];
            super::TEST_PASTEBOARD
                .with(|slot| *slot.borrow_mut() = Some(super::rust_string(&name)));
            let _: isize = msg_send![&*pasteboard, clearContents];
            for (text, kind) in [(html, "public.html"), (rtf, "public.rtf")] {
                let text = super::ns_string(text).expect("string");
                let kind = super::ns_string(kind).expect("string");
                let _: bool = msg_send![&*pasteboard, setString: &*text, forType: &*kind];
            }
            pasteboard
        };
        for (idm, expected) in [
            ("IDM_EDIT_PASTE_AS_HTML", format!("a{html}ˇb")),
            ("IDM_EDIT_PASTE_AS_RTF", format!("a{rtf}ˇb")),
        ] {
            set_marked(&editor, "a«xˇ»b", cx);
            send(idm, &workspace, cx);
            assert_eq!(marked(&editor, cx), expected);
            assert_eq!(undo(&editor, cx), "axb");
        }
        // SAFETY: as above.
        unsafe {
            let _: () = msg_send![&*pasteboard, releaseGlobally];
        }
        super::TEST_PASTEBOARD.with(|slot| *slot.borrow_mut() = None);
    }

    /// Scintilla keeps the main selection through a command that moves several
    /// (Selection.cxx:449, Editor.cxx:3293): with the first caret in the document as Zed's
    /// newest, it is still the newest afterwards.
    #[gpui::test]
    async fn several_selections_keep_the_main_one(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (idm, text, carets, after, newest) in [
            (
                "IDM_EDIT_DUP_LINE",
                "aa\nbb",
                [4, 1],
                "aa\naa\nbb\nbb",
                1..1,
            ),
            ("IDM_EDIT_INS_TAB", "aa\nbb", [4, 1], "a   a\nb   b", 4..4),
            ("IDM_EDIT_RMV_TAB", "    a\n    b", [10, 4], "a\nb", 0..0),
        ] {
            set_marked(&editor, &format!("ˇ{text}"), cx);
            editor.update_in(cx, |editor, window, cx| {
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges(carets.map(|at| MultiBufferOffset(at)..MultiBufferOffset(at)))
                });
            });
            send(idm, &workspace, cx);
            let (text, main) = editor.update(cx, |editor, cx| {
                let snapshot = editor.display_snapshot(cx);
                let main = editor
                    .selections
                    .newest::<MultiBufferOffset>(&snapshot)
                    .range();
                (editor.text(cx), main.start.0..main.end.0)
            });
            assert_eq!(text, after, "{idm}");
            assert_eq!(main, newest, "{idm} keeps the main selection");
        }
        set_marked(&editor, "«abˇ» «cdˇ»", cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([
                    MultiBufferOffset(3)..MultiBufferOffset(5),
                    MultiBufferOffset(0)..MultiBufferOffset(2),
                ])
            });
        });
        send("IDM_EDIT_UPPERCASE", &workspace, cx);
        let main = editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let main = editor
                .selections
                .newest::<MultiBufferOffset>(&snapshot)
                .range();
            main.start.0..main.end.0
        });
        assert_eq!(main, 0..2, "UPPERCASE keeps the main selection");
    }

    /// Runs `idm` on `text` with `ranges` selected in that creation order (the last is Zed's
    /// newest, the main one); the text with every selection marked, and the newest range.
    fn after_ranges(
        idm: &str,
        text: &str,
        ranges: &[std::ops::Range<usize>],
        workspace: &Entity<Workspace>,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> (String, std::ops::Range<usize>) {
        set_marked(editor, &format!("ˇ{text}"), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges(
                    ranges
                        .iter()
                        .map(|r| MultiBufferOffset(r.start)..MultiBufferOffset(r.end)),
                )
            });
        });
        send(idm, workspace, cx);
        let newest = editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let newest = editor
                .selections
                .newest::<MultiBufferOffset>(&snapshot)
                .range();
            newest.start.0..newest.end.0
        });
        (marked(editor, cx), newest)
    }

    /// Scintilla appends selections in creation order (Selection.cxx:490) and takes them in that
    /// order (Editor.cxx:4205), each on the text the earlier ones left: carets made at 2, then
    /// at 1, indent from 2 first.
    #[gpui::test]
    async fn selections_are_taken_in_creation_order(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (idm, text, ranges, after, newest) in [
            (
                "IDM_EDIT_INS_TAB",
                "abc",
                &[2..2, 1..1][..],
                "a   ˇb  ˇc",
                4..4,
            ),
            // The caret past the indentation goes back to its tab stop (8), which the later
            // dedent then deletes under it (Selection.cxx:68), so it ends at the line start.
            (
                "IDM_EDIT_RMV_TAB",
                "        abc",
                &[11..11, 2..2][..],
                "ˇ    ˇabc",
                4..4,
            ),
        ] {
            let result = after_ranges(idm, text, ranges, &workspace, &editor, cx);
            assert_eq!(result, (after.to_string(), newest), "{idm} on {text:?}");
        }
    }

    /// Case conversion with several selections sorts them by position, reversed when the last one
    /// made starts before the first, and writes them back by index, so the main selection's index
    /// (the last) now names another range (ScintillaEditView.cpp:3858-3876, setMultiSelections
    /// :3623).
    #[gpui::test]
    async fn case_conversion_leaves_selections_in_position_order(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        for (ranges, newest) in [
            (&[0..1, 4..5, 2..3][..], 4..5),
            (&[4..5, 0..1, 2..3][..], 0..1),
        ] {
            let result = after_ranges(
                "IDM_EDIT_UPPERCASE",
                "a b c",
                ranges,
                &workspace,
                &editor,
                cx,
            );
            assert_eq!(
                result,
                ("«Aˇ» «Bˇ» «Cˇ»".to_string(), newest),
                "selections made {ranges:?}"
            );
        }
        // Carets alone convert nothing (caseConvertRange returns 0, :3689-3692) but are sorted
        // and written back all the same.
        let result = after_ranges(
            "IDM_EDIT_UPPERCASE",
            "a b c",
            &[0..0, 4..4, 2..2],
            &workspace,
            &editor,
            cx,
        );
        assert_eq!(result, ("ˇa ˇb ˇc".to_string(), 4..4));
    }

    /// One selection made backwards is set forwards over its converted text (`SCI_SETSEL(start,
    /// end)`, ScintillaEditView.cpp:3880-3886).
    #[gpui::test]
    async fn case_conversion_sets_one_selection_forwards(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        #[allow(clippy::reversed_empty_ranges, clippy::single_range_in_vec_init)]
        let backwards = [1..0];
        let result = after_ranges(
            "IDM_EDIT_UPPERCASE",
            "ab",
            &backwards,
            &workspace,
            &editor,
            cx,
        );
        assert_eq!(result, ("«Aˇ»b".to_string(), 0..1));
    }

    /// Two selections that a command makes overlap become one, and when one of them is the main
    /// selection the merged range stays main; Zed would keep the earlier range's id
    /// (selections_collection.rs:880, 888). Tessera's expectation, not Notepad++'s: Scintilla keeps
    /// the two separate (Editor.cxx:4259), which Zed cannot hold (map.md, the indent rows).
    #[gpui::test]
    async fn overlapping_selections_merge_into_the_main_one(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let result = after_ranges(
            "IDM_EDIT_RMV_TAB",
            "aa\nbbbb\ncc\ndddd\nee",
            &[1..4, 17..17, 6..9],
            &workspace,
            &editor,
            cx,
        );
        assert_eq!(result, ("«aa\nbbbb\ncc\nˇ»dddd\nˇee".to_string(), 0..11));
    }

    #[gpui::test]
    async fn blank_operations_edit_as_notepad_plus_plus_does(cx: &mut gpui::TestAppContext) {
        check(BLANK_CASES, cx).await;
    }

    /// Split Lines wraps at the columns Zed lays the editor out in, which it knows once the
    /// window has drawn the editor: every line it leaves is narrower than that width, the text
    /// joined back is the original, and the whole lines end selected, caret at the end
    /// (NppCommands.cpp:2104-2131). A line that fits only becomes selected.
    #[gpui::test]
    async fn split_lines_wraps_at_the_editor_s_width(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let words: Vec<String> = (0..120).map(|i| format!("w{i}")).collect();
        let long = words.join(" ");
        set_marked(&editor, &format!("short\nlo«ngˇ»\n{long}"), cx);
        cx.run_until_parked();
        let width = editor
            .read_with(cx, |editor, _| editor.visible_column_count())
            .expect("Zed knows the editor's width after a draw");
        assert!(width > 10.0, "a usable width: {width}");
        // The width follows the window: narrower after a resize, as each layout sets it.
        cx.simulate_resize(gpui::size(gpui::px(400.), gpui::px(300.)));
        cx.run_until_parked();
        let narrower = editor
            .read_with(cx, |editor, _| editor.visible_column_count())
            .expect("a width after the resize");
        assert!(narrower < width, "{narrower} after a resize from {width}");
        let width = narrower;
        set_marked(&editor, &format!("short\nˇ{long}"), cx);
        send("IDM_EDIT_SPLIT_LINES", &workspace, cx);
        let text = editor.read_with(cx, |editor, cx| editor.text(cx));
        let lines: Vec<&str> = text.lines().skip(1).collect();
        assert!(lines.len() > 1, "{long:?} is wider than {width}");
        assert!(
            lines.iter().all(|line| (line.len() as f64) < width),
            "{lines:?} at {width}"
        );
        assert_eq!(lines.concat(), long);
        let end = text.len();
        assert_eq!(marked(&editor, cx), format!("short\n«{}ˇ»", &text[6..end]));
        assert_eq!(undo(&editor, cx), format!("short\n{long}"));
        set_marked(&editor, "ab\ncˇd\ne", cx);
        send("IDM_EDIT_SPLIT_LINES", &workspace, cx);
        assert_eq!(marked(&editor, cx), "ab\n«cdˇ»\ne");
    }

    /// With an edge set, Split Lines wraps at the last edge column plus one, whatever the
    /// window's width (NppCommands.cpp:2117-2128); a column past 8192 draws no edge, so the
    /// window's width is used again (EDIT-SPLIT-1).
    #[gpui::test]
    async fn split_lines_wraps_at_the_edge(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let edge = |raw: &str, cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let preferences = cx.global_mut::<crate::preferences::Preferences>();
                assert!(preferences.change(
                    "ScintillaPrimaryView",
                    Some("edgeMultiColumnPos"),
                    raw
                ));
            });
        };
        let line = "aaaa bbbb cccc dddd";
        set_marked(&editor, &format!("ˇ{line}"), cx);
        cx.run_until_parked();
        let width = editor
            .read_with(cx, |editor, _| editor.visible_column_count())
            .expect("a width after a draw");
        assert!(width > line.len() as f64, "{line:?} fits {width}");
        edge("20 9", cx);
        send("IDM_EDIT_SPLIT_LINES", &workspace, cx);
        assert_eq!(marked(&editor, cx), "«aaaa \nbbbb \ncccc ddddˇ»");
        edge("9000", cx);
        set_marked(&editor, &format!("ˇ{line}"), cx);
        send("IDM_EDIT_SPLIT_LINES", &workspace, cx);
        assert_eq!(marked(&editor, cx), format!("«{line}ˇ»"));
    }

    /// PositionCache.cxx:372-375 (EDIT-SPLIT-1): in a document with a lexer a line also breaks
    /// where the style changes, here after C++'s `(` before its string, where unstyled text is
    /// cut at the edge.
    #[gpui::test]
    async fn split_lines_breaks_at_a_style_change(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            assert!(preferences.change("ScintillaPrimaryView", Some("edgeMultiColumnPos"), "9"));
        });
        let line = "ˇaaaa(\"bbbbbbbb\")";
        set_marked(&editor, line, cx);
        send("IDM_EDIT_SPLIT_LINES", &workspace, cx);
        assert_eq!(marked(&editor, cx), "«aaaa(\"bbb\nbbbbb\")ˇ»", "unstyled");
        set_marked(&editor, line, cx);
        cx.update(|_, cx| {
            let buffer = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("one buffer");
            crate::highlight::set_language(
                &buffer,
                npp_core::formats::langs::LangType::Cpp,
                "",
                cx,
            );
        });
        cx.run_until_parked();
        send("IDM_EDIT_SPLIT_LINES", &workspace, cx);
        assert_eq!(marked(&editor, cx), "«aaaa(\n\"bbbbbbbb\n\")ˇ»");
    }

    /// A decimal sort that meets a key it cannot read says which line, one-based in the document,
    /// as "Sorting Error" (NppCommands.cpp:1044-1055).
    #[gpui::test]
    async fn a_failed_numeric_sort_names_the_line(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "x\n«2\n1\n-ˇ»", cx);
        send("IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING", &workspace, cx);
        cx.run_until_parked();
        let (message, detail) = cx.pending_prompt().expect("a prompt");
        assert_eq!(message, "Sorting Error");
        assert_eq!(detail, "Unable to perform numeric sorting due to line 4.");
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "x\n2\n1\n-");
    }

    /// L10N-MSG-1: with a translation loaded, the prompt is its `<SortingError>`, the line filled
    /// in (`localization.cpp:1493-1523`).
    #[gpui::test]
    async fn a_failed_numeric_sort_speaks_the_translation(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| {
            assert!(crate::localization::switch("Français", cx).expect("switch"));
        });
        set_marked(&editor, "x\n«2\n1\n-ˇ»", cx);
        send("IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING", &workspace, cx);
        cx.run_until_parked();
        let (message, detail) = cx.pending_prompt().expect("a prompt");
        assert_eq!(message, "Erreur de tri");
        assert_eq!(
            detail,
            "Impossible d’effectuer le tri numérique à cause de la ligne 4."
        );
    }

    /// Sort Lines in Locale Order (SortLocale.cpp:28-317), each "after" written from that code.
    /// Keys are ASCII so the order holds in any locale the tests run under.
    const LOCALE_CASES: &[(&str, &str, &str)] = &[
        // Ignore case and digits as numbers (SortLocale.h:34-37); no selection sorts the whole
        // document, a last line without EOL gets one for the sort (SortLocale.cpp:93-94, 214-224),
        // and the caret follows its line at the same offset (250-260, 317).
        (
            "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
            "fileˇ10\nFile2\nbeta\nAlpha",
            "Alpha\nbeta\nFile2\nfileˇ10",
        ),
        // An empty last line is not sorted (SortLocale.cpp:91-92), unlike the other sorts.
        ("IDM_EDIT_SORTLINES_LOCALE_ASCENDING", "bˇ\na\n", "a\nbˇ\n"),
        // Keys equal ignoring case keep their order (`stable_sort`, 210-212), both ways.
        (
            "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
            "Bˇ\nb\na",
            "a\nBˇ\nb",
        ),
        (
            "IDM_EDIT_SORTLINES_LOCALE_DESCENDING",
            "aˇ\nB\nb",
            "B\nb\naˇ",
        ),
        // A stream selection takes its lines whole, EOL included, and selects them after, in its
        // direction (99-117, 312-315).
        (
            "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
            "x\n«b\naˇ»b\nz",
            "x\n«ab\nb\nˇ»z",
        ),
        // A selection ending at a line start does not take that line (106-109).
        (
            "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
            "«c\nb\nˇ»a",
            "«b\nc\nˇ»a",
        ),
        (
            "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
            "x\n«ˇb\na»",
            "x\n«ˇa\nb»",
        ),
        // Under two lines nothing is sorted and nothing is said (sortNothing, 119).
        (
            "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
            "«bˇ»a\na",
            "«bˇ»a\na",
        ),
        ("IDM_EDIT_SORTLINES_LOCALE_ASCENDING", "bˇ", "bˇ"),
        ("IDM_EDIT_SORTLINES_LOCALE_ASCENDING", "bˇ\n", "bˇ\n"),
        // Windows' word sort, LCMapStringEx without SORT_STRINGSORT (SortLocale.cpp:31, 203),
        // passes over hyphens and apostrophes, so co-op sits by coop, not before coo; keys
        // equal without them are ordered by the whole key.
        (
            "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
            "coopˇ\nco-op\ncoo\ncant\ncan't",
            "can't\ncant\ncoo\nco-op\ncoop",
        ),
        // A block sorts by each line's own selected span (163-167).
        (
            "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
            "1«bˇ»\n2«aˇ»\n3«cˇ»",
            "2a\n1b\n3c",
        ),
    ];

    #[gpui::test]
    async fn locale_sorts_follow_sortlocale_cpp(cx: &mut gpui::TestAppContext) {
        check(LOCALE_CASES, cx).await;
    }

    /// Several selections that are not a block are refused with Notepad++'s warning
    /// (SortLocale.cpp:22, 97; NppCommands.cpp:1075-1080), and the text stays.
    #[gpui::test]
    async fn a_locale_sort_of_several_selections_is_not_performed(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "«cˇ»\nb\n«aˇ»", cx);
        send("IDM_EDIT_SORTLINES_LOCALE_ASCENDING", &workspace, cx);
        cx.run_until_parked();
        let (message, detail) = cx.pending_prompt().expect("a prompt");
        assert_eq!(message, "Sort not performed");
        assert_eq!(detail, "Sorting multiple selections is not supported.");
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "c\nb\na");
    }

    /// After a sort that fails, or that leaves the lines as they were, Notepad++ still selects
    /// the whole lines (NppCommands.cpp:1059-1065).
    #[gpui::test]
    async fn a_sort_reselects_whole_lines_after_an_error_or_no_change(
        cx: &mut gpui::TestAppContext,
    ) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "1«2\n-\n3ˇ»4", cx);
        send("IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING", &workspace, cx);
        cx.run_until_parked();
        assert!(cx.pending_prompt().is_some(), "the sorting error");
        cx.simulate_prompt_answer("OK");
        assert_eq!(marked(&editor, cx), "«12\n-\n34ˇ»");
        set_marked(&editor, "1«2\n34\n5ˇ»", cx);
        send("IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING", &workspace, cx);
        assert_eq!(marked(&editor, cx), "«12\n34\n5ˇ»");
    }

    #[gpui::test]
    async fn line_operations_edit_as_notepad_plus_plus_does(cx: &mut gpui::TestAppContext) {
        check(LINE_CASES, cx).await;
    }

    /// The selections a text command leaves, each derived from the Scintilla calls Notepad++
    /// makes. `SCI_REPLACETARGET` deletes the target, then inserts (Editor.cxx:5916-5962), and
    /// every selection moves with each step (`SelectionPosition::MoveForInsertDelete`,
    /// Selection.cxx:54-82; `SelectionRange::MoveForInsertDelete`, :131-143): an endpoint inside
    /// a deletion goes to its start, and an insertion moves only endpoints after it, or at it
    /// when they start a selection.
    const SELECTION_CASES: &[(&str, &str, &str)] = &[
        // sortLines (ScintillaEditView.cpp:4491) replaces the whole document as one target, so
        // a caret inside it goes to the start; only a selection is put back (NppCommands.cpp:1059).
        (
            "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
            "b\nB\naˇ\nC\n",
            "ˇ\nB\nC\na\nb",
        ),
        ("IDM_EDIT_SORTLINES_REVERSE_ORDER", "1\n2\n3ˇ", "ˇ3\n2\n1"),
        (
            "IDM_EDIT_SORTLINES_LENGTH_DESCENDING",
            "a\ncccˇ\nbb\n",
            "ˇccc\nbb\na\n",
        ),
        // removeAnyDuplicateLines (ScintillaEditView.cpp:4823): one target over the lines, and
        // no selection put back.
        (
            "IDM_EDIT_REMOVE_ANY_DUP_LINES",
            "b\na\nb\ncˇ\na\n",
            "ˇb\na\nc\n",
        ),
        (
            "IDM_EDIT_REMOVE_ANY_DUP_LINES",
            "a\n«b\nb\nb\nˇ»c\nb\n",
            "a\nˇb\nc\nb\n",
        ),
        (
            "IDM_EDIT_REMOVE_ANY_DUP_LINES",
            "a\n«ˇb\nb\nb\n»c\nb\n",
            "a\nˇb\nc\nb\n",
        ),
        // removeDuplicateLines (Notepad_plus.cpp:1821): one SCI_DELETERANGE per run of repeats,
        // so a caret after them moves back and a selection keeps what is left of it.
        (
            "IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES",
            "a\na\nb\na\na\na\ncˇ\n",
            "a\nb\na\ncˇ\n",
        ),
        (
            "IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES",
            "ˇa\na\nb\na\na\na\nc\n",
            "ˇa\nb\na\nc\n",
        ),
        ("IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES", "a\naˇ\nb", "a\nˇb"),
        (
            "IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES",
            "«a\na\nˇ»b\nb\n",
            "«a\nˇ»b\nb\n",
        ),
        // A last line without an EOL that repeats the one above deletes the one above
        // (Notepad_plus.cpp:1878-1890), so a caret on that line goes to its start.
        ("IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES", "a\nbˇ\nb", "a\nˇb"),
        // eol2ws (Notepad_plus.cpp:1769): SCI_LINESJOIN deletes each EOL, then inserts a space
        // (Editor.cxx:1778-1793); a caret before them stays.
        ("IDM_EDIT_EOL2WS", "aˇ\nb \nc\n", "aˇ b c "),
        ("IDM_EDIT_EOL2WS", "a\nˇb", "aˇ b"),
        ("IDM_EDIT_EOL2WS", "«a\nbˇ»\nc\nd\n", "«a bˇ»\nc\nd\n"),
        ("IDM_EDIT_EOL2WS", "«ˇa\nb»\nc", "«ˇa b»\nc"),
        // IDM_EDIT_TRIMALL (NppCommands.cpp:2257): doTrim's regex deletions, then eol2ws.
        ("IDM_EDIT_TRIMALL", "  a  \n\tbˇ\t\n", "a bˇ "),
        ("IDM_EDIT_TRIMALL", "ˇ  a  \n\tb\t\n", "ˇa b "),
        // A selection is widened to its lines and put back over them forwards
        // (FindReplaceDlg.cpp:3437), then joined.
        ("IDM_EDIT_TRIMALL", "x\n« a \n bˇ»\ny", "x\n«a bˇ»\ny"),
        // Nothing trimmed: doTrim puts the original selection back (Notepad_plus.cpp:1757), and
        // that one is joined.
        ("IDM_EDIT_TRIMALL", "a«b\ncˇ»d\ne", "a«b cˇ»d\ne"),
        // IDM_EDIT_REDACT_SELECTION (NppCommands.cpp:711-758): each selection is one target, so
        // it ends as a caret before its mask.
        (
            "IDM_EDIT_REDACT_SELECTION",
            "«secret çã\nliˇ»ne2\n",
            "ˇ█████████\n██ne2\n",
        ),
        ("IDM_EDIT_REDACT_SELECTION", "«aˇ»b\n«cˇ»d", "ˇ█b\nˇ█d"),
        ("IDM_EDIT_REDACT_SELECTION", "«ˇab»c", "ˇ██c"),
        // Replace All in a selection sets it forwards over the result (FindReplaceDlg.cpp:3437),
        // whichever way it was made.
        ("IDM_EDIT_REMOVEEMPTYLINES", "«ˇa\n\n\nb»", "«a\nbˇ»"),
        (
            "IDM_EDIT_TRIMTRAILING",
            "x  \n«ˇa  \nb» \nc  ",
            "x  \n«a\nbˇ»\nc  ",
        ),
        // Over the whole document a caret in a deleted run goes to its start.
        ("IDM_EDIT_REMOVEEMPTYLINES", "a\n\nˇ\nb", "a\nˇb"),
    ];

    #[gpui::test]
    async fn text_commands_leave_notepad_plus_plus_s_selections(cx: &mut gpui::TestAppContext) {
        check(SELECTION_CASES, cx).await;
    }

    /// RandomSorter (Sorters.h:645) shuffles: the lines are the same ones, and one Undo
    /// restores their order.
    #[gpui::test]
    async fn randomize_line_order_keeps_the_lines(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let before: String = (0..40).map(|i| format!("line {i}\n")).collect();
        let before = before.trim_end().to_string();
        set_marked(&editor, &format!("ˇ{before}"), cx);
        send("IDM_EDIT_SORTLINES_RANDOMLY", &workspace, cx);
        let after = editor.read_with(cx, |editor, cx| editor.text(cx));
        assert_ne!(after, before, "40 lines kept their order");
        let mut sorted: Vec<_> = after.split('\n').collect();
        sorted.sort();
        let mut expected: Vec<_> = before.split('\n').collect();
        expected.sort();
        assert_eq!(sorted, expected);
        assert_eq!(undo(&editor, cx), before);
    }

    #[test]
    fn indent_range_unindent_blank_lines_does_not_overallocate() {
        let text = "\n".repeat(10_000);
        let mut doc = super::Doc {
            text: text.clone(),
            sels: vec![(0, text.len())],
            main: 0,
            order: vec![0],
            starts: std::iter::once(0)
                .chain(text.match_indices('\n').map(|(i, _)| i + 1))
                .collect(),
            tab: 256,
            hard_tabs: false,
            words: npp_core::char_class::WordChars::default(),
        };
        let last = doc.starts.len() - 1;
        doc.indent_range(0, last, false);
        assert_eq!(doc.text, text);
        assert_eq!(doc.sels, vec![(0, text.len())]);
    }
}
