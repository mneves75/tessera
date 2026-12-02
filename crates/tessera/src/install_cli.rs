//! MAC-CLI-1: Tessera › Install Command Line Tool… links `tessera` to the `tessera-cli` beside
//! the running app, at the place the user picks in a save panel. Nothing is written anywhere
//! else, and an entry already at that place is replaced only after the user says so: in the
//! save panel's own question, or in Tessera's for a link to nothing, which the panel does not
//! see. A folder is never replaced.

use std::io;
use std::path::{Path, PathBuf};

use gpui::{PromptLevel, Window};
use workspace::Workspace;

/// The name the save panel suggests for the link.
pub(crate) const LINK_NAME: &str = "tessera";

/// What is at the place the user picked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    Nothing,
    /// A link to this tool already: nothing to do.
    Installed,
    /// A folder, which is never replaced.
    Folder,
    /// Anything else, described for the question ("a file", "a link to /x").
    Other(String),
}

fn reject_translocated(tool: &Path) -> io::Result<()> {
    if tool.to_string_lossy().contains("/AppTranslocation/") {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "move Tessera out of App Translocation before installing the command-line tool",
        ));
    }
    Ok(())
}

/// The `tessera-cli` beside the running executable: `Contents/MacOS/tessera-cli` in the bundle.
pub(crate) fn bundled_tool() -> io::Result<PathBuf> {
    let tool = std::env::current_exe()?
        .canonicalize()?
        .with_file_name("tessera-cli");
    reject_translocated(&tool)?;
    if tool.is_file() {
        Ok(tool)
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("this build has no command-line tool at {}", tool.display()),
        ))
    }
}

/// What is at `at`, never following a link there.
pub(crate) fn inspect(at: &Path, tool: &Path) -> io::Result<Found> {
    let metadata = match std::fs::symlink_metadata(at) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Found::Nothing),
        Err(error) => return Err(error),
    };
    if metadata.is_symlink() {
        let target = std::fs::read_link(at)?;
        return Ok(if target == tool {
            Found::Installed
        } else {
            Found::Other(format!("a link to {}", target.display()))
        });
    }
    Ok(if metadata.is_dir() {
        Found::Folder
    } else {
        Found::Other("a file".into())
    })
}

