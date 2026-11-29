//! Tessera's handlers for the File menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use std::path::PathBuf;

use editor::Editor;
use gpui::{App, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, PromptLevel, Window};
use language::Buffer;
use npp_core::codepage::CodePage;
use project::DirectoryLister;
use ui::prelude::*;
use workspace::notifications::DetachAndPromptErr as _;
use workspace::{Item as _, ModalView, Workspace};

use crate::dialog;

type Context<'a> = gpui::Context<'a, Workspace>;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: the disk, Terminal, the default viewer, a folder chosen in a panel (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_FILE_OPEN_CMD",
    "IDM_FILE_OPEN_POWERSHELL",
    "IDM_FILE_OPEN_DEFAULT_VIEWER",
    "IDM_FILE_RELOAD",
    "IDM_FILE_SAVECOPYAS",
    "IDM_FILE_DELETE",
    "IDM_FILE_OPENFOLDERASWORKSPACE",
    "IDM_FILE_CONTAININGFOLDERASWORKSPACE",
    "IDM_EDIT_TOGGLESYSTEMREADONLY",
    "IDM_FILE_RENAME",
    "IDM_FILE_LOADSESSION",
    "IDM_FILE_SAVESESSION",
    "IDM_FILE_RESTORELASTCLOSEDFILE",
    "IDM_OPEN_ALL_RECENT_FILE",
    "IDM_CLEAN_RECENT_FILE_LIST",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context,
) -> super::Done {
    match name {
        "IDM_FILE_RELOAD" => return reload(workspace, window, cx),
        // NppCommands.cpp:325-359
        "IDM_FILE_OPENFOLDERASWORKSPACE" => {
            crate::panels::folder_workspace::open_folder(window, cx)
        }
        // NppCommands.cpp:273-295
        "IDM_FILE_CONTAININGFOLDERASWORKSPACE" => {
            crate::panels::folder_workspace::open_containing_folder(workspace, window, cx)
        }
        "IDM_FILE_SAVECOPYAS" => return save_a_copy_as(workspace, window, cx),
        "IDM_FILE_DELETE" => return move_to_trash(workspace, window, cx),
        "IDM_EDIT_TOGGLESYSTEMREADONLY" => return toggle_system_read_only(workspace, window, cx),
        "IDM_FILE_RENAME" => return rename(workspace, window, cx),
        "IDM_FILE_SAVESESSION" => return save_session(workspace, window, cx),
        "IDM_FILE_LOADSESSION" => return load_session(window, cx),
        "IDM_FILE_OPEN_DEFAULT_VIEWER" => {
            open_default_viewer_with(workspace, window, cx, |path, cx| {
                cx.open_with_system(path);
            });
        }
        "IDM_FILE_RESTORELASTCLOSEDFILE"
        | "IDM_OPEN_ALL_RECENT_FILE"
        | "IDM_CLEAN_RECENT_FILE_LIST" => crate::recent::run(name, window, cx),
        "IDM_FILE_OPEN_CMD" | "IDM_FILE_OPEN_POWERSHELL" => {
            super::run::open_terminal(workspace, cx, &super::run::System)
        }
        _ => {}
    }
    super::done()
}

/// The active editor, its buffer and the file it was read from, when that file exists on disk.
/// Notepad++ enables Reload, Move to Recycle Bin and Open in Default Viewer only then
/// (Notepad_plus.cpp:2788-2795); Tessera's menu items cannot be disabled per document, so the
/// commands do nothing otherwise.
fn existing_file(
    workspace: &Workspace,
    cx: &gpui::App,
) -> Option<(Entity<Editor>, Entity<Buffer>, PathBuf)> {
    let editor = workspace.active_item_as::<Editor>(cx)?;
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let file = buffer.read(cx).file()?;
    if !matches!(file.disk_state(), language::DiskState::Present { .. }) {
        return None;
    }
    let path = file.as_local()?.abs_path(cx);
    Some((editor, buffer, path))
}

/// NppCommands.cpp:297: `ShellExecute(…, L"open", path)` opens the file with the application
/// the system associates with it; on macOS, as the Finder's double-click does.
fn default_viewer_target(workspace: &Workspace, cx: &gpui::App) -> Option<PathBuf> {
    existing_file(workspace, cx).map(|(_, _, path)| path)
}

/// Opens the active document in its default viewer only after `links::checked_file_path` accepts
/// it (CFG-DEV-8): applications, launching types, folders, executables and Finder aliases are
/// refused with the links' alert (`NppCommands.cpp:297-302` hands every path to `ShellExecute`).
fn open_default_viewer_with(
    workspace: &Workspace,
    window: &mut Window,
    cx: &mut gpui::App,
    open: impl FnOnce(&std::path::Path, &mut gpui::App) + 'static,
) {
    let Some(path) = default_viewer_target(workspace, cx) else {
        return;
    };
    // The path is classified off the UI thread: a volume that does not answer leaves it free.
    // The answer goes only to this workspace; one the window no longer shows gets none.
    let origin = workspace.weak_handle();
    let checked = cx.background_spawn({
        let path = path.clone();
        async move { crate::links::checked_file_path(&path) }
    });
    window
        .spawn(cx, async move |cx| {
            let checked = checked.await;
            let _ = cx.update(|window, cx| match checked {
                _ if !crate::links::still_shown(&origin, window, cx) => {}
                Ok(Some(real)) => open(&real, cx),
                Ok(None) => {
                    crate::links::show_refusal_path(&path, crate::links::UNVERIFIED, window, cx)
                }
                Err(what) => crate::links::show_refusal_path(&path, what, window, cx),
            });
        })
        .detach();
}

/// NppCommands.cpp:362 (`fileReload`, NppIO.cpp:2427; `doReload`, NppIO.cpp:588): a document with
/// unsaved edits asks first, and only Yes reloads. Done once the file is read again.
fn reload(workspace: &mut Workspace, window: &mut Window, cx: &mut Context) -> super::Done {
    let Some((editor, buffer, _)) = existing_file(workspace, cx) else {
        return super::done();
    };
    let project = workspace.project().clone();
    let buffer_id = buffer.entity_id();
    if !buffer.read(cx).has_unsaved_edits() {
        if let Some(documents) = crate::documents::global(cx) {
            documents.arm_reload(buffer_id);
        }
        return editor.update(cx, |editor, cx| editor.reload(project, window, cx));
    }
    // `DocReloadWarning` (`NppIO.cpp:592`): its message is the question.
    let (_, question) = crate::localization::message(
        cx,
        "DocReloadWarning",
        "Reload",
        "Are you sure you want to reload the current file and lose the changes made in Notepad++?",
        0,
        None,
    );
    let answer = window.prompt(PromptLevel::Warning, &question, None, &["Yes", "No"], cx);
    let editor = editor.downgrade();
    window.spawn(cx, async move |cx| {
        if answer.await? == 0 {
            editor
                .update_in(cx, |editor, window, cx| {
                    if let Some(documents) = crate::documents::global(cx) {
                        documents.arm_reload(buffer_id);
                    }
                    editor.reload(project, window, cx)
                })?
                .await?;
        }
        anyhow::Ok(())
    })
}

/// NppCommands.cpp:453 (`fileSaveAs(BUFFER_INVALID, true)`, NppIO.cpp:1994): the document's text,
/// encoded as Save encodes it, is written to a chosen path through M1's document door
/// (`crate::fs::save_prepared_copy`, `safe_save`; ADR 0018), never Zed's raw `Fs`. The document keeps its
/// path and its unsaved state (Buffer.cpp:1706-1710). A path open in another tab is refused, and
/// that tab is shown, as Notepad++ does (NppIO.cpp:2076); the door refuses any other claim.
fn save_a_copy_as(workspace: &mut Workspace, window: &mut Window, cx: &mut Context) -> super::Done {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return super::done();
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return super::done();
    };
    let folder = starting_folder(workspace, cx);
    let suggested = buffer
        .read(cx)
        .file()
        .map(|file| file.file_name(cx).to_string());
    let saved = window.spawn(cx, async move |cx| {
        let Some(path) = crate::documents::plain_save_path(&folder, suggested.as_deref(), cx).await
        else {
            return Ok(());
        };
        crate::documents::save_copy_with_confirmation(&buffer, path, cx).await
    });
    let prompted = saved.prompt_err("Failed to save a copy", window, cx, |_, _, _| None);
    cx.spawn(async move |_, _| {
        prompted.await;
        Ok(())
    })
}

/// NppCommands.cpp:399 (`fileDelete`, NppIO.cpp:2346): asks (`doDeleteOrNot`,
/// Notepad_plus.cpp:2681), then M1's document door (`crate::fs::trash`; ADR 0018) moves the file
/// to the Trash (windows-mapping: Recycle Bin) and closes its tabs in every pane without asking to
/// save them (`doClose`). A refusal or failure is Notepad++'s "Delete File failed", with the
/// reason.
fn move_to_trash(workspace: &mut Workspace, window: &mut Window, cx: &mut Context) -> super::Done {
    let Some((_, buffer, path)) = existing_file(workspace, cx) else {
        return super::done();
    };
    // `DoDeleteOrNot` (`Notepad_plus.cpp:2683-2690`); the Recycle Bin is the Trash
    // (windows-mapping).
    let (_, question) = crate::localization::message(
        cx,
        "DoDeleteOrNot",
        "Delete file",
        "The file \"$STR_REPLACE$\"\rwill be moved to your Recycle Bin and this document will be closed.\rContinue?",
        0,
        Some(&path.display().to_string()),
    );
    let question = question.replace("Recycle Bin", "Trash");
    let answer = window.prompt(PromptLevel::Info, &question, None, &["OK", "Cancel"], cx);
    cx.spawn_in(window, async move |workspace, cx| {
        if answer.await? != 0 {
            return anyhow::Ok(());
        }
        let trashing = cx.update(|_, cx| crate::fs::trash(&buffer, cx))?;
        if let Err(error) = trashing.await {
            let reason = error.to_string();
            let failed = workspace.update_in(cx, |_, window, cx| {
                // `DeleteFileFailed` (`NppIO.cpp:2367-2371`), with the system's reason.
                let (_, text) = crate::localization::message(
                    cx,
                    "DeleteFileFailed",
                    "Delete File",
                    "Delete File failed",
                    0,
                    None,
                );
                window.prompt(PromptLevel::Warning, &text, Some(&reason), &["OK"], cx)
            })?;
            failed.await.ok();
        }
        Ok(())
    })
}

/// Edit › Read-Only Attribute in Windows (NppCommands.cpp:2301-2326; EDIT-RO-2): Windows'
/// `FILE_ATTRIBUTE_READONLY` is macOS's owner write bit, flipped through the document door
/// (`crate::fs::toggle_owner_write`), then the buffer's capability follows as
/// `buf->setFileReadOnly` does. A failure is Notepad++'s "Changing file read-only attribute
/// failed", with the reason.
fn toggle_system_read_only(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context,
) -> super::Done {
    let Some((_, buffer, _)) = existing_file(workspace, cx) else {
        return super::done();
    };
    let toggling = crate::fs::toggle_owner_write(&buffer, cx);
    cx.spawn_in(window, async move |workspace, cx| {
        match toggling.await {
            Ok(read_only) => buffer.update(cx, |buffer, cx| {
                use language::Capability;
                // Zed keeps one read-only flag: a writable file clears Edit › Read-Only too.
                match (read_only, buffer.capability()) {
                    (true, Capability::ReadWrite) => buffer.set_capability(Capability::Read, cx),
                    (false, Capability::Read) => buffer.set_capability(Capability::ReadWrite, cx),
                    _ => {}
                }
            }),
            Err(error) => {
                let reason = error.to_string();
                let failed = workspace.update_in(cx, |_, window, cx| {
                    // `NoAdminRight2ChangeReadOnlyFileAttribute` (`NppCommands.cpp:2318-2322`):
                    // its title, and the system's reason for the text, which asks for a Windows
                    // administrator.
                    let (title, _) = crate::localization::message(
                        cx,
                        "NoAdminRight2ChangeReadOnlyFileAttribute",
                        "Changing file read-only attribute failed",
                        "Please run Notepad++ as administrator to change the file attributes.",
                        0,
                        None,
                    );
                    window.prompt(PromptLevel::Warning, &title, Some(&reason), &["OK"], cx)
                })?;
                failed.await.ok();
            }
        }
        Ok(())
    })
}

