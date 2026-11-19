//! Snapshots and `session.xml` (VIEW-SNAP-1, SES-SNAP-1, SES-EX-1, SES-EX-3; ADR 0015;
//! docs/specs/m2-lifecycle/plan.md, ticket 4).
//!
//! At each snapshot moment every dirty document changed since its payload is written to
//! `<settings>/backup/`, and the payload of every document clean again is deleted. Creating or
//! deleting a payload rewrites `session.xml` at once (`Buffer.cpp:1428-1432`), so a crash after
//! the first snapshot still finds it. Dirty means `has_unsaved_edits()`: Zed's `is_dirty` is false
//! for a read-only buffer (`buffer.rs:2534-2537`), whose edits would otherwise be lost. The text
//! and format are taken on the main thread; the disk work runs on a background thread, one
//! snapshot at a time.

use std::{
    collections::HashMap,
    fs::{DirBuilder, OpenOptions},
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result};
use editor::{Editor, ToOffset as _};
use gpui::{App, AppContext as _, Entity, EntityId, Global, Task};
use language::Buffer;
use npp_core::{
    doc,
    formats::session::{self, BeforeWrite, FileEntry, FileTime, Session, SessionFile},
    snapshot::{LocalTime, payload_name},
};
use safe_save::FileBinding;
use text::BufferSnapshot;
use workspace::MultiWorkspace;

use crate::documents::Documents;

/// `snapshotBackupTiming`'s default (`Parameters.h:873`), until M7 reads config.xml.
const SNAPSHOT_PERIOD: Duration = Duration::from_millis(7000);

/// One document's payload: where it is and the text it holds.
struct Payload {
    path: PathBuf,
    written: BufferSnapshot,
}

struct Lifecycle {
    /// Notepad++'s settings folder: `session.xml` and `backup/` live here.
    settings: PathBuf,
    payloads: Mutex<HashMap<EntityId, Payload>>,
    /// A snapshot is writing: a moment meanwhile is skipped, so no document gets two payloads.
    busy: AtomicBool,
}

struct GlobalLifecycle(Arc<Lifecycle>);

impl Global for GlobalLifecycle {}

/// Sessions and snapshots are kept in `settings`.
pub fn init(settings: PathBuf, cx: &mut App) {
    cx.set_global(GlobalLifecycle(Arc::new(Lifecycle {
        settings,
        payloads: Mutex::default(),
        busy: AtomicBool::new(false),
    })));
}

/// The timer moment of VIEW-SNAP-1 (`Notepad_plus.cpp:8982-9001`).
pub fn start_timer(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(SNAPSHOT_PERIOD).await;
            if let Err(error) = cx.update(snapshot).await {
                log::error!("snapshot: {error:#}");
            }
        }
    })
    .detach();
}

/// What one document's snapshot writes: its bytes, to its payload or a new one.
struct Job {
    buffer: EntityId,
    file_name: String,
    existing: Option<PathBuf>,
    bytes: Vec<u8>,
    written: BufferSnapshot,
}

