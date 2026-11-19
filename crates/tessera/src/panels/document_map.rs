//! The Document Map (07-panels, DM-1) is Zed's minimap on the active editor: a scaled copy of the
//! document beside the text, with the visible zone marked, where a click or drag scrolls the
//! editor (`documentMap.cpp`, `ViewZoneDlg`, at v8.9.9). The portability ledger records the
//! mapping.

use editor::EditorSettings;
use gpui::{App, BorrowAppContext as _};
use settings::{DisplayIn, Settings as _, SettingsStore, ShowMinimap};

/// Whether the map shows.
pub(crate) fn is_shown(cx: &App) -> bool {
    EditorSettings::get_global(cx).minimap.minimap_enabled()
}

/// `IDM_VIEW_DOC_MAP` (NppCommands.cpp:1249-1269): shows the map when hidden, hides it when
/// shown. The map follows the active document only, as Notepad++'s single map does.
pub(crate) fn toggle(cx: &mut App) {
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

#[cfg(test)]
mod tests {
    use editor::Editor;

    /// DM-1: View > Document Map shows the minimap on the active editor and hides it again.
    #[gpui::test]
    async fn the_document_map_is_the_active_editors_minimap(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().join("long.txt");
        std::fs::write(&path, "line\n".repeat(500)).expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![path], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut editor = None;
        for _ in 0..200 {
            cx.run_until_parked();
            editor = workspace.read_with(cx, |w, cx| w.active_item_as::<Editor>(cx));
            if editor.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let editor = editor.expect("the file is open");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let id = super::super::command("IDM_VIEW_DOC_MAP");
        assert_eq!(crate::menus::coverage(id), crate::menus::Coverage::Tessera);
        assert!(!cx.update(|_, cx| super::is_shown(cx)));
        assert!(editor.read_with(cx, |e, _| e.minimap().is_none()));

        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| super::is_shown(cx)));
        assert!(editor.read_with(cx, |e, _| e.minimap().is_some()));

        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(!cx.update(|_, cx| super::is_shown(cx)));
        assert!(editor.read_with(cx, |e, _| e.minimap().is_none()));
    }
}
