//! The active document's part of the menu bar's state (CMD-STATE-1 and CMD-CHECK-1,
//! docs/spec/06-commands.md): the items Notepad++ greys and checks by document state in
//! `checkDocState` (`Notepad_plus.cpp:2748-2830` at v8.9.9), `checkUndoState` (`:2832-2836`),
//! `checkClipboard` (`:2710-2746`), `enableConvertMenuItems` (`:5398-5403`) and
//! `checkUnicodeMenuItems` (`:5406-5457`).

use crate::doc::{Eol, UniMode};

/// The active editor's part, which follows the caret, the selection and the edits
/// (`SCN_UPDATEUI`, `NppBigSwitch.cpp:2470-2474`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Editor {
    /// Something is selected (`hasSelection`).
    pub selection: bool,
    /// `lineCopyCutWithoutSelection` is on, so Cut and Copy never grey (`:2716`).
    pub line_copy_cut: bool,
    /// The pasteboard holds text and the document can take it (`SCI_CANPASTE`: `Editor::CanPaste`,
    /// `Editor.cxx:2414-2416`, and `ScintillaWin::CanPaste`, `ScintillaWin.cxx:3031-3035`).
    pub can_paste: bool,
    /// `SCI_CANUNDO`, `SCI_CANREDO` (`UndoHistory.cxx:561-563`): not gated by read-only.
    pub can_undo: bool,
    pub can_redo: bool,
    /// Word wrap is on in the active view (`checkMenuItem(IDM_VIEW_WRAP, …)`, `:5381`).
    pub wrapped: bool,
    /// The caret is beside a brace that has a match (`braceMatch`, `Notepad_plus.cpp:3246`).
    pub brace_matched: bool,
}

/// What the menu bar reads of the active document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Document {
    /// Unsaved (`isDirty`).
    pub dirty: bool,
    /// Some open document is unsaved (`isSeveralDirty`, `:2754-2766`).
    pub any_dirty: bool,
    /// Never saved (`isUntitled`).
    pub untitled: bool,
    /// The file is on disk (`doesFileExist`, `:2755`).
    pub exists: bool,
    /// A session placeholder for a file that could not be opened (`isInaccessible`).
    pub inaccessible: bool,
    /// Monitoring is on (`isMonitoringOn`).
    pub monitored: bool,
    /// Edit › Read-Only is set (`getUserReadOnly`).
    pub read_only: bool,
    /// `-fullReadOnlySavingForbidden` (`_isFullReadOnlySavingForbidden`, `:2776-2782`).
    pub saving_forbidden: bool,
    /// The EOL mode; `None` for a document Tessera does not hold the format of.
    pub eol: Option<Eol>,
    /// The Encoding menu's item that carries the radio mark ([`encoding_item`]).
    pub encoding: Option<u32>,
    pub editor: Editor,
}

/// `IDM_FORMAT_ANSI` … `IDM_FORMAT_AS_UTF_8` (`menuCmdID.h:417-421`).
const IDM_FORMAT_ANSI: u32 = 45004;
const IDM_FORMAT_UTF_8: u32 = 45005;
const IDM_FORMAT_UTF_16BE: u32 = 45006;
const IDM_FORMAT_UTF_16LE: u32 = 45007;
const IDM_FORMAT_AS_UTF_8: u32 = 45008;

/// `checkUnicodeMenuItems` (`Notepad_plus.cpp:5406-5457`): a document in a character set checks
/// that set's item (`character_set`, its `IDM_FORMAT_ENCODE` + index); otherwise its Unicode mode's
/// item, and none for UTF-16 without a BOM.
pub fn encoding_item(mode: UniMode, character_set: Option<u32>) -> Option<u32> {
    if character_set.is_some() {
        return character_set;
    }
    match mode {
        UniMode::Utf8 => Some(IDM_FORMAT_UTF_8),
        UniMode::Utf16Be => Some(IDM_FORMAT_UTF_16BE),
        UniMode::Utf16Le => Some(IDM_FORMAT_UTF_16LE),
        UniMode::Utf8NoBom => Some(IDM_FORMAT_AS_UTF_8),
        UniMode::Uni8Bit => Some(IDM_FORMAT_ANSI),
        UniMode::Uni7Bit | UniMode::Utf16BeNoBom | UniMode::Utf16LeNoBom => None,
    }
}