/// One snapshot moment: every dirty document changed since its payload gets its payload written,
/// and every clean one loses its payload (`FileManager::backupCurrentBuffer`, `Buffer.cpp:1287-1434`,
/// for every document per SES-EX-3). `session.xml` is rewritten when a payload was created or
/// deleted, once the payloads it names are on disk.
pub fn snapshot(cx: &mut App) -> Task<Result<()>> {
    let (Some(lifecycle), Some(documents)) = (
        cx.try_global::<GlobalLifecycle>()
            .map(|global| global.0.clone()),
        crate::documents::global(cx),
    ) else {
        return Task::ready(Ok(()));
    };
    if lifecycle.busy.swap(true, Ordering::SeqCst) {
        return Task::ready(Ok(()));
    }
    let mut jobs = Vec::new();
    let mut deleted = Vec::new();
    let mut failed = None;
    for buffer in open_buffers(cx) {
        let id = buffer.entity_id();
        let known = lock(&lifecycle.payloads)
            .get(&id)
            .map(|payload| (payload.path.clone(), payload.written.version().clone()));
        let read = buffer.read(cx);
        if !read.has_unsaved_edits() {
            // Its entry leaves the map now, so the session written below never names it.
            if let Some((path, _)) = known {
                lock(&lifecycle.payloads).remove(&id);
                deleted.push(path);
            }
            continue;
        }
        let written = read.text_snapshot();
        if known
            .as_ref()
            .is_some_and(|(_, version)| written.version() == version)
        {
            continue;
        }
        // An undecodable document has no format; it is read-only and never edited.
        let (Some((Some(format), _)), Some(name)) = (
            documents.format_of(&buffer, cx),
            session_name(&documents, &buffer, cx),
        ) else {
            continue;
        };
        // SES-SNAP-1: the document's bytes in its own format; `uniUTF8_NoBOM` is written as
        // `uni8Bit`, a straight copy (`Buffer.cpp:1303-1304`), which `doc::encode` already does.
        match doc::encode(&written.text(), &format) {
            Ok(bytes) => jobs.push(Job {
                buffer: id,
                file_name: Path::new(&name)
                    .file_name()
                    .map_or_else(|| name.clone(), |file| file.to_string_lossy().into_owned()),
                existing: known.map(|(path, _)| path),
                bytes,
                written,
            }),
            Err(error) => failed = Some(anyhow::anyhow!("snapshot of {name}: {error}")),
        }
    }
    let mut changed = !deleted.is_empty();
    let disk = lifecycle.clone();
    let writing = cx.background_spawn(async move {
        let backup = disk.settings.join("backup");
        let mut errors = Vec::new();
        for path in &deleted {
            if let Err(error) = std::fs::remove_file(path)
                && error.kind() != ErrorKind::NotFound
            {
                errors.push(anyhow::Error::new(error).context(format!("deleting {path:?}")));
            }
        }
        let done: Vec<(Job, Result<PathBuf>)> = jobs
            .into_iter()
            .map(|job| {
                let written =
                    write_payload(&backup, job.existing.clone(), &job.file_name, &job.bytes);
                (job, written)
            })
            .collect();
        (done, errors)
    });
    cx.spawn(async move |cx| {
        let (done, errors) = writing.await;
        let mut failed = failed.or(errors.into_iter().next());
        for (job, written) in done {
            match written {
                Ok(path) => {
                    changed |= job.existing.is_none();
                    lock(&lifecycle.payloads).insert(
                        job.buffer,
                        Payload {
                            path,
                            written: job.written,
                        },
                    );
                }
                Err(error) => failed = Some(error),
            }
        }
        let result = if changed {
            let session = cx.update(|cx| current_session(Some(&lifecycle), cx));
            let settings = lifecycle.settings.clone();
            cx.background_spawn(async move { write_session(&settings, session) })
                .await
        } else {
            Ok(())
        };
        lifecycle.busy.store(false, Ordering::SeqCst);
        result?;
        failed.map_or(Ok(()), Err)
    })
}

/// The name a session entry and a payload take: the full path, or the untitled name.
fn session_name(documents: &Documents, buffer: &Entity<Buffer>, cx: &App) -> Option<String> {
    match buffer.read(cx).file().and_then(|file| file.as_local()) {
        Some(file) => Some(file.abs_path(cx).to_string_lossy().into_owned()),
        None => documents.untitled_title(buffer),
    }
}

/// Every document buffer an editor in any window shows, once each.
fn open_buffers(cx: &App) -> Vec<Entity<Buffer>> {
    let mut buffers: Vec<Entity<Buffer>> = Vec::new();
    for (panes, _) in views(cx) {
        for (editors, _) in panes {
            for editor in editors {
                if let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton()
                    && !buffers.contains(&buffer)
                {
                    buffers.push(buffer);
                }
            }
        }
    }
    buffers
}

/// Per window: its panes, each with its editors in tab order and the active tab, and the active
/// pane.
type Views = Vec<(Vec<(Vec<Entity<Editor>>, usize)>, usize)>;

fn views(cx: &App) -> Views {
    let mut windows = Vec::new();
    for window in cx.windows() {
        let Some(multi) = window.downcast::<MultiWorkspace>() else {
            continue;
        };
        let Ok(multi) = multi.read(cx) else {
            continue;
        };
        for workspace in multi.workspaces() {
            let workspace = workspace.read(cx);
            let active_pane = workspace.active_pane();
            let mut panes = Vec::new();
            let mut active_view = 0;
            for (index, pane) in workspace.panes().iter().enumerate() {
                if pane == active_pane {
                    active_view = index;
                }
                let pane = pane.read(cx);
                let editors = pane
                    .items()
                    .filter_map(|item| item.act_as::<Editor>(cx))
                    .collect();
                panes.push((editors, pane.active_item_index()));
            }
            windows.push((panes, active_view));
        }
    }
    windows
}

