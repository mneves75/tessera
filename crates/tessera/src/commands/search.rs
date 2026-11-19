//! Tessera's handlers for the Search menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use editor::Editor;
use gpui::{App, Context, Entity, Window};
use npp_core::search::Direction;
use npp_core::search::dialog::Tab;
use npp_core::search::marks::FOUND;
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_SEARCH_FIND",
    "IDM_SEARCH_REPLACE",
    "IDM_SEARCH_FINDINFILES",
    "IDM_SEARCH_FINDNEXT",
    "IDM_SEARCH_FINDPREV",
    "IDM_SEARCH_SETANDFINDNEXT",
    "IDM_SEARCH_SETANDFINDPREV",
    "IDM_SEARCH_VOLATILE_FINDNEXT",
    "IDM_SEARCH_VOLATILE_FINDPREV",
    "IDM_SEARCH_MARK",
    "IDM_SEARCH_GONEXTMARKER_DEF",
    "IDM_SEARCH_GOPREVMARKER_DEF",
    "IDM_SEARCH_MARKEDTOCLIP",
    "IDM_SEARCH_MARKALLEXT1",
    "IDM_SEARCH_MARKONEEXT1",
    "IDM_SEARCH_UNMARKALLEXT1",
    "IDM_SEARCH_GONEXTMARKER1",
    "IDM_SEARCH_GOPREVMARKER1",
    "IDM_SEARCH_STYLE1TOCLIP",
    "IDM_SEARCH_MARKALLEXT2",
    "IDM_SEARCH_MARKONEEXT2",
    "IDM_SEARCH_UNMARKALLEXT2",
    "IDM_SEARCH_GONEXTMARKER2",
    "IDM_SEARCH_GOPREVMARKER2",
    "IDM_SEARCH_STYLE2TOCLIP",
    "IDM_SEARCH_MARKALLEXT3",
    "IDM_SEARCH_MARKONEEXT3",
    "IDM_SEARCH_UNMARKALLEXT3",
    "IDM_SEARCH_GONEXTMARKER3",
    "IDM_SEARCH_GOPREVMARKER3",
    "IDM_SEARCH_STYLE3TOCLIP",
    "IDM_SEARCH_MARKALLEXT4",
    "IDM_SEARCH_MARKONEEXT4",
    "IDM_SEARCH_UNMARKALLEXT4",
    "IDM_SEARCH_GONEXTMARKER4",
    "IDM_SEARCH_GOPREVMARKER4",
    "IDM_SEARCH_STYLE4TOCLIP",
    "IDM_SEARCH_MARKALLEXT5",
    "IDM_SEARCH_MARKONEEXT5",
    "IDM_SEARCH_UNMARKALLEXT5",
    "IDM_SEARCH_GONEXTMARKER5",
    "IDM_SEARCH_GOPREVMARKER5",
    "IDM_SEARCH_STYLE5TOCLIP",
    "IDM_SEARCH_CLEARALLMARKS",
    "IDM_SEARCH_ALLSTYLESTOCLIP",
    "IDM_FOCUS_ON_FOUND_RESULTS",
    "IDM_SEARCH_GOTONEXTFOUND",
    "IDM_SEARCH_GOTOPREVFOUND",
    "IDM_SEARCH_FINDINCREMENT",
    "IDM_SEARCH_FINDCHARINRANGE",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let editor = workspace.active_item_as::<Editor>(cx);
    // NppCommands.cpp:1556-1575: Find, Replace and Mark open the dialog on their tab.
    let tab = match name {
        "IDM_SEARCH_FIND" => Some(Tab::Find),
        "IDM_SEARCH_REPLACE" => Some(Tab::Replace),
        "IDM_SEARCH_MARK" => Some(Tab::Mark),
        // NppCommands.cpp:1577-1599.
        "IDM_SEARCH_FINDINFILES" => Some(Tab::FindInFiles),
        _ => None,
    };
    if let Some(tab) = tab {
        crate::find_window::open(editor, tab, window, cx);
        return;
    }
    // NppCommands.cpp:1908.
    if name == "IDM_SEARCH_FINDCHARINRANGE" {
        crate::chars_in_range::open(workspace, window, cx);
        return;
    }
    // NppCommands.cpp:1584-1599.
    if name == "IDM_SEARCH_FINDINCREMENT" {
        crate::incremental::show(workspace, window, cx);
        return;
    }
    if let Some(panel) = workspace.panel::<crate::results::ResultsPanel>(cx) {
        // NppCommands.cpp:1671-1690. Opening a hit updates the workspace, so after this update.
        let direction = match name {
            "IDM_SEARCH_GOTONEXTFOUND" => Some(Direction::Down),
            "IDM_SEARCH_GOTOPREVFOUND" => Some(Direction::Up),
            _ => None,
        };
        if let Some(direction) = direction {
            window.defer(cx, move |window, cx| {
                panel.update(cx, |panel, cx| panel.go(direction, window, cx));
            });
            return;
        }
        if name == "IDM_FOCUS_ON_FOUND_RESULTS" {
            // Focus on the results switches back to the document (`switchEditViewTo`).
            if panel.read(cx).is_focused(window, cx) {
                workspace.focus_center_pane(window, cx);
            } else if panel.read(cx).has_results() {
                workspace.focus_panel::<crate::results::ResultsPanel>(window, cx);
            }
            return;
        }
    }
    let Some(editor) = editor else {
        return;
    };
    match name {
        // NppCommands.cpp:1601-1634.
        "IDM_SEARCH_FINDNEXT" => {
            crate::find_window::find_next_from_menu(&editor, Direction::Down, window, cx);
        }
        "IDM_SEARCH_FINDPREV" => {
            crate::find_window::find_next_from_menu(&editor, Direction::Up, window, cx);
        }
        // NppCommands.cpp:1636-1670.
        "IDM_SEARCH_SETANDFINDNEXT" => {
            crate::find_window::set_and_find(&editor, Direction::Down, window, cx);
        }
        "IDM_SEARCH_SETANDFINDPREV" => {
            crate::find_window::set_and_find(&editor, Direction::Up, window, cx);
        }
        // NppCommands.cpp:1691-1712.
        "IDM_SEARCH_VOLATILE_FINDNEXT" => {
            crate::find_window::volatile(&editor, Direction::Down, window, cx);
        }
        "IDM_SEARCH_VOLATILE_FINDPREV" => {
            crate::find_window::volatile(&editor, Direction::Up, window, cx);
        }
        // NppCommands.cpp:1803-1851: the Mark tab's indicator 31.
        "IDM_SEARCH_GONEXTMARKER_DEF" => {
            crate::marks::jump(&editor, FOUND, Direction::Down, window, cx);
        }
        "IDM_SEARCH_GOPREVMARKER_DEF" => {
            crate::marks::jump(&editor, FOUND, Direction::Up, window, cx);
        }
        // NppCommands.cpp:1893-1897.
        "IDM_SEARCH_MARKEDTOCLIP" => crate::marks::copy(&editor, Some(FOUND), window, cx),
        // NppCommands.cpp:1853-1861.
        "IDM_SEARCH_CLEARALLMARKS" => crate::marks::clear_style(&editor, None, window, cx),
        // NppCommands.cpp:1888-1891.
        "IDM_SEARCH_ALLSTYLESTOCLIP" => crate::marks::copy(&editor, None, window, cx),
        _ => token_style(name, &editor, window, cx),
    }
}

