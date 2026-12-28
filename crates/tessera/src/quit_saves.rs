//! MAC-QUIT-1. Quit saves each untitled document that has text as a new file in the default folder,
//! through the same Save As as the panel's, instead of asking about it. A document it does not
//! save stays open and unsaved, and quit asks Notepad++'s question about it.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use editor::Editor;
use gpui::{App, AsyncApp, AsyncWindowContext, Entity, Global, WindowHandle};
use language::Buffer;
use npp_core::doc::{self, Encoding, Format, LoadOptions};
use npp_core::snapshot::{LocalTime, payload_name};
use project::{Project, ProjectPath};
use workspace::{MultiWorkspace, item::ItemHandle};

/// Where untitled documents go when Preferences › Default Directory names no folder. A test that
/// sets none saves nothing at quit.
pub(crate) struct DocumentsFolder(pub(crate) PathBuf);

impl Global for DocumentsFolder {}

struct Untitled {
    project: Entity<Project>,
    item: Box<dyn ItemHandle>,
    buffer: Entity<Buffer>,
}

pub(crate) async fn save_untitled(windows: &[WindowHandle<MultiWorkspace>], cx: &mut AsyncApp) {
    let Some(folder) = cx.update(|cx| default_folder(cx)) else {
        return;
    };
    let mut seen = HashSet::new();
    for window in windows {
        // A window already gone has nothing to save.
        let Ok(found) = window.read_with(cx, untitled) else {
            continue;
        };
        for untitled in found {
            if !seen.insert(untitled.buffer.entity_id()) {
                continue;
            }
            let folder = folder.clone();
            let Ok(saved) = window.update(cx, |_, window, cx| {
                window.spawn(cx, async move |cx| save(untitled, folder, cx).await)
            }) else {
                break;
            };
            if let Err(error) = saved.await {
                log::error!("an untitled document at quit: {error:#}");
                // The question that follows is about this document, not about this refusal.
                cx.update(|cx| {
                    if let Some(refused) = cx.try_global::<crate::fs::RefusedSave>() {
                        refused.take();
                    }
                });
            }
        }
    }
}

/// Preferences › Default Directory's own folder (`openSaveDir` 2) while it exists, else
/// [`DocumentsFolder`]; none with the setting off. The settings folder and those in it are never
/// used, not even as [`DocumentsFolder`] (`-settingsDir=` may name it): Tessera writes
/// `session.xml` and others there, over a document of the same name.
fn default_folder(cx: &App) -> Option<PathBuf> {
    if !crate::tessera_defaults::SAVE_UNTITLED_AT_QUIT.get(cx) {
        return None;
    }
    let documents = cx.try_global::<DocumentsFolder>()?.0.clone();
    let settings = crate::lifecycle::settings_folder(cx)?;
    let config = &cx.try_global::<crate::preferences::Preferences>()?.config;
    let chosen = (config.value("openSaveDir", Some("value")) == Some("2"))
        .then(|| {
            let folder = config.value("openSaveDir", Some("defaultDirPath"))?;
            doc::open_save_folder("2", folder, "", |name| std::env::var(name).ok())
        })
        .flatten()
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute() && folder.is_dir());
    chosen
        .into_iter()
        .chain([documents])
        .find(|folder| !is_within(folder, &settings))
}

/// Whether `folder` is `outer` or in it, by the folders themselves, however each is spelled. Of a
/// folder not made yet, the nearest one above it that exists decides.
fn is_within(folder: &Path, outer: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let identity = |path: &Path| {
        let found = std::fs::metadata(path).ok()?;
        Some((found.dev(), found.ino()))
    };
    // Unknown counts as within: such a folder is not used.
    let Some(outer) = identity(outer) else {
        return true;
    };
    folder
        .ancestors()
        .find_map(|above| std::fs::canonicalize(above).ok())
        .is_none_or(|folder| {
            folder
                .ancestors()
                .any(|above| identity(above) == Some(outer))
        })
}