/// Whether the menu item `name` is greyed for `document`.
pub fn greys(name: &str, document: &Document) -> bool {
    let d = document;
    let e = &d.editor;
    match name {
        // `checkDocState`, `:2769-2772`, `:2828-2829`.
        "IDM_FILE_SAVE" => !d.dirty,
        "IDM_FILE_SAVEALL" => !d.any_dirty,
        "IDM_VIEW_GOTO_NEW_INSTANCE" | "IDM_VIEW_LOAD_IN_NEW_INSTANCE" => {
            d.inaccessible || d.dirty || d.untitled
        }
        // `:2775-2782`; the system read-only flag is not known apart (06-commands).
        "IDM_EDIT_TOGGLEREADONLY" => d.monitored || d.saving_forbidden,
        "IDM_EDIT_SETREADONLYFORALLDOCS" | "IDM_EDIT_CLEARREADONLYFORALLDOCS" => {
            d.monitored || d.saving_forbidden
        }
        // `:2788-2800`.
        "IDM_FILE_DELETE"
        | "IDM_FILE_OPEN_CMD"
        | "IDM_FILE_OPEN_POWERSHELL"
        | "IDM_FILE_OPEN_FOLDER"
        | "IDM_FILE_RELOAD"
        | "IDM_FILE_CONTAININGFOLDERASWORKSPACE"
        | "IDM_FILE_OPEN_DEFAULT_VIEWER"
        | "IDM_VIEW_IN_FIREFOX"
        | "IDM_VIEW_IN_CHROME"
        | "IDM_VIEW_IN_IE"
        | "IDM_VIEW_IN_EDGE" => !d.exists,
        // `enableConvertMenuItems`, `:5398-5403`: the document's own EOL is greyed.
        "IDM_FORMAT_TODOS" => d.eol == Some(Eol::Windows),
        "IDM_FORMAT_TOUNIX" => d.eol == Some(Eol::Unix),
        "IDM_FORMAT_TOMAC" => d.eol == Some(Eol::Mac),
        // `:2809`.
        "IDM_VIEW_MONITORING" => d.untitled,
        // `:2813-2824`.
        "IDM_FILE_SAVEAS" | "IDM_FILE_RENAME" => d.inaccessible,
        "IDM_EDIT_TOGGLESYSTEMREADONLY" => d.inaccessible || d.untitled,
        "IDM_VIEW_GOTO_ANOTHER_VIEW" | "IDM_VIEW_CLONE_TO_ANOTHER_VIEW" => d.inaccessible,
        // `checkUndoState`, `:2832-2836`.
        "IDM_EDIT_UNDO" => !e.can_undo,
        "IDM_EDIT_REDO" => !e.can_redo,
        // `checkClipboard`, `:2710-2746`.
        "IDM_EDIT_CUT" | "IDM_EDIT_COPY" => !e.line_copy_cut && !e.selection,
        "IDM_EDIT_PASTE" => !e.can_paste,
        "IDM_EDIT_DELETE"
        | "IDM_EDIT_UPPERCASE"
        | "IDM_EDIT_LOWERCASE"
        | "IDM_EDIT_PROPERCASE_FORCE"
        | "IDM_EDIT_PROPERCASE_BLEND"
        | "IDM_EDIT_SENTENCECASE_FORCE"
        | "IDM_EDIT_SENTENCECASE_BLEND"
        | "IDM_EDIT_INVERTCASE"
        | "IDM_EDIT_RANDOMCASE" => !e.selection,
        "IDM_EDIT_REDACT_SELECTION" => d.read_only || !e.selection,
        // `braceMatch`, `:3246-3248`: off a brace, or beside one with no match.
        "IDM_SEARCH_GOTOMATCHINGBRACE" | "IDM_SEARCH_SELECTMATCHINGBRACES" => !e.brace_matched,
        _ => false,
    }
}

/// Search › Change History's three items, which `NPPM_INTERNAL_ENABLECHANGEHISTORY` greys once
/// `isChangeHistoryEnabled` (as `config::Config` reads it, `Parameters.cpp:7163-7210`) has both
/// the margin and the indicator off, and never enables again in the session
/// (`stopActionUntilNextSession`, `NppBigSwitch.cpp:3625`, `:3641-3658`).
pub const CHANGE_HISTORY_ITEMS: [&str; 3] = [
    "IDM_SEARCH_CHANGED_NEXT",
    "IDM_SEARCH_CHANGED_PREV",
    "IDM_SEARCH_CLEAR_CHANGE_HISTORY",
];

/// Whether `isChangeHistoryEnabled`'s value turns change history off for the session: 0 is
/// `changeHistoryState::disable`; 1 to 3 keep the margin, the indicator or both.
pub fn change_history_stops(is_change_history_enabled: &str) -> bool {
    is_change_history_enabled == "0"
}

