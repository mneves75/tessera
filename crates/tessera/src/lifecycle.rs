//! Snapshots and `session.xml` (VIEW-SNAP-1, SES-SNAP-1, SES-EX-1, SES-EX-3; ADR 0015;
//! docs/specs/m2-lifecycle/plan.md, ticket 4).
//!
//! At each snapshot moment every dirty document changed since its payload is written to
//! `<settings>/backup/`, and the payload of every document clean again leaves the session.
//! Creating or retiring a payload rewrites `session.xml` at once (`Buffer.cpp:1428-1432`), so a
//! crash after the first snapshot still finds it; a retired payload is removed once a published
//! session no longer names it. Dirty means `has_unsaved_edits()`: Zed's `is_dirty` is false
//! for a read-only buffer (`buffer.rs:2534-2537`), whose edits would otherwise be lost. The text
//! and format are taken on the main thread; the disk work runs on a background thread, one
//! snapshot at a time.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result};
use editor::{Editor, ToOffset as _, ToPoint as _};
use gpui::{App, AppContext as _, Entity, EntityId, Global, Task};
use language::Buffer;
use npp_core::{
    doc,
    formats::session::{
        self, BeforeWrite, FileEntry, FileTime, PayloadFormat, Session, SessionFile,
    },
    snapshot::{LocalTime, payload_name},
};
use safe_save::{
    FileBinding,
    settings::{Root, Seeded},
};
use text::BufferSnapshot;
use workspace::MultiWorkspace;

use crate::documents::Documents;

/// `session.xml`, in the settings folder.
const SESSION: &str = "session.xml";
/// The payloads' folder, in the settings folder.
const BACKUP: &str = "backup";
/// MAC-LAUNCH-1: there while a launch loads its session.
const LAUNCHING: &str = "launching";
/// The most `session.xml` read (stylers.md STYLE-READ-4's 64 MiB).
pub(crate) const SESSION_LIMIT: usize = 64 << 20;
/// The most a payload read: Notepad++ takes no snapshot of a large file (`isLargeFile`,
/// `Buffer.cpp:1290`), so 256 MiB bounds memory against corrupted payloads.
const PAYLOAD_LIMIT: usize = 256 << 20;

/// One document's payload: its name in `backup/`, the text it holds and the document's format
/// it was written in, which `session.xml` records (CFG-DEV-12).
#[derive(Clone)]
struct Payload {
    name: String,
    written: BufferSnapshot,
    format: doc::Format,
}

impl Payload {
    /// Whether it holds `buffer`'s text now, in its format now.
    fn holds(&self, buffer: &Entity<Buffer>, documents: &Documents, cx: &App) -> bool {
        self.written.version() == &buffer.read(cx).version()
            && documents
                .format_of(buffer, cx)
                .and_then(|(format, _)| format)
                .is_some_and(|format| format == self.format)
    }
}

struct Lifecycle {
    /// Notepad++'s settings folder, through the settings door (03-editing.md): `session.xml` and
    /// `backup/` are read, written, narrowed and removed only through it, never by path.
    root: Arc<Root>,
    /// `backup/`, opened through `root` the first time a payload is read or written and held
    /// for the run: every payload write, removal and listing is relative to its descriptor, so a
    /// folder put at `backup` later receives nothing.
    backup: Mutex<Option<Arc<Root>>>,
    payloads: Mutex<HashMap<EntityId, Payload>>,
    /// A snapshot is writing: a moment meanwhile is skipped, so no document gets two payloads.
    /// Held by a [`Busy`], so a snapshot dropped unfinished frees it.
    busy: AtomicBool,
    /// The last `session.xml` publication failed: the next snapshot publishes again, whether
    /// or not a document changed.
    session_stale: AtomicBool,
    /// Payloads no document holds any more, removed once a published `session.xml` no longer
    /// names them: a crash before then restores from the session on disk, whose payloads are
    /// all still there. One replaced by a payload in a new format (`Retired::Replaced`) stays
    /// while the corruption backup names it too.
    retired: Mutex<Vec<Retired>>,
    /// Quit is checking and writing the session: no snapshot but quit's own registers a payload,
    /// so the session it commits names exactly the payloads it read back.
    quitting: AtomicBool,
    /// The command-line flag `-nosession`: no session is restored or written, and no snapshot
    /// taken. A later launch that hands files over sets it to its own (`set_no_session`).
    no_session: AtomicBool,
    /// "Don't Reopen Documents" (MAC-LAUNCH-1): the rest of the run behaves as `-nosession`,
    /// whatever the flag says later.
    dont_reopen: AtomicBool,
}

impl Lifecycle {
    /// The rest of the run is `-nosession` (MAC-LAUNCH-1's "Don't Reopen Documents"); nothing
    /// lifts it, a later launch's `-nosession` or its absence included.
    fn skip_sessions(&self) {
        self.dont_reopen.store(true, Ordering::SeqCst);
    }

    /// Whether this run restores, writes and snapshots no session: the flag or the latch.
    fn skips_sessions(&self) -> bool {
        self.no_session.load(Ordering::SeqCst) || self.dont_reopen.load(Ordering::SeqCst)
    }

    /// The run's `backup/` door, opened (and made, `0700`) once; a refusal is not kept, so a
    /// later snapshot tries again.
    fn backup(&self) -> Result<Arc<Root>> {
        let mut held = lock(&self.backup);
        if let Some(backup) = held.as_ref() {
            return Ok(backup.clone());
        }
        let backup = Arc::new(self.root.open_private_dir(Path::new(BACKUP))?);
        *held = Some(backup.clone());
        Ok(backup)
    }
}

struct GlobalLifecycle(Arc<Lifecycle>);

impl Global for GlobalLifecycle {}

/// A payload that left the session.
#[derive(Clone, Debug, PartialEq)]
enum Retired {
    /// Its document is clean again: nothing unsaved to recover, and a draft restored over the
    /// saved file from the corruption backup would be stale, so it goes once the primary no
    /// longer names it, as Notepad++ deletes it (`Buffer.cpp:1413-1425`).
    Clean(String),
    /// Its document still has unsaved work, now in a payload of a new format: the corruption
    /// backup (SES-EX-2) restores this one, so it stays while either session file names it.
    Replaced(String),
}

impl Retired {
    fn name(&self) -> &str {
        match self {
            Retired::Clean(name) | Retired::Replaced(name) => name,
        }
    }
}

/// Holds [`Lifecycle::busy`] for one snapshot; dropping it, when the snapshot ends or its task
/// is dropped unfinished, lets the next one in.
struct Busy(Arc<Lifecycle>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::SeqCst);
    }
}

/// Sessions and snapshots are kept in `settings`; `no_session` is `-nosession`. A settings folder
/// the door refuses is logged, and no session is then restored or written, nor snapshot taken.
pub fn init(settings: PathBuf, no_session: bool, cx: &mut App) {
    let root = match Root::open(&settings) {
        Ok(root) => Arc::new(root),
        Err(error) => {
            crate::rescue::init(None, cx);
            log::error!("sessions and snapshots are off: {error}");
            return;
        }
    };
    crate::rescue::init(Some(root.clone()), cx);
    cx.set_global(GlobalLifecycle(Arc::new(Lifecycle {
        root,
        backup: Mutex::default(),
        no_session: AtomicBool::new(no_session),
        dont_reopen: AtomicBool::new(false),
        payloads: Mutex::default(),
        busy: AtomicBool::new(false),
        session_stale: AtomicBool::new(false),
        retired: Mutex::default(),
        quitting: AtomicBool::new(false),
    })));
}

/// A later launch's `-nosession`, which the running app takes as its own (`COPYDATA_PARAMS`,
/// `NppBigSwitch.cpp:941`): it decides whether quit writes the session and snapshots are taken.
pub fn set_no_session(no_session: bool, cx: &App) {
    if let Some(global) = cx.try_global::<GlobalLifecycle>() {
        global.0.no_session.store(no_session, Ordering::SeqCst);
    }
}

/// The folder of `session.xml`, `backup/` and the other settings files of this run.
pub(crate) fn settings_folder(cx: &App) -> Option<PathBuf> {
    let global = cx.try_global::<GlobalLifecycle>()?;
    Some(global.0.root.path().to_path_buf())
}

/// Whether this run is under `-nosession`, its own or a later launch's, or "Don't Reopen
/// Documents" (MAC-LAUNCH-1); false before [`init`].
pub fn no_session(cx: &App) -> bool {
    cx.try_global::<GlobalLifecycle>()
        .is_some_and(|global| global.0.skips_sessions())
}

/// The timer of VIEW-SNAP-1 (`backupDocument`, `Notepad_plus.cpp:8982-9001`): every
/// `snapshotBackupTiming` ms while snapshot mode is on. The setting is read at each turn, so a
/// change in the Preferences dialog takes effect without a restart.
pub fn start_timer(cx: &mut App) {
    let timer = cx.spawn(async move |cx| {
        loop {
            let period = cx.update(|cx| mode(cx).period);
            cx.background_executor().timer(period).await;
            // Its own task: stopping the timer never drops a snapshot halfway.
            cx.update(|cx| {
                let moment = moment(cx);
                cx.spawn(async move |_| {
                    if let Err(error) = moment.await {
                        log::error!("snapshot: {error:#}");
                    }
                })
                .detach();
            });
        }
    });
    cx.set_global(SnapshotTimer(Some(timer)));
}

/// The running timer of [`start_timer`]; dropping its task stops it.
struct SnapshotTimer(Option<Task<()>>);

impl Global for SnapshotTimer {}

/// Stops the timer; whether one was running.
fn stop_timer(cx: &mut App) -> bool {
    cx.try_global::<SnapshotTimer>()
        .is_some_and(|timer| timer.0.is_some())
        && cx.global_mut::<SnapshotTimer>().0.take().is_some()
}

/// The timer moment of VIEW-SNAP-1: a snapshot, in snapshot mode only.
pub fn moment(cx: &mut App) -> Task<Result<()>> {
    if mode(cx).snapshot {
        snapshot(cx)
    } else {
        Task::ready(Ok(()))
    }
}

/// A tab closed (`pane::Event::RemovedItem`, ADR 0015 decision 1): when that was the last tab of
/// a document with a snapshot payload, a snapshot moment now retires the payload instead of the
/// next timer. A moment already writing, or quit, leaves it to the next one.
pub fn tab_closed(cx: &mut App) {
    let Some(lifecycle) = cx
        .try_global::<GlobalLifecycle>()
        .map(|global| global.0.clone())
    else {
        return;
    };
    let open: HashSet<EntityId> = open_buffers(cx).iter().map(Entity::entity_id).collect();
    if lock(&lifecycle.payloads).keys().all(|id| open.contains(id)) {
        return;
    }
    let moment = moment(cx);
    cx.spawn(async move |_| {
        if let Err(error) = moment.await {
            log::error!("snapshot: {error:#}");
        }
    })
    .detach();
}

/// How many times quit snapshots again for edits that landed while it wrote, before it asks.
const QUIT_ROUNDS: usize = 3;

/// VIEW-QUIT-1 (`NppBigSwitch.cpp:2927-3041`); resolves to whether the app may quit. The app
/// quits through [`quit_then`]; this is the sequence alone, for tests.
#[cfg(test)]
pub fn quit(cx: &mut App) -> Task<bool> {
    quit_then(|_| {}, cx)
}

/// App-global single-flight guard for [`quit_then`].
struct Quitting;

impl Global for Quitting {}

/// Whether [`quit_then`] is currently running.
pub(crate) fn is_quitting(cx: &App) -> bool {
    cx.has_global::<Quitting>()
}

/// Ensures [`Quitting`], `Lifecycle::quitting`, and `SnapshotTimer` are restored even if a quit
/// task is dropped mid-flight.
struct QuitGuard {
    cx: gpui::AsyncApp,
    lifecycle: Option<Arc<Lifecycle>>,
    timer_was_running: bool,
    disarmed: bool,
}

impl QuitGuard {
    fn cancel(mut self, cx: &gpui::AsyncApp) {
        self.disarmed = true;
        if let Some(lifecycle) = &self.lifecycle {
            lifecycle.quitting.store(false, Ordering::SeqCst);
        }
        let restart = self.timer_was_running;
        cx.update(|cx| {
            if cx.has_global::<Quitting>() {
                cx.remove_global::<Quitting>();
            }
            if restart {
                start_timer(cx);
            }
        });
    }

    fn disarm(&mut self) {
        self.disarmed = true;
    }
}

impl Drop for QuitGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        if let Some(lifecycle) = &self.lifecycle {
            lifecycle.quitting.store(false, Ordering::SeqCst);
        }
        let restart = self.timer_was_running;
        self.cx
            .spawn(async move |cx| {
                cx.update(|cx| {
                    if cx.has_global::<Quitting>() {
                        cx.remove_global::<Quitting>();
                    }
                    if restart {
                        start_timer(cx);
                    }
                });
            })
            .detach();
    }
}

fn multi_windows(cx: &App) -> Vec<gpui::WindowHandle<MultiWorkspace>> {
    cx.windows()
        .into_iter()
        .filter_map(|window| window.downcast::<MultiWorkspace>())
        .collect()
}

fn unhandled_or_dirty_windows(
    handled: &HashSet<gpui::WindowId>,
    cx: &App,
) -> Vec<gpui::WindowHandle<MultiWorkspace>> {
    multi_windows(cx)
        .into_iter()
        .filter(|window| {
            !handled.contains(&window.window_id())
                || window
                    .read_with(cx, |multi, cx| {
                        multi.workspaces().any(|workspace| {
                            workspace
                                .read(cx)
                                .items_of_type::<Editor>(cx)
                                .filter_map(|editor| {
                                    editor.read(cx).buffer().read(cx).as_singleton()
                                })
                                .any(|buffer| buffer.read(cx).has_unsaved_edits())
                        })
                    })
                    .unwrap_or(false)
        })
        .collect()
}

/// [`quit`], running `then` (the app's quit) once it may quit, in the same turn as its last
/// check, so no edit lands in between.
///
/// In snapshot mode every dirty document is snapshotted and its payload read back; when all hold
/// their text the session is written and nothing is asked (`fileCloseAll(false, true)`). An edit
/// that landed meanwhile has no payload of its text yet: every document's version is checked
/// again after the session is written, and a changed one is snapshotted again, up to
/// [`QUIT_ROUNDS`] times. A payload that is missing or does not read back, or edits that keep
/// landing, fall through to the questions below, which then ask `NoBackupDoSaveFile`, as
/// Notepad++ asks about a buffer whose backup it cannot find (`NppIO.cpp:1229-1254`). Otherwise
/// untitled documents are saved to the default folder (MAC-QUIT-1, [`crate::quit_saves`]),
/// the session is collected before anything closes, Tessera's Close All sequence asks Notepad++'s
/// `Save file "<path>" ?` about each unsaved document of every window and closes every tab
/// (`fileCloseAll(false, false)`, [`crate::commands::close::close_all_windows`]), Zed's close
/// sequence then asks only about a document still unsaved, and the session is written once both
/// agreed.
pub fn quit_then(then: impl FnOnce(&mut App) + 'static, cx: &mut App) -> Task<bool> {
    if cx.has_global::<Quitting>() {
        return Task::ready(false);
    }
    cx.set_global(Quitting);
    crate::panels::folder_workspace::before_quit(cx);
    let mode = mode(cx);
    let lifecycle = cx
        .try_global::<GlobalLifecycle>()
        .map(|global| global.0.clone());
    // Construct QuitGuard synchronously so dropping the returned Task before its first poll still
    // clears the global Quitting flag.
    let mut guard = QuitGuard {
        cx: cx.to_async(),
        lifecycle: lifecycle.clone(),
        timer_was_running: false,
        disarmed: false,
    };
    cx.spawn(async move |cx| {
        let mut then = Some(then);
        let windows = cx.update(|cx| multi_windows(cx));
        // `saveProjectPanelsParams` asks about each unsaved workspace after `fileCloseAll`
        // (`NppBigSwitch.cpp:2964-2971`), which asks nothing in snapshot mode: there the
        // workspaces are asked first, and Cancel stops the quit before any snapshot.
        let mut workspaces_asked: HashSet<gpui::WindowId> = HashSet::new();
        if mode.snapshot {
            if !crate::panels::project::ask_at_exit(&windows, cx).await {
                guard.cancel(cx);
                return false;
            }
            workspaces_asked.extend(windows.iter().map(|window| window.window_id()));
        }
        if mode.snapshot
            && let Some(lifecycle) = &lifecycle
        {
            // Snapshots freeze: the timer stops and no other snapshot registers a payload until
            // quit is cancelled.
            guard.timer_was_running = cx.update(stop_timer);
            lifecycle.quitting.store(true, Ordering::SeqCst);
            for _ in 0..QUIT_ROUNDS {
                while lifecycle.busy.load(Ordering::SeqCst) {
                    cx.background_executor()
                        .timer(Duration::from_millis(10))
                        .await;
                }
                if let Err(error) = cx.update(|cx| take_snapshot(true, cx)).await {
                    log::error!("snapshot at quit: {error:#}");
                }
                // The exact payloads the session below names: checked, read back and written.
                let frozen = lock(&lifecycle.payloads).clone();
                if !cx
                    .update(|cx| payloads_hold_every_text(lifecycle, &frozen, cx))
                    .await
                {
                    break;
                }
                #[cfg(test)]
                cx.update(tests::after_readback);
                let session = cx.update(|cx| current_session(Some((lifecycle, &frozen)), cx));
                let disk = lifecycle.clone();
                if let Err(error) = cx
                    .background_spawn(async move {
                        write_session(&disk.root, session)?;
                        // Payloads this session no longer names go now; quit is the last
                        // publication of the run.
                        let retired = std::mem::take(&mut *lock(&disk.retired));
                        if let Err(error) = remove_payloads(&disk, retired) {
                            log::error!("payloads at quit: {error:#}");
                        }
                        anyhow::Ok(())
                    })
                    .await
                {
                    log::error!("session at quit: {error:#}");
                    break;
                }
                let held = cx.update(|cx| {
                    let held = payloads_are_current(&frozen, cx);
                    if held {
                        if let Some(then) = then.take() {
                            then(cx);
                        }
                        if cx.has_global::<Quitting>() {
                            cx.remove_global::<Quitting>();
                        }
                    }
                    held
                });
                if held {
                    guard.disarm();
                    return true;
                }
            }
        }
        // Before the session is collected, so it names the files; what is not saved is asked about.
        crate::quit_saves::save_untitled(&windows, cx).await;
        let session = mode.remember.then(|| {
            cx.update(|cx| {
                let mut buffers = [Vec::new(), Vec::new()];
                let session = capture_session(None, Some(&mut buffers), cx);
                (session, buffers)
            })
        });
        let mut handled: HashSet<gpui::WindowId> = HashSet::new();
        let mut all_rescued: HashSet<EntityId> = HashSet::new();
        let mut batch = windows;
        loop {
            if !batch.is_empty() {
                // `fileCloseAll(false, isSnapshotMode)` (`NppBigSwitch.cpp:2964`) over every
                // window, after the session is collected (`:2955`) and before it is written
                // (`:3031`).
                let rescued =
                    crate::commands::close::close_windows_with_rescues(&batch, mode.snapshot, cx)
                        .await;
                let unasked_workspaces: Vec<_> = batch
                    .iter()
                    .copied()
                    .filter(|window| !workspaces_asked.contains(&window.window_id()))
                    .collect();
                // `saveProjectPanelsParams` runs whatever `fileCloseAll` answered (`:2971`).
                let workspaces = unasked_workspaces.is_empty()
                    || crate::panels::project::ask_at_exit(&unasked_workspaces, cx).await;
                workspaces_asked.extend(unasked_workspaces.iter().map(|window| window.window_id()));
                match rescued {
                    Some(rescued)
                        if workspaces && workspace::prepare_windows_to_quit(&batch, cx).await =>
                    {
                        all_rescued.extend(rescued);
                        handled.extend(batch.iter().map(|window| window.window_id()));
                    }
                    _ => {
                        guard.cancel(cx);
                        return false;
                    }
                }
            }
            let remaining = cx.update(|cx| unhandled_or_dirty_windows(&handled, cx));
            if !remaining.is_empty() {
                batch = remaining;
                continue;
            }
            if let (Some((mut session, buffers)), Some(lifecycle)) = (session.clone(), &lifecycle) {
                omit_rescued(&mut session, buffers, &all_rescued);
                let disk = lifecycle.clone();
                if let Err(error) = cx
                    .background_spawn(async move { write_session(&disk.root, session) })
                    .await
                {
                    log::error!("session at quit: {error:#}");
                }
            }
            // Re-scan synchronously in the exact turn `then(cx)` runs so no window opened or
            // edited during prompts or `write_session` can be abandoned on exit.
            let more = cx.update(|cx| {
                let more = unhandled_or_dirty_windows(&handled, cx);
                if more.is_empty() {
                    if let Some(then) = then.take() {
                        then(cx);
                    }
                    if cx.has_global::<Quitting>() {
                        cx.remove_global::<Quitting>();
                    }
                }
                more
            });
            if more.is_empty() {
                guard.disarm();
                return true;
            }
            batch = more;
        }
    })
}

/// Whether every dirty document has a payload in `payloads` of its current version and format,
/// as the session written from them names it.
fn payloads_are_current(payloads: &HashMap<EntityId, Payload>, cx: &App) -> bool {
    let Some(documents) = crate::documents::global(cx) else {
        return false;
    };
    open_buffers(cx).into_iter().all(|buffer| {
        !buffer.read(cx).has_unsaved_edits()
            || payloads
                .get(&buffer.entity_id())
                .is_some_and(|payload| payload.holds(&buffer, &documents, cx))
    })
}

/// Whether every dirty document has a payload in `payloads` of its current text whose bytes
/// read back.
fn payloads_hold_every_text(
    lifecycle: &Arc<Lifecycle>,
    payloads: &HashMap<EntityId, Payload>,
    cx: &mut App,
) -> Task<bool> {
    let Some(documents) = crate::documents::global(cx) else {
        return Task::ready(false);
    };
    let lifecycle = lifecycle.clone();
    let mut expected = Vec::new();
    for buffer in open_buffers(cx) {
        let read = buffer.read(cx);
        if !read.has_unsaved_edits() {
            continue;
        }
        let Some(payload) = payloads
            .get(&buffer.entity_id())
            .filter(|payload| payload.holds(&buffer, &documents, cx))
        else {
            return Task::ready(false);
        };
        let Ok(bytes) = payload_bytes(&payload.written.text(), &payload.format) else {
            return Task::ready(false);
        };
        expected.push((payload.name.clone(), bytes));
    }
    cx.background_spawn(async move {
        let Ok(backup) = lifecycle.backup() else {
            return false;
        };
        expected.iter().all(|(name, bytes)| {
            backup
                .read(Path::new(name), PAYLOAD_LIMIT)
                .is_ok_and(|read| &read == bytes)
        })
    })
}