/// The commands of token styles 1 to 5 (SRCH-STYLE-1): the name's digit is the style and the
/// marks layer, indicator 26 minus the style (`SCE_UNIVERSAL_FOUND_STYLE_EXT1`…`5`, 25 to 21).
fn token_style(name: &str, editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let Some((command, style)) = name
        .strip_prefix("IDM_SEARCH_")
        .and_then(|rest| rest.find(|c: char| c.is_ascii_digit()).map(|at| (rest, at)))
        .and_then(|(rest, at)| {
            let style = rest[at..at + 1].parse::<usize>().ok()?;
            Some((format!("{}{}", &rest[..at], &rest[at + 1..]), style))
        })
    else {
        return;
    };
    match command.as_str() {
        // NppCommands.cpp:1721-1745.
        "MARKALLEXT" => crate::marks::mark_token(editor, style, window, cx),
        // NppCommands.cpp:1748-1779.
        "MARKONEEXT" => crate::marks::mark_one(editor, style, window, cx),
        // NppCommands.cpp:1781-1801.
        "UNMARKALLEXT" => crate::marks::clear_style(editor, Some(style), window, cx),
        // NppCommands.cpp:1803-1851.
        "GONEXTMARKER" => crate::marks::jump(editor, style, Direction::Down, window, cx),
        "GOPREVMARKER" => crate::marks::jump(editor, style, Direction::Up, window, cx),
        // NppCommands.cpp:1863-1887.
        "STYLETOCLIP" => crate::marks::copy(editor, Some(style), window, cx),
        _ => {}
    }
}