/// Links `at` to `tool`. With `replace` off, an entry that appeared at `at` since it was
/// inspected is kept and the link is refused; with it on, the entry itself (a file or a link,
/// never what a link points to) is swapped for the link in one rename, which fails on a folder.
pub(crate) fn link(at: &Path, tool: &Path, replace: bool) -> io::Result<()> {
    reject_translocated(tool)?;
    if !replace {
        return std::os::unix::fs::symlink(tool, at);
    }
    let name = at
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the place has no name"))?;
    let staged = at.with_file_name(format!(
        ".{}.tessera-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    std::os::unix::fs::symlink(tool, &staged)?;
    std::fs::rename(&staged, at).inspect_err(|_| {
        std::fs::remove_file(&staged).ok();
    })
}

/// The folder the save panel opens in: `~/.local/bin` or `~/bin` when there is one, else home.
fn starting_folder() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    [home.join(".local/bin"), home.join("bin")]
        .into_iter()
        .find(|folder| folder.is_dir())
        .unwrap_or(home)
}

/// The menu command: asks where, asks before replacing anything there, links, and says what
/// happened.
pub(crate) fn run(
    tool: io::Result<PathBuf>,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) {
    let tool = match tool {
        Ok(tool) => tool,
        Err(error) => {
            tell(PromptLevel::Critical, &error.to_string(), window, cx);
            return;
        }
    };
    let chosen = cx.prompt_for_new_path(&starting_folder(), Some(LINK_NAME));
    cx.spawn_in(window, async move |workspace, cx| {
        let Some(at) = chosen.await.ok().and_then(Result::ok).flatten() else {
            return;
        };
        let place = at.display().to_string();
        let outcome = match inspect(&at, &tool) {
            Ok(Found::Nothing) => link(&at, &tool, false).map(|()| true),
            Ok(Found::Installed) => Ok(true),
            Ok(Found::Folder) => Err(io::Error::other(format!(
                "{place} is a folder; choose a name for the link inside it"
            ))),
            // NSSavePanel asked "already exists. Do you want to replace it?" for anything it
            // sees there, which follows a link: ask nothing more.
            Ok(Found::Other(_)) if at.exists() => link(&at, &tool, true).map(|()| true),
            // A link to nothing is no file to the panel, so it asked nothing.
            Ok(Found::Other(what)) => {
                let answer = workspace.update_in(cx, |_, window, cx| {
                    window.prompt(
                        PromptLevel::Warning,
                        &format!("{place} is already {what}. Replace it?"),
                        None,
                        &["Cancel", "Replace"],
                        cx,
                    )
                });
                let replace = match answer {
                    Ok(answer) => answer.await.ok() == Some(1),
                    Err(_) => false,
                };
                if replace {
                    link(&at, &tool, true).map(|()| true)
                } else {
                    Ok(false)
                }
            }
            Err(error) => Err(error),
        };
        workspace
            .update_in(cx, |_, window, cx| match outcome {
                Ok(true) => tell(
                    PromptLevel::Info,
                    &format!("tessera is installed at {place}."),
                    window,
                    cx,
                ),
                Ok(false) => {}
                Err(error) => tell(
                    PromptLevel::Critical,
                    &format!("tessera could not be installed at {place}: {error}"),
                    window,
                    cx,
                ),
            })
            .ok();
    })
    .detach();
}

fn tell(level: PromptLevel, text: &str, window: &mut Window, cx: &mut gpui::App) {
    let answer = window.prompt(level, text, None, &["OK"], cx);
    cx.background_executor().spawn(answer).detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn tool(folder: &Path) -> PathBuf {
        let tool = folder.join("tessera-cli");
        std::fs::write(&tool, b"#!/bin/sh\n").expect("tool");
        tool
    }

    /// Each kind of entry at the place is told apart without following a link.
    #[test]
    fn what_is_at_the_place_is_told_apart() {
        let folder = tempfile::tempdir().expect("folder");
        let tool = tool(folder.path());
        let at = folder.path().join("tessera");
        assert_eq!(inspect(&at, &tool).expect("nothing"), Found::Nothing);
        std::os::unix::fs::symlink(&tool, &at).expect("link");
        assert_eq!(inspect(&at, &tool).expect("ours"), Found::Installed);
        std::fs::remove_file(&at).expect("unlink");
        std::os::unix::fs::symlink("/elsewhere", &at).expect("link");
        assert_eq!(
            inspect(&at, &tool).expect("other link"),
            Found::Other("a link to /elsewhere".into())
        );
        std::fs::remove_file(&at).expect("unlink");
        std::fs::write(&at, b"mine").expect("file");
        assert_eq!(
            inspect(&at, &tool).expect("file"),
            Found::Other("a file".into())
        );
        std::fs::remove_file(&at).expect("unlink");
        std::fs::create_dir(&at).expect("folder");
        assert_eq!(inspect(&at, &tool).expect("folder"), Found::Folder);
    }

    /// Without `replace` an entry that is there is kept; with it a file or a link is swapped for
    /// the link, the old link's target untouched, and a folder is refused and kept.
    #[test]
    fn linking_replaces_only_when_asked_and_never_a_folder() {
        let folder = tempfile::tempdir().expect("folder");
        let tool = tool(folder.path());
        let at = folder.path().join("tessera");
        std::fs::write(&at, b"mine").expect("file");
        assert!(link(&at, &tool, false).is_err());
        assert_eq!(std::fs::read(&at).expect("kept"), b"mine");

        link(&at, &tool, true).expect("replaced");
        assert_eq!(std::fs::read_link(&at).expect("a link"), tool);

        let target = folder.path().join("target");
        std::fs::write(&target, b"theirs").expect("target");
        std::fs::remove_file(&at).expect("unlink");
        std::os::unix::fs::symlink(&target, &at).expect("their link");
        link(&at, &tool, true).expect("replaced");
        assert_eq!(std::fs::read_link(&at).expect("a link"), tool);
        assert_eq!(std::fs::read(&target).expect("target"), b"theirs");

        let place = folder.path().join("bin");
        std::fs::create_dir(&place).expect("folder");
        assert!(link(&place, &tool, true).is_err());
        assert!(place.is_dir());
        let left: Vec<_> = std::fs::read_dir(folder.path())
            .expect("list")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .filter(|name| name.to_string_lossy().starts_with('.'))
            .collect();
        assert!(left.is_empty(), "no staged link is left: {left:?}");
    }

    fn start(tool: io::Result<PathBuf>, cx: &mut TestAppContext) {
        let window = cx.update(|cx| {
            cx.windows()
                .into_iter()
                .find_map(|window| window.downcast::<workspace::MultiWorkspace>())
                .expect("a window")
        });
        window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |_, cx| run(tool, window, cx))
            })
            .expect("window");
        cx.run_until_parked();
    }

    /// The menu command links at the place the panel returns. A file there was asked about by
    /// the save panel and is replaced without a second question; a link to nothing, which the
    /// panel does not see, is asked about, and Cancel keeps it; a folder is refused.
    #[gpui::test]
    async fn the_menu_command_asks_before_replacing(cx: &mut TestAppContext) {
        let (folder, _path, _window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let folder = folder.path().canonicalize().expect("folder");
        let tool = tool(&folder);
        let at = folder.join("tessera");

        start(Ok(tool.clone()), cx);
        assert!(cx.did_prompt_for_new_path());
        let chosen = at.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        cx.run_until_parked();
        assert_eq!(std::fs::read_link(&at).expect("linked"), tool);
        assert!(cx.has_pending_prompt(), "it says where");
        cx.simulate_prompt_answer("OK");

        // The save panel asked before replacing a file it sees: Tessera does not ask again.
        std::fs::remove_file(&at).expect("unlink");
        std::fs::write(&at, b"mine").expect("file");
        start(Ok(tool.clone()), cx);
        let chosen = at.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_link(&at).expect("replaced without a second question"),
            tool
        );
        cx.simulate_prompt_answer("OK");
        assert!(!cx.has_pending_prompt(), "only the result was said");

        // A link to nothing is no file the panel sees, so Tessera asks; Cancel keeps it.
        std::fs::remove_file(&at).expect("unlink");
        std::os::unix::fs::symlink("/nonexistent/tessera", &at).expect("dangling link");
        start(Ok(tool.clone()), cx);
        let chosen = at.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "a link to nothing is asked about");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_link(&at).expect("kept"),
            PathBuf::from("/nonexistent/tessera")
        );
        assert!(!cx.has_pending_prompt());

        start(Ok(tool.clone()), cx);
        let chosen = at.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        cx.run_until_parked();
        cx.simulate_prompt_answer("Replace");
        cx.run_until_parked();
        assert_eq!(std::fs::read_link(&at).expect("replaced"), tool);
        cx.simulate_prompt_answer("OK");

        // A folder is refused, never replaced.
        let place = folder.join("bin");
        std::fs::create_dir(&place).expect("folder");
        start(Ok(tool.clone()), cx);
        let chosen = place.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "the refusal is said");
        cx.simulate_prompt_answer("OK");
        assert!(place.is_dir());

        start(Err(io::Error::other("no tool")), cx);
        assert!(!cx.did_prompt_for_new_path(), "no tool, no panel");
        assert!(cx.has_pending_prompt(), "it says why");
        cx.simulate_prompt_answer("OK");
    }

    /// The command is in the Tessera menu, as BBEdit's Install Command Line Tools is.
    #[test]
    fn the_tessera_menu_has_the_install_item() {
        let menus = crate::menus::app_menus(&crate::menus::MenuState::default(), None);
        let found = menus[0].items.iter().any(|item| {
            matches!(item, gpui::MenuItem::Action { name, action, .. }
                if name.as_ref() == "Install Command Line Tool…"
                    && action.name() == "tessera::InstallCommandLineTool")
        });
        assert!(found);
    }

    #[test]
    fn app_translocation_target_is_refused() {
        let folder = tempfile::tempdir().expect("folder");
        let at = folder.path().join("tessera");
        let translocated = Path::new(
            "/private/var/folders/xx/yy/T/AppTranslocation/1234/d/Tessera.app/Contents/MacOS/tessera-cli",
        );
        let err = link(&at, translocated, false).expect_err("must refuse AppTranslocation");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(std::fs::symlink_metadata(&at).is_err());
    }
}