/// VIEW-LAUNCH-1: with *Remember current session* on and no `-nosession`, the last session opens
/// in the front window (`Notepad_plus_Window.cpp:185-189`, `loadLastSession`, NppIO.cpp:2483-2491),
/// with its payloads in snapshot mode. `keep_active` keeps the tab that is active now, the file
/// the command line named, in front. A clean, empty untitled tab the window opened with closes
/// once something was restored, as Notepad++ starts without it.
///
/// MAC-LAUNCH-1: the `launching` marker is there, through the settings door, from before the
/// session loads until every document of it has. When a launch finds it, or `shift` (Shift held
/// at launch), it asks first; "Don't Reopen Documents" makes the whole run `-nosession`
/// ([`Lifecycle::skip_sessions`]), so `session.xml` and `backup/` stay as they are for a later
/// launch. The marker stays then, and that launch asks again.
///
/// CFG-APPLY-1 (`Notepad_plus_Window.cpp:349-352`): with `addNewDocumentOnStartup` and
/// `RememberLastSession` both `yes` in config.xml, a new document opens after the session, in
/// front, whether the session was restored or not.
///
/// Resolves to the files of the session it restored, none when it restored none: the command
/// line's files come after it, and `-ro` leaves those (`NppIO.cpp:317-328`).
pub fn restore_at_launch(keep_active: bool, shift: bool, cx: &mut App) -> Task<Vec<PathBuf>> {
    let config = |entry: &str, attr: Option<&str>, cx: &App| {
        cx.try_global::<crate::preferences::Preferences>()
            .and_then(|preferences| preferences.config.value(entry, attr))
            == Some("yes")
    };
    let add_new = config("NewDocDefaultSettings", Some("addNewDocumentOnStartup"), cx)
        && config("RememberLastSession", None, cx);
    let restoring = restore_documents(keep_active, shift, cx);
    let window = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<MultiWorkspace>());
    cx.spawn(async move |cx| {
        let restored = restoring.await;
        let Some(window) = window.filter(|_| add_new) else {
            return restored;
        };
        // `IDM_FILE_NEW`.
        let creating = window.update(cx, |multi, window, cx| {
            multi.workspace().update(cx, |workspace, cx| {
                Editor::new_in_workspace(workspace, window, cx)
            })
        });
        if let Ok(creating) = creating
            && let Err(error) = creating.await
        {
            log::error!("the new document at launch: {error:#}");
        }
        restored
    })
}

fn restore_documents(keep_active: bool, shift: bool, cx: &mut App) -> Task<Vec<PathBuf>> {
    let mode = mode(cx);
    let Some(lifecycle) = cx
        .try_global::<GlobalLifecycle>()
        .map(|global| global.0.clone())
    else {
        return Task::ready(Vec::new());
    };
    if !mode.remember {
        return Task::ready(Vec::new());
    }
    let Some(window) = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<MultiWorkspace>())
    else {
        return Task::ready(Vec::new());
    };
    cx.spawn(async move |cx| {
        let disk = lifecycle.clone();
        let interrupted = cx
            .background_spawn(async move {
                // Any entry there counts, a link or a folder included: asking is the safe side.
                !matches!(
                    disk.root.read(Path::new(LAUNCHING), 0),
                    Err(error) if error.is_not_found()
                )
            })
            .await;
        if interrupted || shift {
            let answer = window.update(cx, |_, window, cx| {
                window.prompt(
                    gpui::PromptLevel::Warning,
                    "Reopen the documents of the last session?",
                    Some(if interrupted {
                        "Tessera did not finish opening them the last time it started."
                    } else {
                        "The Shift key was held at launch."
                    }),
                    &["Reopen Documents", "Don't Reopen Documents"],
                    cx,
                )
            });
            let reopen = match answer {
                Ok(answer) => answer.await.map_or(true, |index| index == 0),
                Err(_) => true,
            };
            if !reopen {
                lifecycle.skip_sessions();
                return Vec::new();
            }
        }
        let disk = lifecycle.clone();
        if let Err(error) = cx
            .background_spawn(async move { disk.root.write(Path::new(LAUNCHING), b"") })
            .await
        {
            log::error!("the launch marker: {error}");
        }
        let (clean, restored) =
            restore_session(&lifecycle, window, mode.snapshot, keep_active, cx).await;
        // `Notepad_plus_Window.cpp:436-441`: in snapshot mode every file is checked once.
        if mode.snapshot {
            cx.update(crate::documents::external_change::check_all);
        }
        if !clean {
            // The next launch asks again.
            log::error!("the last session did not load cleanly; the launch marker stays");
            return restored;
        }
        let disk = lifecycle.clone();
        if let Err(error) = cx
            .background_spawn(async move { disk.root.remove(Path::new(LAUNCHING)) })
            .await
        {
            log::error!("the launch marker: {error}");
        }
        restored
    })
}

/// The last session, read and opened in `window`; whether every document of it loaded without
/// an error (no session at all is a clean load), and the files it names.
async fn restore_session(
    lifecycle: &Arc<Lifecycle>,
    window: gpui::WindowHandle<MultiWorkspace>,
    snapshot: bool,
    keep_active: bool,
    cx: &mut gpui::AsyncApp,
) -> (bool, Vec<PathBuf>) {
    {
        let disk = lifecycle.clone();
        let (loaded, unreadable) = cx
            .background_spawn(async move {
                // Only a file that is not there is no session; one that is there and cannot be
                // read makes the load unclean, so the launch marker stays.
                let mut unreadable = false;
                let mut read = |path: &Path| match disk.root.read(path, SESSION_LIMIT) {
                    Ok(bytes) => Some(bytes),
                    Err(error) => {
                        unreadable |= !error.is_not_found();
                        None
                    }
                };
                let primary = read(Path::new(SESSION));
                let backup = read(&session_backup());
                (
                    session::load(primary.as_deref(), backup.as_deref()),
                    unreadable,
                )
            })
            .await;
        let session = match loaded {
            Ok(Some(loaded)) => loaded.file.session,
            Ok(None) => return (!unreadable, Vec::new()),
            Err(error) => {
                log::error!("session.xml: {error}");
                return (false, Vec::new());
            }
        };
        let files: Vec<PathBuf> = [&session.main_view, &session.sub_view]
            .into_iter()
            .flat_map(|view| &view.files)
            .map(|file| PathBuf::from(&file.file_name))
            .collect();
        let restore = Restore {
            payloads: snapshot.then(|| lifecycle.clone()),
            keep_active,
            user_session: None,
        };
        let Ok(opening) = window.update(cx, |multi, window, cx| {
            let workspace = multi.workspace().downgrade();
            window.spawn(cx, async move |cx| {
                open_session(session, workspace, restore, cx).await
            })
        }) else {
            return (false, Vec::new());
        };
        match opening.await {
            Ok(clean) => (clean && !unreadable, files),
            Err(error) => {
                log::error!("restoring the last session: {error:#}");
                (false, files)
            }
        }
    }
}

/// How [`open_session`] treats payloads and the active tab.
#[derive(Default)]
struct Restore {
    /// Snapshot mode: a payload's text loads over its file, and the payload is this run's.
    payloads: Option<Arc<Lifecycle>>,
    /// The tab active before stays in front.
    keep_active: bool,
    /// The user's session file File › Load Session reads, None for session.xml at launch.
    user_session: Option<String>,
}

/// Whether sessions are remembered and snapshots taken, and how often: `config.xml`'s
/// `RememberLastSession` and `Backup` (`isSnapshotMode`, `snapshotBackupTiming`), and
/// `-nosession` (`Parameters.h:870-873`).
struct Mode {
    remember: bool,
    snapshot: bool,
    period: Duration,
}

fn mode(cx: &App) -> Mode {
    let no_session = cx
        .try_global::<GlobalLifecycle>()
        .is_none_or(|global| global.0.skips_sessions());
    let config = cx
        .try_global::<crate::preferences::Preferences>()
        .map(|preferences| &preferences.config);
    let value = |entry: &str, attr: Option<&str>, default: &'static str| {
        config
            .and_then(|config| config.value(entry, attr))
            .unwrap_or(default)
            .to_owned()
    };
    let remember = !no_session && value("RememberLastSession", None, "yes") == "yes";
    let snapshot = remember && value("Backup", Some("isSnapshotMode"), "no") == "yes";
    // `Notepad_plus.cpp:8988-8990`: never under a second.
    let period = value("Backup", Some("snapshotBackupTiming"), "7000")
        .parse::<u64>()
        .unwrap_or(7000)
        .max(1000);
    Mode {
        remember,
        snapshot,
        period: Duration::from_millis(period),
    }
}

/// What one document's snapshot writes: its bytes, to its payload or a new one.
struct Job {
    buffer: EntityId,
    file_name: String,
    existing: Option<String>,
    /// The payload it held in another format: retired once the new one is named.
    replaces: Option<String>,
    written: BufferSnapshot,
    format: doc::Format,
}

/// Removes retired payloads through the run's `backup/` door, once a published session no
/// longer names them: `session.xml` for a clean document's, and also its corruption backup
/// (SES-EX-2) for a replaced one's, so a launch that falls back to the backup finds the draft
/// it names. One still named, or that cannot be removed, is kept for a later publication.
fn remove_payloads(lifecycle: &Lifecycle, retired: Vec<Retired>) -> Result<()> {
    let backup = match lifecycle.backup() {
        Ok(backup) => backup,
        Err(error) => {
            lock(&lifecycle.retired).extend(retired);
            return Err(error);
        }
    };
    let primary = named_payloads(lifecycle, &[PathBuf::from(SESSION)]);
    let either = named_payloads(lifecycle, &[PathBuf::from(SESSION), session_backup()]);
    let mut first = None;
    for retired in retired {
        let named = match &retired {
            Retired::Clean(_) => &primary,
            Retired::Replaced(_) => &either,
        };
        if named
            .as_ref()
            .is_none_or(|named| named.contains(retired.name()))
        {
            lock(&lifecycle.retired).push(retired);
            continue;
        }
        let name = retired.name().to_owned();
        match backup.remove(Path::new(&name)) {
            // Removed, or gone already.
            Ok(_) => {}
            Err(error) => {
                first.get_or_insert_with(|| {
                    anyhow::Error::new(error).context(format!("deleting payload {name}"))
                });
                lock(&lifecycle.retired).push(retired);
            }
        }
    }
    first.map_or(Ok(()), Err)
}

/// One snapshot moment: every dirty document changed since its payload gets its payload written,
/// and every clean one loses its payload (`FileManager::backupCurrentBuffer`, `Buffer.cpp:1287-1434`,
/// for every document per SES-EX-3). `session.xml` is rewritten when a payload was created or
/// retired, or the last publication failed, once the payloads it names are on disk; retired
/// payloads are removed after it is. While quit runs, none is taken.
pub fn snapshot(cx: &mut App) -> Task<Result<()>> {
    take_snapshot(false, cx)
}

/// [`snapshot`]; `for_quit` is quit's own, the only one taken while quit runs.
fn take_snapshot(for_quit: bool, cx: &mut App) -> Task<Result<()>> {
    let (Some(lifecycle), Some(documents)) = (
        cx.try_global::<GlobalLifecycle>()
            .map(|global| global.0.clone()),
        crate::documents::global(cx),
    ) else {
        return Task::ready(Ok(()));
    };
    if !for_quit && lifecycle.quitting.load(Ordering::SeqCst) {
        return Task::ready(Ok(()));
    }
    if lifecycle.busy.swap(true, Ordering::SeqCst) {
        return Task::ready(Ok(()));
    }
    let busy = Busy(lifecycle.clone());
    let mut jobs = Vec::new();
    let mut deleted = false;
    let buffers = open_buffers(cx);
    // A payload whose document no tab shows any more was closed, saved or discarded with No
    // (VIEW-CLOSE-1 rule 3): it retires like a clean document's, so the session written below
    // never names it and the next launch never restores a draft the user discarded.
    let open: HashSet<EntityId> = buffers.iter().map(Entity::entity_id).collect();
    let closed: Vec<String> = {
        let mut payloads = lock(&lifecycle.payloads);
        let ids: Vec<EntityId> = payloads
            .keys()
            .filter(|id| !open.contains(id))
            .copied()
            .collect();
        ids.iter()
            .filter_map(|id| payloads.remove(id))
            .map(|payload| payload.name)
            .collect()
    };
    if !closed.is_empty() {
        lock(&lifecycle.retired).extend(closed.into_iter().map(Retired::Clean));
        deleted = true;
    }
    for buffer in buffers {
        let id = buffer.entity_id();
        let known = lock(&lifecycle.payloads).get(&id).map(|payload| {
            (
                payload.name.clone(),
                payload.holds(&buffer, &documents, cx),
                payload.format.clone(),
            )
        });
        // Large-file mode: no snapshot (`FileManager::backupCurrentBuffer`, `Buffer.cpp:1290`).
        if documents.is_large(id) {
            continue;
        }
        let read = buffer.read(cx);
        if !read.has_unsaved_edits() {
            // Its entry leaves the map now, so the session written below never names it.
            if let Some((name, ..)) = known {
                lock(&lifecycle.payloads).remove(&id);
                lock(&lifecycle.retired).push(Retired::Clean(name));
                deleted = true;
            }
            continue;
        }
        let written = read.text_snapshot();
        if known.as_ref().is_some_and(|(_, holds, _)| *holds) {
            continue;
        }
        // An undecodable document has no format; it is read-only and never edited.
        let (Some((Some(format), _)), Some(name)) = (
            documents.format_of(&buffer, cx),
            session_name(&documents, &buffer, cx),
        ) else {
            continue;
        };
        let recorded = |format: &doc::Format| (format.mode, format.eol, format.code_page);
        let known = known.map(|(name, _, before)| (name, recorded(&before) != recorded(&format)));
        // A new format goes to a new payload: the one the session on disk names keeps the
        // bytes of the format it records until a session naming the new one is published.
        let (existing, replaces) = match known {
            Some((name, false)) => (Some(name), None),
            Some((name, true)) => (None, Some(name)),
            None => (None, None),
        };
        jobs.push(Job {
            buffer: id,
            file_name: Path::new(&name)
                .file_name()
                .map_or_else(|| name.clone(), |file| file.to_string_lossy().into_owned()),
            existing,
            replaces,
            written,
            format,
        });
    }
    let mut changed = deleted || lifecycle.session_stale.load(Ordering::SeqCst);
    let disk = lifecycle.clone();
    let writing = cx.background_spawn(async move {
        let backup = disk.backup();
        jobs.into_iter()
            .map(|job| {
                let written = match &backup {
                    // Encoded here: a long document's bytes take tens of milliseconds, every few
                    // seconds while the user types.
                    Ok(backup) => payload_bytes(&job.written.text(), &job.format)
                        .map_err(|error| anyhow::anyhow!("snapshot of {}: {error}", job.file_name))
                        .and_then(|bytes| {
                            write_payload(backup, job.existing.clone(), &job.file_name, &bytes)
                        }),
                    Err(error) => Err(anyhow::anyhow!("{error:#}")),
                };
                (job, written)
            })
            .collect::<Vec<(Job, Result<String>)>>()
    });
    cx.spawn(async move |cx| {
        let busy = busy;
        let done = writing.await;
        let mut failed = None;
        for (job, written) in done {
            match written {
                Ok(name) => {
                    changed |= job.existing.is_none();
                    if let Some(replaced) = job.replaces {
                        lock(&lifecycle.retired).push(Retired::Replaced(replaced));
                    }
                    lock(&lifecycle.payloads).insert(
                        job.buffer,
                        Payload {
                            name,
                            written: job.written,
                            format: job.format,
                        },
                    );
                }
                Err(error) => failed = Some(error),
            }
        }
        let result = if changed {
            let session = cx.update(|cx| {
                let payloads = lock(&lifecycle.payloads).clone();
                current_session(Some((&lifecycle, &payloads)), cx)
            });
            let disk = lifecycle.clone();
            let published = cx
                .background_spawn(async move { write_session(&disk.root, session) })
                .await;
            lifecycle
                .session_stale
                .store(published.is_err(), Ordering::SeqCst);
            if published.is_ok() {
                let retired = std::mem::take(&mut *lock(&lifecycle.retired));
                let disk = lifecycle.clone();
                let removed = cx
                    .background_spawn(async move { remove_payloads(&disk, retired) })
                    .await;
                failed = failed.or(removed.err());
            }
            published
        } else {
            Ok(())
        };
        drop(busy);
        result?;
        failed.map_or(Ok(()), Err)
    })
}

/// The name a session entry and a payload take: the full path, or the untitled name.
/// A session placeholder takes its missing file's path (`getCurrentOpenedFiles` writes its
/// `getFullPathName`).
fn session_name(documents: &Documents, buffer: &Entity<Buffer>, cx: &App) -> Option<String> {
    match buffer.read(cx).file().and_then(|file| file.as_local()) {
        Some(file) => Some(file.abs_path(cx).to_string_lossy().into_owned()),
        None => match documents.placeholder(buffer.entity_id()) {
            Some(path) => Some(path.to_string_lossy().into_owned()),
            None => documents.untitled_title(buffer),
        },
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
fn current_session(
    payloads: Option<(&Lifecycle, &HashMap<EntityId, Payload>)>,
    cx: &mut App,
) -> Session {
    capture_session(payloads, None, cx)
}

fn capture_session(
    payloads: Option<(&Lifecycle, &HashMap<EntityId, Payload>)>,
    mut buffers: Option<&mut [Vec<EntityId>; 2]>,
    cx: &mut App,
) -> Session {
    let mut session = Session::default();
    let Some(documents) = crate::documents::global(cx) else {
        return session;
    };
    let none = HashMap::new();
    let backup = payloads.map(|(lifecycle, _)| lifecycle.root.path().join(BACKUP));
    let payloads = payloads.map_or(&none, |(_, payloads)| payloads);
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
                // `getCurrentOpenedFiles` (Notepad_plus.cpp:6640-6661): bookmarks, folded
                // headers and the first visible document line.
                let marks = crate::marks::bookmark_rows(&editor, &buffer, cx);
                let (folds, first_visible_line) = editor.update(cx, view_state);
                let read = buffer.read(cx);
                if read.file().is_none()
                    && read.is_empty()
                    && !read.has_unsaved_edits()
                    && documents.placeholder(buffer.entity_id()).is_none()
                {
                    continue;
                }
                let mut entry = FileEntry::new(name);
                // `getIndividualTabColourId` (Notepad_plus.cpp:6642), -1 for none.
                entry.tab_colour = crate::commands::tab_colours::colour(editor.entity_id(), cx)
                    .map_or(-1, |colour| colour as i32);
                entry.rtl = documents.rtl(buffer.entity_id()).unwrap_or_default();
                entry.marks = marks.into_iter().map(|row| row as u64).collect();
                entry.folds = folds;
                entry.position.first_visible_line = first_visible_line;
                // `getCurrentOpenedFiles` (Notepad_plus.cpp:6612-6640): the anchor and the caret
                // as Scintilla's byte offsets, and the Language menu's text.
                let (anchor, caret) = selection(&editor, &buffer, cx);
                entry.position.start_pos = i64::try_from(anchor).unwrap_or(i64::MAX);
                entry.position.end_pos = i64::try_from(caret).unwrap_or(i64::MAX);
                if let Some(lang) = documents.language(buffer.entity_id()) {
                    let user_name = documents.user_name(buffer.entity_id()).unwrap_or_default();
                    entry.lang = npp_core::lang_menu::session_text(lang, &user_name);
                }
                let payload = payloads.get(&buffer.entity_id()).zip(backup.as_ref());
                if let Some((payload, backup)) = payload {
                    entry.backup_file_path =
                        backup.join(&payload.name).to_string_lossy().into_owned();
                    entry.payload_format = Some(PayloadFormat {
                        mode: payload.format.mode,
                        eol: payload.format.eol,
                    });
                }
                // An entry with a payload names the code page its bytes were written for.
                let page = match payload {
                    Some((payload, _)) => payload.format.code_page,
                    None => documents
                        .format_of(&buffer, cx)
                        .and_then(|(format, _)| format)
                        .and_then(|format| format.code_page),
                };
                if let Some(page) = page {
                    entry.encoding = i32::try_from(page.number()).unwrap_or(-1);
                }
                // The time the document knows (`_timeStamp`), which Zed's watcher may lag.
                let known = documents.known_time(buffer.entity_id());
                if let Some(time) = known
                    .or_else(|| {
                        read.file()
                            .and_then(|file| file.disk_state().mtime())
                            .map(|mtime| mtime.timestamp_for_user())
                    })
                    .and_then(FileTime::from_system_time)
                {
                    entry.original_modified = time;
                }
                if at == active {
                    view.active_index = view.files.len();
                }
                view.files.push(entry);
                if let Some(buffers) = &mut buffers {
                    buffers[usize::from(index != 0)].push(buffer.entity_id());
                }
            }
            if index == active_view && index <= 1 {
                session.active_view = index;
            }
        }
    }
    session
}

