//! View › Fold Current Level and Unfold Current Level (`NppCommands.cpp:2421-2434`): Zed's
//! `Fold` and `UnfoldLines` on the active editor, or, with `config.xml`'s `MISC
//! enableFoldCmdToggable="yes"`, either one folds the current level when it is open and unfolds
//! it when it is folded (`isCurrentLineFolded`), Zed's `ToggleFold` (VIEW-FOLD-1).

use editor::{Editor, actions};
use gpui::{Context, Window};
use workspace::Workspace;

pub(crate) const STAYS_IN: &[&str] = &["IDM_VIEW_FOLD_CURRENT", "IDM_VIEW_UNFOLD_CURRENT"];

pub(crate) const REACHES_OUT: &[&str] = &[];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    let toggle = cx
        .try_global::<crate::preferences::Preferences>()
        .and_then(|p| p.config.value("MISC", Some("enableFoldCmdToggable")))
        == Some("yes");
    if let Some(editor) = workspace.active_item_as::<Editor>(cx) {
        editor.update(cx, |editor, cx| {
            if toggle {
                editor.toggle_fold(&actions::ToggleFold, window, cx)
            } else if name == "IDM_VIEW_FOLD_CURRENT" {
                editor.fold(&actions::Fold, window, cx)
            } else {
                editor.unfold_lines(&actions::UnfoldLines, window, cx)
            }
        });
    }
    super::done()
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::super::file::tests::{active_editor, funnel, window_with_files};

    /// Fold Current Level folds and Unfold Current Level unfolds; with `enableFoldCmdToggable`
    /// each one toggles, so Fold Current Level twice unfolds again (`NppCommands.cpp:2421-2434`).
    #[gpui::test]
    async fn fold_current_level_toggles_when_config_says(cx: &mut TestAppContext) {
        let text = "a {\n    b\n}\n";
        let (window, workspace) = window_with_files(cx, &[("a.txt", text)]).await;
        let editor = active_editor(cx, &workspace);
        let folded = |cx: &mut TestAppContext| {
            editor.update(cx, |editor, cx| {
                editor.display_text(cx) != editor.buffer().read(cx).snapshot(cx).text()
            })
        };
        funnel(cx, window, &workspace, "IDM_VIEW_FOLD_CURRENT");
        assert!(folded(cx), "Fold folds");
        funnel(cx, window, &workspace, "IDM_VIEW_FOLD_CURRENT");
        assert!(folded(cx), "Fold again keeps it folded");
        funnel(cx, window, &workspace, "IDM_VIEW_UNFOLD_CURRENT");
        assert!(!folded(cx), "Unfold unfolds");
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "MISC",
                Some("enableFoldCmdToggable"),
                "yes",
            )
        });
        funnel(cx, window, &workspace, "IDM_VIEW_FOLD_CURRENT");
        assert!(folded(cx), "toggle: folds an open level");
        funnel(cx, window, &workspace, "IDM_VIEW_FOLD_CURRENT");
        assert!(!folded(cx), "toggle: Fold unfolds a folded one");
        funnel(cx, window, &workspace, "IDM_VIEW_UNFOLD_CURRENT");
        assert!(folded(cx), "toggle: Unfold folds an open one");
    }
}
