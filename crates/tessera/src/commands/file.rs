//! Tessera's handlers for the File menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let _ = (name, workspace, window, cx);
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::Arc;

    use editor::Editor;
    use gpui::{Entity, TestAppContext, WindowHandle};
    use workspace::{MultiWorkspace, OpenOptions, OpenVisible, Workspace};

    /// A workspace window over a `FakeFs` folder `/root` holding `files`, each opened as a tab in
    /// order, the last one active. Set up as `main` does (`real_app_state` isolates Zed's folders
    /// first); the project's file system is fake, so nothing reaches this Mac's disk or Trash.
    pub(in crate::commands) async fn window_with_files(
        cx: &mut TestAppContext,
        files: &[(&str, &str)],
    ) -> (WindowHandle<MultiWorkspace>, Entity<Workspace>) {
        let fs = fake_fs(cx, files).await;
        window_on(cx, fs, files).await
    }

    pub(in crate::commands) async fn fake_fs(
        cx: &mut TestAppContext,
        files: &[(&str, &str)],
    ) -> Arc<fs::FakeFs> {
        crate::tests::real_app_state(cx);
        let fs = fs::FakeFs::new(cx.executor());
        let tree: serde_json::Map<String, serde_json::Value> = files
            .iter()
            .map(|(name, text)| (name.to_string(), serde_json::Value::from(*text)))
            .collect();
        fs.insert_tree("/root", serde_json::Value::Object(tree))
            .await;
        fs
    }

    pub(in crate::commands) async fn window_on(
        cx: &mut TestAppContext,
        fs: Arc<fs::FakeFs>,
        files: &[(&str, &str)],
    ) -> (WindowHandle<MultiWorkspace>, Entity<Workspace>) {
        let project = project::Project::test(fs, ["/root".as_ref()], cx).await;
        let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        for (name, _) in files {
            let open = window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.open_abs_path(
                            format!("/root/{name}").into(),
                            OpenOptions {
                                visible: Some(OpenVisible::All),
                                ..Default::default()
                            },
                            window,
                            cx,
                        )
                    })
                })
                .expect("window");
            open.await.expect("opened");
        }
        cx.run_until_parked();
        (window, workspace)
    }

    /// Runs `name` as the menu does, asserting a module performs it.
    pub(in crate::commands) fn run(
        cx: &mut TestAppContext,
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        name: &str,
    ) {
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    assert!(
                        crate::commands::run(name, workspace, window, cx),
                        "{name} is not performed"
                    );
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    /// The tab titles of the active pane, in order.
    pub(in crate::commands) fn tabs(
        cx: &mut TestAppContext,
        workspace: &Entity<Workspace>,
    ) -> Vec<String> {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_pane()
                .read(cx)
                .items()
                .map(|item| item.tab_content_text(0, cx).to_string())
                .collect()
        })
    }

    pub(in crate::commands) fn active_editor(
        cx: &mut TestAppContext,
        workspace: &Entity<Workspace>,
    ) -> Entity<Editor> {
        workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an editor")
    }
}