/// NppCommands.cpp:395 (`fileRename`, NppIO.cpp:2097-2210). A file on disk: a save panel picks
/// the new name and the door moves the file there ([`crate::fs::rename`]); a refusal, a name
/// that exists included, is "Rename failed" with the reason. An untitled document: the Rename
/// Current Tab dialog names its tab.
fn rename(workspace: &mut Workspace, window: &mut Window, cx: &mut Context) -> super::Done {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return super::done();
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return super::done();
    };
    let Some((_, _, path)) = existing_file(workspace, cx) else {
        // `doesFileExist` is false for an untitled document (NppIO.cpp:2111, 2134).
        if buffer.read(cx).file().is_none() {
            let weak = cx.entity().downgrade();
            dialog::open(workspace, window, cx, |window, cx| {
                TabRename::new(buffer, weak, window, cx)
            });
        }
        return super::done();
    };
    let project = workspace.project().clone();
    let lister = DirectoryLister::Local(project.clone(), project.read(cx).fs().clone());
    let suggested = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    let chosen = workspace.prompt_for_new_path(lister, suggested, window, cx);
    cx.spawn_in(window, async move |workspace, cx| {
        let Some(to) = chosen.await.ok().flatten().into_iter().flatten().next() else {
            return anyhow::Ok(());
        };
        if to == path {
            return Ok(());
        }
        let renaming = cx.update(|_, cx| {
            crate::recent::renaming(buffer.entity_id(), cx);
            crate::fs::rename(&buffer, &project, &to, cx)
        })?;
        if let Err(error) = renaming.await {
            let reason = error.to_string();
            let failed = workspace.update_in(cx, |_, window, cx| {
                window.prompt(
                    PromptLevel::Critical,
                    "Rename failed",
                    Some(&reason),
                    &["OK"],
                    cx,
                )
            })?;
            failed.await.ok();
        }
        Ok(())
    })
}

/// NppCommands.cpp:461 (`fileSaveSession`, NppIO.cpp:2967-2995): a save panel picks the file and
/// the current session is written there (`crate::lifecycle::save_session`). The destination is
/// bound in the turn the panel returns, as Save a Copy As binds it.
///
/// While Folder as Workspace is shown, Notepad++'s save dialog has a "Save Folder as Workspace"
/// box, unticked at first (CustomFileDialog.cpp:818-834); ticked, the panel's roots go in the
/// file (NppIO.cpp:2937-2958). GPUI's save panel takes no extra control, so Tessera asks after
/// the panel returns, No by default.
fn save_session(workspace: &mut Workspace, window: &mut Window, cx: &mut Context) -> super::Done {
    let project = workspace.project().clone();
    let lister = DirectoryLister::Local(project.clone(), project.read(cx).fs().clone());
    let chosen = workspace.prompt_for_new_path(lister, None, window, cx);
    // NppIO.cpp:2938-2956: while the panel is shown, its roots, selected item and expanded
    // folders.
    let shown_browser =
        crate::panels::is_shown::<crate::panels::folder_workspace::FolderPanel>(workspace, cx)
            .then(|| crate::panels::folder_workspace::browser(workspace, cx))
            .flatten();
    let saved = cx.spawn_in(window, async move |_, cx| {
        let Some(path) = chosen.await.ok().flatten().into_iter().flatten().next() else {
            return anyhow::Ok(());
        };
        let approved = safe_save::FileBinding::destination(&path);
        let file_browser = match shown_browser {
            Some(browser) => {
                let answer = cx.update(|window, cx| {
                    window.prompt(
                        gpui::PromptLevel::Info,
                        "Save Folder as Workspace in the session too?",
                        None,
                        &["No", "Yes"],
                        cx,
                    )
                })?;
                (answer.await == Ok(1)).then_some(browser)
            }
            None => None,
        };
        // At app level, outside the window's own update, so every window's tabs can be read.
        let app: gpui::AsyncApp = (**cx).clone();
        app.update(|cx| crate::lifecycle::save_session(&path, approved, file_browser, cx))
            .await
    });
    let prompted = saved.prompt_err("Failed to save the session", window, cx, |_, _, _| None);
    cx.spawn(async move |_, _| {
        prompted.await;
        Ok(())
    })
}

/// The folder the open and save panels start in, by config.xml's `openSaveDir`
/// (`npp_core::doc::open_save_folder`; FILE-DIR-1): the last used folder, the default folder, or
/// the folder of the active document (or the one last active). A configured folder
/// that is not there falls back to the document's (Notepad++ falls back to its own folder).
pub(crate) fn starting_folder(workspace: &Workspace, cx: &App) -> PathBuf {
    // `setWorkingDir` on each activation: the active document's folder, else the last one's.
    let active = workspace
        .active_item_as::<Editor>(cx)
        .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
        .and_then(|buffer| {
            let file = buffer.read(cx).file()?.as_local()?.abs_path(cx);
            Some(file)
        });
    let current = active
        .or_else(|| workspace.most_recent_active_path(cx))
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf));
    let configured = cx
        .try_global::<crate::preferences::Preferences>()
        .and_then(|preferences| {
            let value = |attr| {
                preferences
                    .config
                    .value("openSaveDir", Some(attr))
                    .unwrap_or_default()
            };
            npp_core::doc::open_save_folder(
                value("value"),
                value("defaultDirPath"),
                value("lastUsedDirPath"),
                |name| std::env::var(name).ok(),
            )
        })
        .map(PathBuf::from)
        .filter(|folder| folder.is_dir());
    configured
        .or(current)
        .or_else(std::env::home_dir)
        .unwrap_or_default()
}

/// `openSaveDir` 1 remembers the folder a panel returned in (`CustomFileDialog.cpp:875-881`):
/// `lastUsedDirPath`, written with config.xml at quit.
pub(crate) fn remember_folder(chosen: &std::path::Path, cx: &mut App) {
    let Some(folder) = chosen.parent() else {
        return;
    };
    let folder = folder.to_string_lossy().into_owned();
    cx.update_global::<crate::preferences::Preferences, _>(|preferences, _| {
        if preferences.config.value("openSaveDir", Some("value")) == Some("1") {
            preferences.change("openSaveDir", Some("lastUsedDirPath"), &folder);
        }
    });
}

/// The open panel, started in [`starting_folder`] (`NSOpenPanel.directoryURL`; GPUI's panel
/// takes no folder). The folder it returns in is remembered ([`remember_folder`]). The folder is
/// read once the workspace's update has returned, so any of its commands may call this.
pub(crate) fn open_panel(
    options: gpui::PathPromptOptions,
    cx: &mut Context,
) -> futures::channel::oneshot::Receiver<anyhow::Result<Option<Vec<PathBuf>>>> {
    open_panel_in(cx.entity().downgrade(), None, options, cx)
}

pub(crate) struct SelectedDocuments {
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) code_page: Option<CodePage>,
}

type OpenAnswer<T> = futures::channel::oneshot::Receiver<anyhow::Result<Option<T>>>;

pub(crate) fn open_document_panel(cx: &mut Context) -> OpenAnswer<SelectedDocuments> {
    let workspace = cx.entity().downgrade();
    panel(
        move |cx| Some(starting_folder(workspace.upgrade()?.read(cx), cx)),
        None,
        gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        },
        OpenAccessory::Encoding,
        |selected| selected,
        cx,
    )
}

#[derive(Clone, Copy)]
enum OpenAccessory {
    None,
    Encoding,
}

#[cfg(not(test))]
fn character_sets() -> Vec<(String, CodePage)> {
    npp_core::menu::commands()
        .into_iter()
        .filter_map(|(_, label, id)| {
            let page = crate::documents::character_set(id.value)?;
            Some((npp_core::formats::native_lang::plain(label), page))
        })
        .collect()
}

pub(crate) struct SavePanelSelection {
    pub(crate) path: PathBuf,
    pub(crate) encoding: Option<(npp_core::doc::UniMode, Option<CodePage>)>,
    pub(crate) eol: Option<npp_core::doc::Eol>,
}

#[cfg(not(test))]
pub(crate) fn save_document_panel(
    folder: &std::path::Path,
    suggested_name: Option<&str>,
    current: &npp_core::doc::Format,
    can_convert_eol: bool,
) -> Option<SavePanelSelection> {
    use npp_core::doc::{Eol, UniMode};

    let current_encoding = (current.mode, current.code_page);
    let mut encodings = vec![(crate::documents::encoding_name(current), current_encoding)];
    let unicode_modes = [
        ("UTF-8", UniMode::Utf8NoBom),
        ("UTF-8-BOM", UniMode::Utf8),
        ("UTF-16 BE BOM", UniMode::Utf16Be),
        ("UTF-16 LE BOM", UniMode::Utf16Le),
    ];
    encodings.extend(
        unicode_modes
            .into_iter()
            .map(|(label, mode)| (label.to_owned(), (mode, None)))
            .chain(
                character_sets()
                    .into_iter()
                    .map(|(label, page)| (label, (UniMode::Utf8NoBom, Some(page)))),
            )
            .filter(|(_, encoding)| *encoding != current_encoding),
    );
    let labels = encodings
        .iter()
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    let current_eol = current.eol.unwrap_or(Eol::Unix);
    let endings = if can_convert_eol {
        &[Eol::Windows, Eol::Unix, Eol::Mac]
    } else {
        std::slice::from_ref(&current_eol)
    };
    let selected_eol = endings.iter().position(|eol| *eol == current_eol)?;
    let eol_labels: Vec<_> = endings
        .iter()
        .map(|eol| crate::documents::eol_name(*eol).to_owned())
        .collect();
    let (path, encoding, eol) = super::native_file_panel::save(
        folder,
        suggested_name,
        super::native_file_panel::Choices {
            label: "Encoding:",
            values: &labels,
            selected: 0,
        },
        super::native_file_panel::Choices {
            label: "Line endings:",
            values: &eol_labels,
            selected: selected_eol,
        },
    )?;
    Some(SavePanelSelection {
        path,
        encoding: (encoding != 0).then(|| encodings[encoding].1),
        eol: (eol != selected_eol).then(|| endings[eol]),
    })
}

/// What the test build's open panel was started in, for the tests of FILE-DIR-1's callers.
#[cfg(test)]
pub(crate) struct PanelFolder(pub(crate) PathBuf);

#[cfg(test)]
impl gpui::Global for PanelFolder {}

/// [`open_panel`] for `workspace` from any context: every panel Notepad++ opens through
/// `CustomFileDialog` (`CustomFileDialog.cpp:984-991`, `:744-748`) starts in `initial` when that
/// folder exists (its `setFolder`), else in [`starting_folder`].
pub(crate) fn open_panel_in(
    workspace: gpui::WeakEntity<Workspace>,
    initial: Option<PathBuf>,
    options: gpui::PathPromptOptions,
    cx: &mut App,
) -> futures::channel::oneshot::Receiver<anyhow::Result<Option<Vec<PathBuf>>>> {
    let start = move |cx: &App| {
        let workspace = workspace.upgrade()?;
        Some(starting_folder(workspace.read(cx), cx))
    };
    panel(
        start,
        initial,
        options,
        OpenAccessory::None,
        |selected| selected.paths,
        cx,
    )
}

/// [`open_panel_in`] for the workspace of `window`, for a dialog drawn there; a window with no
/// workspace starts in the home folder.
pub(crate) fn open_panel_on(
    window: &Window,
    initial: Option<PathBuf>,
    options: gpui::PathPromptOptions,
    cx: &mut App,
) -> futures::channel::oneshot::Receiver<anyhow::Result<Option<Vec<PathBuf>>>> {
    let multi = window
        .root::<workspace::MultiWorkspace>()
        .flatten()
        .map(|multi| multi.downgrade());
    let start = move |cx: &App| Some(starting_folder_of(multi, cx));
    panel(
        start,
        initial,
        options,
        OpenAccessory::None,
        |selected| selected.paths,
        cx,
    )
}