/// The check mark the menu item `name` carries for `document`; `None` for an item whose mark is
/// not the document's.
pub fn checks(name: &str, value: u32, document: &Document) -> Option<bool> {
    match name {
        // `:2784-2785`.
        "IDM_EDIT_TOGGLEREADONLY" => Some(document.read_only),
        // `:2815-2824`: unchecked when untitled or inaccessible; otherwise the system flag,
        // which Tessera does not know apart (06-commands).
        "IDM_EDIT_TOGGLESYSTEMREADONLY" => Some(false),
        // `:5381`.
        "IDM_VIEW_WRAP" => Some(document.editor.wrapped),
        _ if is_encoding_item(value) => Some(document.encoding == Some(value)),
        _ => None,
    }
}

/// `IDM_FORMAT_ENCODE` … `IDM_FORMAT_ENCODE_END` (`menuCmdID.h:428-477`): the character sets.
pub const IDM_FORMAT_ENCODE: u32 = 45020;
pub const IDM_FORMAT_ENCODE_END: u32 = 45068;

/// The Encoding menu's radio items (`checkUnicodeMenuItems`'s `doCheck(_formatMenuHandle, …)`):
/// the five Unicode modes and the character sets, not the Convert to commands.
fn is_encoding_item(value: u32) -> bool {
    (IDM_FORMAT_ANSI..=IDM_FORMAT_AS_UTF_8).contains(&value)
        || (IDM_FORMAT_ENCODE..=IDM_FORMAT_ENCODE_END).contains(&value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_disk() -> Document {
        Document {
            exists: true,
            eol: Some(Eol::Unix),
            ..Document::default()
        }
    }

    /// CMD-STATE-1: `checkDocState`'s file items (`Notepad_plus.cpp:2768-2827`).
    #[test]
    fn file_items_follow_the_document() {
        let clean = on_disk();
        assert!(greys("IDM_FILE_SAVE", &clean));
        assert!(greys("IDM_FILE_SAVEALL", &clean));
        assert!(!greys("IDM_FILE_RELOAD", &clean));
        assert!(!greys("IDM_VIEW_GOTO_NEW_INSTANCE", &clean));
        let dirty = Document {
            dirty: true,
            any_dirty: true,
            ..on_disk()
        };
        assert!(!greys("IDM_FILE_SAVE", &dirty));
        assert!(!greys("IDM_FILE_SAVEALL", &dirty));
        assert!(greys("IDM_VIEW_LOAD_IN_NEW_INSTANCE", &dirty));
        let other_dirty = Document {
            any_dirty: true,
            ..on_disk()
        };
        assert!(greys("IDM_FILE_SAVE", &other_dirty));
        assert!(!greys("IDM_FILE_SAVEALL", &other_dirty));
        let untitled = Document {
            untitled: true,
            ..Document::default()
        };
        for name in [
            "IDM_FILE_DELETE",
            "IDM_FILE_RELOAD",
            "IDM_FILE_OPEN_FOLDER",
            "IDM_FILE_CONTAININGFOLDERASWORKSPACE",
            "IDM_FILE_OPEN_DEFAULT_VIEWER",
            "IDM_VIEW_IN_FIREFOX",
            "IDM_VIEW_MONITORING",
            "IDM_EDIT_TOGGLESYSTEMREADONLY",
            "IDM_VIEW_GOTO_NEW_INSTANCE",
        ] {
            assert!(greys(name, &untitled), "{name}");
        }
        // Gone from disk but not untitled: only an untitled or inaccessible document greys it.
        assert!(!greys(
            "IDM_EDIT_TOGGLESYSTEMREADONLY",
            &Document::default()
        ));
        assert!(!greys("IDM_FILE_SAVEAS", &untitled));
        let placeholder = Document {
            inaccessible: true,
            ..Document::default()
        };
        for name in [
            "IDM_FILE_SAVEAS",
            "IDM_FILE_RENAME",
            "IDM_VIEW_GOTO_ANOTHER_VIEW",
            "IDM_VIEW_CLONE_TO_ANOTHER_VIEW",
        ] {
            assert!(greys(name, &placeholder), "{name}");
        }
        let monitored = Document {
            monitored: true,
            ..on_disk()
        };
        assert!(greys("IDM_EDIT_TOGGLEREADONLY", &monitored));
        assert!(greys("IDM_EDIT_CLEARREADONLYFORALLDOCS", &monitored));
        assert!(!greys("IDM_EDIT_TOGGLEREADONLY", &clean));
    }

    /// CMD-STATE-1: the document's own EOL is greyed (`enableConvertMenuItems`, `:5398-5403`).
    #[test]
    fn the_document_s_eol_is_greyed() {
        let windows = Document {
            eol: Some(Eol::Windows),
            ..Document::default()
        };
        assert!(greys("IDM_FORMAT_TODOS", &windows));
        assert!(!greys("IDM_FORMAT_TOUNIX", &windows));
        assert!(!greys("IDM_FORMAT_TOMAC", &windows));
    }

    /// CMD-STATE-1: `checkUndoState` and `checkClipboard` (`:2710-2746`, `:2832-2836`).
    #[test]
    fn editing_items_follow_the_editor() {
        let mut d = on_disk();
        for name in [
            "IDM_EDIT_UNDO",
            "IDM_EDIT_REDO",
            "IDM_EDIT_PASTE",
            "IDM_EDIT_DELETE",
            "IDM_EDIT_UPPERCASE",
            "IDM_EDIT_RANDOMCASE",
            "IDM_EDIT_REDACT_SELECTION",
            "IDM_EDIT_CUT",
        ] {
            assert!(greys(name, &d), "{name}");
        }
        d.editor = Editor {
            selection: true,
            can_paste: true,
            can_undo: true,
            can_redo: true,
            ..Editor::default()
        };
        for name in [
            "IDM_EDIT_UNDO",
            "IDM_EDIT_REDO",
            "IDM_EDIT_PASTE",
            "IDM_EDIT_DELETE",
            "IDM_EDIT_INVERTCASE",
            "IDM_EDIT_REDACT_SELECTION",
            "IDM_EDIT_COPY",
        ] {
            assert!(!greys(name, &d), "{name}");
        }
        d.read_only = true;
        assert!(greys("IDM_EDIT_REDACT_SELECTION", &d));
        d.editor.selection = false;
        d.editor.line_copy_cut = true;
        assert!(!greys("IDM_EDIT_CUT", &d), "line copy and cut");
    }

    /// CMD-STATE-1: `braceMatch` (`Notepad_plus.cpp:3246-3248`) greys Go to Matching Brace and
    /// Select All In-between unless the caret is beside a brace with a match.
    #[test]
    fn brace_items_follow_the_match() {
        let mut d = on_disk();
        for name in [
            "IDM_SEARCH_GOTOMATCHINGBRACE",
            "IDM_SEARCH_SELECTMATCHINGBRACES",
        ] {
            assert!(greys(name, &d), "{name} off a brace");
            d.editor.brace_matched = true;
            assert!(!greys(name, &d), "{name} at a matched brace");
            d.editor.brace_matched = false;
        }
    }

    /// CMD-STATE-1: change history is off for the session at `isChangeHistoryEnabled="0"` only
    /// (`NppBigSwitch.cpp:3629-3647`).
    #[test]
    fn change_history_stops_with_both_displays_off() {
        assert!(change_history_stops("0"));
        for value in ["1", "2", "3"] {
            assert!(!change_history_stops(value), "{value}");
        }
    }

    /// CMD-CHECK-1: the Encoding menu's radio mark (`checkUnicodeMenuItems`, `:5406-5457`).
    #[test]
    fn the_encoding_item_is_checked() {
        assert_eq!(encoding_item(UniMode::Utf8NoBom, None), Some(45008));
        assert_eq!(encoding_item(UniMode::Utf8, None), Some(45005));
        assert_eq!(encoding_item(UniMode::Uni8Bit, None), Some(45004));
        assert_eq!(encoding_item(UniMode::Utf16LeNoBom, None), None);
        assert_eq!(encoding_item(UniMode::Utf8NoBom, Some(45022)), Some(45022));
        let d = Document {
            encoding: Some(45008),
            read_only: true,
            ..Document::default()
        };
        assert_eq!(checks("IDM_FORMAT_AS_UTF_8", 45008, &d), Some(true));
        assert_eq!(checks("IDM_FORMAT_UTF_8", 45005, &d), Some(false));
        assert_eq!(checks("IDM_FORMAT_WIN_1252", 45022, &d), Some(false));
        assert_eq!(checks("IDM_FORMAT_CONV2_UTF_8", 45011, &d), None);
        assert_eq!(checks("IDM_FORMAT_TODOS", 45001, &d), None);
        assert_eq!(checks("IDM_EDIT_TOGGLEREADONLY", 0, &d), Some(true));
    }
}