fn untitled(multi: &MultiWorkspace, cx: &App) -> Vec<Untitled> {
    let mut found = Vec::new();
    for workspace in multi.workspaces() {
        let workspace = workspace.read(cx);
        for item in workspace
            .panes()
            .iter()
            .flat_map(|pane| pane.read(cx).items())
        {
            if let Some(buffer) = item
                .act_as::<Editor>(cx)
                .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                && unsaved(&buffer, cx)
            {
                found.push(Untitled {
                    project: workspace.project().clone(),
                    item: item.boxed_clone(),
                    buffer,
                });
            }
        }
    }
    found
}

/// Whether `buffer` is an untitled document with text to save: not a missing file's placeholder,
/// which stands for that file, and not one `fileSave` refuses as read-only.
fn unsaved(buffer: &Entity<Buffer>, cx: &App) -> bool {
    let read = buffer.read(cx);
    read.file().is_none()
        && read.has_unsaved_edits()
        && !read.is_empty()
        && crate::documents::global(cx).is_some_and(|documents| {
            documents.placeholder(buffer.entity_id()).is_none()
                && !documents.is_read_only(buffer, cx)
        })
}

async fn save(
    untitled: Untitled,
    folder: PathBuf,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    let Untitled {
        project,
        item,
        buffer,
    } = untitled;
    let documents = cx
        .update(|_, cx| crate::documents::global(cx))?
        .context("no documents")?;
    let title = documents.untitled_title(&buffer).context("no title")?;
    let now = crate::lifecycle::local_time()?;
    let (snapshot, format) = cx.update(|_, cx| {
        let format = documents
            .format_of(&buffer, cx)
            .and_then(|(format, _)| format);
        (buffer.read(cx).text_snapshot(), format)
    })?;
    let format = format.context("no format")?;
    let checked = snapshot.clone();
    let plain_open = documents.load_options(Encoding::Undecided);
    // The first look at a folder in Documents may wait for macOS to ask the user.
    let path = smol::unblock(move || {
        reads_back(&checked.text(), &format, &plain_open).then(|| new_path(&folder, &title, now))
    })
    .await
    .context("its file would not read back as its text")?;
    let (worktree, relative) = project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(&path, true, cx)
        })
        .await?;
    let saved = cx.update(|window, cx| {
        if !unsaved(&buffer, cx)
            || buffer.read(cx).version() != *snapshot.version()
            || !documents.approve_new(buffer.entity_id(), &path)
        {
            return None;
        }
        let to = ProjectPath {
            worktree_id: worktree.read(cx).id(),
            path: relative,
        };
        Some(item.save_as(project.clone(), to, window, cx))
    })?;
    saved
        .with_context(|| format!("{} cannot be created now", path.display()))?
        .await
}

/// Whether a file of `text` in `format` opens as the same text with `plain_open`, which knows only
/// its bytes: not one its encoding cannot hold, a leading U+FEFF that would open as a BOM, or bytes
/// that detection takes for another encoding.
pub(crate) fn reads_back(text: &str, format: &Format, plain_open: &LoadOptions) -> bool {
    doc::encode(text, format)
        .ok()
        .and_then(|bytes| doc::load(&bytes, plain_open).ok())
        .is_some_and(|loaded| loaded.text == text)
}

/// A file of `title`'s name in `folder` that is not there yet: `.txt` unless the title has an
/// extension, and with the time, as Notepad++ names a backup, when that name is taken.
fn new_path(folder: &Path, title: &str, now: LocalTime) -> PathBuf {
    let title = doc::content_tab_name(title);
    let title = title.trim_matches(['.', ' ']);
    let (stem, extension) = title
        .rsplit_once('.')
        .filter(|(_, extension)| {
            (1..=10).contains(&extension.len())
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
        .unwrap_or((title, "txt"));
    let stem = if stem.is_empty() { "untitled" } else { stem };
    let path = |stem: &str| folder.join(format!("{stem}.{extension}"));
    let taken = |stem: &str| std::fs::symlink_metadata(path(stem)).is_ok();
    if taken(stem) {
        path(&payload_name(stem, now, taken))
    } else {
        path(stem)
    }
}