/// The current session (`getCurrentOpenedFiles`, `Notepad_plus.cpp:6588-6666`): the first pane of
/// each window is the main view, any other the sub view, and an empty clean untitled document is
/// left out. With more than one window every window's tabs are in it, so no payload is orphaned.
fn current_session(lifecycle: Option<&Lifecycle>, cx: &App) -> Session {
    let mut session = Session::default();
    let Some(documents) = crate::documents::global(cx) else {
        return session;
    };
    let none = Mutex::default();
    let payloads = lock(lifecycle.map_or(&none, |lifecycle| &lifecycle.payloads));
    for (panes, active_view) in views(cx) {
        for (index, (editors, active)) in panes.into_iter().enumerate() {
            let view = if index == 0 {
                &mut session.main_view
            } else {
                &mut session.sub_view
            };
            for (at, editor) in editors.into_iter().enumerate() {
                let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                    continue;
                };
                let Some(name) = session_name(&documents, &buffer, cx) else {
                    continue;
                };
                let read = buffer.read(cx);
                if read.file().is_none() && read.is_empty() && !read.has_unsaved_edits() {
                    continue;
                }
                let mut entry = FileEntry::new(name);
                // `getCurrentOpenedFiles` (Notepad_plus.cpp:6612-6640): the anchor and the caret
                // as Scintilla's byte offsets, and the Language menu's text.
                let (anchor, caret) = selection(&editor, &buffer, cx);
                entry.position.start_pos = i64::try_from(anchor).unwrap_or(i64::MAX);
                entry.position.end_pos = i64::try_from(caret).unwrap_or(i64::MAX);
                if let Some(lang) = documents.language(buffer.entity_id()) {
                    let user_name = documents.user_name(buffer.entity_id()).unwrap_or_default();
                    entry.lang = npp_core::lang_menu::session_text(lang, &user_name);
                }
                if let Some(payload) = payloads.get(&buffer.entity_id()) {
                    entry.backup_file_path = payload.path.to_string_lossy().into_owned();
                }
                if let Some(page) = documents
                    .format_of(&buffer, cx)
                    .and_then(|(format, _)| format)
                    .and_then(|format| format.code_page)
                {
                    entry.encoding = i32::try_from(page.number()).unwrap_or(-1);
                }
                if let Some(time) = read
                    .file()
                    .and_then(|file| file.disk_state().mtime())
                    .and_then(|mtime| FileTime::from_system_time(mtime.timestamp_for_user()))
                {
                    entry.original_modified = time;
                }
                if at == active {
                    view.active_index = view.files.len();
                }
                view.files.push(entry);
            }
            if index == active_view && index <= 1 {
                session.active_view = index;
            }
        }
    }
    session
}