/// [`starting_folder`] for the workspace `multi` shows; the home folder when it has none.
pub(crate) fn starting_folder_of(
    multi: Option<gpui::WeakEntity<workspace::MultiWorkspace>>,
    cx: &App,
) -> PathBuf {
    multi
        .and_then(|multi| multi.upgrade())
        .map(|multi| starting_folder(multi.read(cx).workspace().read(cx), cx))
        .or_else(std::env::home_dir)
        .unwrap_or_default()
}

/// The open panel in `initial`, else in the folder `start` gives once the caller's update has
/// returned; nothing when `start` gives none (its workspace is gone).
fn panel<T: 'static>(
    start: impl FnOnce(&App) -> Option<PathBuf> + 'static,
    initial: Option<PathBuf>,
    options: gpui::PathPromptOptions,
    accessory: OpenAccessory,
    value: fn(SelectedDocuments) -> T,
    cx: &mut App,
) -> OpenAnswer<T> {
    let (answer, answered) = futures::channel::oneshot::channel();
    cx.spawn(async move |cx| {
        let initial = initial.filter(|folder| folder.is_dir());
        let Some(folder) = initial.or_else(|| cx.update(|cx| start(cx))) else {
            answer.send(Ok(None)).ok();
            return;
        };
        #[cfg(not(test))]
        let chosen = Ok({
            let pages = match accessory {
                OpenAccessory::Encoding => character_sets(),
                OpenAccessory::None => Vec::new(),
            };
            let labels: Vec<_> = std::iter::once("Automatic".into())
                .chain(pages.iter().map(|(name, _)| name.clone()))
                .collect();
            let picker = matches!(accessory, OpenAccessory::Encoding).then_some(
                super::native_file_panel::Choices {
                    label: "Encoding:",
                    values: &labels,
                    selected: 0,
                },
            );
            super::native_file_panel::open(&options, &folder, picker).map(|(paths, choice)| {
                let code_page = choice
                    .checked_sub(1)
                    .and_then(|index| pages.get(index))
                    .map(|(_, page)| *page);
                SelectedDocuments { paths, code_page }
            })
        });
        #[cfg(test)]
        let chosen = {
            let _ = accessory;
            let chosen = cx.update(|cx| {
                cx.set_global(PanelFolder(folder));
                cx.prompt_for_paths(options)
            });
            chosen.await.unwrap_or_else(|_| Ok(None)).map(|chosen| {
                chosen.map(|paths| SelectedDocuments {
                    paths,
                    code_page: None,
                })
            })
        };
        if let Ok(Some(selected)) = &chosen
            && let Some(first) = selected.paths.first()
        {
            cx.update(|cx| remember_folder(first, cx));
        }
        answer.send(chosen.map(|chosen| chosen.map(value))).ok();
    })
    .detach();
    answered
}

/// NppCommands.cpp:457 (`fileLoadSession`, NppIO.cpp:2852-2918): an open panel picks one
/// session file, whose files open in this window (`crate::lifecycle::load_session`).
fn load_session(window: &mut Window, cx: &mut Context) -> super::Done {
    let paths = open_panel(
        gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        },
        cx,
    );
    cx.spawn_in(window, async move |workspace, cx| {
        let Some(path) = paths
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
            .and_then(|paths| paths.into_iter().next())
        else {
            return anyhow::Ok(());
        };
        load_session_file(path, workspace, cx).await
    })
}