fn omit_rescued(session: &mut Session, buffers: [Vec<EntityId>; 2], rescued: &HashSet<EntityId>) {
    if rescued.is_empty() {
        return;
    }
    for (view, buffers) in [&mut session.main_view, &mut session.sub_view]
        .into_iter()
        .zip(buffers)
    {
        let mut entries = buffers.into_iter().enumerate();
        let previous_active = view.active_index;
        let mut active = previous_active;
        view.files.retain(|_| {
            let Some((index, id)) = entries.next() else {
                return true;
            };
            let remove = rescued.contains(&id);
            if remove && index < previous_active {
                active -= 1;
            }
            !remove
        });
        view.active_index = active.min(view.files.len().saturating_sub(1));
    }
    if session.active_view == 1 && session.sub_view.files.is_empty() {
        session.active_view = 0;
    } else if session.active_view == 0
        && session.main_view.files.is_empty()
        && !session.sub_view.files.is_empty()
    {
        session.active_view = 1;
    }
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
/// document claims is refused (`crate::fs::write_chosen`). `file_browser` is the Folder as
/// Workspace part, when the user asked for it (`<FileBrowser>`, Parameters.cpp:4942-4958).
pub fn save_session(
    path: &Path,
    approved: Result<FileBinding, safe_save::SaveError>,
    file_browser: Option<npp_core::formats::session::FileBrowser>,
    cx: &mut App,
) -> Task<Result<()>> {
    let lifecycle = cx
        .try_global::<GlobalLifecycle>()
        .map(|global| global.0.clone());
    let payloads = lifecycle
        .as_deref()
        .map(|lifecycle| (lifecycle, lock(&lifecycle.payloads).clone()));
    let mut session = current_session(
        payloads
            .as_ref()
            .map(|(lifecycle, payloads)| (*lifecycle, payloads)),
        cx,
    );
    session.file_browser = file_browser;
    match SessionFile::from(session).to_bytes() {
        Ok(bytes) => crate::fs::write_chosen(path, bytes, approved, cx),
        Err(error) => Task::ready(Err(anyhow::anyhow!("writing the session: {error}"))),
    }
}

/// File › Load Session (`fileLoadSession`, NppIO.cpp:2852-2918; `loadSession` with snapshot mode
/// off, NppIO.cpp:2494-2850): the session file's tabs open in this window. The file is read
/// bound, at most session.xml's cap, off the UI thread (review 5, P2).
pub fn load_session(
    path: PathBuf,
    workspace: gpui::WeakEntity<workspace::Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Task<Result<()>> {
    cx.spawn(async move |cx| {
        let read = path.clone();
        let (bytes, _) = cx
            .background_spawn(
                async move { safe_save::read_bound_at_most(&read, SESSION_LIMIT as u64) },
            )
            .await?;
        let file = SessionFile::parse(&bytes)
            .map_err(|error| anyhow::anyhow!("{} is not a session: {error}", path.display()))?;
        let browser = file
            .session
            .file_browser
            .clone()
            .filter(|browser| !browser.roots.is_empty());
        let restore = Restore {
            user_session: Some(path.to_string_lossy().into_owned()),
            ..Restore::default()
        };
        open_session(file.session, workspace.clone(), restore, cx).await?;
        // NppIO.cpp:2829-2835: a user's session file with roots launches Folder as Workspace
        // from scratch with them, its selected item and expanded folders (`launchFileBrowser`,
        // Notepad_plus.cpp:7752-7826). session.xml's roots live in config.xml instead
        // (`writeFileBrowserSettings`, Parameters.cpp:5677).
        if let Some(browser) = browser {
            workspace.update_in(cx, |workspace, window, cx| {
                crate::panels::folder_workspace::launch(workspace, &browser, window, cx)
            })?;
        }
        Ok(())
    })
}

/// `loadSession` (NppIO.cpp:2494-2850): every listed file that exists opens, with its language,
/// code page and selection. In snapshot mode an entry with a payload in `backup/` loads the
/// payload's text over its file, dirty, the file on disk untouched; a missing file or an untitled
/// tab with a payload opens untitled under its name (`:2570-2620`). Any other entry with no file
/// is left out, unless *KeepSessionAbsentFileEntries* is set and the user says Yes to the one
/// question per load: then it becomes a placeholder ([`Documents::make_placeholder`],
/// `newPlaceholderDocument`, Buffer.cpp:1861-1905; NppIO.cpp:2550-2554). Resolves to whether every entry loaded without
/// an error: a file that would not open, or a payload of `backup/` that would not read or decode,
/// is logged and skipped, and makes it false (MAC-LAUNCH-1 then keeps the launch marker).
async fn open_session(
    session: Session,
    workspace: gpui::WeakEntity<workspace::Workspace>,
    restore: Restore,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<bool> {
    let mut clean = true;
    let (before, active_before) = workspace.read_with(cx, |workspace, cx| {
        (
            workspace.items_of_type::<Editor>(cx).collect::<Vec<_>>(),
            workspace.active_item(cx),
        )
    })?;
    let backup = restore.payloads.clone();
    let mut opened = 0;
    // Each view's editors in the session's order: the main view is the first pane, the sub view
    // the second, made when the first sub view entry opens.
    let mut placed: [Vec<Entity<Editor>>; 2] = [Vec::new(), Vec::new()];
    // The payload each file's document took, its name and bytes, and how many other drafts of it
    // came back untitled: two windows on one file leave two payloads, and neither goes over the
    // other. Drafts are told apart by payload, never by pane or by whether another view of the
    // file was clean.
    let mut drafted: HashMap<PathBuf, (String, Vec<u8>, i32, Option<PayloadFormat>)> =
        HashMap::new();
    let mut recovered: HashMap<PathBuf, usize> = HashMap::new();
    // The untitled document each payload made: a second entry naming the same payload is that
    // document in the other view (a clone), never a second document.
    let mut untitled: HashMap<String, Entity<Editor>> = HashMap::new();
    // NppIO.cpp:2499: the placeholder question is asked once per load.
    let mut placeholders: Option<bool> = None;
    let keep_absent = cx.update(|_, cx| {
        cx.try_global::<crate::preferences::Preferences>()
            .and_then(|preferences| {
                preferences
                    .config
                    .value("KeepSessionAbsentFileEntries", None)
            })
            == Some("yes")
    })?;
    let entries = session
        .main_view
        .files
        .iter()
        .map(|entry| (0, entry))
        .chain(session.sub_view.files.iter().map(|entry| (1, entry)));
    for (view, entry) in entries {
        let payload = match backup
            .as_deref()
            .and_then(|lifecycle| payload_of(lifecycle, &entry.backup_file_path))
        {
            Some(Ok(payload)) => Some(payload),
            Some(Err(error)) => {
                log::error!("{}: {error:#}", entry.backup_file_path);
                clean = false;
                None
            }
            None => None,
        };
        // NppIO.cpp:2524-2530, 2667-2673: no session or workspace file opens from a session.
        let defined = cx.update(|_, cx| {
            crate::documents::global(cx)
                .and_then(|documents| documents.defined_kind(&entry.file_name))
        })?;
        if defined.is_some() {
            continue;
        }
        let file = PathBuf::from(&entry.file_name);
        let exists = file.is_absolute() && file.is_file();
        // The first payload of a file goes into its document, whichever view shows it and
        // whether or not an entry before showed the file clean. Another payload with other
        // bytes or another format is a second draft, untitled; the same payload again (its
        // name, or its bytes in its format) is the draft the document holds already, shown in
        // another view.
        let (draft, takes) = match &payload {
            Some((name, bytes)) if exists => match drafted.get(&file) {
                Some((first, held, encoding, format))
                    if first != name
                        && (held, *encoding, *format)
                            != (bytes, entry.encoding, entry.payload_format) =>
                {
                    let count = recovered.entry(file.clone()).or_default();
                    *count += 1;
                    let base = file.file_name().map_or_else(
                        || entry.file_name.clone(),
                        |name| name.to_string_lossy().into_owned(),
                    );
                    (Some(format!("{base} (recovered {count})")), true)
                }
                Some(_) => (None, false),
                None => {
                    drafted.insert(
                        file.clone(),
                        (
                            name.clone(),
                            bytes.clone(),
                            entry.encoding,
                            entry.payload_format,
                        ),
                    );
                    (None, true)
                }
            },
            Some(_) => (None, true),
            None => (None, false),
        };
        let payload = payload.filter(|_| takes);
        let made = match &payload {
            Some((name, _)) if !exists => untitled.get(name).cloned(),
            _ => None,
        };
        let payload = if made.is_some() { None } else { payload };
        let editor = if let Some(editor) = made {
            editor
        } else if exists && draft.is_none() {
            let opening = workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(file.clone(), Default::default(), window, cx)
            })?;
            let item = match opening.await {
                Ok(item) => item,
                Err(error) => {
                    log::error!("{}: {error:#}", file.display());
                    clean = false;
                    continue;
                }
            };
            let Some(editor) = cx.update(|_, cx| item.act_as::<Editor>(cx))? else {
                clean = false;
                continue;
            };
            editor
        } else if payload.is_some() {
            let creating = workspace.update_in(cx, |workspace, window, cx| {
                Editor::new_in_workspace(workspace, window, cx)
            })?;
            let editor = creating.await?;
            let name = if let Some(draft) = draft {
                draft
            } else if file.is_absolute() {
                file.file_name().map_or_else(
                    || entry.file_name.clone(),
                    |name| name.to_string_lossy().into_owned(),
                )
            } else {
                entry.file_name.clone()
            };
            cx.update(|_, cx| {
                let buffer = editor.read(cx).buffer().read(cx).as_singleton();
                if let (Some(buffer), Some(documents)) = (buffer, crate::documents::global(cx)) {
                    documents.restore_untitled(buffer.entity_id(), &name);
                }
                editor.update(cx, |editor, cx| {
                    editor
                        .buffer()
                        .update(cx, |multi_buffer, cx| multi_buffer.set_title(name, cx))
                });
            })?;
            if let Some((name, _)) = &payload {
                untitled.insert(name.clone(), editor.clone());
            }
            editor
        } else if keep_absent && file.is_absolute() {
            if placeholders.is_none() {
                placeholders = Some(ask_placeholders(&restore, &workspace, cx).await?);
            }
            if placeholders != Some(true) {
                continue;
            }
            let creating = workspace.update_in(cx, |workspace, window, cx| {
                Editor::new_in_workspace(workspace, window, cx)
            })?;
            let editor = creating.await?;
            cx.update(|_, cx| {
                let buffer = editor.read(cx).buffer().read(cx).as_singleton();
                let (Some(buffer), Some(documents)) = (buffer, crate::documents::global(cx)) else {
                    return;
                };
                documents.make_placeholder(buffer.entity_id(), &file);
                let title = documents.untitled_title(&buffer).unwrap_or_default();
                editor.update(cx, |editor, cx| {
                    editor.set_read_only(true);
                    editor
                        .buffer()
                        .update(cx, |multi_buffer, cx| multi_buffer.set_title(title, cx))
                });
            })?;
            editor
        } else {
            continue;
        };
        let Some(buffer) = cx.update(|_, cx| editor.read(cx).buffer().read(cx).as_singleton())?
        else {
            continue;
        };
        opened += 1;
        // A file the main view already shows is cloned into the sub view (a document in both
        // views, `loadSession`'s `loadBufferIntoView`, NppIO.cpp:2681-2700); anything else moves
        // to its view's pane.
        let cloned = view == 1 && placed[0].contains(&editor);
        let editor = workspace
            .update_in(cx, |workspace, window, cx| {
                place(workspace, editor, view, cloned, window, cx)
            })?
            .await;
        let Some(editor) = editor else { continue };
        placed[view].push(editor.clone());
        // `setIndividualTabColour` (NppIO.cpp:2623, :2763); out of range is none.
        let colour = usize::try_from(entry.tab_colour).ok();
        cx.update(|_, cx| {
            crate::commands::tab_colours::set_colour(editor.entity_id(), colour, cx);
            // NppIO.cpp:2619,2761 sets direction in both passes, including the sub-view clone.
            if let Some(direction) = crate::documents::global(cx)
                .and_then(|documents| documents.set_rtl(buffer.entity_id(), entry.rtl, cx))
            {
                editor.update(cx, |editor, cx| {
                    editor.set_text_direction(Some(direction), cx)
                });
            }
        })?;
        // A clone shows a document that has its text and language; one whose draft comes with
        // this entry takes it below.
        if cloned && payload.is_none() {
            restore_position(&editor, &buffer, entry, cx)?;
            continue;
        }
        let user_name = cx
            .update(|_, cx| crate::highlight::udl_names(cx))?
            .into_iter()
            .find(|name| *name == entry.lang);
        match (
            npp_core::lang_menu::from_session_text(&entry.lang),
            user_name,
        ) {
            (Some(lang), _) => {
                cx.update(|_, cx| crate::highlight::set_language(&buffer, lang, "", cx))?;
            }
            // A UDL's name (`setLangType(L_USER, langName)`, NppIO.cpp:2565-2620).
            (None, Some(name)) => {
                cx.update(|_, cx| {
                    crate::highlight::set_language(
                        &buffer,
                        npp_core::formats::langs::LangType::User,
                        &name,
                        cx,
                    )
                })?;
            }
            (None, None) => {}
        }
        let page = u32::try_from(entry.encoding)
            .ok()
            .and_then(|number| npp_core::codepage::CodePage::new(number).ok());
        let placeholder = cx.update(|_, cx| {
            crate::documents::global(cx)
                .is_some_and(|documents| documents.placeholder(buffer.entity_id()).is_some())
        })?;
        if placeholder {
            continue;
        }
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
        if let (Some((name, bytes)), Some(lifecycle)) = (payload, &restore.payloads) {
            // The code page's reload reads the file; the payload's text goes over it after.
            while cx.update(|_, cx| {
                crate::documents::global(cx)
                    .is_some_and(|documents| documents.reinterpreting(buffer.entity_id()))
            })? {
                cx.background_executor()
                    .timer(Duration::from_millis(10))
                    .await;
            }
            // CFG-DEV-10: a code page document's payload is UTF-8; its text goes in unsaved, in
            // the code page. CFG-DEV-12: the document takes the mode and EOL mode the session
            // recorded, the payload's own when it recorded none.
            match doc::decode(&bytes, payload_encoding(page)) {
                Ok((text, decoded)) => cx.update(|_, cx| {
                    let format = restored_format(&text, decoded, page, entry.payload_format);
                    let Some(documents) = crate::documents::global(cx) else {
                        return;
                    };
                    documents.restore_draft(&buffer, text, format, cx);
                    // VIEW-LAUNCH-1: the file is compared with the time the snapshot recorded.
                    let recorded = Some(entry.original_modified).filter(|time| time.ticks() != 0);
                    if let Some(time) = recorded.and_then(|time| time.to_system_time()) {
                        documents.restored_time(buffer.entity_id(), time);
                    }
                    if let Some((Some(format), _)) = documents.format_of(&buffer, cx) {
                        lock(&lifecycle.payloads).insert(
                            buffer.entity_id(),
                            Payload {
                                name,
                                written: buffer.read(cx).text_snapshot(),
                                format,
                            },
                        );
                    }
                })?,
                Err(error) => {
                    log::error!("payload {name}: {error:?}");
                    clean = false;
                }
            }
        }
        // Bookmarks (`SCI_MARKERADD`, NppIO.cpp:2632-2635) join any the document has; Zed keeps
        // them for files only.
        cx.update(|_, cx| {
            let lines = buffer.read(cx).max_point().row as usize + 1;
            let before = crate::marks::bookmark_rows(&editor, &buffer, cx);
            let mut now = before.clone();
            now.extend(
                entry
                    .marks
                    .iter()
                    .filter_map(|&line| usize::try_from(line).ok())
                    .filter(|&line| line < lines),
            );
            crate::marks::set_bookmark_rows(&editor, &buffer, false, &before, &now, cx);
        })?;
        restore_position(&editor, &buffer, entry, cx)?;
    }
    if !restore.keep_active {
        // The saved active tab of each view, then the active view (NppIO.cpp:2797-2817).
        workspace.update_in(cx, |workspace, window, cx| {
            let actives = [
                (0, session.main_view.active_index),
                (1, session.sub_view.active_index),
            ];
            for (view, index) in actives {
                if let Some(editor) = placed[view].get(index) {
                    workspace.activate_item(editor, false, false, window, cx);
                }
            }
            let front = usize::from(session.active_view == 1 && !placed[1].is_empty());
            if let Some(editor) = placed[front]
                .get(if front == 0 {
                    session.main_view.active_index
                } else {
                    session.sub_view.active_index
                })
                .or_else(|| placed[front].first())
            {
                workspace.activate_item(editor, true, true, window, cx);
            }
        })?;
    }
    if opened > 0 {
        // The clean, empty untitled tab a new window opens with goes (`Notepad_plus_Window.cpp:349`).
        workspace.update_in(cx, |workspace, window, cx| {
            for editor in &before {
                let empty = editor
                    .read(cx)
                    .buffer()
                    .read(cx)
                    .as_singleton()
                    .is_some_and(|buffer| {
                        let read = buffer.read(cx);
                        read.file().is_none() && read.is_empty() && !read.has_unsaved_edits()
                    });
                if !empty {
                    continue;
                }
                for pane in workspace.panes().to_vec() {
                    pane.update(cx, |pane, cx| {
                        pane.remove_item(editor.entity_id(), false, false, window, cx)
                    });
                }
            }
            if restore.keep_active
                && let Some(item) = active_before
                && workspace
                    .items(cx)
                    .any(|kept| kept.item_id() == item.item_id())
            {
                workspace.activate_item(item.as_ref(), true, true, window, cx);
            }
        })?;
    }
    Ok(clean)
}

/// `newPlaceholderDocument`'s question (`Buffer.cpp:1865-1893`): Yes makes placeholders of the
/// load's missing files.
async fn ask_placeholders(
    restore: &Restore,
    workspace: &gpui::WeakEntity<workspace::Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<bool> {
    let answer = workspace.update_in(cx, |_, window, cx| {
        let (_, text) = match &restore.user_session {
            Some(name) => crate::localization::message(
                cx,
                "FileInaccessibleUserSession",
                "File inaccessible",
                "Some files from your manually-saved session \"$STR_REPLACE$\" are inaccessible. They can be opened as empty and read-only documents as placeholders.\n\nWould you like to create those placeholders?\n\nNOTE: Choosing not to create the placeholders or closing them later, your manually-saved session will NOT be modified on exit.",
                0,
                Some(name),
            ),
            None => crate::localization::message(
                cx,
                "FileInaccessibleDefaultSessionXml",
                "File inaccessible",
                "Some files from your past session are inaccessible. They can be opened as empty and read-only documents as placeholders.\n\nWould you like to create those placeholders?\n\nNOTE: Choosing not to create the placeholders or closing them later, your session WILL BE MODIFIED ON EXIT! We suggest you backup your \"session.xml\" now.",
                0,
                None,
            ),
        };
        window.prompt(gpui::PromptLevel::Warning, &text, None, &["Yes", "No"], cx)
    })?;
    Ok(answer.await.ok() == Some(0))
}

/// Puts `editor` in `view`'s pane, the sub view's made by a split the first time: moved there, or,
/// with `cloned`, a clone added there (ADR 0015 decision 5, `clone_on_split`). Resolves to the
/// editor that shows the entry.
fn place(
    workspace: &mut workspace::Workspace,
    editor: Entity<Editor>,
    view: usize,
    cloned: bool,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<workspace::Workspace>,
) -> Task<Option<Entity<Editor>>> {
    use workspace::Item as _;
    let panes = workspace.panes().to_vec();
    let main = panes[0].clone();
    let target = match (view, panes.get(1)) {
        (0, _) => main,
        (_, Some(sub)) => sub.clone(),
        (_, None) => workspace.split_pane(main, workspace::SplitDirection::Right, window, cx),
    };
    if cloned {
        let id = workspace.database_id();
        let cloning = editor.update(cx, |editor, cx| editor.clone_on_split(id, window, cx));
        return cx.spawn_in(window, async move |_, cx| {
            let clone = cloning.await?;
            target
                .update_in(cx, |pane, window, cx| {
                    pane.add_item(Box::new(clone.clone()), false, false, None, window, cx)
                })
                .ok()?;
            Some(clone)
        });
    }
    if let Some(source) = workspace.pane_for(&editor)
        && source != target
    {
        let index = target.read(cx).items_len();
        workspace::move_item(
            &source,
            &target,
            editor.entity_id(),
            index,
            false,
            window,
            cx,
        );
    }
    Task::ready(Some(editor))
}

/// The entry's selection, folds and first visible line on `editor` (`setPosition`, then
/// `restoreCurrentPosPreStep`; NppIO.cpp:2594-2603, ScintillaEditView.cpp:2244-2250).
fn restore_position(
    editor: &Entity<Editor>,
    buffer: &Entity<Buffer>,
    entry: &FileEntry,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let (start, end) = (entry.position.start_pos, entry.position.end_pos);
    editor.update_in(cx, |editor, window, cx| {
        let anchor = from_view(buffer, usize::try_from(start).unwrap_or(0), cx);
        let caret = from_view(buffer, usize::try_from(end).unwrap_or(0), cx);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([
                editor::MultiBufferOffset(anchor)..editor::MultiBufferOffset(caret)
            ])
        });
        fold_lines(editor, &entry.folds, window, cx);
        scroll_to_line(editor, entry.position.first_visible_line, window, cx);
    })
}

/// A document's folded header lines (`getHeaderLineState`, Notepad_plus.cpp:6654-6661) and its
/// first visible document line (`SCI_DOCLINEFROMVISIBLE`, ScintillaEditView.cpp:2210-2218), as
/// `session.xml` keeps them. A fold's header is the line its range starts on.
fn view_state(editor: &mut Editor, cx: &mut gpui::Context<Editor>) -> (Vec<u64>, i64) {
    use editor::display_map::DisplayRow;
    let top = editor.scroll_position(cx).y.max(0.).floor() as u32;
    let display = editor.display_snapshot(cx);
    let buffer = display.buffer_snapshot();
    let mut folds: Vec<u64> = display
        .folds_in_range(editor::MultiBufferOffset(0)..buffer.len())
        .map(|fold| u64::from(fold.range.start.to_point(buffer).row))
        .collect();
    folds.sort_unstable();
    folds.dedup();
    let line = editor::DisplayPoint::new(DisplayRow(top), 0)
        .to_point(&display)
        .row;
    (folds, i64::from(line))
}

/// Folds the folds that `lines` head (`setHeaderLineState`, Buffer.cpp): Zed's crease at each
/// line, as View › Unfold Level walks them (`commands/view.rs`). A line that heads none is
/// skipped.
fn fold_lines(
    editor: &mut Editor,
    lines: &[u64],
    window: &mut gpui::Window,
    cx: &mut gpui::Context<Editor>,
) {
    let display = editor.display_snapshot(cx);
    let max = display.buffer_snapshot().max_row();
    let creases: Vec<_> = lines
        .iter()
        .filter_map(|&line| u32::try_from(line).ok())
        .filter(|&line| line <= max.0)
        .filter_map(|line| {
            // `MultiBufferRow` is not re-exported by `editor`; its field is public.
            let mut row = max;
            row.0 = line;
            display.crease_for_buffer_row(row)
        })
        .collect();
    if !creases.is_empty() {
        editor.fold_creases(creases, false, window, cx);
    }
}