/// The newest selection's anchor and caret, as offsets into the document as Scintilla holds it
/// (every break its own bytes, `commands::document_view`).
fn selection(editor: &Entity<Editor>, buffer: &Entity<Buffer>, cx: &App) -> (usize, usize) {
    let editor = editor.read(cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let newest = editor.selections.newest_anchor();
    let (_, _, _, to_view) = crate::commands::document_view(buffer, cx);
    (
        to_view(newest.tail().to_offset(&snapshot).0),
        to_view(newest.head().to_offset(&snapshot).0),
    )
}

/// The Zed offset of a Scintilla offset `view` (the inverse of `commands::document_view`'s map):
/// the last offset that maps at or before it.
fn from_view(buffer: &Entity<Buffer>, view: usize, cx: &App) -> usize {
    let (_, _, _, to_view) = crate::commands::document_view(buffer, cx);
    let (mut low, mut high) = (0, buffer.read(cx).len());
    while low < high {
        let middle = (low + high).div_ceil(2);
        if to_view(middle) <= view {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    low
}

/// File › Save Session (`fileSaveSession`, NppIO.cpp:2921-2964): the current session
/// (`getCurrentOpenedFiles`) written to `path` in session.xml's format (SES-WRITE-1), through the
/// door: `approved` is what the save panel's path named the moment it returned, and a file a
/// document claims is refused (`crate::fs::write_chosen`).
pub fn save_session(
    path: &Path,
    approved: Result<FileBinding, safe_save::SaveError>,
    cx: &mut App,
) -> Task<Result<()>> {
    let lifecycle = cx
        .try_global::<GlobalLifecycle>()
        .map(|global| global.0.clone());
    let session = current_session(lifecycle.as_deref(), cx);
    match SessionFile::from(session).to_bytes() {
        Ok(bytes) => crate::fs::write_chosen(path, bytes, approved, cx),
        Err(error) => Task::ready(Err(anyhow::anyhow!("writing the session: {error}"))),
    }
}

/// File › Load Session (`fileLoadSession`, NppIO.cpp:2852-2918; `loadSession` with snapshot mode
/// off, NppIO.cpp:2494-2850): every listed file that exists opens in this window, with its
/// language, code page and selection. A file that no longer exists is left out
/// (*KeepSessionAbsentFileEntries* off); an untitled entry has no file to open.
pub fn load_session(
    path: PathBuf,
    workspace: gpui::WeakEntity<workspace::Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Task<Result<()>> {
    cx.spawn(async move |cx| {
        let (bytes, _) = safe_save::read_bound(&path)?;
        let file = SessionFile::parse(&bytes)
            .map_err(|error| anyhow::anyhow!("{} is not a session: {error}", path.display()))?;
        let session = file.session;
        let entries = session
            .main_view
            .files
            .iter()
            .chain(&session.sub_view.files);
        for entry in entries {
            let file = PathBuf::from(&entry.file_name);
            if !file.is_absolute() || !file.is_file() {
                continue;
            }
            let opening = workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(file.clone(), Default::default(), window, cx)
            })?;
            let Ok(item) = opening.await else { continue };
            let Some(editor) = cx.update(|_, cx| item.act_as::<Editor>(cx))? else {
                continue;
            };
            let Some(buffer) =
                cx.update(|_, cx| editor.read(cx).buffer().read(cx).as_singleton())?
            else {
                continue;
            };
            if let Some(lang) = npp_core::lang_menu::from_session_text(&entry.lang) {
                cx.update(|_, cx| crate::highlight::set_language(&buffer, lang, "", cx))?;
            }
            let (start, end) = (entry.position.start_pos, entry.position.end_pos);
            editor.update_in(cx, |editor, window, cx| {
                let buffer_entity = buffer.clone();
                let anchor = from_view(&buffer_entity, usize::try_from(start).unwrap_or(0), cx);
                let caret = from_view(&buffer_entity, usize::try_from(end).unwrap_or(0), cx);
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([
                        editor::MultiBufferOffset(anchor)..editor::MultiBufferOffset(caret)
                    ])
                });
            })?;
            let page = u32::try_from(entry.encoding)
                .ok()
                .and_then(|number| npp_core::codepage::CodePage::new(number).ok());
            if let Some(page) = page {
                workspace.update_in(cx, |workspace, window, cx| {
                    crate::documents::run_encoding(
                        workspace,
                        buffer.clone(),
                        crate::documents::EncodingCommand::CharacterSet(page),
                        window,
                        cx,
                    )
                })?;
            }
        }
        anyhow::Ok(())
    })
}

/// SES-WRITE-1 with SES-EX-2's step 1, then an atomic write. Unknown XML of the session on disk
/// is carried over (SES-WRITE-2).
fn write_session(settings: &Path, session: Session) -> Result<()> {
    let path = settings.join("session.xml");
    let backup = settings.join(format!("session.xml{}", session::BACKUP_SUFFIX));
    let primary = std::fs::read(&path).ok();
    let kept = std::fs::read(&backup).ok();
    match session::before_write(primary.as_deref(), kept.as_deref()) {
        BeforeWrite::Nothing | BeforeWrite::OverwriteCorruptPrimary => {}
        BeforeWrite::BackUpPrimary => write_file(&backup, primary.as_deref().unwrap_or_default())?,
        BeforeWrite::QuarantinePrimaryAndRestoreBackup => {
            let failed = settings.join(format!("session.xml{}", session::FAILED_SUFFIX));
            std::fs::rename(&path, &failed).with_context(|| format!("quarantining {path:?}"))?;
            write_file(&path, kept.as_deref().unwrap_or_default())?;
        }
        BeforeWrite::RestoreBackup => write_file(&path, kept.as_deref().unwrap_or_default())?,
    }
    let mut file = session::load(std::fs::read(&path).ok().as_deref(), kept.as_deref())
        .ok()
        .flatten()
        .map_or_else(
            || SessionFile::from(Session::default()),
            |loaded| loaded.file,
        );
    file.session = session;
    let bytes = file.to_bytes().context("writing session.xml")?;
    write_file(&path, &bytes)
}