/// `fileLoadSession(fn)`: `path`'s files open in `workspace`'s window; a file that is no session
/// says why (`SessionFileInvalidError`). Under "Open session in a new instance" or "Always in
/// multi-instance mode" a window that is not empty starts a new one for it instead
/// (`NppIO.cpp:2880-2901`; VIEW-INST-2).
async fn load_session_file(
    path: PathBuf,
    workspace: gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> anyhow::Result<()> {
    let elsewhere = workspace.read_with(cx, |workspace, cx| {
        let empty = super::instance::is_empty(workspace, cx);
        super::instance::multi_inst(cx)
            .session_in_new_instance(empty)
            .then(|| workspace.app_state().clone())
    })?;
    if let Some(app_state) = elsewhere {
        cx.update(|_, cx| load_session_in_new_window(path, app_state, cx))?;
        return Ok(());
    }
    load_session_here(path, workspace, cx).await
}

/// A new window, an instance in Tessera's model, with `path`'s session loaded in it
/// (`-multiInst -nosession -openSession`, `NppIO.cpp:2896`).
pub(crate) fn load_session_in_new_window(
    path: PathBuf,
    app_state: std::sync::Arc<workspace::AppState>,
    cx: &mut App,
) {
    let before: Vec<_> = cx
        .windows()
        .iter()
        .map(|window| window.window_id())
        .collect();
    let opening = crate::open_in_new_window(Vec::new(), app_state, cx);
    cx.spawn(async move |cx| {
        opening.await?;
        let window = cx
            .update(|cx| {
                cx.windows()
                    .into_iter()
                    .filter(|window| !before.contains(&window.window_id()))
                    .find_map(|window| window.downcast::<workspace::MultiWorkspace>())
            })
            .ok_or_else(|| anyhow::anyhow!("no window for the session"))?;
        window.update(cx, |multi, window, cx| {
            let workspace = multi.workspace().downgrade();
            window
                .spawn(cx, async move |cx| {
                    load_session_here(path, workspace, cx).await
                })
                .detach_and_log_err(cx);
        })
    })
    .detach_and_log_err(cx);
}

async fn load_session_here(
    path: PathBuf,
    workspace: gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> anyhow::Result<()> {
    let loaded = crate::lifecycle::load_session(path, workspace.clone(), cx).await;
    if let Err(error) = loaded {
        let reason = format!("{error:#}");
        let failed = workspace.update_in(cx, |_, window, cx| {
            // `SessionFileInvalidError` (`Parameters.cpp:3208-3212`), with the reason.
            let (title, text) = crate::localization::message(
                cx,
                "SessionFileInvalidError",
                "Could not Load Session",
                "Session file is either corrupted or not valid.",
                0,
                None,
            );
            let detail = format!("{text}\n\n{reason}");
            window.prompt(PromptLevel::Critical, &title, Some(&detail), &["OK"], cx)
        })?;
        failed.await.ok();
    }
    Ok(())
}

/// `doOpen` on a file of `sessionExt` or `workspaceExt` (NppIO.cpp:332-345; FILE-OPEN-EXT-1),
/// in the active window: a session loads as Load Session loads it (`fileLoadSession(fn)`); a
/// workspace opens in Project Panel 1, shown (`launchProjectPanel(IDM_VIEW_PROJECT_PANEL_1)`),
/// as its Open Workspace opens a file.
pub(crate) fn open_as(path: PathBuf, kind: crate::documents::open_as::OpenAs, cx: &mut App) {
    let window = cx
        .active_window()
        .and_then(|window| window.downcast::<workspace::MultiWorkspace>())
        .or_else(|| {
            cx.windows()
                .into_iter()
                .find_map(|window| window.downcast::<workspace::MultiWorkspace>())
        });
    let Some(window) = window else {
        return;
    };
    window
        .update(cx, |multi, window, cx| {
            let workspace = multi.workspace().clone();
            match kind {
                crate::documents::open_as::OpenAs::Session => {
                    let weak = workspace.downgrade();
                    window
                        .spawn(cx, async move |cx| load_session_file(path, weak, cx).await)
                        .detach_and_log_err(cx);
                }
                crate::documents::open_as::OpenAs::Workspace => {
                    // `setWorkSpaceFilePath(0, …)` (NppIO.cpp:340): Panel 1 shown again reopens
                    // it (PRJ-CONFIG-4).
                    if cx.has_global::<crate::preferences::Preferences>() {
                        cx.global_mut::<crate::preferences::Preferences>()
                            .config
                            .workspace_files[0] = path.to_string_lossy().into_owned();
                    }
                    workspace.update(cx, |workspace, cx| {
                        type Panel = crate::panels::project::ProjectPanel<1>;
                        workspace.open_panel::<Panel>(window, cx);
                        if let Some(panel) = workspace.panel::<Panel>(cx) {
                            panel.update(cx, |panel, cx| panel.open(Some(path), window, cx));
                        }
                    });
                }
            }
        })
        .ok();
}

/// Notepad++'s "Rename Current Tab" dialog (`StringDlg`, NppIO.cpp:2139-2145).
pub(crate) struct TabRename {
    buffer: Entity<Buffer>,
    /// The workspace it was opened over: its window is busy while the dialog acts, so it is not
    /// reached through `cx.windows()`.
    workspace: gpui::WeakEntity<Workspace>,
    pub(crate) name: Entity<Editor>,
}

impl TabRename {
    fn new(
        buffer: Entity<Buffer>,
        workspace: gpui::WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let current = crate::documents::global(cx)
            .and_then(|documents| documents.untitled_title(&buffer))
            .unwrap_or_default();
        Self {
            buffer,
            workspace,
            name: dialog::field(&current, window, cx),
        }
    }

    /// NppIO.cpp:2148-2186: the name is trimmed; an unchanged name does nothing, an empty one or
    /// one another tab shows is refused, otherwise the tab takes it.
    pub(crate) fn confirm(
        &mut self,
        _: &menu::Confirm,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.emit(DismissEvent);
        let name = dialog::text(&self.name, cx).trim().to_owned();
        let Some(documents) = crate::documents::global(cx) else {
            return;
        };
        if documents.untitled_title(&self.buffer).as_deref() == Some(name.as_str()) {
            return;
        }
        // `RenameTabTemporaryNameIsEmpty` and `…AlreadyInUse` (`NppIO.cpp:2160-2176`).
        let refusal = if name.is_empty() {
            Some((
                "RenameTabTemporaryNameIsEmpty",
                "The specified name cannot be empty, or it cannot contain only space(s) or TAB(s).",
            ))
        } else if tab_names(&self.buffer, &self.workspace, cx).contains(&name) {
            Some((
                "RenameTabTemporaryNameAlreadyInUse",
                "The specified name is already in use on another tab.",
            ))
        } else {
            None
        };
        if let Some((key, text)) = refusal {
            let (title, text) =
                crate::localization::message(cx, key, "Rename failed", text, 0, None);
            let answer = window.prompt(PromptLevel::Critical, &title, Some(&text), &["OK"], cx);
            cx.background_spawn(answer).detach();
            return;
        }
        documents.rename_tab(self.buffer.entity_id(), &name);
        for editor in editors_of(&self.buffer, &self.workspace, cx) {
            editor.update(cx, |editor, cx| {
                editor.buffer().update(cx, |multi_buffer, cx| {
                    multi_buffer.set_title(name.clone(), cx)
                })
            });
        }
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut gpui::Context<Self>) {
        cx.emit(DismissEvent);
    }
}

/// Every workspace: `current`, whose window is busy, and those of every other window.
fn workspaces(current: &gpui::WeakEntity<Workspace>, cx: &App) -> Vec<Entity<Workspace>> {
    let mut all: Vec<Entity<Workspace>> = current.upgrade().into_iter().collect();
    for window in cx.windows() {
        let Some(multi) = window.downcast::<workspace::MultiWorkspace>() else {
            continue;
        };
        let Ok(multi) = multi.read(cx) else { continue };
        for workspace in multi.workspaces() {
            if !all.contains(workspace) {
                all.push(workspace.clone());
            }
        }
    }
    all
}

/// Every editor in any window showing `buffer`.
fn editors_of(
    buffer: &Entity<Buffer>,
    current: &gpui::WeakEntity<Workspace>,
    cx: &App,
) -> Vec<Entity<Editor>> {
    let mut editors = Vec::new();
    {
        for workspace in workspaces(current, cx) {
            for item in workspace.read(cx).items(cx) {
                if let Some(editor) = item.act_as::<Editor>(cx)
                    && editor.read(cx).buffer().read(cx).as_singleton().as_ref() == Some(buffer)
                {
                    editors.push(editor);
                }
            }
        }
    }
    editors
}

/// The names the other tabs show, in both views of every window (`findBufferByName` on both
/// tab bars, NppIO.cpp:2154-2158): a file's name, or an untitled document's.
fn tab_names(
    buffer: &Entity<Buffer>,
    current: &gpui::WeakEntity<Workspace>,
    cx: &App,
) -> Vec<String> {
    let documents = crate::documents::global(cx);
    let mut names = Vec::new();
    {
        for workspace in workspaces(current, cx) {
            for item in workspace.read(cx).items(cx) {
                let Some(other) = item
                    .act_as::<Editor>(cx)
                    .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                else {
                    continue;
                };
                if other == *buffer {
                    continue;
                }
                let name = match other.read(cx).file() {
                    Some(file) => Some(file.file_name(cx).to_string()),
                    None => documents
                        .as_ref()
                        .and_then(|documents| documents.untitled_title(&other)),
                };
                names.extend(name);
            }
        }
    }
    names
}

impl EventEmitter<DismissEvent> for TabRename {}

impl ModalView for TabRename {}

impl Focusable for TabRename {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for TabRename {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        dialog::frame("TabRename", "Rename Current Tab", cx)
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .child(dialog::row("New name", dialog::boxed(&self.name, cx)))
            .child(
                ui::h_flex()
                    .justify_end()
                    .gap_1()
                    .child(
                        ui::Button::new("tab-rename-cancel", "Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(ui::Button::new("tab-rename-ok", "OK").on_click(
                        cx.listener(|this, _, window, cx| this.confirm(&menu::Confirm, window, cx)),
                    )),
            )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use editor::Editor;
    use gpui::{Entity, TestAppContext, WindowHandle};
    use workspace::{MultiWorkspace, OpenOptions, OpenVisible, Workspace};

    /// A workspace window over a `FakeFs` folder `/root` holding `files`, each opened as a tab in
    /// order, the last one active. Set up as `main` does (`real_app_state` isolates Zed's folders
    /// first); the project's file system is fake, so nothing reaches this Mac's disk or Trash.
    pub(crate) async fn window_with_files(
        cx: &mut TestAppContext,
        files: &[(&str, &str)],
    ) -> (WindowHandle<MultiWorkspace>, Entity<Workspace>) {
        let fs = fake_fs(cx, files).await;
        window_on(cx, fs, files).await
    }

    pub(crate) async fn fake_fs(
        cx: &mut TestAppContext,
        files: &[(&str, &str)],
    ) -> Arc<fs::FakeFs> {
        crate::tests::real_app_state(cx);
        // `FakeFs` serves in-memory `/root/*` paths that do not exist on real disk, so drop the
        // real-disk `ReloadByteLoader` installed by `real_app_state` so reloads read `FakeFs`.
        cx.update(|cx| {
            if cx.has_global::<language::ReloadByteLoader>() {
                cx.remove_global::<language::ReloadByteLoader>();
            }
        });
        let fs = fs::FakeFs::new(cx.executor());
        let tree: serde_json::Map<String, serde_json::Value> = files
            .iter()
            .map(|(name, text)| (name.to_string(), serde_json::Value::from(*text)))
            .collect();
        fs.insert_tree("/root", serde_json::Value::Object(tree))
            .await;
        fs
    }

    pub(crate) async fn window_on(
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
                    crate::commands::run(name, workspace, window, cx)
                        .unwrap_or_else(|| panic!("{name} is not performed"))
                        .detach();
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    /// Runs `name` through the funnel (CMD-FUNNEL-1), as the menu sends it.
    pub(in crate::commands) fn funnel(
        cx: &mut TestAppContext,
        window: gpui::WindowHandle<workspace::MultiWorkspace>,
        workspace: &gpui::Entity<workspace::Workspace>,
        name: &str,
    ) {
        let (_, _, id) = npp_core::menu::commands()
            .into_iter()
            .find(|(_, _, id)| id.name == name)
            .expect("a menu command");
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    crate::menus::run(workspace, id, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    /// Each pane's tab titles, and which pane is active.
    pub(in crate::commands) fn views(
        cx: &mut TestAppContext,
        workspace: &gpui::Entity<workspace::Workspace>,
    ) -> (Vec<Vec<String>>, usize) {
        workspace.read_with(cx, |workspace, cx| {
            let panes = workspace.panes();
            let titles = panes
                .iter()
                .map(|pane| {
                    pane.read(cx)
                        .items()
                        .map(|item| item.tab_content_text(0, cx).to_string())
                        .collect()
                })
                .collect();
            let active = panes
                .iter()
                .position(|pane| pane == workspace.active_pane())
                .expect("the active pane");
            (titles, active)
        })
    }

    pub(in crate::commands) fn strings(views: &[&[&str]]) -> Vec<Vec<String>> {
        views
            .iter()
            .map(|view| view.iter().map(|title| title.to_string()).collect())
            .collect()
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

    pub(in crate::commands) fn type_text(
        cx: &mut TestAppContext,
        window: WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
        text: &str,
    ) {
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| editor.insert(text, window, cx))
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn text(cx: &mut TestAppContext, editor: &Entity<Editor>) -> String {
        editor.read_with(cx, |editor, cx| editor.text(cx))
    }

    fn dirty(cx: &mut TestAppContext, editor: &Entity<Editor>) -> bool {
        editor.read_with(cx, |editor, cx| {
            editor
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("one buffer")
                .read(cx)
                .is_dirty()
        })
    }

    fn answer(cx: &mut TestAppContext, button: &str) {
        assert!(cx.has_pending_prompt(), "a question before {button}");
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
    }

    /// Notepad_plus.cpp:2795: a saved file opens with the system's application; an untitled
    /// document has nothing to open.
    #[gpui::test]
    async fn default_viewer_opens_only_a_file_on_disk(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a")]).await;
        let target = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                super::default_viewer_target(workspace, cx)
            })
        };
        assert_eq!(target(cx), Some(std::path::PathBuf::from("/root/a.txt")));
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &workspace::NewFile, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(target(cx), None);
        // GPUI's test platform does not record `open_with_system`; with no file, nothing is sent.
        run(cx, window, &workspace, "IDM_FILE_OPEN_DEFAULT_VIEWER");
    }

    /// CFG-DEV-8: Open in Default Viewer on a `.command` document shows the links' refusal and
    /// opens nothing (the test platform's `open_with_system` panics if it is reached).
    #[gpui::test]
    async fn default_viewer_refuses_command_document(cx: &mut TestAppContext) {
        let (_folder, _path, window, _buffer) =
            crate::tests::one_document("run.command", b"#!/bin/sh\n", cx).await;
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    crate::commands::run("IDM_FILE_OPEN_DEFAULT_VIEWER", workspace, window, cx)
                        .expect("performed")
                        .detach();
                })
            })
            .expect("window");
        assert!(
            !cx.has_pending_prompt(),
            "the path was classified on the UI thread"
        );
        cx.run_until_parked();
        let (title, detail) = cx.pending_prompt().expect("links refusal");
        assert_eq!(title, "Tessera does not open this link.");
        assert!(detail.contains("macOS runs or follows"), "{detail}");
        assert_eq!(cx.opened_url(), None);
        cx.simulate_prompt_answer("OK");
    }

    /// CFG-DEV-8: an executable file and a file inside an `.app` bundle are refused the same way;
    /// an ordinary `.txt` document still opens, with no question.
    #[gpui::test]
    async fn default_viewer_refuses_executable_and_app_bundle_and_opens_txt(
        cx: &mut TestAppContext,
    ) {
        use std::os::unix::fs::PermissionsExt as _;
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let exec = root.join("tool");
        std::fs::write(&exec, "#!/bin/sh\n").expect("seed");
        std::fs::set_permissions(&exec, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let app_plist = root.join("Some App.app/Contents/Info.plist");
        std::fs::create_dir_all(app_plist.parent().expect("parent")).expect("mkdir");
        std::fs::write(&app_plist, "<plist/>\n").expect("seed");
        let plain = root.join("plain.txt");
        std::fs::write(&plain, "hello\n").expect("seed");

        cx.update(|cx| {
            crate::open_in_new_window(
                vec![exec.clone(), app_plist.clone(), plain.clone()],
                app_state,
                cx,
            )
        })
        .await
        .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("workspace");
        for _ in 0..400 {
            cx.run_until_parked();
            let loaded = workspace.read_with(cx, |w, cx| {
                let pane = w.active_pane().read(cx);
                pane.items_len() == 3
                    && pane.items().all(|item| {
                        item.act_as::<Editor>(cx)
                            .and_then(|e| e.read(cx).buffer().read(cx).as_singleton())
                            .and_then(|b| b.read(cx).file().map(|f| f.disk_state()))
                            .is_some_and(|s| matches!(s, language::DiskState::Present { .. }))
                    })
            });
            if loaded {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let activate = |cx: &mut TestAppContext, idx: usize| {
            window
                .update(cx, |multi, window, cx| {
                    let pane = multi.workspace().read(cx).active_pane().clone();
                    pane.update(cx, |pane, cx| {
                        pane.activate_item(idx, true, true, window, cx);
                    });
                })
                .expect("activate");
            cx.run_until_parked();
        };

        // Tab 0: executable file -> refused.
        activate(cx, 0);
        run(cx, window, &workspace, "IDM_FILE_OPEN_DEFAULT_VIEWER");
        let (title, detail) = cx.pending_prompt().expect("exec refusal");
        assert_eq!(title, "Tessera does not open this link.");
        assert!(detail.contains("a program"), "{detail}");
        assert_eq!(cx.opened_url(), None);
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();

        // Tab 1: file inside .app bundle -> refused.
        activate(cx, 1);
        run(cx, window, &workspace, "IDM_FILE_OPEN_DEFAULT_VIEWER");
        let (title, detail) = cx.pending_prompt().expect("app refusal");
        assert_eq!(title, "Tessera does not open this link.");
        assert!(detail.contains("an application"), "{detail}");
        assert_eq!(cx.opened_url(), None);
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();

        // Tab 2: plain .txt -> opens in default viewer without prompt.
        activate(cx, 2);
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        window
            .update(cx, |multi, window, cx| {
                let ws = multi.workspace().clone();
                let opened = opened.clone();
                ws.update(cx, |workspace, cx| {
                    super::open_default_viewer_with(workspace, window, cx, move |path, _| {
                        opened.borrow_mut().push(path.to_path_buf());
                    });
                });
            })
            .expect("open plain");
        assert!(
            opened.borrow().is_empty(),
            "the path was classified on the UI thread"
        );
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(*opened.borrow(), vec![plain]);
    }

    /// Audit 0.6.0 review: Open in Default Viewer reports only to the workspace that asked; when
    /// the window shows another before the check is back, nothing opens and nothing is shown.
    #[gpui::test]
    async fn default_viewer_drops_a_result_its_workspace_no_longer_shows(cx: &mut TestAppContext) {
        use gpui::AppContext as _;
        for (name, text) in [("plain.txt", "hello\n"), ("run.command", "#!/bin/sh\n")] {
            let (_folder, _path, window, _buffer) =
                crate::tests::one_document(name, text.as_bytes(), cx).await;
            let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            window
                .update(cx, |multi, window, cx| {
                    let ws = multi.workspace().clone();
                    let opened = opened.clone();
                    ws.update(cx, |workspace, cx| {
                        super::open_default_viewer_with(workspace, window, cx, move |path, _| {
                            opened.borrow_mut().push(path.to_path_buf());
                        });
                    });
                })
                .expect("window");
            cx.update_window(window.into(), |_, window, cx| {
                crate::links::tests::replace_workspace(window, cx)
            })
            .expect("window");
            cx.run_until_parked();
            assert!(
                opened.borrow().is_empty(),
                "{name}: opened for a workspace the window no longer shows"
            );
            assert!(
                !cx.has_pending_prompt(),
                "{name}: an alert reached the workspace that replaced the one that asked"
            );
        }
    }

    /// NppIO.cpp:588: with unsaved edits Reload asks, and only Yes discards them.
    #[gpui::test]
    async fn reload_asks_before_discarding_edits(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "alpha")]).await;
        let editor = active_editor(cx, &workspace);
        type_text(cx, window, &editor, "x");
        run(cx, window, &workspace, "IDM_FILE_RELOAD");
        answer(cx, "No");
        assert_eq!(text(cx, &editor), "xalpha");
        run(cx, window, &workspace, "IDM_FILE_RELOAD");
        answer(cx, "Yes");
        assert_eq!(text(cx, &editor), "alpha");
        assert!(!dirty(cx, &editor));
    }

    /// A folder outside Tessera's data and temporary folders, where Zed's raw writes are refused
    /// (ADR 0018): a command that reached `Fs` instead of the document door fails here.
    pub(in crate::commands) fn user_folder() -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir_in(std::env::current_dir().expect("cwd")).expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        (folder, root)
    }

    /// Runs the executor until `done` or about four seconds, letting the door's blocking threads
    /// finish; whether `done` held.
    pub(in crate::commands) fn reached(
        cx: &mut TestAppContext,
        mut done: impl FnMut(&mut TestAppContext) -> bool,
    ) -> bool {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    fn until(cx: &mut TestAppContext, done: impl FnMut(&mut TestAppContext) -> bool) {
        assert!(reached(cx, done), "condition never held");
    }

    /// A window on Tessera's own file system over this Mac's disk, as `main` opens one, with
    /// `paths` opened as tabs in order, the last one active. A second call opens another window
    /// in the same app.
    pub(in crate::commands) async fn window_on_disk(
        cx: &mut TestAppContext,
        paths: &[std::path::PathBuf],
    ) -> (WindowHandle<MultiWorkspace>, Entity<Workspace>) {
        let app_state = cx
            .update(|cx| workspace::AppState::try_global(cx))
            .unwrap_or_else(|| crate::tests::real_app_state(cx));
        cx.update(|cx| crate::open_in_new_window(vec![paths[0].clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        until(cx, |cx| {
            workspace.read_with(cx, |workspace, cx| workspace.items(cx).count() == 1)
        });
        for path in &paths[1..] {
            let open = window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.open_abs_path(path.clone(), OpenOptions::default(), window, cx)
                    })
                })
                .expect("window");
            open.await.expect("opened");
        }
        cx.run_until_parked();
        (window, workspace)
    }

    fn utf16(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    }

    /// `openSaveDir` (FILE-DIR-1; Parameters.cpp:3184-3196, 6871-6886; Notepad_plus.cpp:7345-7358;
    /// CustomFileDialog.cpp:875-881, 988): 0 starts the save panel in the document's folder, 2 in
    /// `defaultDirPath` while it exists, 1 in `lastUsedDirPath`, which follows the folder chosen.
    #[gpui::test]
    async fn panels_start_in_the_open_save_dir_folder(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, "a\n").expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let (_default, default) = user_folder();
        let (_last, last) = user_folder();
        let (_chosen, chosen) = user_folder();
        let start = |cx: &mut TestAppContext, pick: Option<std::path::PathBuf>| {
            run(cx, window, &workspace, "IDM_FILE_SAVECOPYAS");
            let seen = std::rc::Rc::new(std::cell::RefCell::new(std::path::PathBuf::new()));
            let into = seen.clone();
            cx.simulate_new_path_selection(move |folder| {
                *into.borrow_mut() = folder.to_path_buf();
                pick
            });
            cx.run_until_parked();
            seen.take()
        };
        let prefer = |cx: &mut TestAppContext, attr: &str, raw: &str| {
            cx.update(|cx| {
                cx.global_mut::<crate::preferences::Preferences>().change(
                    "openSaveDir",
                    Some(attr),
                    raw,
                )
            });
        };
        assert_eq!(start(cx, None), root, "0: the document's folder");
        prefer(cx, "value", "2");
        prefer(cx, "defaultDirPath", &default.to_string_lossy());
        assert_eq!(start(cx, None), default, "2: the default folder");
        prefer(
            cx,
            "defaultDirPath",
            &default.join("gone").to_string_lossy(),
        );
        assert_eq!(start(cx, None), root, "2, missing: the document's folder");
        prefer(cx, "value", "1");
        prefer(cx, "lastUsedDirPath", &last.to_string_lossy());
        assert_eq!(start(cx, None), last, "1: the last used folder");
        let copy = chosen.join("copy.txt");
        assert_eq!(start(cx, Some(copy.clone())), last);
        until(cx, |_| copy.exists());
        assert_eq!(start(cx, None), chosen, "1: the folder chosen last");
        let kept = cx.update(|cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .value("openSaveDir", Some("lastUsedDirPath"))
                .map(str::to_owned)
        });
        assert_eq!(kept, Some(chosen.to_string_lossy().into_owned()));

        // An open panel's folder is remembered too: Load Session's.
        let (_opened, opened) = user_folder();
        let session = opened.join("none.xml");
        std::fs::write(&session, "<NotepadPlus><Session /></NotepadPlus>").expect("session");
        run(cx, window, &workspace, "IDM_FILE_LOADSESSION");
        assert!(
            cx.did_prompt_for_paths(),
            "Load Session shows the open panel"
        );
        let picked = session.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![picked]));
        cx.run_until_parked();
        assert_eq!(start(cx, None), opened, "1: the folder Load Session chose");
    }

    /// FILE-DIR-1 beyond Open and Save: every panel Notepad++ opens through a `CustomFileDialog`
    /// with no folder of its own starts in the open and save folder (`CustomFileDialog.cpp:
    /// 984-991`, `:744-748`): File > Open Folder as Workspace (`Common.cpp:224-240`), the style
    /// theme and plugin imports (`Notepad_plus.cpp:7261-7300`), Run's browse button
    /// (`RunDlg.cpp:461-465`) and the hash tools' file chooser (`md5Dlgs.cpp:124-127`).
    #[gpui::test]
    async fn every_panel_starts_in_the_open_save_dir_folder(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, "a\n").expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let (_default, default) = user_folder();
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            preferences.change("openSaveDir", Some("value"), "2");
            preferences.change(
                "openSaveDir",
                Some("defaultDirPath"),
                &default.to_string_lossy(),
            );
        });
        let started = |cx: &mut TestAppContext, what: &str| {
            cx.run_until_parked();
            assert!(cx.did_prompt_for_paths(), "{what} shows the open panel");
            let folder = cx.update(|cx| {
                let folder = cx
                    .try_global::<super::PanelFolder>()
                    .map(|folder| folder.0.clone());
                if folder.is_some() {
                    cx.remove_global::<super::PanelFolder>();
                }
                folder
            });
            cx.simulate_path_prompt_response(|_| None);
            cx.run_until_parked();
            assert_eq!(folder.as_ref(), Some(&default), "{what}");
        };
        let dispatch = |cx: &mut TestAppContext, name: &str| {
            let (_, _, id) = npp_core::menu::commands()
                .into_iter()
                .find(|(_, _, id)| id.name == name)
                .expect("a menu command");
            window
                .update(cx, |_, window, cx| {
                    window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
                })
                .expect("window");
        };
        for name in [
            "IDM_FILE_OPENFOLDERASWORKSPACE",
            "IDM_SETTING_IMPORTSTYLETHEMES",
            "IDM_SETTING_IMPORTPLUGIN",
        ] {
            dispatch(cx, name);
            started(cx, name);
        }

        dispatch(cx, "IDM_EXECUTE");
        cx.run_until_parked();
        let run_dialog = workspace
            .read_with(cx, |w, cx| {
                w.active_modal::<super::super::run::RunDialog>(cx)
            })
            .expect("the Run dialog");
        // As a click does: the window's root is not being updated.
        gpui::AppContext::update_window(cx, window.into(), |_, window, cx| {
            run_dialog.update(cx, |dialog, cx| dialog.browse(window, cx))
        })
        .expect("window");
        started(cx, "Run's browse button");

        dispatch(cx, "IDM_TOOL_MD5_GENERATEFROMFILE");
        cx.run_until_parked();
        let hash = workspace
            .read_with(cx, |w, cx| {
                w.active_modal::<super::super::hash::HashFiles>(cx)
            })
            .expect("the hash dialog");
        // As a click does: the window's root is not being updated.
        gpui::AppContext::update_window(cx, window.into(), |_, window, cx| {
            hash.update(cx, |dialog, cx| dialog.choose(window, cx))
        })
        .expect("window");
        started(cx, "the hash tools' file chooser");
    }

    /// NppIO.cpp:1994 with isSaveCopy: the copy has the document's encoding, byte order mark and
    /// line ending; the document keeps its path and stays unsaved. On this Mac's disk, outside
    /// Tessera's own folders, through the document door (`crate::fs::save_copy`).
    #[gpui::test]
    async fn save_a_copy_writes_the_document_as_it_would_be_saved(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, utf16("one\r\ntwo")).expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let worktrees = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                workspace.project().read(cx).worktrees(cx).count()
            })
        };
        let before = worktrees(cx);
        let editor = active_editor(cx, &workspace);
        let titles = tabs(cx, &workspace);
        type_text(cx, window, &editor, "x");
        let copy = root.join("copy.txt");
        run(cx, window, &workspace, "IDM_FILE_SAVECOPYAS");
        let chosen = copy.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        until(cx, |cx| copy.exists() || cx.has_pending_prompt());
        assert!(!cx.has_pending_prompt(), "the copy was not refused");
        assert_eq!(
            std::fs::read(&copy).expect("the copy"),
            utf16("xone\r\ntwo")
        );
        assert_eq!(std::fs::read(&a).expect("original"), utf16("one\r\ntwo"));
        assert!(dirty(cx, &editor), "the document is still unsaved");
        assert_eq!(tabs(cx, &workspace), titles, "one tab, its title unchanged");

        // Outside the document's folder too, and no worktree is made for it.
        let (_elsewhere, other) = user_folder();
        let copy = other.join("copy.txt");
        run(cx, window, &workspace, "IDM_FILE_SAVECOPYAS");
        let chosen = copy.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        until(cx, |cx| copy.exists() || cx.has_pending_prompt());
        assert!(!cx.has_pending_prompt(), "the copy was not refused");
        assert_eq!(
            std::fs::read(&copy).expect("the copy"),
            utf16("xone\r\ntwo")
        );
        assert_eq!(worktrees(cx), before, "no worktree for the copy");
    }

    /// NppIO.cpp:2076: a copy onto a file open in another tab is refused and that tab is shown.
    #[gpui::test]
    async fn save_a_copy_onto_an_open_file_is_refused(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        std::fs::write(&a, "a").expect("seed");
        std::fs::write(&b, "bee").expect("seed");
        let (window, workspace) = window_on_disk(cx, &[b.clone(), a.clone()]).await;
        run(cx, window, &workspace, "IDM_FILE_SAVECOPYAS");
        let chosen = b.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        until(cx, |cx| cx.has_pending_prompt());
        answer(cx, "OK");
        let editor = active_editor(cx, &workspace);
        assert_eq!(text(cx, &editor), "bee", "b.txt is shown, unchanged");
        assert_eq!(std::fs::read(&b).expect("read"), b"bee");
    }

    /// EDIT-RO-2: Read-Only Attribute in Windows clears and sets the owner write bit of the bound
    /// file by descriptor, and the buffer's read-only state follows (NppCommands.cpp:2301-2326).
    #[gpui::test]
    async fn read_only_attribute_flips_the_owner_write_bit(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, "a").expect("seed");
        std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o640)).expect("chmod");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let editor = active_editor(cx, &workspace);
        let buffer = editor.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().expect("one buffer")
        });
        let mode = || std::fs::metadata(&a).expect("stat").permissions().mode() & 0o7777;
        let capability = |cx: &mut TestAppContext| buffer.read_with(cx, |b, _| b.capability());
        run(cx, window, &workspace, "IDM_EDIT_TOGGLESYSTEMREADONLY");
        assert!(reached(cx, |_| mode() == 0o440), "u-w: {:o}", mode());
        assert!(reached(cx, |cx| capability(cx) == language::Capability::Read));
        run(cx, window, &workspace, "IDM_EDIT_TOGGLESYSTEMREADONLY");
        assert!(reached(cx, |_| mode() == 0o640), "u+w: {:o}", mode());
        assert!(reached(cx, |cx| capability(cx) == language::Capability::ReadWrite));
        assert!(!cx.has_pending_prompt());
    }

    /// EDIT-RO-2: a file replaced on disk since it was read is not the bound file: its mode stays
    /// and Notepad++'s failure title says why.
    #[gpui::test]
    async fn read_only_attribute_refuses_a_replaced_file(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, "a").expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let other = root.join("other.txt");
        std::fs::write(&other, "b").expect("seed");
        std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        std::fs::rename(&other, &a).expect("replace");
        run(cx, window, &workspace, "IDM_EDIT_TOGGLESYSTEMREADONLY");
        assert!(
            reached(cx, |cx| cx.has_pending_prompt()),
            "the failure is said"
        );
        let mode = std::fs::metadata(&a).expect("stat").permissions().mode() & 0o7777;
        assert_eq!(mode, 0o644);
        answer(cx, "OK");
    }

    /// NppIO.cpp:2346: Move to Recycle Bin asks; OK moves the file to the Trash through
    /// the document door (`crate::fs::trash`) and closes its tab without asking to save it.
    #[gpui::test]
    async fn move_to_trash_asks_then_trashes_and_closes(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        std::fs::write(&a, "a").expect("seed");
        std::fs::write(&b, "b").expect("seed");
        let (window, workspace) = window_on_disk(cx, &[b.clone(), a.clone()]).await;
        // Puts the file back even when an assertion fails.
        let restorer = crate::fs::TrashRestorer::new(cx);
        let editor = active_editor(cx, &workspace);
        type_text(cx, window, &editor, "unsaved");
        run(cx, window, &workspace, "IDM_FILE_DELETE");
        answer(cx, "Cancel");
        assert!(a.exists());
        assert_eq!(tabs(cx, &workspace).len(), 2);
        run(cx, window, &workspace, "IDM_FILE_DELETE");
        answer(cx, "OK");
        // The tab closes once the door has recorded the trashed file.
        let closed = reached(cx, |cx| {
            tabs(cx, &workspace).len() == 1 || cx.has_pending_prompt()
        });
        let refused = cx.has_pending_prompt();
        let gone = !a.exists();
        let left = tabs(cx, &workspace);
        // Back out of the Trash before any assertion can fail.
        let restored = restorer.restore();
        assert!(!refused, "no question about the unsaved edit, no failure");
        assert!(
            closed && gone,
            "the file left its folder and its tab closed"
        );
        assert_eq!(restored.len(), 1);
        assert_eq!(left.len(), 1);
        assert!(left[0].ends_with("b.txt"), "{left:?}");
    }

    /// Saves the active document as File › Save does; the save's error, if any.
    async fn save_active(
        cx: &mut TestAppContext,
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
    ) -> anyhow::Result<()> {
        let saving = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.save_active_item(workspace::SaveIntent::Save, window, cx)
                })
            })
            .expect("window");
        saving.await
    }

    fn path_of(cx: &mut TestAppContext, editor: &Entity<Editor>) -> Option<std::path::PathBuf> {
        editor.read_with(cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton()?;
            let file = buffer.read(cx).file()?.as_local()?.abs_path(cx);
            Some(file)
        })
    }

    /// NppIO.cpp:2097-2133 and Buffer.cpp:1212-1237: Rename moves a saved file on disk and the
    /// document follows, its unsaved edit kept; its next Save writes the new name, through the
    /// door (`crate::fs::rename`), outside Tessera's own folders.
    #[gpui::test]
    async fn rename_moves_a_saved_file_and_the_document_follows(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        std::fs::write(&a, "alpha").expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let editor = active_editor(cx, &workspace);
        type_text(cx, window, &editor, "x");
        run(cx, window, &workspace, "IDM_FILE_RENAME");
        let chosen = b.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        until(cx, |cx| {
            path_of(cx, &editor).as_ref() == Some(&b) || cx.has_pending_prompt()
        });
        assert!(!cx.has_pending_prompt(), "the rename was not refused");
        assert!(!a.exists(), "the old name is gone");
        assert_eq!(std::fs::read(&b).expect("renamed"), b"alpha");
        assert!(dirty(cx, &editor), "the edit is still unsaved");
        assert_eq!(text(cx, &editor), "xalpha");
        assert!(
            tabs(cx, &workspace)[0].ends_with("b.txt"),
            "{:?}",
            tabs(cx, &workspace)
        );
        save_active(cx, window, &workspace)
            .await
            .expect("saved at the new name");
        assert_eq!(std::fs::read(&b).expect("saved"), b"xalpha");
        assert!(!a.exists(), "nothing written at the old name");
        // `fileRename` leaves the recent files alone (FILE-RECENT-1), unlike Save As.
        cx.run_until_parked();
        assert!(cx.read(|cx| crate::recent::menu(cx).0.is_empty()));
    }

    /// A name that exists is refused (`RENAME_EXCL`), never replaced; both files stay.
    #[gpui::test]
    async fn rename_onto_an_existing_name_is_refused(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        std::fs::write(&a, "alpha").expect("seed");
        std::fs::write(&b, "beta").expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let editor = active_editor(cx, &workspace);
        run(cx, window, &workspace, "IDM_FILE_RENAME");
        let chosen = b.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        until(cx, |cx| cx.has_pending_prompt());
        answer(cx, "OK");
        assert_eq!(std::fs::read(&a).expect("kept"), b"alpha");
        assert_eq!(std::fs::read(&b).expect("kept"), b"beta");
        assert_eq!(path_of(cx, &editor), Some(a));
    }

    /// One file open in two windows: Rename in one moves the other window's document to the new
    /// name too, and its Save writes there.
    #[gpui::test]
    async fn rename_moves_the_same_file_in_another_window(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        std::fs::write(&a, "alpha").expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let (other_window, other) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let editor = active_editor(cx, &workspace);
        let twin = active_editor(cx, &other);
        run(cx, window, &workspace, "IDM_FILE_RENAME");
        let chosen = b.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        let followed = reached(cx, |cx| {
            path_of(cx, &twin).as_ref() == Some(&b) || cx.has_pending_prompt()
        });
        assert!(followed, "the other window follows");
        assert!(!cx.has_pending_prompt(), "the rename was not refused");
        assert_eq!(path_of(cx, &editor).as_ref(), Some(&b));
        type_text(cx, other_window, &twin, "y");
        save_active(cx, other_window, &other)
            .await
            .expect("the other window saves at the new name");
        assert_eq!(std::fs::read(&b).expect("saved"), b"yalpha");
        assert!(!a.exists());
    }

    /// NppIO.cpp:2134-2186: an untitled document's Rename names its tab; an empty name and a
    /// name another tab has are refused with Notepad++'s messages.
    #[gpui::test]
    async fn rename_names_an_untitled_tab(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a")]).await;
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &workspace::NewFile, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        let rename = |cx: &mut TestAppContext, name: &str| {
            run(cx, window, &workspace, "IDM_FILE_RENAME");
            let dialog = workspace
                .read_with(cx, |workspace, cx| {
                    workspace.active_modal::<super::TabRename>(cx)
                })
                .expect("the Rename Current Tab dialog");
            window
                .update(cx, |_, window, cx| {
                    dialog.update(cx, |dialog, cx| {
                        dialog
                            .name
                            .update(cx, |field, cx| field.set_text(name, window, cx));
                        dialog.confirm(&menu::Confirm, window, cx);
                    })
                })
                .expect("window");
            cx.run_until_parked();
        };
        rename(cx, "  notes ");
        assert_eq!(
            tabs(cx, &workspace).last().map(String::as_str),
            Some("notes")
        );
        rename(cx, " \t ");
        assert!(cx.has_pending_prompt(), "an empty name is refused");
        answer(cx, "OK");
        rename(cx, "a.txt");
        assert!(cx.has_pending_prompt(), "another tab's name is refused");
        answer(cx, "OK");
        assert_eq!(
            tabs(cx, &workspace).last().map(String::as_str),
            Some("notes")
        );
    }

    /// NppIO.cpp:2921-2964 and Notepad_plus.cpp:6588-6666: Save Session writes the open files to
    /// the chosen file, with each one's language (the Language menu's text) and selection; a
    /// session onto an open document is refused.
    #[gpui::test]
    async fn save_session_writes_the_open_files(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        std::fs::write(&a, "alpha").expect("seed");
        std::fs::write(&b, "one\r\ntwo").expect("seed");
        let (window, workspace) = window_on_disk(cx, &[a.clone(), b.clone()]).await;
        let editor = active_editor(cx, &workspace);
        let buffer = editor.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().expect("one buffer")
        });
        cx.update(|cx| {
            crate::highlight::set_language(&buffer, npp_core::formats::langs::LangType::Php, "", cx)
        });
        // The caret after "two" on the second line: byte 8 in the file, its CR counted.
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges(
                            [editor::MultiBufferOffset(4)..editor::MultiBufferOffset(7)],
                        )
                    })
                })
            })
            .expect("window");
        let session = root.join("work.session");
        run(cx, window, &workspace, "IDM_FILE_SAVESESSION");
        let chosen = session.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        until(cx, |cx| session.exists() || cx.has_pending_prompt());
        assert!(!cx.has_pending_prompt(), "the session was not refused");
        let written = npp_core::formats::session::SessionFile::parse(
            &std::fs::read(&session).expect("written"),
        )
        .expect("a session");
        let files = &written.session.main_view.files;
        let names: Vec<&str> = files.iter().map(|file| file.file_name.as_str()).collect();
        assert_eq!(
            names,
            [a.to_str().expect("UTF-8"), b.to_str().expect("UTF-8")]
        );
        assert_eq!(files[1].lang, "PHP");
        assert_eq!(
            (files[1].position.start_pos, files[1].position.end_pos),
            (5, 8)
        );
        assert_eq!(written.session.main_view.active_index, 1);

        // Onto an open document: refused, the document's file untouched.
        run(cx, window, &workspace, "IDM_FILE_SAVESESSION");
        let chosen = a.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        until(cx, |cx| cx.has_pending_prompt());
        answer(cx, "OK");
        assert_eq!(std::fs::read(&a).expect("kept"), b"alpha");
    }

    /// The Folder as Workspace roots of `workspace`'s project, in order.
    fn browser_roots(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> Vec<String> {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .project()
                .read(cx)
                .visible_worktrees(cx)
                .map(|worktree| worktree.read(cx).abs_path().to_string_lossy().into_owned())
                .collect()
        })
    }

    fn add_browser_root(
        cx: &mut TestAppContext,
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        folder: &std::path::Path,
    ) {
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    crate::panels::folder_workspace::add_folder(workspace, folder, window, cx)
                })
            })
            .expect("window");
        let want = folder.to_string_lossy().into_owned();
        until(cx, |cx| browser_roots(cx, workspace).contains(&want));
    }

    /// The Folder as Workspace panel's selected path and expanded folders.
    fn browser_view(
        cx: &mut TestAppContext,
        workspace: &Entity<Workspace>,
    ) -> (Option<std::path::PathBuf>, Vec<std::path::PathBuf>) {
        workspace.read_with(cx, |workspace, cx| {
            let panel = workspace
                .panel::<crate::panels::folder_workspace::FolderPanel>(cx)
                .expect("the panel");
            let inner = panel.read(cx).inner().read(cx);
            let selected = inner
                .selected_entry(cx)
                .map(|(worktree, entry)| worktree.absolutize(&entry.path));
            (selected, inner.expanded_paths(cx))
        })
    }

    /// Selects `path` in the panel as a click on it does, its folders expanded to show it, once
    /// the panel's scan has it.
    fn select_in_browser(
        cx: &mut TestAppContext,
        workspace: &Entity<Workspace>,
        path: &std::path::Path,
    ) {
        let entry = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                let project = workspace.project().read(cx);
                project
                    .find_project_path(path, cx)
                    .and_then(|project_path| project.entry_for_path(&project_path, cx))
                    .map(|entry| entry.id)
            })
        };
        until(cx, |cx| entry(cx).is_some());
        let id = entry(cx).expect("an entry");
        workspace.update(cx, |workspace, cx| {
            workspace.project().update(cx, |_, cx| {
                cx.emit(project::Event::RevealInProjectPanel(id))
            })
        });
        until(cx, |cx| {
            browser_view(cx, workspace).0.as_deref() == Some(path)
        });
    }

    /// Parameters.cpp:3785-3830, NppCommands.cpp:1214-1225 and Notepad_plus.cpp:7797-7826: the
    /// first View > Folder as Workspace of a run shows config.xml's roots, its listed folders
    /// expanded and every other folded, its selected item selected; later ones only hide and
    /// show the panel.
    #[gpui::test]
    async fn the_first_folder_as_workspace_shows_the_roots_config_xml_keeps(
        cx: &mut TestAppContext,
    ) {
        use npp_core::formats::session::{BrowserRoot, FileBrowser};
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, "alpha").expect("seed");
        let (kept, other) = (root.join("kept"), root.join("other"));
        let (open, closed) = (kept.join("open"), kept.join("closed"));
        std::fs::create_dir_all(&open).expect("folder");
        std::fs::create_dir_all(&closed).expect("folder");
        std::fs::create_dir(&other).expect("folder");
        let chosen = open.join("f.txt");
        std::fs::write(&chosen, "f").expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let text = |path: &std::path::Path| path.to_string_lossy().into_owned();
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>()
                .config
                .file_browser = Some(FileBrowser {
                selected_item: text(&chosen),
                roots: vec![BrowserRoot {
                    folder: text(&kept),
                    expanded: vec![text(&kept), text(&open)],
                    ..BrowserRoot::default()
                }],
            });
        });
        run(cx, window, &workspace, "IDM_VIEW_FILEBROWSER");
        until(cx, |cx| browser_roots(cx, &workspace) == vec![text(&kept)]);
        until(cx, |cx| {
            browser_view(cx, &workspace).0.as_deref() == Some(chosen.as_path())
        });
        let (_, expanded) = browser_view(cx, &workspace);
        assert!(
            expanded.contains(&open) && !expanded.contains(&closed),
            "{expanded:?}"
        );

        add_browser_root(cx, window, &workspace, &other);
        run(cx, window, &workspace, "IDM_VIEW_FILEBROWSER");
        run(cx, window, &workspace, "IDM_VIEW_FILEBROWSER");
        cx.run_until_parked();
        assert_eq!(
            browser_roots(cx, &workspace),
            vec![text(&kept), text(&other)]
        );
    }

    /// NppBigSwitch.cpp:2972 and Notepad_plus.cpp:1048-1058: quit puts Folder as Workspace's
    /// roots, selected item and expanded folders in config.xml's `<FileBrowser>`
    /// (`writeFileBrowserSettings`), written with the other preferences; a run that never
    /// showed the panel leaves what config.xml had.
    #[gpui::test]
    async fn quit_keeps_folder_as_workspace_in_config_xml(cx: &mut TestAppContext) {
        use npp_core::formats::session::FileBrowser;
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, "alpha").expect("seed");
        let browsed = root.join("project");
        std::fs::create_dir_all(browsed.join("sub")).expect("folder");
        let chosen = browsed.join("sub").join("f.txt");
        std::fs::write(&chosen, "f").expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let before = Some(FileBrowser {
            selected_item: "/earlier".into(),
            roots: Vec::new(),
        });
        let kept = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                cx.global::<crate::preferences::Preferences>()
                    .config
                    .file_browser
                    .clone()
            })
        };
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>()
                .config
                .file_browser = before.clone();
        });
        let quit = |cx: &mut TestAppContext| {
            let quitting = cx.update(crate::lifecycle::quit);
            cx.run_until_parked();
            drop(quitting);
        };
        quit(cx);
        assert_eq!(kept(cx), before, "the panel was never shown");

        add_browser_root(cx, window, &workspace, &browsed);
        select_in_browser(cx, &workspace, &chosen);
        quit(cx);
        let browser = kept(cx).expect("written");
        assert_eq!(browser.selected_item, chosen.to_string_lossy());
        assert_eq!(browser.roots.len(), 1);
        assert_eq!(browser.roots[0].folder, browsed.to_string_lossy());
        assert!(
            browser.roots[0]
                .expanded
                .contains(&browsed.join("sub").to_string_lossy().into_owned()),
            "{browser:?}"
        );
    }

    /// config.xml with Folder as Workspace's `PluginDlg` (`isVisible` `shown`), "Panel state
    /// and -nosession"'s `folderAsWorkspace` `keep`, and `<FileBrowser>` with the root `kept`.
    fn faw_config(
        shown: &str,
        keep: &str,
        kept: &std::path::Path,
    ) -> npp_core::formats::config::Config {
        let text = format!(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="multiInst" setting="0" folderAsWorkspace="{keep}" /><GUIConfig name="DockingManager" leftWidth="200" rightWidth="200" topHeight="200" bottomHeight="200"><PluginDlg pluginName="Notepad++::InternalFunction" id="44085" curr="0" prev="-1" isVisible="{shown}" /></GUIConfig></GUIConfigs><FileBrowser latestSelectedItem=""><root foldername="{}" /></FileBrowser></NotepadPlus>"#,
            kept.to_string_lossy()
        );
        npp_core::formats::config::Config::parse(text.as_bytes()).expect("config")
    }

    /// What a Folder as Workspace test holds: its folders, the root `kept`, and the window.
    struct FawRig {
        _folders: (tempfile::TempDir, tempfile::TempDir),
        kept: std::path::PathBuf,
        window: WindowHandle<MultiWorkspace>,
        workspace: Entity<Workspace>,
    }

    /// A window on disk with lifecycle started (`-nosession` as given) and config.xml as
    /// [`faw_config`] gives it.
    async fn faw_rig(shown: &str, keep: &str, no_session: bool, cx: &mut TestAppContext) -> FawRig {
        let (folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, "alpha").expect("seed");
        let kept = root.join("kept");
        std::fs::create_dir_all(&kept).expect("folder");
        let settings = tempfile::tempdir().expect("settings");
        // The settings door opens no link on the way, and the temp folder is under one (/var).
        let settings_dir = settings.path().canonicalize().expect("canonical");
        cx.update(|cx| crate::lifecycle::init(settings_dir, no_session, cx));
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let config = faw_config(shown, keep, &kept);
        cx.update(|cx| cx.global_mut::<crate::preferences::Preferences>().config = config);
        FawRig {
            _folders: (folder, settings),
            kept,
            window,
            workspace,
        }
    }

    fn faw_shown(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> bool {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            crate::panels::is_shown::<crate::panels::folder_workspace::FolderPanel>(workspace, cx)
        })
    }

    fn faw_recorded(cx: &mut TestAppContext) -> bool {
        cx.update(|cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .internal_panel_shown(44085)
        })
    }

    fn quit_now(cx: &mut TestAppContext) {
        let quitting = cx.update(crate::lifecycle::quit);
        cx.run_until_parked();
        drop(quitting);
    }

    /// Notepad_plus.cpp:897-933 and Notepad_plus_Window.cpp:311-318: Folder as Workspace open at
    /// the last exit (`DockingManager`'s `PluginDlg`, `isVisible="yes"`) reopens at launch with
    /// config.xml's roots, and one closed stays closed; quit records whether it is open
    /// (`saveDockingParams`, Notepad_plus.cpp:1061-1150), except under `-nosession`, which
    /// leaves `DockingManager` as read (Parameters.cpp:7636, 8295).
    #[gpui::test]
    async fn folder_as_workspace_reopens_at_launch(cx: &mut TestAppContext) {
        let FawRig {
            _folders,
            kept,
            window,
            workspace,
        } = faw_rig("no", "no", false, cx).await;
        cx.update(crate::panels::folder_workspace::reopen_at_launch);
        assert!(!faw_shown(cx, &workspace), "closed at the last exit");

        let config = faw_config("yes", "no", &kept);
        cx.update(|cx| cx.global_mut::<crate::preferences::Preferences>().config = config);
        cx.update(crate::panels::folder_workspace::reopen_at_launch);
        until(cx, |cx| {
            browser_roots(cx, &workspace) == vec![kept.to_string_lossy().into_owned()]
        });
        assert!(faw_shown(cx, &workspace), "open at the last exit");
        cx.update(crate::panels::folder_workspace::reopen_at_launch);
        assert!(faw_shown(cx, &workspace), "a launched panel stays open");

        run(cx, window, &workspace, "IDM_VIEW_FILEBROWSER");
        assert!(!faw_shown(cx, &workspace));
        quit_now(cx);
        assert!(!faw_recorded(cx), "closed at quit");
        run(cx, window, &workspace, "IDM_VIEW_FILEBROWSER");
        assert!(faw_shown(cx, &workspace));
        quit_now(cx);
        assert!(faw_recorded(cx), "open at quit");

        cx.update(|cx| crate::lifecycle::set_no_session(true, cx));
        run(cx, window, &workspace, "IDM_VIEW_FILEBROWSER");
        assert!(!faw_shown(cx, &workspace));
        quit_now(cx);
        assert!(faw_recorded(cx), "-nosession keeps DockingManager as read");
    }

    /// Notepad_plus.cpp:904-923: under `-nosession` the panel reopens only when "Panel state
    /// and -nosession" keeps Folder as Workspace's (`multiInst` `folderAsWorkspace`).
    #[gpui::test]
    async fn folder_as_workspace_reopens_under_nosession_only_when_kept(cx: &mut TestAppContext) {
        let rig = faw_rig("yes", "no", true, cx).await;
        cx.update(crate::panels::folder_workspace::reopen_at_launch);
        assert!(!faw_shown(cx, &rig.workspace), "not kept");
        let config = faw_config("yes", "yes", &rig.kept);
        cx.update(|cx| cx.global_mut::<crate::preferences::Preferences>().config = config);
        cx.update(crate::panels::folder_workspace::reopen_at_launch);
        assert!(faw_shown(cx, &rig.workspace), "kept");
    }

    /// NppIO.cpp:2937-2958 and Parameters.cpp:4942-4958: Save Session with "Save Folder as
    /// Workspace" ticked writes the panel's roots in `<FileBrowser>`; the box starts unticked
    /// (CustomFileDialog.cpp:818), so No writes none.
    #[gpui::test]
    async fn save_session_keeps_the_folder_as_workspace_roots_when_asked(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, "alpha").expect("seed");
        let browsed = root.join("project");
        std::fs::create_dir_all(browsed.join("sub")).expect("folder");
        let chosen_file = browsed.join("sub").join("f.txt");
        std::fs::write(&chosen_file, "f").expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        add_browser_root(cx, window, &workspace, &browsed);
        select_in_browser(cx, &workspace, &chosen_file);
        for (answer_with, want) in [("Yes", true), ("No", false)] {
            let session = root.join(format!("{answer_with}.session"));
            run(cx, window, &workspace, "IDM_FILE_SAVESESSION");
            let chosen = session.clone();
            cx.simulate_new_path_selection(move |_| Some(chosen));
            until(cx, |cx| cx.has_pending_prompt());
            answer(cx, answer_with);
            until(cx, |_| session.exists());
            let written = npp_core::formats::session::SessionFile::parse(
                &std::fs::read(&session).expect("written"),
            )
            .expect("a session");
            let roots: Option<Vec<String>> = written
                .session
                .file_browser
                .clone()
                .map(|browser| browser.roots.into_iter().map(|r| r.folder).collect());
            if want {
                assert_eq!(roots, Some(vec![browsed.to_string_lossy().into_owned()]));
                // NppIO.cpp:2940-2955: the selected item and each root's expanded folders.
                let browser = written.session.file_browser.clone().expect("browser");
                assert_eq!(browser.selected_item, chosen_file.to_string_lossy());
                assert!(
                    browser.roots[0]
                        .expanded
                        .contains(&browsed.join("sub").to_string_lossy().into_owned()),
                    "{browser:?}"
                );
            } else {
                assert_eq!(roots, None, "{answer_with}");
            }
        }
    }

    /// NppIO.cpp:2830-2836 and Notepad_plus.cpp:7797-7807: a session file with Folder as
    /// Workspace roots shows the panel with exactly those roots (`fromScratch`), the ones there
    /// before removed; a root that is not a folder is left out.
    #[gpui::test]
    async fn load_session_restores_the_folder_as_workspace_roots(cx: &mut TestAppContext) {
        use npp_core::formats::session::{
            BrowserRoot, FileBrowser, FileEntry, Session, SessionFile,
        };
        let (_folder, root) = user_folder();
        let (x, a) = (root.join("x.txt"), root.join("a.txt"));
        std::fs::write(&x, "x").expect("seed");
        std::fs::write(&a, "a").expect("seed");
        let (before, saved) = (root.join("before"), root.join("saved"));
        std::fs::create_dir(&before).expect("folder");
        let (open, closed) = (saved.join("open"), saved.join("closed"));
        std::fs::create_dir_all(&open).expect("folder");
        std::fs::create_dir_all(&closed).expect("folder");
        let chosen = open.join("f.txt");
        std::fs::write(&chosen, "f").expect("seed");
        let mut session = Session::default();
        session.main_view.files = vec![FileEntry::new(a.to_string_lossy())];
        let folder = |path: &std::path::Path| BrowserRoot {
            folder: path.to_string_lossy().into_owned(),
            ..BrowserRoot::default()
        };
        let text = |path: &std::path::Path| path.to_string_lossy().into_owned();
        session.file_browser = Some(FileBrowser {
            selected_item: text(&chosen),
            roots: vec![
                BrowserRoot {
                    expanded: vec![text(&saved), text(&open)],
                    ..folder(&saved)
                },
                folder(&root.join("gone")),
            ],
        });
        let file = root.join("work.session");
        std::fs::write(&file, SessionFile::from(session).to_bytes().expect("bytes")).expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&x)).await;
        add_browser_root(cx, window, &workspace, &before);
        run(cx, window, &workspace, "IDM_FILE_LOADSESSION");
        let picked = file.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![picked]));
        let want = vec![saved.to_string_lossy().into_owned()];
        assert!(
            reached(cx, |cx| browser_roots(cx, &workspace) == want),
            "{:?}",
            browser_roots(cx, &workspace)
        );
        assert!(workspace.read_with(cx, |workspace, cx| {
            crate::panels::is_shown::<crate::panels::folder_workspace::FolderPanel>(workspace, cx)
        }));
        // Notepad_plus.cpp:7803-7820: the listed folders expanded, every other folded, the
        // selected item selected.
        assert!(
            reached(cx, |cx| browser_view(cx, &workspace).0.as_deref()
                == Some(chosen.as_path())),
            "{:?}",
            browser_view(cx, &workspace)
        );
        let (_, expanded) = browser_view(cx, &workspace);
        assert!(
            expanded.contains(&open) && !expanded.contains(&closed),
            "{expanded:?}"
        );
    }

    /// NppIO.cpp:2880-2901 (VIEW-INST-2): under "Open session in a new instance" Load Session in
    /// a window with a document starts a new instance, a new window, with the session; this
    /// window keeps its tab.
    #[gpui::test]
    async fn load_session_opens_a_new_window_under_multi_instance(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, Session, SessionFile};
        let (_folder, root) = user_folder();
        let (x, a) = (root.join("x.txt"), root.join("a.txt"));
        std::fs::write(&x, "x").expect("seed");
        std::fs::write(&a, "a").expect("seed");
        let mut session = Session::default();
        session.main_view.files = vec![FileEntry::new(a.to_string_lossy())];
        let file = root.join("work.session");
        std::fs::write(&file, SessionFile::from(session).to_bytes().expect("bytes")).expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&x)).await;
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "multiInst",
                Some("setting"),
                "1",
            );
        });
        run(cx, window, &workspace, "IDM_FILE_LOADSESSION");
        let chosen = file.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
        let windows = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                cx.windows()
                    .into_iter()
                    .filter_map(|window| window.downcast::<MultiWorkspace>())
                    .collect::<Vec<_>>()
            })
        };
        let opened_a = |cx: &mut TestAppContext| {
            windows(cx).into_iter().any(|other| {
                other.window_id() != window.window_id()
                    && other
                        .read_with(cx, |multi, cx| {
                            multi
                                .workspace()
                                .read(cx)
                                .items(cx)
                                .any(|item| item.tab_content_text(0, cx).ends_with("a.txt"))
                        })
                        .unwrap_or(false)
            })
        };
        until(cx, |cx| opened_a(cx) || cx.has_pending_prompt());
        assert!(!cx.has_pending_prompt(), "the session loaded");
        assert_eq!(windows(cx).len(), 2, "a new window");
        assert_eq!(tabs(cx, &workspace).len(), 1, "this window keeps its tab");
    }

    /// NppIO.cpp:2494-2850 with snapshot mode off: Load Session opens every listed file that
    /// exists, with its language, selection and code page; a missing file is left out.
    #[gpui::test]
    async fn load_session_opens_the_listed_files(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, Session, SessionFile};
        let (_folder, root) = user_folder();
        let (x, a, c) = (root.join("x.txt"), root.join("a.txt"), root.join("c.txt"));
        std::fs::write(&x, "x").expect("seed");
        std::fs::write(&a, "one\r\ntwo").expect("seed");
        std::fs::write(&c, [b'c', 0xE9]).expect("seed");
        let mut session = Session::default();
        let mut first = FileEntry::new(a.to_string_lossy());
        first.lang = "PHP".into();
        (first.position.start_pos, first.position.end_pos) = (5, 8);
        let mut second = FileEntry::new(c.to_string_lossy());
        second.encoding = 1252;
        let missing = FileEntry::new(root.join("gone.txt").to_string_lossy());
        session.main_view.files = vec![first, missing, second];
        let file = root.join("work.session");
        std::fs::write(&file, SessionFile::from(session).to_bytes().expect("bytes")).expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&x)).await;
        run(cx, window, &workspace, "IDM_FILE_LOADSESSION");
        let chosen = file.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
        until(cx, |cx| {
            tabs(cx, &workspace).len() == 3 || cx.has_pending_prompt()
        });
        assert!(!cx.has_pending_prompt(), "the session loaded");
        let editor_of = |cx: &mut TestAppContext, path: &std::path::Path| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .items_of_type::<Editor>(cx)
                    .find(|editor| {
                        editor
                            .read(cx)
                            .buffer()
                            .read(cx)
                            .as_singleton()
                            .and_then(|buffer| buffer.read(cx).file().cloned())
                            .and_then(|file| file.as_local().map(|file| file.abs_path(cx)))
                            .as_deref()
                            == Some(path)
                    })
                    .expect("a tab of that file")
            })
        };
        let first = editor_of(cx, &a);
        use editor::ToOffset as _;
        let (language, selected) = first.read_with(cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().expect("one buffer");
            let language = crate::documents::global(cx)
                .and_then(|documents| documents.language(buffer.entity_id()));
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let newest = editor.selections.newest_anchor();
            (
                language,
                newest.start.to_offset(&snapshot).0..newest.end.to_offset(&snapshot).0,
            )
        });
        assert_eq!(language, Some(npp_core::formats::langs::LangType::Php));
        assert_eq!(
            selected,
            4..7,
            "Scintilla's 5..8 in the text without its CR"
        );
        let second = editor_of(cx, &c);
        until(cx, |cx| text(cx, &second) == "cé");
    }

    /// Close All but Pinned closes every unpinned document in both views
    /// (`Notepad_plus::fileCloseAllButPinned`, `NppIO.cpp:1512-1544`), and an unsaved one in the
    /// view that is not active is asked about through the close sequence first: Cancel keeps it.
    #[gpui::test]
    async fn close_all_but_pinned_closes_in_both_views_and_asks(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]).await;
        let main = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        main.update(cx, |pane, _| pane.set_pinned_count(1));
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        let moved = active_editor(cx, &workspace);
        type_text(cx, window, &moved, "x");
        let focus_main = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    window.focus(&gpui::Focusable::focus_handle(main.read(cx), cx), cx)
                })
                .expect("window");
            cx.run_until_parked();
        };
        focus_main(cx);
        assert_eq!(
            views(cx, &workspace),
            (strings(&[&["a.txt", "b.txt"], &["c.txt"]]), 0)
        );
        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL_BUT_PINNED");
        assert!(
            cx.has_pending_prompt(),
            "the sub view's unsaved document is asked about"
        );
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(text(cx, &moved), "xc", "Cancel keeps it");
        assert_eq!(views(cx, &workspace).0[1], ["c.txt"]);

        focus_main(cx);
        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL_BUT_PINNED");
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        assert_eq!(views(cx, &workspace).0, strings(&[&["a.txt"]]));
    }
}