/// Puts the first visible document line `line` at the top (`restoreCurrentPosPreStep`,
/// ScintillaEditView.cpp:2244-2250).
fn scroll_to_line(
    editor: &mut Editor,
    line: i64,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<Editor>,
) {
    use editor::display_map::ToDisplayPoint as _;
    let Ok(line) = u32::try_from(line) else {
        return;
    };
    let display = editor.display_snapshot(cx);
    let max = display.buffer_snapshot().max_point();
    let point = text::Point::new(line.min(max.row), 0);
    let row = point.to_display_point(&display).row().0;
    let x = editor.scroll_position(cx).x;
    editor.set_scroll_position(gpui::point(x, f64::from(row)), window, cx);
}

/// SES-SNAP-1's payload bytes for `text` in `format`, only when restore gives `text` back from
/// them. A Unicode document's are its own bytes; `uniUTF8_NoBOM` is written as `uni8Bit`, a
/// straight copy (`Buffer.cpp:1303-1304`), which `doc::encode` already does. A code page
/// document's are its text as UTF-8 in its own line endings, its code page in `session.xml`'s
/// `encoding` (CFG-DEV-10): Notepad++ converts the payload into the code page
/// (`Buffer.cpp:1365-1380`), which turns a character the code page lacks into another.
fn payload_bytes(text: &str, format: &doc::Format) -> Result<Vec<u8>> {
    let bytes = match format.code_page {
        Some(_) => doc::encode(
            text,
            &doc::Format {
                mode: doc::UniMode::Utf8NoBom,
                code_page: None,
                ..format.clone()
            },
        )?,
        None => doc::encode(text, format)?,
    };
    match doc::decode(&bytes, payload_encoding(format.code_page)) {
        Ok((back, _)) if back == text => Ok(bytes),
        _ => Err(anyhow::anyhow!(
            "its payload would not read back as its text"
        )),
    }
}

/// The format a restored draft takes: the code page `page` of `session.xml`'s `encoding` (its
/// payload is UTF-8, CFG-DEV-10), the mode and EOL mode `recorded` (`tesseraFormat`,
/// CFG-DEV-12) or else the payload's own, `decoded`, and each break of `text` that is not the
/// EOL mode as an exception, its ending the payload's.
fn restored_format(
    text: &str,
    decoded: doc::Format,
    page: Option<npp_core::codepage::CodePage>,
    recorded: Option<PayloadFormat>,
) -> doc::Format {
    let mode = match (page, recorded) {
        (Some(_), _) => doc::UniMode::Utf8NoBom,
        (None, Some(recorded)) => recorded.mode,
        (None, None) => decoded.mode,
    };
    let eol = recorded.and_then(|recorded| recorded.eol).or(decoded.eol);
    let mut exceptions = decoded.exceptions.iter().peekable();
    let breaks: Vec<(usize, doc::Eol)> = text
        .match_indices('\n')
        .map(|(at, _)| {
            let ending = match exceptions.next_if(|&&(offset, _)| offset == at) {
                Some(&(_, ending)) => ending,
                None => decoded.eol.unwrap_or(doc::Eol::Unix),
            };
            (at, ending)
        })
        .collect();
    doc::Format {
        mode,
        code_page: page,
        eol,
        exceptions: breaks
            .into_iter()
            .filter(|&(_, ending)| Some(ending) != eol)
            .collect(),
    }
}

/// How restore reads a payload of a document whose `session.xml` entry names code page `page`.
fn payload_encoding(page: Option<npp_core::codepage::CodePage>) -> doc::Encoding {
    match page {
        Some(_) => doc::Encoding::Utf8,
        None => doc::Encoding::Undecided,
    }
}

/// A payload's name and bytes, when `written` names a file right inside the settings folder's
/// `backup` (session.md, payload loader: `Parameters.cpp:3575-3617` confines it there), read
/// through the run's `backup/` door. None when `written` names no payload of `backup/`; an error
/// when it does and the payload cannot be read.
fn payload_of(lifecycle: &Lifecycle, written: &str) -> Option<Result<(String, Vec<u8>)>> {
    let path = Path::new(written);
    if path.parent() != Some(lifecycle.root.path().join(BACKUP).as_path()) {
        return None;
    }
    let name = path.file_name()?.to_str()?.to_owned();
    Some(
        lifecycle
            .backup()
            .and_then(|backup| Ok(backup.read(Path::new(&name), PAYLOAD_LIMIT)?))
            .map(|bytes| (name, bytes)),
    )
}

/// The payloads of `backup/` that the session files `files` name. A session file that is there
/// but cannot be read or parsed could name any of them: None, every payload is kept.
fn named_payloads(lifecycle: &Lifecycle, files: &[PathBuf]) -> Option<HashSet<String>> {
    let folder = lifecycle.root.path().join(BACKUP);
    let mut named = HashSet::new();
    for path in files {
        let bytes = match lifecycle.root.read(path, SESSION_LIMIT) {
            Ok(bytes) => bytes,
            Err(error) if error.is_not_found() => continue,
            Err(_) => return None,
        };
        let file = SessionFile::parse(&bytes).ok()?;
        let views = [&file.session.main_view, &file.session.sub_view];
        for entry in views.into_iter().flat_map(|view| &view.files) {
            let path = Path::new(&entry.backup_file_path);
            if path.parent() == Some(folder.as_path())
                && let Some(name) = path.file_name().and_then(|name| name.to_str())
            {
                named.insert(name.to_owned());
            }
        }
    }
    Some(named)
}

/// `session.xml`'s backup (SES-EX-2).
fn session_backup() -> PathBuf {
    PathBuf::from(format!("{SESSION}{}", session::BACKUP_SUFFIX))
}

/// SES-WRITE-1 with SES-EX-2's step 1, then an atomic write, every step through the settings
/// door: a link at `session.xml` or its backup is refused, never written through. Unknown XML of
/// the session on disk is carried over (SES-WRITE-2).
fn write_session(root: &Root, session: Session) -> Result<()> {
    let path = Path::new(SESSION);
    let backup = session_backup();
    let primary = root.read(path, SESSION_LIMIT).ok();
    let kept = root.read(&backup, SESSION_LIMIT).ok();
    match session::before_write(primary.as_deref(), kept.as_deref()) {
        BeforeWrite::Nothing | BeforeWrite::OverwriteCorruptPrimary => {}
        BeforeWrite::BackUpPrimary => {
            root.write_private(&backup, primary.as_deref().unwrap_or_default())?
        }
        BeforeWrite::QuarantinePrimaryAndRestoreBackup => {
            let failed = PathBuf::from(format!("{SESSION}{}", session::FAILED_SUFFIX));
            root.rename(path, &failed)
                .context("quarantining session.xml")?;
            root.write_private(path, kept.as_deref().unwrap_or_default())?;
        }
        BeforeWrite::RestoreBackup => {
            root.write_private(path, kept.as_deref().unwrap_or_default())?
        }
    }
    let mut file = session::load(
        root.read(path, SESSION_LIMIT).ok().as_deref(),
        kept.as_deref(),
    )
    .ok()
    .flatten()
    .map_or_else(
        || SessionFile::from(Session::default()),
        |loaded| loaded.file,
    );
    file.session = session;
    let bytes = file.to_bytes().context("writing session.xml")?;
    root.write_private(path, &bytes)?;
    Ok(())
}

/// Writes a payload into `backup`, the run's held door (0700, MAC-REST-1), at 0600 and returns
/// its name: over its own payload, or the first time under a new name taken exclusively, so no
/// other document's payload is replaced (SES-EX-1).
fn write_payload(
    backup: &Root,
    existing: Option<String>,
    file_name: &str,
    bytes: &[u8],
) -> Result<String> {
    if let Some(name) = existing {
        backup.write_private(Path::new(&name), bytes)?;
        return Ok(name);
    }
    let now = local_time()?;
    let listing = backup.list_own()?;
    let mut taken: HashSet<String> = listing
        .files
        .iter()
        .chain(&listing.links)
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    loop {
        let name = payload_name(file_name, now, |name| taken.contains(name));
        match backup.seed_private(Path::new(&name), bytes)? {
            Seeded::Written => return Ok(name),
            // Something took the name meanwhile (a folder, another program's file): the next.
            Seeded::Kept => {
                taken.insert(name);
            }
        }
    }
}

/// `localtime(time(0))` (`Buffer.cpp:1328-1331`).
pub(crate) fn local_time() -> Result<LocalTime> {
    // SAFETY: `time` with a null pointer only returns the time.
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    local_time_at(now)
}