/// A settings file through `safe_save`, bound to what is there now.
fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let binding = FileBinding::destination(path)?;
    safe_save::write_atomically(path, bytes, &binding)?;
    Ok(())
}

/// Writes a payload into `backup` (0700), reserving a new name exclusively at 0600 the first time
/// (SES-EX-1), and returns its path.
fn write_payload(
    backup: &Path,
    existing: Option<PathBuf>,
    file_name: &str,
    bytes: &[u8],
) -> Result<PathBuf> {
    if let Err(error) = DirBuilder::new().recursive(true).mode(0o700).create(backup)
        && error.kind() != ErrorKind::AlreadyExists
    {
        return Err(anyhow::Error::new(error).context(format!("creating {backup:?}")));
    }
    // An earlier run may have left the folder wider (MAC-REST-1).
    std::fs::set_permissions(backup, std::fs::Permissions::from_mode(0o700))
        .with_context(|| format!("restricting {backup:?}"))?;
    let (path, reserved) = match existing {
        Some(path) => (path, false),
        None => (reserve(backup, file_name)?, true),
    };
    if let Err(error) = write_file(&path, bytes) {
        // A failed first write leaves no empty reservation behind, or a full disk would add one
        // each moment.
        if reserved {
            std::fs::remove_file(&path).ok();
        }
        return Err(error);
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("restricting {path:?}"))?;
    Ok(path)
}

/// A new payload's path, created empty at 0600 so no other document takes it (SES-EX-1).
fn reserve(backup: &Path, file_name: &str) -> Result<PathBuf> {
    let now = local_time()?;
    loop {
        let path = backup.join(payload_name(file_name, now, |name| {
            backup.join(name).exists()
        }));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(anyhow::Error::new(error).context(format!("creating {path:?}")));
            }
        }
    }
}