/// CFG-TOOLBAR-1: the toolbar buttons file is Notepad++'s toolbar layout, which it only reads
/// (`Parameters.cpp:1660-1673`). Tessera reads it once through the settings door to hide buttons
/// (`crate::toolbar`), so one constant names it and no line that uses it writes, and a copied
/// settings folder keeps it byte for byte.
#[cfg(test)]
mod toolbar_buttons_conf {
    fn sources(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(folder).expect("a source folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }

    #[test]
    fn only_a_read_names_the_file() {
        // Built at run time, so this test's own text does not match.
        let name = ["toolbar", "ButtonsConf"].concat();
        let constant = ["BUTTONS", "_CONF"].concat();
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut found = Vec::new();
        for krate in ["tessera", "npp_core", "safe_save"] {
            sources(&crates.join(krate).join("src"), &mut found);
        }
        assert!(found.len() > 50, "{} sources", found.len());
        let mut naming = Vec::new();
        let mut writing = Vec::new();
        for path in &found {
            let text = std::fs::read_to_string(path).expect("a source");
            if text.contains(&format!("\"{name}.xml\"")) {
                naming.push(path.clone());
            }
            writing.extend(
                text.lines()
                    .filter(|line| line.contains(&constant) && line.contains("write"))
                    .map(str::to_owned),
            );
        }
        assert_eq!(naming.len(), 1, "{naming:?}");
        assert!(naming[0].ends_with("npp_core/src/toolbar.rs"), "{naming:?}");
        assert!(writing.is_empty(), "{writing:?}");
    }
}

#[cfg(test)]
mod content_tab_name {
    use editor::Editor;
    use gpui::{Entity, VisualTestContext};
    use workspace::NewFile;

    use crate::commands::edit::tests::{editor_window, set_marked};

    fn title(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        cx.update(|_, cx| editor.read(cx).buffer().read(cx).title(cx).to_string())
    }

    /// *useContentAsTabName* (NppNotification.cpp:55-64; NppIO.cpp:2213-2262): off, an untitled
    /// tab keeps "new N"; on, an edit of its first line names it, unless another tab has the
    /// name; File > Rename's name stays.
    #[gpui::test]
    async fn an_untitled_tab_takes_its_first_line_as_its_name(cx: &mut gpui::TestAppContext) {
        let (window, workspace, first) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&first, "ˇmy notes", cx);
        assert_eq!(title(&first, cx), "new 1", "off");
        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "NewDocDefaultSettings",
                Some("useContentAsTabName"),
                "yes",
            )
        });
        set_marked(&first, "ˇ  My: Notes?\nmore", cx);
        assert_eq!(title(&first, cx), "My Notes");
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                Editor::new_file(workspace, &NewFile, window, cx)
            })
        });
        cx.run_until_parked();
        let second = cx
            .update(|_, cx| workspace.read(cx).active_item_as::<Editor>(cx))
            .expect("a second untitled editor");
        set_marked(&second, "ˇmy notes", cx);
        assert_eq!(title(&second, cx), "new 2", "the name is another tab's");
        set_marked(&second, "ˇother", cx);
        assert_eq!(title(&second, cx), "other");
        let buffer = cx.update(|_, cx| second.read(cx).buffer().read(cx).as_singleton());
        let buffer = buffer.expect("one buffer");
        cx.update(|_, cx| {
            crate::documents::global(cx)
                .expect("documents")
                .rename_tab(buffer.entity_id(), "kept")
        });
        set_marked(&second, "ˇchanged", cx);
        assert_ne!(
            title(&second, cx),
            "changed",
            "a renamed tab keeps its name"
        );
    }
}