pub(crate) fn local_time_at(now: i64) -> Result<LocalTime> {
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
    use std::os::unix::fs::PermissionsExt as _;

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
        cx.update(|cx| init(settings_dir, false, cx));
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

        /// Waits for each file's tab, then orders the view's tabs as `order` (indexes into
        /// `paths`) with Move Tab Backward (`Pane::swap_item_left`), for an order other than
        /// the one the files were opened in (VIEW-OPEN-1 rule 5).
        fn tabs_in(&self, order: &[usize], cx: &mut TestAppContext) {
            let window = cx
                .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
                .expect("a window");
            let pane = window
                .read_with(cx, |multi, cx| {
                    multi.workspace().read(cx).active_pane().clone()
                })
                .expect("a pane");
            let tabs = |cx: &mut TestAppContext| -> Vec<PathBuf> {
                pane.read_with(cx, |pane, cx| {
                    pane.items()
                        .filter_map(|item| item.project_path(cx))
                        .filter_map(|path| self.project.read(cx).absolute_path(&path, cx))
                        .collect()
                })
            };
            for _ in 0..400 {
                cx.run_until_parked();
                if tabs(cx).len() == self.paths.len() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let wanted: Vec<PathBuf> = order.iter().map(|&i| self.paths[i].clone()).collect();
            for (to, path) in wanted.iter().enumerate() {
                let from =
                    (tabs(cx).iter().position(|tab| tab == path)).expect("a tab of the file");
                window
                    .update(cx, |_, window, cx| {
                        pane.update(cx, |pane, cx| {
                            pane.activate_item(from, false, false, window, cx);
                            for _ in to..from {
                                pane.swap_item_left(&workspace::pane::SwapItemLeft, window, cx);
                            }
                        })
                    })
                    .expect("the window");
            }
            cx.run_until_parked();
            assert_eq!(tabs(cx), wanted);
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

    /// VIEW-CLOSE-1 rule 3 in snapshot mode: No discards the draft, so its payload leaves
    /// `backup/` and `session.xml` with the close (ADR 0015 decision 1), before any timer, and
    /// the next launch does not bring the discarded text back.
    #[gpui::test]
    async fn closed_with_no_retires_its_payload(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        snapshots_on(cx);
        append(&rig.buffer(0, cx), "draft\n", cx);
        snap(cx).await;
        assert_eq!(rig.payloads().len(), 1);
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("window");
        let close = window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    crate::commands::close::close_active(workspace, window, cx)
                })
            })
            .expect("window");
        let (closed, asked) = answered(close, &["No"], cx);
        closed.expect("closed");
        assert_eq!(asked, [save_file(&rig.paths[0])]);
        for _ in 0..400 {
            cx.run_until_parked();
            if rig.payloads().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            cx.executor().advance_clock(Duration::from_millis(10));
        }
        assert!(rig.payloads().is_empty(), "{:?}", rig.payloads());
        let named = rig.session().main_view.files;
        assert!(
            named.iter().all(|entry| entry.backup_file_path.is_empty()),
            "{named:?}"
        );
        rig.relaunch(cx).await;
        let text = rig.text_of(&rig.paths[0], cx);
        assert!(
            text.as_ref()
                .is_none_or(|(text, dirty)| text == "one\n" && !dirty),
            "{text:?}"
        );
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

    /// Large-file mode: no snapshot (`FileManager::backupCurrentBuffer`, `Buffer.cpp:1290`).
    #[gpui::test]
    async fn a_large_document_takes_no_snapshot(cx: &mut TestAppContext) {
        let rig = rig(&[("big.txt", b"big\n"), ("small.txt", b"small\n")], cx).await;
        let documents = cx
            .update(|cx| crate::documents::global(cx))
            .expect("documents");
        documents.make_large(rig.buffer(0, cx).entity_id());
        append(&rig.buffer(0, cx), "more\n", cx);
        append(&rig.buffer(1, cx), "more\n", cx);
        snap(cx).await;
        let payloads = rig.payloads();
        assert_eq!(payloads.len(), 1, "{payloads:?}");
        let name = payloads[0].file_name().expect("name").to_string_lossy();
        assert!(name.starts_with("small.txt@"), "{name}");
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

    /// The settings door (03-editing.md): a `backup` folder or a `session.xml` that is a link to
    /// a place outside the settings folder is never written through, narrowed or replaced there;
    /// the snapshot fails instead, and quit then asks.
    #[gpui::test]
    async fn a_linked_backup_or_session_is_never_written_through(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        let outside = tempfile::tempdir().expect("outside");
        let outside = outside.path().canonicalize().expect("canonical");
        std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let outside_session = outside.join("session.xml");
        std::fs::write(&outside_session, b"OUTSIDE").expect("outside");
        std::fs::set_permissions(&outside_session, std::fs::Permissions::from_mode(0o644))
            .expect("chmod");
        let listing = |folder: &Path| -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(folder)
                .expect("list")
                .map(|entry| {
                    entry
                        .expect("entry")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            names.sort();
            names
        };
        let mode =
            |path: &Path| std::fs::metadata(path).expect("stat").permissions().mode() & 0o777;
        std::os::unix::fs::symlink(&outside, rig.backup()).expect("link");
        append(&rig.buffer(0, cx), "two\n", cx);
        let snapshotting = cx.update(snapshot);
        assert!(
            snapshotting.await.is_err(),
            "the linked backup folder is refused"
        );
        assert_eq!(
            listing(&outside),
            ["session.xml"],
            "no payload went outside"
        );
        assert_eq!(mode(&outside), 0o755, "the folder outside keeps its mode");

        // With a real backup folder the payload is written, and the linked session.xml refused.
        std::fs::remove_file(rig.backup()).expect("unlinked");
        std::os::unix::fs::symlink(&outside_session, rig.session_file()).expect("link");
        let snapshotting = cx.update(snapshot);
        assert!(
            snapshotting.await.is_err(),
            "the linked session.xml is refused"
        );
        assert_eq!(rig.payloads().len(), 1);
        assert_eq!(
            std::fs::read(&outside_session).expect("outside"),
            b"OUTSIDE"
        );
        assert_eq!(mode(&outside_session), 0o644);
        assert_eq!(listing(&outside), ["session.xml"]);
        assert!(
            std::fs::symlink_metadata(rig.session_file())
                .expect("still there")
                .file_type()
                .is_symlink()
        );
    }

    /// The backup folder is opened once a run and held: a folder put at `backup` mid-run, in
    /// place of the one the run opened, receives no payload; every later write, removal and
    /// listing stays in the folder the run holds.
    #[gpui::test]
    async fn a_backup_folder_swapped_mid_run_receives_nothing(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n"), ("b.txt", b"b\n")], cx).await;
        append(&rig.buffer(0, cx), "two\n", cx);
        snap(cx).await;
        let held = rig.backup().with_file_name("backup.held");
        std::fs::rename(rig.backup(), &held).expect("moved");
        std::fs::create_dir(rig.backup()).expect("replacement");
        append(&rig.buffer(0, cx), "three\n", cx);
        append(&rig.buffer(1, cx), "c\n", cx);
        snap(cx).await;
        assert!(
            rig.payloads().is_empty(),
            "the replacement got {:?}",
            rig.payloads()
        );
        let mut texts: Vec<Vec<u8>> = std::fs::read_dir(&held)
            .expect("held")
            .map(|entry| std::fs::read(entry.expect("entry").path()).expect("payload"))
            .collect();
        texts.sort();
        assert_eq!(texts, [b"b\nc\n".to_vec(), b"one\ntwo\nthree\n".to_vec()]);
    }

    /// `session.xml` and `backup/` are reached only through the settings door: the module makes
    /// no file call of its own (a user's session file goes through `safe_save`'s bound writer).
    #[test]
    fn sessions_and_snapshots_reach_disk_only_through_the_door() {
        let source = include_str!("lifecycle.rs");
        let (code, _) = source
            .split_once("\n#[cfg(test)]\nmod tests {")
            .expect("production section before mod tests");
        assert!(
            code.contains("fn write_session("),
            "must scan all production code, not stop at inline #[cfg(test)] helpers"
        );
        for call in [
            "std::fs",
            "fs::File",
            "OpenOptions",
            "DirBuilder",
            "set_permissions",
            "::fs::Fs",
            "write_atomically",
        ] {
            assert!(!code.contains(call), "lifecycle.rs calls {call}");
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

    /// A preference changed as the Preferences dialog would.
    fn prefer(entry: &str, attr: Option<&str>, raw: &str, cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>()
                .change(entry, attr, raw)
        });
    }

    fn snapshots_on(cx: &mut TestAppContext) {
        prefer("Backup", Some("isSnapshotMode"), "yes", cx);
    }

    /// Runs `task` to its end, failing if a question comes up meanwhile.
    fn unasked<T: 'static>(task: Task<T>, cx: &mut TestAppContext) -> T {
        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        let into = done.clone();
        cx.spawn(async move |_| *into.borrow_mut() = Some(task.await))
            .detach();
        for _ in 0..400 {
            cx.run_until_parked();
            assert!(!cx.has_pending_prompt(), "a question was asked");
            if let Some(value) = done.borrow_mut().take() {
                return value;
            }
            std::thread::sleep(Duration::from_millis(10));
            // The test clock moves only when told: a wait on a timer (a reload's end, a
            // snapshot still writing) needs it.
            cx.executor().advance_clock(Duration::from_millis(10));
        }
        panic!("never finished");
    }

    impl Rig {
        /// A file in the rig's folder that no window opens.
        fn seed(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.paths[0].parent().expect("folder").join(name);
            std::fs::write(&path, bytes).expect("seed");
            path
        }

        fn session_file(&self) -> PathBuf {
            self.settings.path().join("session.xml")
        }

        fn text_of(&self, path: &Path, cx: &mut TestAppContext) -> Option<(String, bool)> {
            cx.update(|cx| {
                open_buffers(cx).into_iter().find_map(|buffer| {
                    let read = buffer.read(cx);
                    let local = read.file().and_then(|file| file.as_local())?;
                    (local.abs_path(cx) == path).then(|| (read.text(), read.has_unsaved_edits()))
                })
            })
        }
    }

    impl Rig {
        /// The next launch: a fresh lifecycle over the same settings folder restores the last
        /// session into a new, empty window, and every window before goes without a question,
        /// as a crash or an agreed quit leaves them.
        async fn relaunch(&self, cx: &mut TestAppContext) {
            let before = cx.update(|cx| cx.windows());
            let settings = self.settings.path().canonicalize().expect("canonical");
            cx.update(|cx| init(settings, false, cx));
            let app_state = cx.update(|cx| workspace::AppState::global(cx));
            cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
                .await
                .expect("window");
            for window in before {
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            }
            cx.run_until_parked();
            unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        }

        /// Sets document `index` to code page `number`, as Encoding > Character sets does, and
        /// waits for its reload.
        fn set_code_page(&self, index: usize, number: u32, cx: &mut TestAppContext) {
            let buffer = self.buffer(index, cx);
            let page = npp_core::codepage::CodePage::new(number).expect("a code page");
            let window = cx
                .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
                .expect("window");
            window
                .update(cx, |multi, window, cx| {
                    multi.workspace().update(cx, |workspace, cx| {
                        crate::documents::run_encoding(
                            workspace,
                            buffer.clone(),
                            crate::documents::EncodingCommand::CharacterSet(page),
                            window,
                            cx,
                        )
                    })
                })
                .expect("window");
            for _ in 0..400 {
                cx.run_until_parked();
                let done = cx.update(|cx| {
                    crate::documents::global(cx)
                        .is_some_and(|documents| !documents.reinterpreting(buffer.entity_id()))
                });
                if done {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the reload never ended");
        }

        /// The code page of the document showing `path`.
        fn code_page_of(&self, path: &Path, cx: &mut TestAppContext) -> Option<u32> {
            cx.update(|cx| {
                let documents = crate::documents::global(cx)?;
                let buffer = open_buffers(cx).into_iter().find(|buffer| {
                    buffer
                        .read(cx)
                        .file()
                        .and_then(|file| file.as_local())
                        .is_some_and(|file| file.abs_path(cx) == path)
                })?;
                let (format, _) = documents.format_of(&buffer, cx)?;
                Some(format?.code_page?.number())
            })
        }
    }

    /// A document whose payload would not give its text back is never trusted to one: quit asks
    /// about it (`NppIO.cpp:1241`), and Cancel keeps the app. A leading U+FEFF in a UTF-8
    /// document without a BOM would read back as a BOM, and the character would be gone.
    #[gpui::test]
    async fn quit_asks_about_a_document_its_payload_would_not_give_back(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        rig.buffer(0, cx).update(cx, |buffer, cx| {
            buffer.edit([(0..0, "\u{FEFF}")], None, cx);
        });
        let quitting = cx.update(quit);
        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        let into = done.clone();
        cx.spawn(async move |_| *into.borrow_mut() = Some(quitting.await))
            .detach();
        let mut asked = false;
        for _ in 0..400 {
            cx.run_until_parked();
            if cx.has_pending_prompt() {
                asked = true;
                cx.simulate_prompt_answer("Cancel");
            }
            if done.borrow().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(asked, "the document was asked about");
        assert_eq!(
            done.borrow_mut().take(),
            Some(false),
            "Cancel keeps the app"
        );
        assert!(rig.payloads().is_empty(), "{:?}", rig.payloads());
    }

    /// CFG-DEV-10: a code page document's payload holds its text as UTF-8, its code page in
    /// `session.xml`'s `encoding`, so "€✓" in a cp1252 document quits unasked with both, and the
    /// next launch restores both, unsaved, in cp1252. Notepad++ writes the payload in the code
    /// page (`Buffer.cpp:1365-1380`), where "✓" becomes "?".
    #[gpui::test]
    async fn a_code_page_document_snapshots_and_restores_every_character(cx: &mut TestAppContext) {
        // 0x80 is "€" in cp1252; "✓" is not in it.
        let rig = rig(&[("a.txt", b"\x80\r\n")], cx).await;
        snapshots_on(cx);
        rig.set_code_page(0, 1252, cx);
        let path = rig.paths[0].clone();
        assert_eq!(rig.text_of(&path, cx), Some(("€\n".into(), false)));
        append(&rig.buffer(0, cx), "✓", cx);
        assert!(unasked(cx.update(quit), cx), "the app may quit");
        let session = rig.session();
        let entry = &session.main_view.files[0];
        assert_eq!(entry.encoding, 1252);
        assert_eq!(
            std::fs::read(&entry.backup_file_path).expect("payload"),
            "€\r\n✓".as_bytes(),
            "the payload is the text in UTF-8, in its line endings"
        );
        assert_eq!(std::fs::read(&path).expect("a"), b"\x80\r\n");

        rig.relaunch(cx).await;
        assert_eq!(rig.text_of(&path, cx), Some(("€\n✓".into(), true)));
        assert_eq!(rig.code_page_of(&path, cx), Some(1252));
    }

    /// Every document with no file and its untitled title, text and dirty state.
    fn untitled_documents(cx: &mut TestAppContext) -> Vec<(String, String, bool)> {
        cx.update(|cx| {
            let documents = crate::documents::global(cx).expect("documents");
            let mut found: Vec<_> = open_buffers(cx)
                .into_iter()
                .filter_map(|buffer| {
                    let title = documents.untitled_title(&buffer)?;
                    let read = buffer.read(cx);
                    Some((title, read.text(), read.has_unsaved_edits()))
                })
                .collect();
            found.sort();
            found
        })
    }

    /// Two windows editing one file keep two payloads (SES-EX-1), and both drafts come back:
    /// the first into the file's document, each other one as its own untitled document named
    /// after the file with " (recovered N)", so no draft is lost. Notepad++ has one window, so
    /// one document per file (`loadSession`, NppIO.cpp:2494-2850).
    #[gpui::test]
    async fn two_drafts_of_one_file_both_come_back(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        snapshots_on(cx);
        let path = rig.paths[0].clone();
        let app_state = cx.update(|cx| workspace::AppState::global(cx));
        cx.update(|cx| crate::open_in_new_window(vec![path.clone()], app_state, cx))
            .await
            .expect("window");
        let drafts = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                open_buffers(cx)
                    .into_iter()
                    .filter(|buffer| {
                        buffer
                            .read(cx)
                            .file()
                            .and_then(|file| file.as_local())
                            .is_some_and(|file| file.abs_path(cx) == path)
                    })
                    .collect::<Vec<_>>()
            })
        };
        let mut buffers = Vec::new();
        for _ in 0..400 {
            cx.run_until_parked();
            buffers = drafts(cx);
            if buffers.len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            buffers.len(),
            2,
            "each window has its own document of a.txt"
        );
        append(&buffers[0], "first\n", cx);
        append(&buffers[1], "second\n", cx);
        assert!(unasked(cx.update(quit), cx), "the app may quit");
        assert_eq!(rig.payloads().len(), 2, "{:?}", rig.payloads());

        rig.relaunch(cx).await;
        let mut texts = vec![rig.text_of(&path, cx).expect("the file is open").0];
        let untitled = untitled_documents(cx);
        assert_eq!(untitled.len(), 1, "{untitled:?}");
        assert_eq!(untitled[0].0, "a.txt (recovered 1)");
        assert!(untitled[0].2, "the recovered draft is unsaved");
        texts.push(untitled[0].1.clone());
        texts.sort();
        assert_eq!(texts, ["one\nfirst\n", "one\nsecond\n"]);
        assert_eq!(rig.text_of(&path, cx).map(|(_, dirty)| dirty), Some(true));
        assert_eq!(std::fs::read(&path).expect("a"), b"one\n");
    }

    /// What another program, or the user, does once quit has read every payload back. It
    /// returns whether to act again at the next readback.
    type Act = Box<dyn FnMut(&mut App) -> bool>;

    thread_local! {
        static AFTER_READBACK: std::cell::RefCell<Option<Act>> = std::cell::RefCell::new(None);
    }

    /// The seam in [`quit`] between the readback and the session's write.
    pub(super) fn after_readback(cx: &mut App) {
        if let Some(mut act) = AFTER_READBACK.with(|slot| slot.borrow_mut().take())
            && act(cx)
        {
            AFTER_READBACK.with(|slot| *slot.borrow_mut() = Some(act));
        }
    }

    /// VIEW-QUIT-1 in snapshot mode: an edit that lands after quit read the payloads back, while
    /// the session is written, is not left behind. Quit writes that document's payload again
    /// before it agrees, so the next launch has the edit.
    #[gpui::test]
    async fn an_edit_during_the_quit_is_in_its_payload(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        snapshots_on(cx);
        let buffer = rig.buffer(0, cx);
        append(&buffer, "two\n", cx);
        let late = buffer.clone();
        AFTER_READBACK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |cx: &mut App| {
                late.update(cx, |buffer, cx| {
                    let end = buffer.len();
                    buffer.edit([(end..end, "late\n")], None, cx);
                });
                false
            }))
        });
        assert!(unasked(cx.update(quit), cx), "the app may quit");
        assert!(
            AFTER_READBACK.with(|slot| slot.borrow().is_none()),
            "the edit landed"
        );
        let session = rig.session();
        assert_eq!(
            std::fs::read(&session.main_view.files[0].backup_file_path).expect("payload"),
            b"one\ntwo\nlate\n"
        );
    }

    /// Edits that keep landing while quit writes never let it agree unasked: after three rounds
    /// (03-editing.md, VIEW-QUIT-1) it asks, and Cancel keeps the app.
    #[gpui::test]
    async fn edits_that_keep_landing_during_the_quit_are_asked_about(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        snapshots_on(cx);
        let buffer = rig.buffer(0, cx);
        append(&buffer, "two\n", cx);
        let late = buffer.clone();
        let rounds = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = rounds.clone();
        AFTER_READBACK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |cx: &mut App| {
                counted.set(counted.get() + 1);
                late.update(cx, |buffer, cx| {
                    let end = buffer.len();
                    buffer.edit([(end..end, "x")], None, cx);
                });
                true
            }))
        });
        let quitting = cx.update(quit);
        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        let into = done.clone();
        cx.spawn(async move |_| *into.borrow_mut() = Some(quitting.await))
            .detach();
        let mut asked = false;
        for _ in 0..400 {
            cx.run_until_parked();
            if cx.has_pending_prompt() {
                asked = true;
                cx.simulate_prompt_answer("Cancel");
            }
            if done.borrow().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            cx.executor().advance_clock(Duration::from_millis(10));
        }
        AFTER_READBACK.with(|slot| slot.borrow_mut().take());
        assert_eq!(rounds.get(), 3, "three rounds, then quit asks");
        assert!(asked, "the document was asked about");
        assert_eq!(
            done.borrow_mut().take(),
            Some(false),
            "Cancel keeps the app"
        );
    }

    /// The open document of `path`.
    fn buffer_at(path: &Path, cx: &mut TestAppContext) -> Entity<Buffer> {
        cx.update(|cx| {
            open_buffers(cx).into_iter().find(|buffer| {
                buffer
                    .read(cx)
                    .file()
                    .and_then(|file| file.as_local())
                    .is_some_and(|file| file.abs_path(cx) == path)
            })
        })
        .expect("a document of that file")
    }

    /// SES-EX-2 on disk, through the real launch, snapshot and quit: a corrupt `session.xml`
    /// beside a readable backup restores the backup's session at launch; the quit's write
    /// quarantines the corrupt file as `.fail2Load`, puts the backup back first and keeps its
    /// unknown XML (SES-WRITE-2); the next launch restores the edit from its payload. With the
    /// primary gone after a quarantine (an interrupted recovery), the backup is still restored.
    #[gpui::test]
    async fn a_corrupt_session_recovers_from_its_backup_through_quit_and_launch(
        cx: &mut TestAppContext,
    ) {
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        let a = rig.seed("a.txt", b"one\n");
        let corrupt: &[u8] = b"<NotepadPlus><Session>";
        let backup = rig
            .settings
            .path()
            .join(format!("session.xml{}", session::BACKUP_SUFFIX));
        let good = format!(
            "<NotepadPlus><Session activeView=\"0\"><mainView activeIndex=\"0\"><File filename=\"{}\" /></mainView><subView activeIndex=\"0\" /></Session><Future keep=\"1\" /></NotepadPlus>",
            a.display()
        );
        std::fs::write(rig.session_file(), corrupt).expect("corrupt");
        std::fs::write(&backup, &good).expect("backup");

        unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        assert_eq!(rig.text_of(&a, cx), Some(("one\n".into(), false)));
        append(&buffer_at(&a, cx), "two\n", cx);
        assert!(unasked(cx.update(quit), cx), "the app may quit");
        let failed = rig
            .settings
            .path()
            .join(format!("session.xml{}", session::FAILED_SUFFIX));
        assert_eq!(std::fs::read(&failed).expect("quarantined"), corrupt);
        let written = std::fs::read_to_string(rig.session_file()).expect("session.xml");
        assert!(written.contains("<Future keep=\"1\""), "{written}");
        let session = rig.session();
        let entry = session
            .main_view
            .files
            .iter()
            .find(|entry| entry.file_name == a.to_string_lossy())
            .expect("a.txt's entry");
        assert_eq!(
            std::fs::read(&entry.backup_file_path).expect("payload"),
            b"one\ntwo\n"
        );

        rig.relaunch(cx).await;
        assert_eq!(rig.text_of(&a, cx), Some(("one\ntwo\n".into(), true)));

        // Interrupted after the quarantine: no primary, the backup alone.
        std::fs::remove_file(rig.session_file()).expect("primary gone");
        std::fs::write(&backup, &good).expect("backup");
        rig.relaunch(cx).await;
        assert_eq!(rig.text_of(&a, cx), Some(("one\n".into(), false)));
        assert!(unasked(cx.update(quit), cx));
        let restored = std::fs::read_to_string(rig.session_file()).expect("session.xml again");
        assert!(restored.contains("<Future keep=\"1\""), "{restored}");
    }

    /// CFG-DEV-6: with the default preferences the timer's moment writes nothing; once the
    /// config turns snapshots on, it writes the payload (`Notepad_plus.cpp:8986-8999`).
    #[gpui::test]
    async fn snapshots_are_off_by_default(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        append(&rig.buffer(0, cx), "two\n", cx);
        cx.update(moment).await.expect("moment");
        assert!(rig.payloads().is_empty(), "{:?}", rig.payloads());
        assert!(!rig.session_file().exists());
        snapshots_on(cx);
        cx.update(moment).await.expect("moment");
        assert_eq!(rig.payloads().len(), 1);
    }

    /// VIEW-QUIT-1 in snapshot mode (`NppBigSwitch.cpp:2946-2953`, `fileCloseAll(false, true)`):
    /// quit asks nothing, every dirty document's text is in its payload, the session names it, and
    /// no file on disk changes.
    #[gpui::test]
    async fn quit_in_snapshot_mode_asks_nothing_and_keeps_every_text(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n"), ("b.txt", b"b\n")], cx).await;
        snapshots_on(cx);
        append(&rig.buffer(0, cx), "two\n", cx);
        append(&rig.buffer(1, cx), "c\n", cx);
        let quitting = cx.update(quit);
        assert!(unasked(quitting, cx), "the app may quit");
        let session = rig.session();
        assert_eq!(session.main_view.files.len(), 2);
        for (index, expected) in [(0, &b"one\ntwo\n"[..]), (1, &b"b\nc\n"[..])] {
            let path = rig.paths[index].to_string_lossy().into_owned();
            let entry = session
                .main_view
                .files
                .iter()
                .find(|entry| entry.file_name == path)
                .expect("an entry");
            assert_eq!(
                std::fs::read(&entry.backup_file_path).expect("payload"),
                expected
            );
        }
        assert_eq!(std::fs::read(&rig.paths[0]).expect("a"), b"one\n");
        assert_eq!(std::fs::read(&rig.paths[1]).expect("b"), b"b\n");
    }

    /// A payload that cannot be written is never trusted: quit asks Notepad++'s question
    /// (`NppIO.cpp:1241`), and Cancel keeps the app.
    #[gpui::test]
    async fn quit_with_a_payload_it_cannot_write_asks(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        snapshots_on(cx);
        // `backup` is a file, so no payload can be made in it.
        std::fs::write(rig.backup(), b"not a folder").expect("block");
        append(&rig.buffer(0, cx), "two\n", cx);
        let quitting = cx.update(quit);
        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        let into = done.clone();
        cx.spawn(async move |_| *into.borrow_mut() = Some(quitting.await))
            .detach();
        let mut asked = false;
        for _ in 0..400 {
            cx.run_until_parked();
            if cx.has_pending_prompt() {
                asked = true;
                cx.simulate_prompt_answer("Cancel");
            }
            if done.borrow().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(asked, "the unsaved document was asked about");
        assert_eq!(
            done.borrow_mut().take(),
            Some(false),
            "Cancel keeps the app"
        );
    }

    /// `NoBackupDoSaveFile`'s question (`NppIO.cpp:1237-1243`) about `path`.
    fn no_backup(path: &Path) -> String {
        format!(
            "Your backup file cannot be found (deleted from outside).\nSave it otherwise your data \
             will be lost\nDo you want to save file \"{}\" ?",
            path.display()
        )
    }

    /// Snapshot mode with payloads quit cannot trust: `fileCloseAll(false, true)` asks
    /// `NoBackupDoSaveFile` about each unsaved document, with Yes, No and Cancel only, never Yes
    /// to all or No to all (`MB_YESNOCANCEL`, `NppIO.cpp:1229-1254`), and never Zed's question.
    /// Cancel keeps the app; Yes saves (`fileSave`, `:1246-1249`), No leaves the file, and the
    /// app quits with nothing more asked. The questions follow the tabs, here b's first.
    #[gpui::test]
    async fn quit_without_trusted_payloads_asks_no_backup_do_save_file(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n"), ("b.txt", b"b\n")], cx).await;
        rig.tabs_in(&[1, 0], cx);
        snapshots_on(cx);
        // `backup` is a file, so no payload can be made in it.
        std::fs::write(rig.backup(), b"not a folder").expect("block");
        append(&rig.buffer(0, cx), "x\n", cx);
        append(&rig.buffer(1, cx), "y\n", cx);

        let quitting = cx.update(quit);
        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        let into = done.clone();
        cx.spawn(async move |_| *into.borrow_mut() = Some(quitting.await))
            .detach();
        for _ in 0..400 {
            cx.run_until_parked();
            if cx.has_pending_prompt() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            cx.executor().advance_clock(Duration::from_millis(10));
        }
        assert_eq!(
            cx.pending_prompt().map(|(message, _)| message),
            Some(no_backup(&rig.paths[1]))
        );
        let offered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cx.simulate_prompt_answer("Yes to all")
        }))
        .is_ok();
        assert!(!offered, "Yes, No and Cancel only");
        // The question left unanswered is Cancel.
        for _ in 0..400 {
            cx.run_until_parked();
            assert!(!cx.has_pending_prompt(), "Cancel asks no more");
            if done.borrow().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            done.borrow_mut().take(),
            Some(false),
            "Cancel keeps the app"
        );
        assert_eq!(rig.buffer(0, cx).read_with(cx, |b, _| b.text()), "a\nx\n");
        assert_eq!(rig.buffer(1, cx).read_with(cx, |b, _| b.text()), "b\ny\n");

        let (quits, asked) = answered(cx.update(quit), &["Yes", "No"], cx);
        assert!(quits, "the app may quit");
        assert_eq!(asked, [no_backup(&rig.paths[1]), no_backup(&rig.paths[0])]);
        assert_eq!(
            std::fs::read(&rig.paths[1]).expect("b"),
            b"b\ny\n",
            "Yes saves"
        );
        assert_eq!(
            std::fs::read(&rig.paths[0]).expect("a"),
            b"a\n",
            "No leaves the file"
        );
    }

    /// VIEW-QUIT-1 step 4 (`NppBigSwitch.cpp:3040-3041`): with *Remember current session* on,
    /// quit writes the session; with it off, none.
    #[gpui::test]
    async fn quit_writes_the_session_only_when_remembered(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        assert!(unasked(cx.update(quit), cx));
        let session = rig.session();
        assert_eq!(session.main_view.files.len(), 1);
        assert_eq!(
            session.main_view.files[0].file_name,
            rig.paths[0].to_string_lossy()
        );
        assert_eq!(session.main_view.files[0].backup_file_path, "");
        std::fs::remove_file(rig.session_file()).expect("removed");
        prefer("RememberLastSession", None, "no", cx);
        assert!(unasked(cx.update(quit), cx));
        assert!(!rig.session_file().exists());
    }

    /// Runs `task` to its end, answering each question with the next of `answers`; returns its
    /// result and each question's text. A question past the answers fails the test.
    fn answered<T: 'static>(
        task: Task<T>,
        answers: &[&str],
        cx: &mut TestAppContext,
    ) -> (T, Vec<String>) {
        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        let into = done.clone();
        cx.spawn(async move |_| *into.borrow_mut() = Some(task.await))
            .detach();
        let mut asked = Vec::new();
        for _ in 0..400 {
            cx.run_until_parked();
            if let Some((message, _)) = cx.pending_prompt() {
                let answer = answers
                    .get(asked.len())
                    .unwrap_or_else(|| panic!("asked once more: {message}; before: {asked:?}"));
                asked.push(message);
                cx.simulate_prompt_answer(answer);
                continue;
            }
            if let Some(value) = done.borrow_mut().take() {
                return (value, asked);
            }
            std::thread::sleep(Duration::from_millis(10));
            cx.executor().advance_clock(Duration::from_millis(10));
        }
        panic!("never finished; asked {asked:?}");
    }

    /// `doSaveOrNot`'s question about `path` (`Notepad_plus.cpp:2585-2629`).
    fn save_file(path: &Path) -> String {
        format!("Save file \"{}\" ?", path.display())
    }

    /// VIEW-QUIT-1 out of snapshot mode: quit is `fileCloseAll(false, false)`
    /// (`NppBigSwitch.cpp:2964`, `NppIO.cpp:1204-1400`), which asks `Save file "<path>" ?` about
    /// each unsaved document, with Yes to all and No to all while more than one is unsaved, never
    /// Zed's question. Cancel stops the quit (`:1264`): every text stays, no file changes and no
    /// session is written (`NppBigSwitch.cpp:2972-2989`). No to all quits with nothing saved, and
    /// Zed's question after it asks nothing; the session, collected before the questions
    /// (`:2955`), names both files. The first question is the first tab's, here b's.
    #[gpui::test]
    async fn quit_asks_notepad_s_question_about_every_unsaved_document(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n"), ("b.txt", b"b\n")], cx).await;
        rig.tabs_in(&[1, 0], cx);
        append(&rig.buffer(0, cx), "x\n", cx);
        append(&rig.buffer(1, cx), "y\n", cx);
        let first = [save_file(&rig.paths[1])];

        let (quits, asked) = answered(cx.update(quit), &["Cancel"], cx);
        assert!(!quits, "Cancel keeps the app");
        assert_eq!(asked, first);
        assert_eq!(rig.buffer(0, cx).read_with(cx, |b, _| b.text()), "a\nx\n");
        assert_eq!(rig.buffer(1, cx).read_with(cx, |b, _| b.text()), "b\ny\n");
        assert!(
            !rig.session_file().exists(),
            "a cancelled quit writes no session"
        );

        let (quits, asked) = answered(cx.update(quit), &["No to all"], cx);
        assert!(quits, "No to all quits");
        assert_eq!(asked, first, "No to all asks no more");
        assert_eq!(std::fs::read(&rig.paths[0]).expect("a"), b"a\n");
        assert_eq!(std::fs::read(&rig.paths[1]).expect("b"), b"b\n");
        let named: Vec<_> = (rig.session().main_view.files.iter())
            .map(|entry| entry.file_name.clone())
            .collect();
        for path in &rig.paths {
            assert!(
                named.contains(&path.to_string_lossy().into_owned()),
                "{named:?}"
            );
        }
    }

    /// Yes saves the document it asks about and No leaves the other unsaved, then the app quits
    /// (`NppIO.cpp:1259-1266`). The second question counts the unsaved documents again
    /// (`getNbDirtyBuffers`, `:1270`): one is left, so it is the plain Yes, No and Cancel. The
    /// questions follow the tabs (`NppIO.cpp:1215-1217`), here b's first.
    #[gpui::test]
    async fn quit_yes_saves_and_no_leaves_the_file(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n"), ("b.txt", b"b\n")], cx).await;
        rig.tabs_in(&[1, 0], cx);
        append(&rig.buffer(0, cx), "x\n", cx);
        append(&rig.buffer(1, cx), "y\n", cx);
        let (quits, asked) = answered(cx.update(quit), &["Yes", "No"], cx);
        assert!(quits, "the app may quit");
        assert_eq!(asked, [save_file(&rig.paths[1]), save_file(&rig.paths[0])]);
        assert_eq!(
            std::fs::read(&rig.paths[1]).expect("saved"),
            b"b\ny\n",
            "Yes saves"
        );
        assert_eq!(
            std::fs::read(&rig.paths[0]).expect("left"),
            b"a\n",
            "No leaves the file"
        );
    }

    /// A new untitled document holding `text`, in the first window.
    async fn draft(text: &str, cx: &mut TestAppContext) -> Entity<Buffer> {
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a window");
        let before = cx.update(|cx| open_buffers(cx));
        window
            .update(cx, |multi, window, cx| {
                multi.workspace().clone().update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &workspace::NewFile, window, cx)
                })
            })
            .expect("the window");
        let mut opened = None;
        wait_until(cx, |cx| {
            opened = cx.update(|cx| {
                open_buffers(cx)
                    .into_iter()
                    .find(|buffer| !before.contains(buffer))
            });
            opened.is_some()
        });
        let buffer = opened.expect("a new document");
        append(&buffer, text, cx);
        cx.run_until_parked();
        buffer
    }

    /// Where quit saves untitled documents, as `main` sets it at launch.
    fn untitled_folder(folder: PathBuf, cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(crate::quit_saves::DocumentsFolder(folder)));
    }

    /// MAC-QUIT-1: quit asks nothing about untitled documents with text and saves each as a new
    /// file in the default folder, made when missing, before the session is collected, so the
    /// session names the files. A name already there gets the time and its file stays as it was.
    /// A document with a file of its own is still asked about.
    #[gpui::test]
    async fn quit_saves_untitled_documents_in_the_default_folder(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        let folder = rig.paths[0].with_file_name("made").join("Tessera");
        untitled_folder(folder.clone(), cx);
        append(&rig.buffer(0, cx), "x\n", cx);
        draft("first \u{e9}\n", cx).await;
        let named = draft("print(1)\n", cx).await;
        cx.update(|cx| {
            let documents = crate::documents::global(cx).expect("documents");
            documents.rename_tab(named.entity_id(), "../script.py");
        });

        let (quits, asked) = answered(cx.update(quit), &["No"], cx);
        assert!(quits);
        assert_eq!(asked, [save_file(&rig.paths[0])], "only the named file");
        let first = folder.join("new 1.txt");
        let script = folder.join("script.py");
        assert_eq!(
            std::fs::read(&first).expect("saved"),
            "first \u{e9}\n".as_bytes()
        );
        assert_eq!(std::fs::read(&script).expect("saved"), b"print(1)\n");
        let session: Vec<_> = (rig.session().main_view.files.iter())
            .map(|entry| PathBuf::from(&entry.file_name))
            .collect();
        assert_eq!(session, [rig.paths[0].clone(), first.clone(), script]);

        let same_name = draft("second\n", cx).await;
        cx.update(|cx| {
            let documents = crate::documents::global(cx).expect("documents");
            documents.rename_tab(same_name.entity_id(), "new 1");
        });
        let (quits, asked) = answered(cx.update(quit), &[], cx);
        assert!(quits && asked.is_empty(), "{asked:?}");
        assert_eq!(
            std::fs::read(&first).expect("kept"),
            "first \u{e9}\n".as_bytes()
        );
        let dated: Vec<_> = std::fs::read_dir(&folder)
            .expect("folder")
            .map(|entry| entry.expect("entry").path())
            .filter(|path| {
                let name = path.file_name().expect("a name").to_string_lossy();
                name.starts_with("new 1@") && name.ends_with(".txt")
            })
            .collect();
        assert_eq!(dated.len(), 1, "{dated:?}");
        assert_eq!(std::fs::read(&dated[0]).expect("saved"), b"second\n");
    }

    /// An untitled document quit cannot save, here in a folder that refuses new files, is asked
    /// about as before, and Cancel keeps the app and the text.
    #[gpui::test]
    async fn quit_asks_about_an_untitled_document_it_cannot_save(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        let locked = rig.paths[0].with_file_name("locked");
        std::fs::create_dir(&locked).expect("folder");
        let mode = |mode| std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&locked, mode(0o500)).expect("locked");
        untitled_folder(locked.clone(), cx);
        let buffer = draft("kept\n", cx).await;

        let (quits, asked) = answered(cx.update(quit), &["Cancel"], cx);
        std::fs::set_permissions(&locked, mode(0o700)).expect("unlocked");
        assert!(!quits, "Cancel keeps the app");
        assert_eq!(asked, [save_file(Path::new("new 1"))]);
        assert!(buffer.read_with(cx, |buffer, _| {
            buffer.text() == "kept\n" && buffer.has_unsaved_edits() && buffer.file().is_none()
        }));
        assert_eq!(std::fs::read_dir(&locked).expect("folder").count(), 0);

        let (quits, asked) = answered(cx.update(quit), &[], cx);
        assert!(quits && asked.is_empty(), "{asked:?}");
        assert_eq!(
            std::fs::read(locked.join("new 1.txt")).expect("saved"),
            b"kept\n"
        );
    }

    /// Preferences › Default Directory's own folder is the default folder while it is chosen, and
    /// with the setting off quit asks about untitled documents as Notepad++ does.
    #[gpui::test]
    async fn quit_saves_untitled_documents_as_the_preferences_say(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        let chosen = rig.paths[0].with_file_name("chosen");
        std::fs::create_dir(&chosen).expect("folder");
        let unused = rig.paths[0].with_file_name("unused");
        untitled_folder(unused.clone(), cx);
        let path = chosen.to_string_lossy();
        prefer("openSaveDir", Some("defaultDirPath"), &path, cx);
        prefer("openSaveDir", Some("value"), "2", cx);
        let setting = crate::tessera_defaults::SAVE_UNTITLED_AT_QUIT;
        cx.update(|cx| setting.set(false, cx));
        draft("text\n", cx).await;
        let (quits, asked) = answered(cx.update(quit), &["Cancel"], cx);
        assert!(!quits);
        assert_eq!(asked, [save_file(Path::new("new 1"))]);

        cx.update(|cx| setting.set(true, cx));
        let (quits, asked) = answered(cx.update(quit), &[], cx);
        assert!(quits && asked.is_empty(), "{asked:?}");
        assert_eq!(
            std::fs::read(chosen.join("new 1.txt")).expect("saved"),
            b"text\n"
        );
        assert!(!unused.exists());
    }

    /// The settings folder is never the default folder, even through a link: quit writes
    /// `session.xml` there over a document saved under that name.
    #[gpui::test]
    async fn quit_never_saves_a_document_among_the_settings(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        let documents = rig.paths[0].with_file_name("documents");
        untitled_folder(documents.clone(), cx);
        let link = rig.paths[0].with_file_name("link");
        std::os::unix::fs::symlink(rig.settings.path(), &link).expect("link");
        prefer(
            "openSaveDir",
            Some("defaultDirPath"),
            &link.to_string_lossy(),
            cx,
        );
        prefer("openSaveDir", Some("value"), "2", cx);
        let buffer = draft("mine\n", cx).await;
        cx.update(|cx| {
            let documents = crate::documents::global(cx).expect("documents");
            documents.rename_tab(buffer.entity_id(), "session.xml");
        });
        let (quits, asked) = answered(cx.update(quit), &[], cx);
        assert!(quits && asked.is_empty(), "{asked:?}");
        assert_eq!(
            std::fs::read(documents.join("session.xml")).expect("saved"),
            b"mine\n"
        );
        assert_eq!(rig.session().main_view.files.len(), 2);

        // `-settingsDir=` may name the fallback too, or a folder above it not made yet.
        let settings = rig.settings.path().to_path_buf();
        for folder in [settings.clone(), settings.join("new")] {
            untitled_folder(folder, cx);
            let buffer = draft("mine\n", cx).await;
            let (quits, asked) = answered(cx.update(quit), &["Cancel"], cx);
            assert!(!quits);
            assert_eq!(asked.len(), 1, "{asked:?}");
            assert!(buffer.read_with(cx, |buffer, _| buffer.has_unsaved_edits()));
            let (quits, _) = answered(cx.update(quit), &["No"], cx);
            assert!(quits);
        }
    }

    /// A file holds only its bytes, so a plain open of them decides: a character the first block
    /// cuts (ENC-EX-5) is no reason to ask, and Windows-1252 text whose bytes are UTF-8 is one.
    #[test]
    fn a_plain_open_decides_whether_an_untitled_document_reads_back() {
        use npp_core::doc::{Encoding, Format};
        let plain = crate::documents::load_options(Encoding::Undecided);
        let utf8 = npp_core::doc::load("\u{e9}\n".as_bytes(), &plain)
            .expect("UTF-8")
            .format;
        let ansi = Format {
            code_page: plain.default_code_page.into(),
            ..utf8.clone()
        };
        let cut = format!("{}\u{1F600}\n", "a".repeat(131_075));
        assert!(crate::quit_saves::reads_back(&cut, &utf8, &plain));
        assert!(!crate::quit_saves::reads_back(
            "\u{c3}\u{a9}\n",
            &ansi,
            &plain
        ));
    }

    /// An untitled document whose file would open as other text is asked about, not saved.
    #[gpui::test]
    async fn quit_asks_about_an_untitled_document_that_would_not_read_back(
        cx: &mut TestAppContext,
    ) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        let folder = rig.paths[0].with_file_name("documents");
        untitled_folder(folder.clone(), cx);
        draft("\u{FEFF}text\n", cx).await;
        let (quits, asked) = answered(cx.update(quit), &["Cancel"], cx);
        assert!(!quits);
        assert_eq!(asked, [save_file(Path::new("new 1"))]);
        assert!(!folder.exists());
    }

    /// Yes on a document `fileSave` refuses, here a read-only one, says so in Notepad++'s words
    /// (`NppIO.cpp:1777-1787`) and stops the quit ("abort entire procedure", `:1277-1278`): the
    /// edit stays unsaved, the file as it was, and nothing else is asked.
    #[gpui::test]
    async fn quit_stops_at_a_refused_save_and_keeps_the_text(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        append(&rig.buffer(0, cx), "x\n", cx);
        let window = cx.update(|cx| cx.windows()[0]);
        cx.dispatch_action(window, workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
        let (quits, asked) = answered(cx.update(quit), &["Yes", "OK"], cx);
        assert!(!quits, "the refused save stops the quit");
        assert_eq!(
            asked,
            [
                save_file(&rig.paths[0]),
                "Save Failed - File is Read-Only".to_owned()
            ]
        );
        let buffer = rig.buffer(0, cx);
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "a\nx\n");
        assert!(buffer.read_with(cx, |b, _| b.has_unsaved_edits()));
        assert_eq!(std::fs::read(&rig.paths[0]).expect("a"), b"a\n");
    }

    /// Quit closes every tab once its questions are answered (`fileCloseAll`,
    /// `NppIO.cpp:1383-1399`). With *Remember current session* on, the recent list is locked
    /// meanwhile (`_lastRecentFileList.setLock`, `NppBigSwitch.cpp:2958-2962`) and stays empty.
    #[gpui::test]
    async fn quit_s_closes_keep_off_the_recent_list_with_the_session(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        append(&rig.buffer(0, cx), "x\n", cx);
        let (quits, _) = answered(cx.update(quit), &["No"], cx);
        assert!(quits);
        let (labels, _) = cx.update(|cx| crate::recent::menu(cx));
        assert!(
            labels.is_empty(),
            "locked while the session is remembered: {labels:?}"
        );
    }

    /// With *Remember current session* off, each file quit closes joins the recent list
    /// (`doClose`, `NppIO.cpp:950-953`).
    #[gpui::test]
    async fn quit_s_closes_join_the_recent_list_without_the_session(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        prefer("RememberLastSession", None, "no", cx);
        append(&rig.buffer(0, cx), "x\n", cx);
        let (quits, _) = answered(cx.update(quit), &["No"], cx);
        assert!(quits);
        let (labels, _) = cx.update(|cx| crate::recent::menu(cx));
        assert!(
            labels.len() == 1 && labels[0].ends_with("a.txt"),
            "the closed file joins the list: {labels:?}"
        );
    }

    /// The lock follows *Remember current session* alone (`_rememberLastSession`,
    /// `NppBigSwitch.cpp:2958-2962`), not whether this run writes the session: with `-nosession`
    /// quit writes none (`:3040`), and its closes still keep off the recent list.
    #[gpui::test]
    async fn quit_s_closes_keep_off_the_recent_list_under_nosession(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        cx.update(|cx| set_no_session(true, cx));
        append(&rig.buffer(0, cx), "x\n", cx);
        let (quits, _) = answered(cx.update(quit), &["No"], cx);
        assert!(quits);
        assert!(!rig.session_file().exists(), "-nosession writes no session");
        let (labels, _) = cx.update(|cx| crate::recent::menu(cx));
        assert!(
            labels.is_empty(),
            "locked while the session is remembered: {labels:?}"
        );
    }

    /// MAC-CLI-1 (`NppBigSwitch.cpp:941`, `COPYDATA_PARAMS`, sent only with files,
    /// `winmain.cpp:902-919`): a later launch that hands files to the running app sets its
    /// `-nosession` to that launch's value. With `-nosession` quit writes no session; a later
    /// plain open turns the exit save back on.
    #[gpui::test]
    async fn a_later_launch_sets_nosession_in_the_running_app(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n"), ("b.txt", b"two\n")], cx).await;
        let open = |path: &PathBuf, no_session: bool, cx: &mut TestAppContext| {
            let request = tessera_cli::Request::Open {
                paths: vec![path.clone()],
                line: None,
                column: None,
                language: None,
                read_only: false,
                new_window: false,
                wait: false,
                no_session,
                params: Default::default(),
            };
            let app_state = cx.update(|cx| {
                let window = cx.windows()[0]
                    .downcast::<MultiWorkspace>()
                    .expect("window");
                window
                    .read(cx)
                    .expect("window")
                    .workspace()
                    .read(cx)
                    .app_state()
                    .clone()
            });
            let task = cx.spawn(async move |mut cx| {
                crate::cli_server::handle(request, app_state, &mut cx).await
            });
            let reply = unasked(task, cx);
            assert_eq!(reply.error, None);
        };
        open(&rig.paths[1], true, cx);
        assert!(unasked(cx.update(quit), cx));
        assert!(
            !rig.session_file().exists(),
            "-nosession: no session at exit"
        );
        open(&rig.paths[1], false, cx);
        assert!(unasked(cx.update(quit), cx));
        assert!(
            rig.session_file().exists(),
            "a plain open: the session again"
        );
    }

    /// VIEW-LAUNCH-1 (`Notepad_plus_Window.cpp:185-189`, `loadSession`, `NppIO.cpp:2494-2850`):
    /// the last session's files open; in snapshot mode a payload's text loads dirty over its file,
    /// an untitled payload keeps its "new N", and an entry with nothing to open is dropped.
    #[gpui::test]
    async fn launch_restores_the_last_session(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, Session, SessionFile};
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        let a = rig.seed("a.txt", b"one\ntwo\n");
        let b = rig.seed("b.txt", b"b\n");
        std::fs::create_dir(rig.backup()).expect("backup");
        let b_payload = rig.backup().join("b.txt@2026-11-19_101010");
        std::fs::write(&b_payload, b"b\nedited\n").expect("payload");
        let untitled_payload = rig.backup().join("new 3@2026-11-19_101010");
        std::fs::write(&untitled_payload, b"draft").expect("payload");
        let mut session = Session::default();
        let mut first = FileEntry::new(a.to_string_lossy());
        (first.position.start_pos, first.position.end_pos) = (4, 7);
        let mut second = FileEntry::new(b.to_string_lossy());
        second.backup_file_path = b_payload.to_string_lossy().into_owned();
        let mut third = FileEntry::new("new 3");
        third.backup_file_path = untitled_payload.to_string_lossy().into_owned();
        let gone = FileEntry::new(a.with_file_name("gone.txt").to_string_lossy());
        session.main_view.files = vec![first, second, third, gone];
        std::fs::write(
            rig.session_file(),
            SessionFile::from(session).to_bytes().expect("bytes"),
        )
        .expect("session");

        unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        assert_eq!(rig.text_of(&a, cx), Some(("one\ntwo\n".into(), false)));
        assert_eq!(rig.text_of(&b, cx), Some(("b\nedited\n".into(), true)));
        assert_eq!(
            std::fs::read(&b).expect("b"),
            b"b\n",
            "the file is untouched"
        );
        let untitled = cx.update(|cx| {
            let documents = crate::documents::global(cx).expect("documents");
            open_buffers(cx).into_iter().find_map(|buffer| {
                let title = documents.untitled_title(&buffer)?;
                let read = buffer.read(cx);
                Some((title, read.text(), read.has_unsaved_edits()))
            })
        });
        assert_eq!(untitled, Some(("new 3".into(), "draft".into(), true)));
        assert_eq!(
            cx.update(|cx| open_buffers(cx).len()),
            4,
            "x, a, b and new 3"
        );
        // The restored payloads are this run's: an unchanged document writes none again, and
        // the session names them.
        snap(cx).await;
        let mut payloads = rig.payloads();
        payloads.sort();
        let mut expected = vec![b_payload.clone(), untitled_payload.clone()];
        expected.sort();
        assert_eq!(payloads, expected);
    }

    /// VIEW-LAUNCH-1 with VIEW-EXT-1 (`Notepad_plus_Window.cpp:436-441`): in snapshot mode a
    /// file whose time is not the one its snapshot recorded asks the dirty reload question,
    /// whatever `Auto-detection` says; No keeps the restored edits and the file. A file still at
    /// its recorded time asks nothing.
    #[gpui::test]
    async fn snapshot_launch_asks_about_a_file_changed_since(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, FileTime, Session, SessionFile};
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        prefer("Auto-detection", None, "no", cx);
        let b = rig.seed("b.txt", b"b\n");
        let c = rig.seed("c.txt", b"c\n");
        std::fs::create_dir(rig.backup()).expect("backup");
        let mtime = |path: &Path| {
            std::fs::metadata(path)
                .and_then(|m| m.modified())
                .expect("time")
        };
        let mut entries = Vec::new();
        for (path, recorded) in [(&b, mtime(&b) - Duration::from_secs(60)), (&c, mtime(&c))] {
            let name = path.file_name().expect("name").to_string_lossy();
            let payload = rig.backup().join(format!("{name}@2026-11-19_101010"));
            std::fs::write(&payload, b"edited\n").expect("payload");
            let mut entry = FileEntry::new(path.to_string_lossy());
            entry.backup_file_path = payload.to_string_lossy().into_owned();
            entry.original_modified = FileTime::from_system_time(recorded).expect("time");
            entries.push(entry);
        }
        let mut session = Session::default();
        session.main_view.files = entries;
        std::fs::write(
            rig.session_file(),
            SessionFile::from(session).to_bytes().expect("bytes"),
        )
        .expect("session");

        let restoring = cx.update(|cx| restore_at_launch(false, false, cx));
        let mut asked = Vec::new();
        for _ in 0..300 {
            cx.run_until_parked();
            if let Some((message, _)) = cx.pending_prompt() {
                cx.simulate_prompt_answer("No");
                asked.push(message);
            }
            std::thread::sleep(Duration::from_millis(10));
            cx.executor().advance_clock(Duration::from_millis(10));
        }
        restoring.await;
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(asked[0].contains("b.txt"), "{}", asked[0]);
        assert!(asked[0].contains("lose the changes"), "{}", asked[0]);
        assert_eq!(rig.text_of(&b, cx), Some(("edited\n".into(), true)));
        assert_eq!(rig.text_of(&c, cx), Some(("edited\n".into(), true)));
        assert_eq!(
            std::fs::read(&b).expect("b"),
            b"b\n",
            "the file is untouched"
        );
    }

    /// Closing the last window is Quit (VIEW-WIN-1), so it runs VIEW-QUIT-1's sequence: in
    /// snapshot mode it asks nothing and writes the session with the payload.
    #[gpui::test]
    async fn closing_the_last_window_runs_the_quit_sequence(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        snapshots_on(cx);
        append(&rig.buffer(0, cx), "two\n", cx);
        let window = cx.update(|cx| cx.windows()[0]);
        let mut visual = gpui::VisualTestContext::from_window(window, cx);
        visual.simulate_close();
        for _ in 0..400 {
            visual.run_until_parked();
            assert!(!visual.has_pending_prompt(), "a question was asked");
            if rig.session_file().exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let session = rig.session();
        let entry = &session.main_view.files[0];
        assert_eq!(
            std::fs::read(&entry.backup_file_path).expect("payload"),
            b"one\ntwo\n"
        );
    }

    /// 300 lines; lines 3 to 5 are indented under line 2, so line 2 heads a fold.
    fn indented() -> Vec<u8> {
        let mut text = String::new();
        for n in 0..300 {
            let indent = if (3..=5).contains(&n) { "    " } else { "" };
            text.push_str(&format!("{indent}line {n}\n"));
        }
        text.into_bytes()
    }

    fn editor_of(path: &Path, cx: &mut TestAppContext) -> Entity<Editor> {
        cx.update(|cx| {
            views(cx)
                .into_iter()
                .flat_map(|(panes, _)| panes)
                .flat_map(|(editors, _)| editors)
                .find(|editor| {
                    editor
                        .read(cx)
                        .buffer()
                        .read(cx)
                        .as_singleton()
                        .and_then(|buffer| {
                            buffer
                                .read(cx)
                                .file()
                                .and_then(|file| file.as_local())
                                .map(|file| file.abs_path(cx))
                        })
                        .as_deref()
                        == Some(path)
                })
        })
        .expect("an editor of that file")
    }

    fn first_udl(cx: &mut TestAppContext) -> String {
        cx.update(|cx| crate::highlight::udl_names(cx))
            .into_iter()
            .next()
            .expect("a shipped UDL")
    }

    /// `getCurrentOpenedFiles` (Notepad_plus.cpp:6588-6666): each file's first visible document
    /// line (ScintillaEditView.cpp:2210-2218), its bookmarks (`SCI_MARKERNEXT`, :6645-6652), its
    /// folded headers (:6654-6661) and its UDL's name, and the second view's files in `subView`.
    #[gpui::test]
    async fn session_carries_view_state(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", &indented()), ("b.txt", b"b\n")], cx).await;
        let (a, b) = (rig.paths[0].clone(), rig.paths[1].clone());
        let window = cx.update(|cx| cx.windows()[0]);
        // b.txt is the tab that moves to the sub view.
        let moving = editor_of(&b, cx);
        window
            .update(cx, |root, window, cx| {
                let multi = root
                    .downcast::<MultiWorkspace>()
                    .expect("a workspace window");
                multi.update(cx, |multi, cx| {
                    multi.workspace().update(cx, |workspace, cx| {
                        workspace.activate_item(&moving, true, true, window, cx)
                    })
                })
            })
            .expect("window");
        cx.run_until_parked();
        cx.dispatch_action(
            window,
            workspace::MoveItemToPaneInDirection {
                direction: workspace::SplitDirection::Right,
                focus: true,
                clone: false,
            },
        );
        cx.run_until_parked();
        let editor = editor_of(&a, cx);
        let buffer = rig.buffer(0, cx);
        let udl = first_udl(cx);
        cx.update(|cx| {
            let before = std::collections::BTreeSet::new();
            let now = std::collections::BTreeSet::from([1, 7]);
            crate::marks::set_bookmark_rows(&editor, &buffer, false, &before, &now, cx);
            crate::highlight::set_language(
                &buffer,
                npp_core::formats::langs::LangType::User,
                &udl,
                cx,
            );
        });
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    fold_lines(editor, &[2], window, cx);
                    // Display row 20 is document line 23 once lines 3 to 5 are folded away.
                    editor.set_scroll_position(gpui::point(0., 20.), window, cx);
                })
            })
            .expect("window");
        cx.run_until_parked();
        let session = cx.update(|cx| current_session(None, cx));
        let entry = &session.main_view.files[0];
        assert_eq!(entry.file_name, a.to_string_lossy());
        assert_eq!(entry.marks, [1, 7]);
        assert_eq!(entry.folds, [2]);
        assert_eq!(entry.position.first_visible_line, 23);
        assert_eq!(entry.lang, udl);
        let sub: Vec<&str> = session
            .sub_view
            .files
            .iter()
            .map(|f| f.file_name.as_str())
            .collect();
        assert_eq!(sub, [b.to_str().expect("UTF-8")]);
    }

    /// `addNewDocumentOnStartup` (Notepad_plus_Window.cpp:349-352): with `RememberLastSession`
    /// on, a new untitled document opens in front after the session's files; off, none does.
    #[gpui::test]
    async fn a_new_document_opens_after_the_session_when_asked(cx: &mut TestAppContext) {
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        let untitled = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                open_buffers(cx)
                    .iter()
                    .filter(|buffer| buffer.read(cx).file().is_none())
                    .count()
            })
        };
        unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        assert_eq!(untitled(cx), 0, "off: no new document");
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "NewDocDefaultSettings",
                Some("addNewDocumentOnStartup"),
                "yes",
            )
        });
        unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        assert_eq!(untitled(cx), 1, "a new document");
        let front = cx.update(|cx| {
            let (panes, active) = views(cx).remove(0);
            let (editors, index) = &panes[active];
            editors[*index]
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .is_some_and(|buffer| buffer.read(cx).file().is_none())
        });
        assert!(front, "the new document is in front");
        drop(rig);
    }

    /// KeepSessionAbsentFileEntries (Parameters.cpp:6227; NppIO.cpp:2550-2554, Buffer.cpp:1861-1905):
    /// off, a missing file is left out unasked; on, one question per load, and Yes keeps each
    /// missing file as an empty, read-only placeholder that the session writes back by its path.
    #[gpui::test]
    async fn missing_session_files_become_placeholders_when_kept(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, Session, SessionFile};
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        let gone = rig
            .settings
            .path()
            .canonicalize()
            .expect("c")
            .join("gone.txt");
        let also = rig
            .settings
            .path()
            .canonicalize()
            .expect("c")
            .join("also.txt");
        let mut session = Session::default();
        session.main_view.files = vec![
            FileEntry::new(gone.to_string_lossy()),
            FileEntry::new(also.to_string_lossy()),
        ];
        let file = rig.settings.path().join("work.session");
        std::fs::write(&file, SessionFile::from(session).to_bytes().expect("bytes")).expect("seed");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("window");
        let load = |cx: &mut TestAppContext| {
            let file = file.clone();
            window
                .update(cx, |multi, window, cx| {
                    let workspace = multi.workspace().downgrade();
                    window.spawn(cx, async move |cx| load_session(file, workspace, cx).await)
                })
                .expect("window")
        };
        let names = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                current_session(None, cx)
                    .main_view
                    .files
                    .into_iter()
                    .map(|entry| entry.file_name)
                    .collect::<Vec<_>>()
            })
        };
        let x = rig.paths[0].to_string_lossy().into_owned();
        unasked(load(cx), cx).expect("loaded");
        assert_eq!(
            names(cx),
            std::slice::from_ref(&x),
            "off: left out, unasked"
        );

        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "KeepSessionAbsentFileEntries",
                None,
                "yes",
            )
        });
        let loading = load(cx);
        let mut asked = 0;
        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        let into = done.clone();
        cx.spawn(async move |_| *into.borrow_mut() = Some(loading.await))
            .detach();
        for _ in 0..400 {
            cx.run_until_parked();
            if cx.has_pending_prompt() {
                let (message, _) = cx.pending_prompt().expect("asked");
                assert!(message.contains("work.session"), "{message}");
                asked += 1;
                cx.simulate_prompt_answer("Yes");
            }
            if done.borrow().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        done.borrow_mut().take().expect("finished").expect("loaded");
        assert_eq!(asked, 1, "one question for the load");
        let gone_name = gone.to_string_lossy().into_owned();
        let also_name = also.to_string_lossy().into_owned();
        assert_eq!(names(cx), [x, gone_name, also_name]);
        let (panes, _) = cx.update(|cx| views(cx).remove(0));
        let placeholder = panes[0].0[1].clone();
        cx.update(|cx| {
            let editor = placeholder.read(cx);
            let buffer = editor.buffer().read(cx).as_singleton().expect("one");
            assert!(buffer.read(cx).is_empty() && !buffer.read(cx).is_dirty());
            assert_eq!(editor.buffer().read(cx).title(cx), "gone.txt");
            assert!(editor.read_only(cx), "typing is refused");
            let documents = crate::documents::global(cx).expect("documents");
            assert!(documents.is_read_only(&buffer, cx), "Save is refused");
        });
    }

    /// `loadSession` (NppIO.cpp:2494-2850): the sub view's files open in the second view, a file
    /// listed in both views is cloned there, bookmarks (`SCI_MARKERADD`, :2632-2635), folds
    /// (`setHeaderLineState`, :2594-2602), the first visible line (`restoreCurrentPosPreStep`,
    /// ScintillaEditView.cpp:2244-2250), a UDL's name and the document's direction (:2619, :2761)
    /// are restored, and the saved active view is in front (:2814-2817).
    #[gpui::test]
    async fn load_session_restores_view_state(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, Session, SessionFile};
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("window");
        cx.update(|cx| {
            cx.set_global(crate::localization::Localization::starting_with(
                "hebrew.xml",
            ))
        });
        let ordinary = rig.seed("ordinary.txt", b"ordinary\n");
        let opening = window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    workspace.open_paths(
                        vec![ordinary],
                        workspace::OpenOptions {
                            visible: Some(workspace::OpenVisible::OnlyDirectories),
                            ..Default::default()
                        },
                        None,
                        window,
                        cx,
                    )
                })
            })
            .expect("window");
        unasked(opening, cx);
        let a = rig.seed("a.txt", &indented());
        let b = rig.seed("b.txt", b"b\n");
        let udl = first_udl(cx);
        let mut session = Session::default();
        let mut first = FileEntry::new(a.to_string_lossy());
        first.marks = vec![1, 7];
        first.folds = vec![2];
        first.position.first_visible_line = 23;
        first.lang = udl.clone();
        first.tab_colour = 3;
        session.main_view.files = vec![first];
        let mut second = FileEntry::new(b.to_string_lossy());
        second.tab_colour = 0;
        let mut clone = FileEntry::new(a.to_string_lossy());
        clone.tab_colour = 7;
        clone.rtl = true;
        session.sub_view.files = vec![second, clone];
        session.active_view = 1;
        let file = rig.settings.path().join("work.session");
        std::fs::write(&file, SessionFile::from(session).to_bytes().expect("bytes")).expect("seed");
        let loading = window
            .update(cx, |multi, window, cx| {
                let workspace = multi.workspace().downgrade();
                window.spawn(cx, async move |cx| load_session(file, workspace, cx).await)
            })
            .expect("window");
        unasked(loading, cx).expect("loaded");
        cx.run_until_parked();

        let (panes, active_view) = cx.update(|cx| views(cx).remove(0));
        assert_eq!(panes.len(), 2, "two views");
        assert_eq!(active_view, 1, "the sub view is in front");
        let names = |editors: &Vec<Entity<Editor>>, cx: &mut TestAppContext| -> Vec<String> {
            cx.update(|cx| {
                editors
                    .iter()
                    .filter_map(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                    .filter_map(|buffer| {
                        buffer
                            .read(cx)
                            .file()
                            .map(|file| file.file_name(cx).to_string())
                    })
                    .collect()
            })
        };
        assert_eq!(names(&panes[0].0, cx), ["x.txt", "ordinary.txt", "a.txt"]);
        assert_eq!(names(&panes[1].0, cx), ["b.txt", "a.txt"]);
        let editor = panes[0].0[2].clone();
        let buffer = cx
            .update(|cx| editor.read(cx).buffer().read(cx).as_singleton())
            .expect("a buffer");
        let clone_buffer = cx.update(|cx| panes[1].0[1].read(cx).buffer().read(cx).as_singleton());
        assert_eq!(
            clone_buffer.as_ref(),
            Some(&buffer),
            "the sub view's a.txt is a clone"
        );
        let marks = cx.update(|cx| crate::marks::bookmark_rows(&editor, &buffer, cx));
        assert_eq!(marks.into_iter().collect::<Vec<_>>(), [1, 7]);
        let (folds, top) = editor.update(cx, view_state);
        assert_eq!(folds, [2]);
        assert_eq!(top, 23);
        let lang = cx.update(|cx| {
            let documents = crate::documents::global(cx).expect("documents");
            (
                documents.language(buffer.entity_id()),
                documents.user_name(buffer.entity_id()),
            )
        });
        assert_eq!(
            lang,
            (Some(npp_core::formats::langs::LangType::User), Some(udl))
        );
        // VIEW-TABCOL-1: each tab's `tabColourId`, per view; 7 is out of range, so none.
        let colour = |editor: &Entity<Editor>, cx: &mut TestAppContext| {
            cx.update(|cx| crate::commands::tab_colours::colour(editor.entity_id(), cx))
        };
        assert_eq!(colour(&editor, cx), Some(3));
        assert_eq!(colour(&panes[1].0[0], cx), Some(0));
        assert_eq!(colour(&panes[1].0[1], cx), None);
        let written = cx.update(|cx| current_session(None, cx));
        let ids = |view: &npp_core::formats::session::View| -> Vec<i32> {
            view.files.iter().map(|entry| entry.tab_colour).collect()
        };
        assert_eq!(ids(&written.main_view), [-1, -1, 3]);
        assert_eq!(ids(&written.sub_view), [0, -1]);
        let bytes = SessionFile::from(written)
            .to_bytes()
            .expect("session bytes");
        let read_back = SessionFile::parse(&bytes).expect("written session").session;
        let direction = |view: &npp_core::formats::session::View| -> Vec<bool> {
            view.files.iter().map(|entry| entry.rtl).collect()
        };
        // x.txt keeps its English direction. ordinary.txt inherits Hebrew. The imported
        // clone's RTL wins in both views, and b.txt's saved LTR overrides Hebrew.
        assert_eq!(direction(&read_back.main_view), [false, true, true]);
        assert_eq!(direction(&read_back.sub_view), [false, true]);
    }

    /// A last session in snapshot mode: `a.txt` with a payload of its edit.
    fn last_session_with_a_payload(rig: &Rig) -> PathBuf {
        use npp_core::formats::session::{FileEntry, Session, SessionFile};
        let a = rig.seed("a.txt", b"one\n");
        std::fs::create_dir(rig.backup()).expect("backup");
        let payload = rig.backup().join("a.txt@2026-11-20_101010");
        std::fs::write(&payload, b"one\nedited\n").expect("payload");
        let mut entry = FileEntry::new(a.to_string_lossy());
        entry.backup_file_path = payload.to_string_lossy().into_owned();
        let mut session = Session::default();
        session.main_view.files = vec![entry];
        std::fs::write(
            rig.session_file(),
            SessionFile::from(session).to_bytes().expect("bytes"),
        )
        .expect("session");
        a
    }

    /// Every file of the settings folder, `launching` aside, by name with its bytes.
    fn settings_files(rig: &Rig) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(folder: &Path, found: &mut Vec<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(folder).expect("list") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.file_name() != Some(std::ffi::OsStr::new(LAUNCHING)) {
                    found.push((path.clone(), std::fs::read(&path).expect("read")));
                }
            }
        }
        let mut found = Vec::new();
        walk(rig.settings.path(), &mut found);
        found.sort();
        found
    }

    /// Runs `task`, answering its one question with `button`; the question's text.
    fn answering<T: 'static>(task: Task<T>, button: &str, cx: &mut TestAppContext) -> String {
        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        let into = done.clone();
        cx.spawn(async move |_| *into.borrow_mut() = Some(task.await))
            .detach();
        let mut asked = None;
        for _ in 0..400 {
            cx.run_until_parked();
            if cx.has_pending_prompt() {
                assert!(asked.is_none(), "asked twice");
                let (message, detail) = cx.pending_prompt().expect("a prompt");
                asked = Some(format!("{message}\n{detail}"));
                cx.simulate_prompt_answer(button);
            }
            if done.borrow().is_some() {
                return asked.expect("a question was asked");
            }
            std::thread::sleep(Duration::from_millis(10));
            cx.executor().advance_clock(Duration::from_millis(10));
        }
        panic!("never finished");
    }

    /// MAC-LAUNCH-1, fixture MAC-01: a `launching` marker left by a launch that never finished
    /// asks before the session reopens. "Don't Reopen Documents" makes the run `-nosession`: the
    /// session does not load, and a snapshot moment and a quit leave `session.xml` and every
    /// payload byte-identical.
    #[gpui::test]
    async fn mac_01_an_interrupted_launch_asks_and_dont_reopen_keeps_the_session(
        cx: &mut TestAppContext,
    ) {
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        let a = last_session_with_a_payload(&rig);
        std::fs::write(rig.settings.path().join(LAUNCHING), b"").expect("marker");
        let before = settings_files(&rig);
        let asked = answering(
            cx.update(|cx| restore_at_launch(false, false, cx)),
            "Don't Reopen Documents",
            cx,
        );
        assert!(asked.contains("Reopen"), "{asked}");
        assert_eq!(rig.text_of(&a, cx), None, "the session did not load");
        let x = rig.buffer(0, cx);
        append(&x, "y\n", cx);
        cx.update(moment).await.expect("moment");
        rig.project
            .update(cx, |project, cx| project.save_buffer(x, cx))
            .await
            .expect("saved");
        assert!(unasked(cx.update(quit), cx), "the app may quit");
        assert_eq!(
            settings_files(&rig),
            before,
            "session.xml and backup/ are untouched"
        );
    }

    /// MAC-LAUNCH-1 with MAC-CLI-1: after "Don't Reopen Documents", a later plain launch (no
    /// `-nosession`) sets the command-line flag but does not lift the choice; a snapshot moment
    /// and a quit leave `session.xml` and every payload byte-identical
    /// (12-macos-integration.md, MAC-LAUNCH-1).
    #[gpui::test]
    async fn dont_reopen_holds_after_a_later_plain_launch(cx: &mut TestAppContext) {
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        let a = last_session_with_a_payload(&rig);
        std::fs::write(rig.settings.path().join(LAUNCHING), b"").expect("marker");
        let before = settings_files(&rig);
        answering(
            cx.update(|cx| restore_at_launch(false, false, cx)),
            "Don't Reopen Documents",
            cx,
        );
        assert_eq!(rig.text_of(&a, cx), None, "the session did not load");
        cx.update(|cx| set_no_session(false, cx));
        assert!(
            cx.update(|cx| no_session(cx)),
            "the choice holds for the run"
        );
        let x = rig.buffer(0, cx);
        append(&x, "y\n", cx);
        cx.update(moment).await.expect("moment");
        rig.project
            .update(cx, |project, cx| project.save_buffer(x, cx))
            .await
            .expect("saved");
        assert!(unasked(cx.update(quit), cx), "the app may quit");
        assert_eq!(
            settings_files(&rig),
            before,
            "session.xml and backup/ are untouched"
        );
    }

    /// MAC-LAUNCH-1: "Reopen Documents" reopens the session, payloads included, and the marker
    /// goes once it has loaded; a launch that finds no marker asks nothing and leaves none.
    #[gpui::test]
    async fn an_interrupted_launch_reopened_loads_and_clears_the_marker(cx: &mut TestAppContext) {
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        let a = last_session_with_a_payload(&rig);
        let marker = rig.settings.path().join(LAUNCHING);
        std::fs::write(&marker, b"").expect("marker");
        answering(
            cx.update(|cx| restore_at_launch(false, false, cx)),
            "Reopen Documents",
            cx,
        );
        assert_eq!(rig.text_of(&a, cx), Some(("one\nedited\n".into(), true)));
        assert!(!marker.exists(), "the marker went once the session loaded");

        rig.relaunch(cx).await;
        assert!(!marker.exists(), "a finished launch leaves no marker");
        assert_eq!(rig.text_of(&a, cx), Some(("one\nedited\n".into(), true)));
    }

    /// MAC-LAUNCH-1: Shift held at launch asks too, with no marker.
    #[gpui::test]
    async fn shift_at_launch_asks_before_reopening(cx: &mut TestAppContext) {
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        let a = last_session_with_a_payload(&rig);
        let before = settings_files(&rig);
        answering(
            cx.update(|cx| restore_at_launch(false, true, cx)),
            "Don't Reopen Documents",
            cx,
        );
        assert_eq!(rig.text_of(&a, cx), None);
        assert!(unasked(cx.update(quit), cx));
        assert_eq!(settings_files(&rig), before);
    }

    /// With *Remember current session* off nothing is restored (`Notepad_plus_Window.cpp:185`).
    #[gpui::test]
    async fn launch_restores_nothing_when_not_remembered(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, Session, SessionFile};
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        let a = rig.seed("a.txt", b"a\n");
        let mut session = Session::default();
        session.main_view.files = vec![FileEntry::new(a.to_string_lossy())];
        std::fs::write(
            rig.session_file(),
            SessionFile::from(session).to_bytes().expect("bytes"),
        )
        .expect("session");
        prefer("RememberLastSession", None, "no", cx);
        unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        assert_eq!(rig.text_of(&a, cx), None);
    }

    /// Whether `path`'s own extended ACL, not followed, has an entry (`ls -led`).
    fn has_acl(path: &Path) -> bool {
        let listed = std::process::Command::new("/bin/ls")
            .arg("-led")
            .arg(path)
            .output()
            .expect("ls runs");
        String::from_utf8_lossy(&listed.stdout)
            .lines()
            .skip(1)
            .any(|line| line.trim_start().starts_with("0:"))
    }

    /// MAC-REST-1: under a settings folder whose inheritable ACL lets everyone read, `backup/`
    /// is 0700 and every payload, `session.xml` and its backup 0600, each with no ACL entry, so
    /// nobody else reads a draft or the list of open files.
    #[gpui::test]
    async fn snapshots_and_the_session_drop_inherited_acls(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        let settings = rig.settings.path().canonicalize().expect("canonical");
        let status = std::process::Command::new("/bin/chmod")
            .arg("+a")
            .arg("everyone allow read,list,search,readattr,readextattr,readsecurity,file_inherit,directory_inherit")
            .arg(&settings)
            .status()
            .expect("chmod runs");
        assert!(status.success(), "chmod +a");
        append(&rig.buffer(0, cx), "two\n", cx);
        snap(cx).await;
        append(&rig.buffer(0, cx), "three\n", cx);
        snap(cx).await;
        let mode =
            |path: &Path| std::fs::metadata(path).expect("stat").permissions().mode() & 0o777;
        let payloads = rig.payloads();
        assert_eq!(payloads.len(), 1);
        let mut private = vec![(rig.backup(), 0o700), (payloads[0].clone(), 0o600)];
        private.push((rig.session_file().canonicalize().expect("session"), 0o600));
        for (path, expected) in private {
            assert_eq!(mode(&path), expected, "{path:?}");
            assert!(!has_acl(&path), "{path:?} kept an inherited ACL");
        }
    }

    /// The format of the document showing `path`.
    fn format_of(path: &Path, cx: &mut TestAppContext) -> Option<doc::Format> {
        cx.update(|cx| {
            let documents = crate::documents::global(cx)?;
            let buffer = open_buffers(cx).into_iter().find(|buffer| {
                buffer
                    .read(cx)
                    .file()
                    .and_then(|file| file.as_local())
                    .is_some_and(|file| file.abs_path(cx) == path)
            })?;
            documents.format_of(&buffer, cx)?.0
        })
    }

    /// Restore keeps each document's format: an unsaved CRLF→LF conversion comes back LF, an
    /// unsaved conversion of a document without a break comes back as its EOL mode, and a
    /// UTF-8 document with BOM keeps its BOM; every one unsaved.
    #[gpui::test]
    async fn restore_keeps_every_unsaved_format(cx: &mut TestAppContext) {
        let rig = rig(
            &[
                ("a.txt", b"one\r\ntwo\r\n"),
                ("b.txt", b"x"),
                ("c.txt", b"\xEF\xBB\xBFc\r\n"),
            ],
            cx,
        )
        .await;
        snapshots_on(cx);
        let (a, b, c) = (rig.buffer(0, cx), rig.buffer(1, cx), rig.buffer(2, cx));
        cx.update(|cx| crate::documents::convert_eol(&a, doc::Eol::Unix, cx));
        cx.update(|cx| crate::documents::convert_eol(&b, doc::Eol::Windows, cx));
        append(&b, "y", cx);
        append(&c, "d", cx);
        assert!(unasked(cx.update(quit), cx), "the app may quit");

        rig.relaunch(cx).await;
        let [a, b, c] = [0, 1, 2].map(|index| rig.paths[index].clone());
        assert_eq!(rig.text_of(&a, cx), Some(("one\ntwo\n".into(), true)));
        let format = format_of(&a, cx).expect("a format");
        assert_eq!(format.eol, Some(doc::Eol::Unix), "the conversion came back");
        assert!(format.exceptions.is_empty(), "{:?}", format.exceptions);
        assert_eq!(rig.text_of(&b, cx), Some(("xy".into(), true)));
        assert_eq!(
            format_of(&b, cx).and_then(|format| format.eol),
            Some(doc::Eol::Windows),
            "the EOL mode of a document without a break"
        );
        assert_eq!(rig.text_of(&c, cx), Some(("c\nd".into(), true)));
        let format = format_of(&c, cx).expect("c format");
        assert_eq!(
            (format.mode, format.eol),
            (doc::UniMode::Utf8, Some(doc::Eol::Windows))
        );
        assert_eq!(std::fs::read(&a).expect("a"), b"one\r\ntwo\r\n");
    }

    /// Drafts are matched by payload, not pane: a file clean in the main view and dirty in the
    /// sub view comes back with the sub view's draft in the file's document, and another
    /// distinct draft of it as "a.txt (recovered 1)".
    #[gpui::test]
    async fn a_clean_main_view_keeps_the_sub_views_draft(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, Session, SessionFile};
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        let a = rig.seed("a.txt", b"one\n");
        std::fs::create_dir(rig.backup()).expect("backup");
        let first = rig.backup().join("a.txt@2026-11-20_101010");
        std::fs::write(&first, b"one\nfirst\n").expect("payload");
        let second = rig.backup().join("a.txt@2026-11-20_101011");
        std::fs::write(&second, b"one\nsecond\n").expect("payload");
        let entry = |payload: Option<&Path>| {
            let mut entry = FileEntry::new(a.to_string_lossy());
            if let Some(payload) = payload {
                entry.backup_file_path = payload.to_string_lossy().into_owned();
            }
            entry
        };
        let mut session = Session::default();
        session.main_view.files = vec![entry(None)];
        session.sub_view.files = vec![entry(Some(&first)), entry(Some(&second))];
        std::fs::write(
            rig.session_file(),
            SessionFile::from(session).to_bytes().expect("bytes"),
        )
        .expect("session");

        unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        assert_eq!(rig.text_of(&a, cx), Some(("one\nfirst\n".into(), true)));
        let untitled = untitled_documents(cx);
        assert_eq!(
            untitled,
            [(
                "a.txt (recovered 1)".to_owned(),
                "one\nsecond\n".to_owned(),
                true
            )]
        );
        assert_eq!(std::fs::read(&a).expect("a"), b"one\n");
    }

    /// Quit freezes snapshots: a timer snapshot that would register between quit's readback
    /// and its session write is refused, so the session quit agrees on names a read-back
    /// payload of every dirty document, the one edited at that moment included. The race
    /// depends on the scheduler, so every seed of 64 runs (seed 4 failed before the freeze).
    #[gpui::test(iterations = 64)]
    async fn a_timer_snapshot_during_the_quit_is_refused(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n"), ("b.txt", b"b\n")], cx).await;
        snapshots_on(cx);
        append(&rig.buffer(0, cx), "two\n", cx);
        let late = rig.buffer(1, cx);
        AFTER_READBACK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |cx: &mut App| {
                late.update(cx, |buffer, cx| {
                    let end = buffer.len();
                    buffer.edit([(end..end, "late\n")], None, cx);
                });
                moment(cx).detach();
                false
            }))
        });
        let session_file = rig.session_file();
        let committed = std::rc::Rc::new(std::cell::RefCell::new(None));
        let into = committed.clone();
        let quitting = cx.update(|cx| {
            quit_then(
                move |_| *into.borrow_mut() = Some(std::fs::read(&session_file).expect("session")),
                cx,
            )
        });
        assert!(unasked(quitting, cx), "the app may quit");
        let bytes = committed.borrow_mut().take().expect("quit ran");
        let session = SessionFile::parse(&bytes).expect("parses").session;
        let b = rig.paths[1].to_string_lossy();
        let entry = session
            .main_view
            .files
            .iter()
            .find(|entry| entry.file_name == b)
            .expect("b in the session");
        assert_eq!(
            std::fs::read(&entry.backup_file_path).expect("b's payload"),
            b"b\nlate\n"
        );
    }

    /// A cancelled quit takes snapshots again: the moment after it writes a payload.
    #[gpui::test]
    async fn a_cancelled_quit_snapshots_again(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"x\n"), ("b.txt", b"b\n")], cx).await;
        snapshots_on(cx);
        // A leading U+FEFF has no payload that reads back, so quit asks.
        rig.buffer(0, cx).update(cx, |buffer, cx| {
            buffer.edit([(0..0, "\u{FEFF}")], None, cx);
        });
        answering(cx.update(quit), "Cancel", cx);
        append(&rig.buffer(1, cx), "c\n", cx);
        cx.update(moment).await.ok();
        let payloads = rig.payloads();
        assert_eq!(payloads.len(), 1, "{payloads:?}");
        assert_eq!(std::fs::read(&payloads[0]).expect("payload"), b"b\nc\n");
    }

    /// MAC-LAUNCH-1: a launch whose session did not load cleanly keeps the `launching` marker,
    /// so the next launch asks: here a payload the session names is missing.
    #[gpui::test]
    async fn a_restore_error_keeps_the_launch_marker(cx: &mut TestAppContext) {
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        last_session_with_a_payload(&rig);
        for payload in rig.payloads() {
            std::fs::remove_file(payload).expect("gone");
        }
        unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        assert!(
            rig.settings.path().join(LAUNCHING).exists(),
            "the marker stays for the next launch"
        );
    }

    /// The settings folder refuses new files while `during` runs, as a full or read-only
    /// volume does: `session.xml` cannot be published, payloads in the held `backup/` can.
    fn publication_refused<T>(rig: &Rig, during: impl FnOnce() -> T) -> T {
        let settings = rig.settings.path().canonicalize().expect("canonical");
        let mode = |bits| std::fs::Permissions::from_mode(bits);
        std::fs::set_permissions(&settings, mode(0o500)).expect("narrow");
        let result = during();
        std::fs::set_permissions(&settings, mode(0o700)).expect("restore");
        result
    }

    /// A snapshot dropped before it ends (the timer stopped under it, as quit stops it) frees
    /// the next one: quit then snapshots and agrees without a question, never waiting forever.
    #[gpui::test]
    async fn a_snapshot_dropped_unfinished_never_blocks_the_quit(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\n")], cx).await;
        snapshots_on(cx);
        append(&rig.buffer(0, cx), "two\n", cx);
        drop(cx.update(moment));
        assert!(unasked(cx.update(quit), cx), "the app may quit");
        let entry = &rig.session().main_view.files[0];
        assert_eq!(
            std::fs::read(&entry.backup_file_path).expect("payload"),
            b"one\ntwo\n"
        );
    }

    /// A cancelled quit starts the timer again: with no moment called by hand, the next turn
    /// of the timer writes the payload of an edit made after the cancel.
    #[gpui::test]
    async fn a_cancelled_quit_restarts_the_timer(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"x\n"), ("b.txt", b"b\n")], cx).await;
        snapshots_on(cx);
        prefer("Backup", Some("snapshotBackupTiming"), "1000", cx);
        cx.update(start_timer);
        rig.buffer(0, cx).update(cx, |buffer, cx| {
            buffer.edit([(0..0, "\u{FEFF}")], None, cx);
        });
        answering(cx.update(quit), "Cancel", cx);
        append(&rig.buffer(1, cx), "c\n", cx);
        for _ in 0..30 {
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
        let b = rig.paths[1].to_string_lossy().into_owned();
        let session = rig.session();
        let entry = session
            .main_view
            .files
            .iter()
            .find(|entry| entry.file_name == b)
            .expect("b in the session");
        assert_eq!(
            std::fs::read(&entry.backup_file_path).expect("b's payload"),
            b"b\nc\n"
        );
    }

    /// A session that could not be published is published at the next moment, though no
    /// document changed since: the payload written meanwhile is named.
    #[gpui::test]
    async fn a_failed_publication_is_retried(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n"), ("b.txt", b"b\n")], cx).await;
        append(&rig.buffer(0, cx), "1\n", cx);
        snap(cx).await;
        append(&rig.buffer(1, cx), "2\n", cx);
        let refused = publication_refused(&rig, || {
            let snapshot = cx.update(snapshot);
            cx.run_until_parked();
            snapshot
        });
        assert!(refused.await.is_err(), "the publication failed");
        snap(cx).await;
        let b = rig.paths[1].to_string_lossy().into_owned();
        assert!(
            rig.session()
                .main_view
                .files
                .iter()
                .any(|entry| entry.file_name == b && !entry.backup_file_path.is_empty()),
            "b's payload is named"
        );
    }

    /// A format change never overwrites the payload the published session names: until a
    /// session naming the new payload is on disk, the old one keeps the bytes of the format
    /// recorded for it, so a crash meanwhile restores the right text. Once published, the old
    /// payload goes.
    #[gpui::test]
    async fn a_format_change_keeps_the_named_payload_until_published(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\r\n")], cx).await;
        let a = rig.buffer(0, cx);
        append(&a, "two\n", cx);
        snap(cx).await;
        let before = rig.session().main_view.files[0].backup_file_path.clone();
        let old = std::fs::read(&before).expect("payload");
        assert_eq!(old, b"one\r\ntwo\r\n");
        cx.update(|cx| crate::documents::convert_eol(&a, doc::Eol::Unix, cx));
        let refused = publication_refused(&rig, || {
            let snapshot = cx.update(snapshot);
            cx.run_until_parked();
            snapshot
        });
        assert!(refused.await.is_err(), "the publication failed");
        assert_eq!(rig.session().main_view.files[0].backup_file_path, before);
        assert_eq!(std::fs::read(&before).expect("named payload"), old);
        snap(cx).await;
        let after = rig.session().main_view.files[0].backup_file_path.clone();
        assert_ne!(after, before);
        assert_eq!(std::fs::read(&after).expect("new payload"), b"one\ntwo\n");
        // The corruption backup is the session before, which names the old payload: it stays
        // until a publication leaves neither session file naming it.
        assert!(
            Path::new(&before).exists(),
            "the backup session's payload stays"
        );
        append(&a, "three\n", cx);
        cx.update(|cx| crate::documents::convert_eol(&a, doc::Eol::Windows, cx));
        snap(cx).await;
        assert!(!Path::new(&before).exists(), "the old payload went");
    }

    /// A session entry with a payload names the payload's code page, not the document's now:
    /// restore reads the payload by it.
    #[gpui::test]
    async fn a_session_entry_names_its_payloads_code_page(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        rig.set_code_page(0, 1252, cx);
        let buffer = rig.buffer(0, cx);
        let session = cx.update(|cx| {
            let lifecycle = cx.global::<GlobalLifecycle>().0.clone();
            let payload = Payload {
                name: "a.txt@2026-11-20_101010".into(),
                written: buffer.read(cx).text_snapshot(),
                format: doc::Format {
                    mode: doc::UniMode::Utf16Le,
                    code_page: None,
                    eol: Some(doc::Eol::Unix),
                    exceptions: Vec::new(),
                },
            };
            let payloads = HashMap::from([(buffer.entity_id(), payload)]);
            current_session(Some((&lifecycle, &payloads)), cx)
        });
        assert_eq!(session.main_view.files[0].encoding, -1);
    }

    /// Two payloads of one file with the same bytes but different formats are two drafts:
    /// the second comes back as "a.txt (recovered 1)".
    #[gpui::test]
    async fn equal_bytes_in_another_format_are_another_draft(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, PayloadFormat, Session, SessionFile};
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        let a = rig.seed("a.txt", b"one\n");
        std::fs::create_dir(rig.backup()).expect("backup");
        let first = rig.backup().join("a.txt@2026-11-20_101010");
        let second = rig.backup().join("a.txt@2026-11-20_101011");
        for payload in [&first, &second] {
            std::fs::write(payload, b"one\ndraft\n").expect("payload");
        }
        let entry = |payload: &Path, eol| {
            let mut entry = FileEntry::new(a.to_string_lossy());
            entry.backup_file_path = payload.to_string_lossy().into_owned();
            entry.payload_format = Some(PayloadFormat {
                mode: doc::UniMode::Utf8NoBom,
                eol: Some(eol),
            });
            entry
        };
        let mut session = Session::default();
        session.main_view.files = vec![entry(&first, doc::Eol::Unix)];
        session.sub_view.files = vec![entry(&second, doc::Eol::Windows)];
        std::fs::write(
            rig.session_file(),
            SessionFile::from(session).to_bytes().expect("bytes"),
        )
        .expect("session");

        unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        assert_eq!(rig.text_of(&a, cx), Some(("one\ndraft\n".into(), true)));
        assert_eq!(
            untitled_documents(cx),
            [(
                "a.txt (recovered 1)".to_owned(),
                "one\ndraft\n".to_owned(),
                true
            )]
        );
    }

    /// SES-EX-2: the corruption fallback's payloads stay. After a format change retires a
    /// payload, `session.xml.inCaseOfCorruption.bak` (the session before) still names it, so it
    /// is removed only once neither session file does; a launch whose primary is corrupt then
    /// restores the draft from the backup.
    #[gpui::test]
    async fn a_retired_payload_the_backup_session_names_stays(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"one\r\n")], cx).await;
        snapshots_on(cx);
        let a = rig.buffer(0, cx);
        append(&a, "two\n", cx);
        snap(cx).await;
        let first = rig.session().main_view.files[0].backup_file_path.clone();
        cx.update(|cx| crate::documents::convert_eol(&a, doc::Eol::Unix, cx));
        snap(cx).await;
        let backup_session = rig
            .settings
            .path()
            .join(format!("session.xml{}", session::BACKUP_SUFFIX));
        let kept = SessionFile::parse(&std::fs::read(&backup_session).expect("backup session"))
            .expect("parses")
            .session;
        assert_eq!(kept.main_view.files[0].backup_file_path, first);
        assert!(
            Path::new(&first).exists(),
            "the backup session's payload stays"
        );

        std::fs::write(rig.session_file(), b"<NotepadPlus><Session").expect("corrupt");
        rig.relaunch(cx).await;
        assert_eq!(
            rig.text_of(&rig.paths[0], cx),
            Some(("one\ntwo\n".into(), true))
        );
    }

    /// An untitled document shown in both views is one document after a restore, as Notepad++
    /// clones it (`loadBufferIntoView`, NppIO.cpp:2681-2700): its two entries name one payload.
    #[gpui::test]
    async fn a_cloned_untitled_draft_restores_as_one_document(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, Session, SessionFile};
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        snapshots_on(cx);
        std::fs::create_dir(rig.backup()).expect("backup");
        let payload = rig.backup().join("new 1@2026-11-20_101010");
        std::fs::write(&payload, b"draft\n").expect("payload");
        let entry = || {
            let mut entry = FileEntry::new("new 1");
            entry.backup_file_path = payload.to_string_lossy().into_owned();
            entry
        };
        let mut session = Session::default();
        session.main_view.files = vec![entry()];
        session.sub_view.files = vec![entry()];
        std::fs::write(
            rig.session_file(),
            SessionFile::from(session).to_bytes().expect("bytes"),
        )
        .expect("session");

        unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        assert_eq!(
            untitled_documents(cx),
            [("new 1".to_owned(), "draft\n".to_owned(), true)]
        );
        let shown = cx.update(|cx| {
            views(cx)
                .into_iter()
                .flat_map(|(panes, _)| panes)
                .filter(|(editors, _)| {
                    editors.iter().any(|editor| {
                        editor
                            .read(cx)
                            .buffer()
                            .read(cx)
                            .as_singleton()
                            .is_some_and(|buffer| {
                                buffer.read(cx).file().is_none() && !buffer.read(cx).is_empty()
                            })
                    })
                })
                .count()
        });
        assert_eq!(shown, 2, "shown in both views");
    }

    /// MAC-LAUNCH-1: a `session.xml` that is there but cannot be read is not "no session": the
    /// marker stays, so the next launch asks.
    #[gpui::test]
    async fn an_unreadable_session_keeps_the_launch_marker(cx: &mut TestAppContext) {
        let rig = rig(&[("x.txt", b"x\n")], cx).await;
        std::fs::create_dir(rig.session_file()).expect("a folder at session.xml");
        unasked(cx.update(|cx| restore_at_launch(false, false, cx)), cx);
        assert!(
            rig.settings.path().join(LAUNCHING).exists(),
            "the marker stays for the next launch"
        );
    }

    /// Marks Project Panels 1 and 3 of the first window unsaved; panel 3 has a workspace file
    /// in `folder`, panel 1 none. Returns panel 3's file.
    fn dirty_workspaces(folder: &Path, cx: &mut TestAppContext) -> PathBuf {
        use crate::panels::project::ProjectPanel;
        let file = folder.join("three.workspace");
        cx.update(|cx| {
            let window = cx.windows()[0]
                .downcast::<MultiWorkspace>()
                .expect("window");
            let workspace = window.read(cx).expect("window").workspace().clone();
            let first = workspace
                .read(cx)
                .panel::<ProjectPanel<1>>(cx)
                .expect("panel 1");
            let third = workspace
                .read(cx)
                .panel::<ProjectPanel<3>>(cx)
                .expect("panel 3");
            first.update(cx, |panel, cx| panel.new_project(cx));
            third.update(cx, |panel, cx| {
                panel.save_to(&file, cx).expect("saved");
                panel.new_project(cx);
            });
        });
        file
    }

    /// PRJ-QUIT-1 out of snapshot mode: after `fileCloseAll`'s questions, quit asks
    /// `checkIfNeedSave` of Project Panels 1, 2 and 3 in turn, whatever the documents' answers
    /// were (`NppBigSwitch.cpp:2964-2989`, `Notepad_plus.cpp:1026-1046`); Cancel stops the quit
    /// before the next panel is asked, No goes on, Yes saves the workspace file.
    #[gpui::test]
    async fn quit_asks_about_each_unsaved_workspace_after_the_documents(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        append(&rig.buffer(0, cx), "x\n", cx);
        let three = dirty_workspaces(rig.paths[0].parent().expect("folder"), cx);
        let document = save_file(&rig.paths[0]);

        let (quits, asked) = answered(cx.update(quit), &["Cancel", "No", "No"], cx);
        assert!(!quits, "the document's Cancel keeps the app");
        assert_eq!(
            asked,
            [document.as_str(), "Project Panel 1", "three.workspace"],
            "the workspaces are asked after a cancelled document too"
        );

        let (quits, asked) = answered(cx.update(quit), &["No", "Cancel"], cx);
        assert!(!quits, "a workspace's Cancel keeps the app");
        assert_eq!(
            asked,
            [document.as_str(), "Project Panel 1"],
            "panel 3 is not asked"
        );

        let (quits, asked) = answered(cx.update(quit), &["No", "Yes"], cx);
        assert!(quits);
        assert_eq!(asked, ["Project Panel 1", "three.workspace"]);
        assert!(
            std::fs::read_to_string(&three)
                .expect("saved")
                .contains("Project Name"),
            "Yes saved the workspace"
        );
    }

    /// PRJ-QUIT-1 in snapshot mode, where `fileCloseAll` asks nothing: the workspaces are
    /// asked, and their Cancel stops the quit before the session is written.
    #[gpui::test]
    async fn snapshot_quit_asks_about_unsaved_workspaces(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        snapshots_on(cx);
        append(&rig.buffer(0, cx), "x\n", cx);
        dirty_workspaces(rig.paths[0].parent().expect("folder"), cx);

        let (quits, asked) = answered(cx.update(quit), &["Cancel"], cx);
        assert!(!quits);
        assert_eq!(asked, ["Project Panel 1"]);
        assert!(!rig.session_file().exists(), "Cancel writes no session");

        let (quits, asked) = answered(cx.update(quit), &["No", "No"], cx);
        assert!(quits);
        assert_eq!(asked, ["Project Panel 1", "three.workspace"]);
        assert!(rig.session_file().exists());
    }

    fn wait_until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("condition never held");
    }

    #[gpui::test]
    async fn reentrant_quit_is_single_flight_and_clears_on_cancel(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        append(&rig.buffer(0, cx), "dirty\n", cx);

        let first = cx.update(quit);
        wait_until(cx, |cx| cx.has_pending_prompt());

        // A second concurrent quit must immediately return false without overlapping prompts.
        let second = cx.update(quit);
        cx.run_until_parked();
        assert!(
            !second.await,
            "re-entrant quit must return false immediately"
        );

        // Cancelling the first quit must clear the guard so a later quit can run.
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!first.await, "cancelled quit returns false");
        assert!(!cx.has_pending_prompt());

        let (quits, asked) = answered(cx.update(quit), &["No"], cx);
        assert!(quits, "subsequent quit runs after cancel cleared the guard");
        assert_eq!(asked.len(), 1);
    }

    #[gpui::test]
    async fn quit_includes_window_opened_during_prompts(cx: &mut TestAppContext) {
        let rig = rig(&[("a.txt", b"a\n")], cx).await;
        append(&rig.buffer(0, cx), "dirty-a\n", cx);
        let b_path = rig.paths[0].with_file_name("b.txt");
        std::fs::write(&b_path, b"b\n").expect("b");

        let quitting = cx.update(quit);
        wait_until(cx, |cx| cx.has_pending_prompt());
        let (first_msg, _) = cx.pending_prompt().expect("first prompt");
        assert!(first_msg.contains("a.txt"), "{first_msg}");

        // Open a second window with a dirty document while quit is prompting Window 1.
        let app_state = cx.update(|cx| workspace::AppState::global(cx));
        cx.update(|cx| crate::open_in_new_window(vec![b_path.clone()], app_state, cx))
            .await
            .expect("second window");
        wait_until(cx, |cx| cx.update(|cx| cx.windows().len()) >= 2);
        let second_win = cx
            .update(|cx| {
                cx.windows()
                    .last()
                    .and_then(|w| w.downcast::<MultiWorkspace>())
            })
            .expect("second window");
        wait_until(cx, |cx| {
            second_win
                .read_with(cx, |m, cx| {
                    m.workspace().read(cx).items_of_type::<Editor>(cx).any(|e| {
                        e.read(cx)
                            .buffer()
                            .read(cx)
                            .as_singleton()
                            .is_some_and(|b| b.read(cx).file().is_some())
                    })
                })
                .unwrap_or(false)
        });
        let b_buf = second_win
            .read_with(cx, |m, cx| {
                m.workspace()
                    .read(cx)
                    .items_of_type::<Editor>(cx)
                    .find_map(|e| e.read(cx).buffer().read(cx).as_singleton())
            })
            .expect("window")
            .expect("b buffer");
        append(&b_buf, "dirty-b\n", cx);

        // Answer No to a.txt: quit must now discover Window 2 and prompt about b.txt!
        cx.simulate_prompt_answer("No");
        wait_until(cx, |cx| cx.has_pending_prompt());
        let (second_msg, _) = cx.pending_prompt().expect("prompt for Window 2's b.txt");
        assert!(second_msg.contains("b.txt"), "{second_msg}");
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        assert!(quitting.await);
    }
}
