//! The Document Map (07-panels, DM-1) is Zed's minimap on the active editor: a scaled copy of the
//! document beside the text, with the visible zone marked, where a click or drag scrolls the
//! editor (`documentMap.cpp`, `ViewZoneDlg`, at v8.9.9). The portability ledger records the
//! mapping. It needs nothing from the app that hosts it, so it has no trait.

use editor::EditorSettings;
use gpui::{App, BorrowAppContext as _};
use settings::{DisplayIn, Settings as _, SettingsStore, ShowMinimap};

/// Whether the map shows.
pub fn is_shown(cx: &App) -> bool {
    EditorSettings::get_global(cx).minimap.minimap_enabled()
}

/// `IDM_VIEW_DOC_MAP` (NppCommands.cpp:1249-1269): shows the map when hidden, hides it when
/// shown. The map follows the active document only, as Notepad++'s single map does.
pub fn toggle(cx: &mut App) {
    let show = if is_shown(cx) {
        ShowMinimap::Never
    } else {
        ShowMinimap::Always
    };
    // `override_global` exists outside tests and leaves the user's settings content alone;
    // updating the store as a global notifies the editors that observe it.
    let mut settings = EditorSettings::get_global(cx).clone();
    settings.minimap.show = show;
    settings.minimap.display_in = DisplayIn::ActiveEditor;
    cx.update_global::<SettingsStore, _>(|store, _| store.override_global(settings));
}