/// `localtime(time(0))` (`Buffer.cpp:1328-1331`).
fn local_time() -> Result<LocalTime> {
    // SAFETY: `time` with a null pointer only returns the time.
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    // SAFETY: `tm` is plain data; zeroed is a valid value that `localtime_r` overwrites.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call; `localtime_r` is the reentrant form.
    let filled = unsafe { libc::localtime_r(&now, &mut tm) };
    anyhow::ensure!(!filled.is_null(), "the local time is unknown");
    let field = |value: libc::c_int| u32::try_from(value).context("a negative time field");
    Ok(LocalTime {
        year: tm.tm_year + 1900,
        month: field(tm.tm_mon + 1)?,
        day: field(tm.tm_mday)?,
        hour: field(tm.tm_hour)?,
        minute: field(tm.tm_min)?,
        second: field(tm.tm_sec)?,
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {

    use gpui::TestAppContext;
    use language::Capability;
    use npp_core::formats::session::SessionFile;

    use super::*;

    /// A window on `files` written into a temporary folder, with sessions kept in another.
    struct Rig {
        _files: tempfile::TempDir,
        settings: tempfile::TempDir,
        paths: Vec<PathBuf>,
        project: Entity<project::Project>,
    }

    async fn rig(files: &[(&str, &[u8])], cx: &mut TestAppContext) -> Rig {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let paths: Vec<PathBuf> = files
            .iter()
            .map(|(name, bytes)| {
                let path = dir.join(name);
                std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
                std::fs::write(&path, bytes).expect("seed");
                path
            })
            .collect();
        let settings = tempfile::tempdir().expect("settings");
        let settings_dir = settings.path().canonicalize().expect("canonical");
        cx.update(|cx| init(settings_dir, cx));
        cx.update(|cx| crate::open_in_new_window(paths.clone(), app_state, cx))
            .await
            .expect("window");
        let project = cx
            .update(|cx| {
                let window = cx.windows()[0].downcast::<MultiWorkspace>()?;
                window
                    .read(cx)
                    .ok()
                    .map(|multi| multi.workspace().read(cx).project().clone())
            })
            .expect("a project");
        let rig = Rig {
            _files: folder,
            settings,
            paths,
            project,
        };
        for _ in 0..400 {
            cx.run_until_parked();
            if cx.update(|cx| open_buffers(cx).len()) == files.len() {
                return rig;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the files never opened");
    }

    impl Rig {
        fn buffer(&self, index: usize, cx: &mut TestAppContext) -> Entity<Buffer> {
            let path = self.paths[index].clone();
            cx.update(|cx| {
                open_buffers(cx).into_iter().find(|buffer| {
                    buffer
                        .read(cx)
                        .file()
                        .and_then(|file| file.as_local())
                        .map(|file| file.abs_path(cx))
                        == Some(path.clone())
                })
            })
            .expect("a buffer of that file")
        }

        fn backup(&self) -> PathBuf {
            self.settings
                .path()
                .canonicalize()
                .expect("c")
                .join("backup")
        }

        fn payloads(&self) -> Vec<PathBuf> {
            let mut found: Vec<PathBuf> = std::fs::read_dir(self.backup())
                .map(|entries| entries.map(|entry| entry.expect("entry").path()).collect())
                .unwrap_or_default();
            found.sort();
            found
        }

        fn session(&self) -> Session {
            let path = self.settings.path().join("session.xml");
            let bytes = std::fs::read(&path).expect("session.xml");
            SessionFile::parse(&bytes).expect("parses").session
        }
    }

    fn append(buffer: &Entity<Buffer>, text: &str, cx: &mut TestAppContext) {
        buffer.update(cx, |buffer, cx| {
            let end = buffer.len();
            buffer.edit([(end..end, text)], None, cx);
        });
    }

    async fn snap(cx: &mut TestAppContext) {
        let snapshot = cx.update(snapshot);
        snapshot.await.expect("snapshot");
    }

    #[gpui::test]
    async fn first_payload_rewrites_session(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        append(&rig.buffer(0, cx), "two\n", cx);
        snap(cx).await;
        let payloads = rig.payloads();
        assert_eq!(payloads.len(), 1, "{payloads:?}");
        let name = payloads[0].file_name().expect("name").to_string_lossy();
        assert!(name.starts_with("a.txt@"), "{name}");
        assert_eq!(std::fs::read(&payloads[0]).expect("read"), b"one\ntwo\n");
        let session = rig.session();
        assert_eq!(session.main_view.files.len(), 1);
        let entry = &session.main_view.files[0];
        assert_eq!(entry.file_name, rig.paths[0].to_string_lossy());
        assert_eq!(entry.backup_file_path, payloads[0].to_string_lossy());
        assert_ne!(entry.original_modified, FileTime::default());
        // A later snapshot of more edits reuses the payload.
        append(&rig.buffer(0, cx), "three\n", cx);
        snap(cx).await;
        assert_eq!(rig.payloads(), payloads);
        assert_eq!(
            std::fs::read(&payloads[0]).expect("read"),
            b"one\ntwo\nthree\n"
        );
    }

    #[gpui::test]
    async fn clean_again_deletes_payload(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        let buffer = rig.buffer(0, cx);
        append(&buffer, "two\n", cx);
        snap(cx).await;
        assert_eq!(rig.payloads().len(), 1);
        rig.project
            .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
            .await
            .expect("saved");
        snap(cx).await;
        assert!(rig.payloads().is_empty(), "the payload went");
        assert_eq!(rig.session().main_view.files[0].backup_file_path, "");
    }

    /// Plan finding 6: Zed's `is_dirty` is false for a `ReadOnly` buffer (`buffer.rs:2537-2539`),
    /// so edits made before it became read-only would never be snapshotted by it.
    #[gpui::test]
    async fn read_only_document_with_edits_is_snapshotted(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        let buffer = rig.buffer(0, cx);
        append(&buffer, "two\n", cx);
        buffer.update(cx, |buffer, cx| {
            buffer.set_capability(Capability::ReadOnly, cx)
        });
        assert!(!buffer.read_with(cx, |buffer, _| buffer.is_dirty()));
        snap(cx).await;
        let payloads = rig.payloads();
        assert_eq!(payloads.len(), 1);
        assert_eq!(std::fs::read(&payloads[0]).expect("read"), b"one\ntwo\n");
    }

    /// MAC-REST-1: the backup folder is 0700 and every payload 0600, whatever the umask.
    #[gpui::test]
    async fn backup_is_0700_files_0600(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n"), ("b.txt", b"b\n")], cx).await;
        let chmod = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod")
        };
        // An earlier run left the folder wider.
        std::fs::create_dir(rig.backup()).expect("backup");
        chmod(&rig.backup(), 0o755);
        append(&rig.buffer(0, cx), "two\n", cx);
        append(&rig.buffer(1, cx), "c\n", cx);
        snap(cx).await;
        let mode =
            |path: &Path| std::fs::metadata(path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode(&rig.backup()), 0o700);
        let payloads = rig.payloads();
        assert_eq!(payloads.len(), 2, "SES-EX-3: both dirty documents");
        for payload in &payloads {
            assert_eq!(mode(payload), 0o600, "{payload:?}");
        }
        // A payload made wider keeps 0600 at its next write, which copies the old mode.
        chmod(&payloads[0], 0o644);
        append(&rig.buffer(0, cx), "three\n", cx);
        append(&rig.buffer(1, cx), "d\n", cx);
        snap(cx).await;
        for payload in &payloads {
            assert_eq!(mode(payload), 0o600, "{payload:?}");
        }
    }

    /// SES-EX-1: two `report.txt` from two folders, snapshotted in one moment, get two payloads,
    /// each with its own document's bytes.
    #[gpui::test]
    async fn ses_ex_1_two_same_names_keep_two_payloads(cx: &mut TestAppContext) {
        let rig = rig(&[("x/report.txt", b"x\n"), ("y/report.txt", b"y\n")], cx).await;
        append(&rig.buffer(0, cx), "1", cx);
        append(&rig.buffer(1, cx), "2", cx);
        snap(cx).await;
        let payloads = rig.payloads();
        assert_eq!(payloads.len(), 2, "{payloads:?}");
        let mut bytes: Vec<Vec<u8>> = payloads
            .iter()
            .map(|payload| std::fs::read(payload).expect("read"))
            .collect();
        bytes.sort();
        assert_eq!(bytes, [b"x\n1".to_vec(), b"y\n2".to_vec()]);
    }

    /// SES-SNAP-1: a payload holds the document in its own UniMode and line endings.
    #[gpui::test]
    async fn ses_06_payload_bytes_per_unimode(cx: &mut TestAppContext) {
        let utf16 = |bom: &[u8], text: &str, big: bool| {
            let mut bytes = bom.to_vec();
            for unit in text.encode_utf16() {
                bytes.extend(if big {
                    unit.to_be_bytes()
                } else {
                    unit.to_le_bytes()
                });
            }
            bytes
        };
        let files: Vec<(&str, Vec<u8>, Vec<u8>)> = vec![
            ("utf8.txt", b"ab\n".to_vec(), b"ab\nc".to_vec()),
            (
                "bom.txt",
                b"\xEF\xBB\xBFab\n".to_vec(),
                b"\xEF\xBB\xBFab\nc".to_vec(),
            ),
            ("crlf.txt", b"ab\r\n".to_vec(), b"ab\r\nc".to_vec()),
            (
                "le.txt",
                utf16(&[0xFF, 0xFE], "ab\n", false),
                utf16(&[0xFF, 0xFE], "ab\nc", false),
            ),
            (
                "be.txt",
                utf16(&[0xFE, 0xFF], "ab\n", true),
                utf16(&[0xFE, 0xFF], "ab\nc", true),
            ),
        ];
        let seeds: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(name, bytes, _)| (*name, bytes.as_slice()))
            .collect();
        let rig = rig(&seeds, cx).await;
        for index in 0..files.len() {
            append(&rig.buffer(index, cx), "c", cx);
        }
        snap(cx).await;
        let session = rig.session();
        for (index, (name, _, expected)) in files.iter().enumerate() {
            let path = rig.paths[index].to_string_lossy().into_owned();
            let entry = session
                .main_view
                .files
                .iter()
                .find(|entry| entry.file_name == path)
                .expect("an entry");
            let bytes = std::fs::read(&entry.backup_file_path).expect("payload");
            assert_eq!(&bytes, expected, "{name}");
        }
    }
}
