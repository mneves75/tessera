//! External change detection (docs/spec/03-editing.md, VIEW-EXT-1). Tessera stats each checked
//! file itself, on window activation and tab activation (and once after a snapshot-mode launch,
//! [`check_all`]), applies `npp_core::file_state`'s rules, and asks Notepad++'s questions. Zed's
//! own watcher reload is refused at the load door unless armed here ([`Documents::reload`]).

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

use editor::Editor;
use gpui::{App, Context, Entity, EntityId, PromptLevel, Window};
use language::{Buffer, Capability};
use npp_core::file_state::{self, AutoDetection, Changed, Known, OnDisk, Reaction, Scope};
use workspace::{Pane, Workspace};

use super::{Documents, abs_path, close_everywhere, global, save_revision::Deletion};

/// What `path` holds now: a regular file's last-write time and its read-only attribute, which on
/// macOS is the owner's write bit (Edit › Set Read-Only's `fs::toggle_owner_write`). None when
/// no regular file is there.
pub(super) fn on_disk(path: &Path) -> Option<OnDisk> {
    use std::os::unix::fs::PermissionsExt as _;
    let metadata = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let modified = filetime_precision(metadata.modified().ok()?)?;
    Some(OnDisk {
        modified,
        read_only: metadata.permissions().mode() & 0o200 == 0,
    })
}

fn filetime_precision(modified: std::time::SystemTime) -> Option<std::time::SystemTime> {
    // `FILETIME` precision, 100 ns, so a time a session recorded compares equal.
    let since = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    modified.checked_sub(std::time::Duration::from_nanos(u64::from(
        since.subsec_nanos() % 100,
    )))
}

pub(super) fn published(binding: &safe_save::FileBinding) -> Option<OnDisk> {
    let safe_save::FileBinding::File {
        permissions,
        revision,
        ..
    } = binding
    else {
        return None;
    };
    Some(OnDisk {
        modified: filetime_precision(revision.system_time()?)?,
        read_only: permissions.mode & 0o200 == 0,
    })
}

/// `<GUIConfig name="Auto-detection">`, `yes` when absent.
pub(crate) fn setting(cx: &App) -> AutoDetection {
    cx.try_global::<crate::preferences::Preferences>()
        .and_then(|preferences| preferences.config.value("Auto-detection", None))
        .map_or_else(AutoDetection::default, AutoDetection::parse)
}

/// Checks each workspace on window activation (`WM_ACTIVATEAPP`, `NppBigSwitch.cpp:2485-2502`;
/// GPUI has no app-level hook) and on tab activation (`Notepad_plus.cpp:7080-7088`).
pub(super) fn init(cx: &mut App) {
    cx.observe_new(
        |_: &mut Workspace, window: Option<&mut Window>, cx: &mut Context<Workspace>| {
            let Some(window) = window else {
                return;
            };
            let this = cx.entity();
            // Only a switch counts: Zed's Save activates the item it saves again
            // (`Pane::save_item`), which is no tab activation.
            let mut shown: Option<EntityId> = None;
            cx.subscribe_in(
                &this,
                window,
                move |workspace, _, event: &workspace::Event, window, cx| {
                    if !matches!(event, workspace::Event::ActiveItemChanged) {
                        return;
                    }
                    let active = active_buffer(workspace.active_pane(), cx);
                    let now = active.as_ref().map(Entity::entity_id);
                    if std::mem::replace(&mut shown, now) == now {
                        return;
                    }
                    let setting = setting(cx);
                    if setting.on_tab_activation() {
                        check(workspace, active.into_iter().collect(), setting, window, cx);
                    }
                },
            )
            .detach();
            cx.observe_window_activation(window, |workspace, window, cx| {
                let setting = setting(cx);
                if let Some(scope) = setting.on_activation()
                    && window.is_window_active()
                {
                    let buffers = buffers(workspace, scope, cx);
                    check(workspace, buffers, setting, window, cx);
                }
            })
            .detach();
        },
    )
    .detach();
}

/// `checkModifiedDocument(false)` after a snapshot-mode launch (`Notepad_plus_Window.cpp:436-441`):
/// every open file of every window, whatever `Auto-detection` says.
pub(crate) fn check_all(cx: &mut App) {
    let setting = setting(cx);
    for handle in cx.windows() {
        let Some(handle) = handle.downcast::<workspace::MultiWorkspace>() else {
            continue;
        };
        let _ = handle.update(cx, |multi, window, cx| {
            let workspaces: Vec<_> = multi.workspaces().cloned().collect();
            for workspace in workspaces {
                workspace.update(cx, |workspace, cx| {
                    let buffers = buffers(workspace, Scope::All, cx);
                    check(workspace, buffers, setting, window, cx);
                });
            }
        });
    }
}

fn active_buffer(pane: &Entity<Pane>, cx: &App) -> Option<Entity<Buffer>> {
    let editor = pane.read(cx).active_item()?.act_as::<Editor>(cx)?;
    editor.read(cx).buffer().read(cx).as_singleton()
}

/// `FileManager::checkFilesystemChanges` (`Buffer.cpp:850-882`): the active buffer of each
/// view (Tessera's panes), or every buffer open in the workspace.
fn buffers(workspace: &Workspace, scope: Scope, cx: &App) -> Vec<Entity<Buffer>> {
    let mut buffers: Vec<Entity<Buffer>> = match scope {
        Scope::Current => workspace
            .panes()
            .iter()
            .filter_map(|pane| active_buffer(pane, cx))
            .collect(),
        Scope::All => workspace
            .items(cx)
            .filter_map(|item| item.act_as::<Editor>(cx))
            .filter_map(|editor| editor.read(cx).buffer().read(cx).as_singleton())
            .collect(),
    };
    let mut seen = std::collections::HashSet::new();
    buffers.retain(|buffer| seen.insert(buffer.entity_id()));
    buffers
}

/// One question or reload to do, in order. Its reaction is decided in its turn, from the
/// buffer as it is then ([`reload_in_turn`]).
struct Pending {
    documents: Arc<Documents>,
    buffer: Entity<Buffer>,
    path: String,
    initial_path: PathBuf,
    initial_snapshot: text::BufferSnapshot,
    status: file_state::Status,
    known: Known,
    setting: AutoDetection,
    deletion: Option<Deletion>,
}

/// Single prompt gate per workspace (ADR 0015 decision 4): concurrent window activations or tab
/// switches enqueue behind the running task instead of opening overlapping prompts.
#[derive(Default)]
struct PromptQueues {
    next_generation: u64,
    by_workspace: HashMap<EntityId, WorkspaceQueue>,
}

impl gpui::Global for PromptQueues {}

enum WorkspaceQueue {
    Running {
        generation: u64,
        pending: VecDeque<Pending>,
    },
}

struct QueueGuard {
    workspace: EntityId,
    generation: u64,
    cx: gpui::AsyncApp,
    disarmed: bool,
}

impl Drop for QueueGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let workspace = self.workspace;
        let generation = self.generation;
        self.cx
            .spawn(async move |cx| {
                cx.update(|cx| {
                    if cx.has_global::<PromptQueues>() {
                        let queues = cx.global_mut::<PromptQueues>();
                        if matches!(
                            queues.by_workspace.get(&workspace),
                            Some(WorkspaceQueue::Running { generation: g, .. }) if *g == generation
                        ) {
                            queues.by_workspace.remove(&workspace);
                        }
                    }
                });
            })
            .detach();
    }
}

/// `Buffer::checkFileState` on each buffer, then `notifyBufferChanged`'s reaction. The new state
/// is recorded before any question is asked, so another activation does not ask again.
fn check(
    _: &mut Workspace,
    buffers: Vec<Entity<Buffer>>,
    setting: AutoDetection,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(documents) = global(cx) else {
        return;
    };
    let mut pending = Vec::new();
    for buffer in buffers {
        let id = buffer.entity_id();
        // Buffer.cpp:436-438: monitoring (tail -f) reloads by its own timer.
        if crate::commands::monitoring::monitored(id, cx) {
            continue;
        }
        let Some(path) = abs_path(&buffer, cx) else {
            continue;
        };
        let Some((changed, known)) = documents.check_file(id, on_disk(&path)) else {
            continue;
        };
        let dirty = buffer.read(cx).has_unsaved_edits();
        apply(&documents, &buffer, changed, cx);
        let Some(status) = changed.status else {
            continue;
        };
        if file_state::reaction(status, dirty, false, setting) != Reaction::Nothing {
            let deletion = if status == file_state::Status::Deleted {
                Deletion::capture(&documents, id, &path)
            } else {
                None
            };
            let initial_snapshot = buffer.read(cx).as_text_snapshot().clone();
            pending.push(Pending {
                documents: documents.clone(),
                buffer,
                path: path.display().to_string(),
                initial_path: path,
                initial_snapshot,
                status,
                known,
                setting,
                deletion,
            });
        }
    }
    if pending.is_empty() {
        return;
    }
    let workspace_id = cx.entity_id();
    let queues = cx.default_global::<PromptQueues>();
    if let Some(WorkspaceQueue::Running {
        pending: queued, ..
    }) = queues.by_workspace.get_mut(&workspace_id)
    {
        queued.extend(pending);
        return;
    }
    queues.next_generation = queues.next_generation.wrapping_add(1);
    let generation = queues.next_generation;
    queues.by_workspace.insert(
        workspace_id,
        WorkspaceQueue::Running {
            generation,
            pending: pending.into(),
        },
    );
    cx.spawn_in(window, async move |workspace, cx| {
        let app: &gpui::AsyncApp = cx;
        let mut guard = QueueGuard {
            workspace: workspace_id,
            generation,
            cx: app.clone(),
            disarmed: false,
        };
        loop {
            let next = cx.update(|_, cx| {
                let queues = cx.default_global::<PromptQueues>();
                let next = match queues.by_workspace.get_mut(&workspace_id) {
                    Some(WorkspaceQueue::Running {
                        generation: g,
                        pending,
                    }) if *g == generation => pending.pop_front(),
                    _ => None,
                };
                if next.is_none()
                    && matches!(
                        queues.by_workspace.get(&workspace_id),
                        Some(WorkspaceQueue::Running { generation: g, .. }) if *g == generation
                    )
                {
                    queues.by_workspace.remove(&workspace_id);
                }
                next
            })?;
            let Some(Pending {
                documents,
                buffer,
                path,
                initial_path,
                initial_snapshot,
                status,
                known,
                setting,
                deletion,
            }) = next
            else {
                guard.disarmed = true;
                break;
            };
            if status == file_state::Status::Deleted {
                let Ok(still_same) = cx.update(|_, cx| {
                    let buf = buffer.read(cx);
                    buf.version() == *initial_snapshot.version()
                        && abs_path(&buffer, cx).as_deref() == Some(initial_path.as_path())
                }) else {
                    continue;
                };
                if !still_same || on_disk(&initial_path).is_some() {
                    continue;
                }
                // `doCloseOrNot` (`Notepad_plus.cpp:2669-2678`): only its No closes, in
                // every view and unasked, and only while neither edits, Save As, nor file
                // recreation landed since deletion was detected.
                let fallback =
                    "The file \"$STR_REPLACE$\" doesn't exist anymore.\nKeep this file in editor?";
                let answer = ask_keep(&workspace, fallback, &path, cx).await;
                if answer == Some(true)
                    && let Some(deletion) = deletion
                {
                    deletion.acknowledge(&documents).await;
                }
                if answer == Some(false) {
                    let id = buffer.entity_id();
                    // From the app, not this window's update: the synchronous remove updates
                    // every window in the same turn as the final version/path check, never
                    // triggering Zed's SaveIntent::Skip reload.
                    let app: &gpui::AsyncApp = cx;
                    app.update(|cx| {
                        let buf = buffer.read(cx);
                        if buf.version() != *initial_snapshot.version()
                            || abs_path(&buffer, cx).as_deref() != Some(initial_path.as_path())
                            || on_disk(&initial_path).is_some()
                        {
                            return;
                        }
                        close_everywhere(id, cx);
                    });
                }
            } else {
                let turn = Turn {
                    documents: &documents,
                    buffer: &buffer,
                    path: &path,
                    status,
                    known,
                    setting,
                };
                reload_in_turn(turn, &workspace, cx).await;
            }
        }
        anyhow::Ok(())
    })
    .detach();
}

/// A changed file's turn in the queue.
struct Turn<'a> {
    documents: &'a Arc<Documents>,
    buffer: &'a Entity<Buffer>,
    path: &'a str,
    status: file_state::Status,
    known: Known,
    setting: AutoDetection,
}

/// A changed file's turn: `notifyBufferChanged`'s reaction from the buffer's dirty state now,
/// not when the queue was made, since text typed while an earlier file was asked about or
/// reloaded must not be reloaded over unasked (review 5, P1). Text typed while the file itself
/// is read abandons the reload (ADR 0016) and asks the dirty question; so does text typed while
/// a question waited. Notepad++ reloads synchronously, so neither can happen there.
async fn reload_in_turn(
    turn: Turn<'_>,
    workspace: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) {
    let Turn {
        documents,
        buffer,
        path,
        status,
        known,
        setting,
    } = turn;
    loop {
        let Ok((dirty, version)) = cx.update(|_, cx| {
            let buffer = buffer.read(cx);
            (buffer.has_unsaved_edits(), buffer.version())
        }) else {
            return;
        };
        let to_end = match file_state::reaction(status, dirty, false, setting) {
            Reaction::Reload { to_end } => to_end,
            Reaction::AskReload { dirty, to_end } => {
                // `doReloadOrNot` (`Notepad_plus.cpp:2650-2668`). The dirty question's default
                // is No (`MB_DEFBUTTON2`): NSAlert's first button takes Return.
                let (key, fallback, buttons) = if dirty {
                    (
                        "DoReloadOrNotAndLooseChange",
                        "\"$STR_REPLACE$\"\n\nThis file has been modified by another program.\nDo you want to reload it and lose the changes made in Notepad++?",
                        ["No", "Yes"],
                    )
                } else {
                    (
                        "DoReloadOrNot",
                        "\"$STR_REPLACE$\"\n\nThis file has been modified by another program.\nDo you want to reload it?",
                        ["Yes", "No"],
                    )
                };
                if !ask(workspace, key, fallback, &buttons, path, cx).await {
                    // Notepad_plus.cpp:6856-6862: the text stays, unsaved and out of sync.
                    let _ = cx.update(|_, cx| keep_unsynced(documents, buffer, known, cx));
                    return;
                }
                let typed = cx.update(|_, cx| buffer.read(cx).version() != version);
                if typed.unwrap_or(true) {
                    continue;
                }
                to_end
            }
            Reaction::Nothing | Reaction::AskKeep => return,
        };
        if !reload(documents, buffer, to_end, workspace, cx).await {
            return;
        }
    }
}

/// The read-only attribute and the deletion's unsaved state, at once (`Buffer.cpp:494-533`).
fn apply(documents: &Documents, buffer: &Entity<Buffer>, changed: Changed, cx: &mut App) {
    if let Some(read_only) = changed.read_only {
        buffer.update(cx, |buffer, cx| {
            // Zed keeps one read-only flag, as File › Set Read-Only's toggle does.
            match (read_only, buffer.capability()) {
                (true, Capability::ReadWrite) => buffer.set_capability(Capability::Read, cx),
                (false, Capability::Read) => buffer.set_capability(Capability::ReadWrite, cx),
                _ => {}
            }
        });
    }
    if changed.dirty && !buffer.read(cx).has_unsaved_edits() {
        documents.mark_unsaved(buffer, cx);
    }
}

/// Yes, or the silent reload: Tessera's armed reload, then `performPostReload`'s scroll to the
/// end in each view showing the buffer (`Notepad_plus.cpp:5313-5330`). True when it was
/// abandoned for text typed while the file was read, which that text keeps (ADR 0016).
async fn reload(
    documents: &Arc<Documents>,
    buffer: &Entity<Buffer>,
    to_end: bool,
    workspace: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> bool {
    let Ok((reloading, version)) = cx.update(|_, cx| {
        documents.arm_reload(buffer.entity_id());
        let version = buffer.read(cx).version();
        (buffer.update(cx, |buffer, cx| buffer.reload(cx)), version)
    }) else {
        return false;
    };
    // An abandoned reload drops its sender; so does a failed one, with nothing typed.
    if reloading.await.is_err() {
        return cx
            .update(|_, cx| buffer.read(cx).version() != version)
            .unwrap_or(false);
    }
    if !to_end {
        return false;
    }
    let id = buffer.entity_id();
    let _ = workspace.update_in(cx, |workspace, window, cx| {
        for pane in workspace.panes().to_vec() {
            let Some(editor) = pane
                .read(cx)
                .active_item()
                .and_then(|item| item.act_as::<Editor>(cx))
            else {
                continue;
            };
            let shows = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .is_some_and(|shown| shown.entity_id() == id);
            if shows {
                editor.update(cx, |editor, cx| {
                    editor.move_to_end(&editor::actions::MoveToEnd, window, cx)
                });
            }
        }
    });
    false
}

/// No: the buffer is unsaved, and Zed's own conflict state takes the new time so it does not ask
/// again (`Buffer::did_reload` with the saved version kept; probe
/// `acknowledged_time_silences_zeds_conflict`).
fn keep_unsynced(documents: &Documents, buffer: &Entity<Buffer>, known: Known, cx: &mut App) {
    if !buffer.read(cx).has_unsaved_edits() {
        documents.mark_unsaved(buffer, cx);
    }
    let mtime = known
        .modified
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| ::fs::MTime::from_seconds_and_nanos(since.as_secs(), since.subsec_nanos()));
    if buffer.read(cx).has_unsaved_edits() {
        buffer.update(cx, |buffer, cx| {
            let saved = buffer.saved_version().clone();
            let line_ending = buffer.line_ending();
            buffer.did_reload(saved, line_ending, mtime, cx);
        });
    }
}

/// The reload question: whether Yes was chosen. Ended unanswered, it is No, which keeps the text.
async fn ask(
    workspace: &gpui::WeakEntity<Workspace>,
    key: &str,
    fallback: &str,
    buttons: &[&str; 2],
    path: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> bool {
    let answer = workspace.update_in(cx, |_, window, cx| {
        let (_, text) = crate::localization::message(cx, key, "Reload", fallback, 0, Some(path));
        let level = if buttons[0] == "No" {
            PromptLevel::Warning
        } else {
            PromptLevel::Info
        };
        window.prompt(level, &text, None, buttons, cx)
    });
    let Ok(answer) = answer else {
        return false;
    };
    answer
        .await
        .ok()
        .is_some_and(|index| buttons.get(index) == Some(&"Yes"))
}

/// The deleted-file question: Some(true) for Yes, Some(false) for No, None unanswered.
async fn ask_keep(
    workspace: &gpui::WeakEntity<Workspace>,
    fallback: &str,
    path: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Option<bool> {
    let answer = workspace
        .update_in(cx, |_, window, cx| {
            let (_, text) = crate::localization::message(
                cx,
                "DoCloseOrNot",
                "Keep non existing file",
                fallback,
                0,
                Some(path),
            );
            window.prompt(PromptLevel::Info, &text, None, &["Yes", "No"], cx)
        })
        .ok()?;
    answer.await.ok().map(|index| index == 0)
}

impl Documents {
    /// The next reload of `buffer` is Tessera's own (VIEW-EXT-1's Yes or silent reload).
    pub(crate) fn arm_reload(&self, buffer: EntityId) {
        let mut state = self.lock();
        if let Some(document) = state.documents.get_mut(&buffer) {
            document.armed = true;
            document.watched = false;
            state
                .reload_triggers
                .retain(|&(id, kind)| !(id == buffer && kind == super::ReloadKind::Watched));
            state
                .reload_triggers
                .push_back((buffer, super::ReloadKind::Armed));
        }
    }

    /// `checkFileState` against what the document knew; None when nothing changed or the
    /// document has no record yet (it takes `on_disk` as its record then).
    fn check_file(&self, buffer: EntityId, on_disk: Option<OnDisk>) -> Option<(Changed, Known)> {
        let mut state = self.lock();
        let document = state.documents.get_mut(&buffer)?;
        // A save of its own is between its write and Zed's `Saved`: its time is not news.
        if !document.queued.is_empty() || !document.saved_as.is_empty() {
            return None;
        }
        let Some(known) = document.known.as_mut() else {
            document.known = Some(Known::read(on_disk));
            return None;
        };
        let changed = file_state::check(known, on_disk);
        (changed != Changed::default()).then_some((changed, *known))
    }

    /// A snapshot's payload went over the file: the document knows the file as the session
    /// recorded it (`originalFileLastModifTimestamp`), so the launch check sees a change since.
    pub(crate) fn restored_time(&self, buffer: EntityId, time: std::time::SystemTime) {
        if let Some(known) = self
            .lock()
            .documents
            .get_mut(&buffer)
            .and_then(|document| document.known.as_mut())
        {
            known.modified = Some(time);
        }
    }

    /// The file's last-write time the document knows (`Buffer::_timeStamp`), which a session
    /// records as `originalFileLastModifTimestamp`.
    pub(crate) fn known_time(&self, buffer: EntityId) -> Option<std::time::SystemTime> {
        self.lock()
            .documents
            .get(&buffer)?
            .known
            .and_then(|known| known.modified)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{Duration, SystemTime},
    };

    use gpui::{TestAppContext, VisualTestContext, WindowHandle};
    use workspace::MultiWorkspace;

    use super::*;

    struct Open {
        window: WindowHandle<MultiWorkspace>,
        workspace: Entity<Workspace>,
        paths: Vec<PathBuf>,
        _folder: tempfile::TempDir,
    }

    /// A window on the real disk with `files` as tabs, the last one active, and `Auto-detection`
    /// set to `setting`.
    async fn open(files: &[(&str, &str)], setting: &str, cx: &mut TestAppContext) -> Open {
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "Auto-detection",
                None,
                setting,
            )
        });
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let paths: Vec<PathBuf> = files
            .iter()
            .map(|(name, text)| {
                let path = root.join(name);
                std::fs::write(&path, text).expect("write");
                path
            })
            .collect();
        cx.update(|cx| crate::open_in_new_window(paths.clone(), app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let open = Open {
            window,
            workspace,
            paths,
            _folder: folder,
        };
        until(cx, |cx| {
            open.paths
                .iter()
                .all(|path| buffer_of(&open, path, cx).is_some())
        });
        open
    }

    #[track_caller]
    fn until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("condition never held");
    }

    /// Lets the real file system's threads and Zed's watcher run for a while.
    fn settle(cx: &mut TestAppContext) {
        for _ in 0..30 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn buffer_of(open: &Open, path: &Path, cx: &mut TestAppContext) -> Option<Entity<Buffer>> {
        open.workspace.read_with(cx, |workspace, cx| {
            workspace
                .items(cx)
                .filter_map(|item| item.act_as::<Editor>(cx))
                .filter_map(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                .find(|buffer| abs_path(buffer, cx).as_deref() == Some(path))
        })
    }

    /// Which of `open.paths` the visible tab shows: Zed opens files concurrently, so the last
    /// path is not always the active tab.
    fn shown_path(open: &Open, cx: &mut TestAppContext) -> usize {
        let shown = open.workspace.read_with(cx, |workspace, cx| {
            active_buffer(workspace.active_pane(), cx).and_then(|buffer| abs_path(&buffer, cx))
        });
        open.paths
            .iter()
            .position(|path| Some(path) == shown.as_ref())
            .expect("a visible tab")
    }

    fn text(open: &Open, at: usize, cx: &mut TestAppContext) -> String {
        let buffer = buffer_of(open, &open.paths[at], cx).expect("open");
        buffer.read_with(cx, |buffer, _| buffer.text())
    }

    fn unsaved(open: &Open, at: usize, cx: &mut TestAppContext) -> bool {
        let buffer = buffer_of(open, &open.paths[at], cx).expect("open");
        buffer.read_with(cx, |buffer, _| buffer.has_unsaved_edits())
    }

    /// Another program writes `text`, with a last-write time no earlier write had.
    fn change(path: &Path, text: &str) {
        static LATER: AtomicU64 = AtomicU64::new(100);
        std::fs::write(path, text).expect("write");
        let later = LATER.fetch_add(10, Ordering::SeqCst);
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open")
            .set_modified(SystemTime::now() + Duration::from_secs(later))
            .expect("time");
    }

    /// The user leaves the app and comes back.
    fn reactivate(open: &Open, cx: &mut TestAppContext) {
        settle(cx);
        VisualTestContext::from_window(open.window.into(), cx).deactivate_window();
        open.window
            .update(cx, |_, window, _| window.activate_window())
            .expect("window");
        settle(cx);
    }

    fn answer(cx: &mut TestAppContext, button: &str) -> String {
        let (message, _) = cx.pending_prompt().expect("a question");
        cx.simulate_prompt_answer(button);
        settle(cx);
        message
    }

    fn caret_at_end(open: &Open, cx: &mut TestAppContext) -> bool {
        open.window
            .update(cx, |_, _, cx| {
                let editor = open
                    .workspace
                    .read(cx)
                    .active_item_as::<Editor>(cx)
                    .expect("editor");
                editor.update(cx, |editor, cx| {
                    let end = editor.buffer().read(cx).len(cx);
                    let snapshot = editor.display_snapshot(cx);
                    editor
                        .selections
                        .newest::<editor::MultiBufferOffset>(&snapshot)
                        .head()
                        == end
                })
            })
            .expect("window")
    }

    /// Zed's own reload when its watcher sees the file change under a clean buffer
    /// (`BufferEvent::ReloadNeeded`, `buffer.rs:1809`; `project.rs:4130-4133`) is refused at the
    /// load door: `yes` asks first. Tessera's armed reload of the same change goes through.
    #[gpui::test]
    async fn zeds_watcher_reload_waits_for_the_check(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "yes", cx).await;
        change(&open.paths[0], "two\n");
        let buffer = buffer_of(&open, &open.paths[0], cx).expect("open");
        buffer.update(cx, |_, cx| cx.emit(language::BufferEvent::ReloadNeeded));
        settle(cx);
        assert_eq!(text(&open, 0, cx), "one\n");
        assert!(!cx.has_pending_prompt());
        reactivate(&open, cx);
        answer(cx, "Yes");
        until(cx, |cx| text(&open, 0, cx) == "two\n");
    }

    /// R1 (`docs/formal/FINDINGS-save.md`, variant b): a watcher event for the same change
    /// arrives while the Yes reload runs, so Zed starts a reload of its own (`project.rs`,
    /// `ReloadNeeded`) that would replace the Yes reload and claim its authorization. A key typed
    /// after the Yes, before that reload starts, is kept.
    #[gpui::test]
    async fn a_key_typed_after_yes_survives_a_late_watcher_reload(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "yes", cx).await;
        change(&open.paths[0], "two\n");
        let buffer = buffer_of(&open, &open.paths[0], cx).expect("open");
        reactivate(&open, cx);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Yes");
        // Only as far as the Yes starting its reload, whose own task has not run yet.
        while !buffer.read_with(cx, |buffer, _| buffer.is_reloading()) {
            assert!(cx.executor().tick(), "the Yes starts a reload");
        }
        buffer.update(cx, |_, cx| cx.emit(language::BufferEvent::ReloadNeeded));
        type_into(&open, 0, "k", cx);
        until(cx, |cx| {
            !buffer.read_with(cx, |buffer, _| buffer.is_reloading())
        });
        settle(cx);
        assert_eq!(text(&open, 0, cx), "kone\n", "the key survives");
        assert!(unsaved(&open, 0, cx));
    }

    /// `yes`: activation asks; Yes reloads.
    #[gpui::test]
    async fn yes_asks_and_yes_reloads(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "yes", cx).await;
        change(&open.paths[0], "two\n");
        reactivate(&open, cx);
        let message = answer(cx, "Yes");
        assert!(message.contains("modified by another program"), "{message}");
        assert!(message.contains("Do you want to reload it?"), "{message}");
        until(cx, |cx| text(&open, 0, cx) == "two\n");
        assert!(!unsaved(&open, 0, cx));
    }

    /// `yes`, No: the text stays, unsaved, and the next activation does not ask again
    /// (Notepad_plus.cpp:6856-6862).
    #[gpui::test]
    async fn yes_no_keeps_the_text_unsaved(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "yes", cx).await;
        change(&open.paths[0], "two\n");
        reactivate(&open, cx);
        answer(cx, "No");
        assert_eq!(text(&open, 0, cx), "one\n");
        assert!(unsaved(&open, 0, cx));
        reactivate(&open, cx);
        assert!(!cx.has_pending_prompt(), "the new time was recorded");
    }

    /// MAC-SAVE-2: keeping an edited buffer does not approve overwriting the disk revision.
    #[gpui::test]
    async fn saving_after_keep_needs_approval_for_the_current_disk_revision(
        cx: &mut TestAppContext,
    ) {
        let open = open(&[("a.txt", "original\n")], "yes", cx).await;
        let path = &open.paths[0];
        let save = |cx: &mut TestAppContext| {
            cx.dispatch_action(open.window.into(), workspace::Save { save_intent: None });
            settle(cx);
            let (message, detail) = cx
                .pending_prompt()
                .expect("Save must ask about the external edit after Keep");
            assert!(
                message.contains("a.txt") || detail.contains("a.txt"),
                "the warning should name the file: {message} {detail}"
            );
        };
        type_into(&open, 0, "mine ", cx);
        change(path, "another editor\n");
        reactivate(&open, cx);
        answer(cx, "No");

        save(cx);
        answer(cx, "Cancel");
        assert_eq!(
            std::fs::read_to_string(path).expect("disk"),
            "another editor\n"
        );
        assert_eq!(text(&open, 0, cx), "mine original\n");
        assert!(unsaved(&open, 0, cx));

        save(cx);
        answer(cx, "Overwrite");
        until(cx, |cx| !unsaved(&open, 0, cx));
        assert_eq!(
            std::fs::read_to_string(path).expect("disk"),
            "mine original\n"
        );

        type_into(&open, 0, "one more edit: ", cx);
        change(path, "next external edit\n");
        reactivate(&open, cx);
        answer(cx, "No");
        save(cx);
        change(path, "newer external edit\n");
        answer(cx, "Overwrite");
        assert_eq!(
            std::fs::read_to_string(path).expect("disk"),
            "newer external edit\n"
        );
        assert_eq!(text(&open, 0, cx), "one more edit: mine original\n");
        assert!(unsaved(&open, 0, cx));

        if cx.has_pending_prompt() {
            answer(cx, "OK");
        }
        let buffer = buffer_of(&open, path, cx).expect("open document");
        buffer.update(cx, |buffer, _| buffer.set_conflict());
        assert!(buffer.read_with(cx, |buffer, _| buffer.has_conflict()));
        cx.update(|cx| crate::tessera_defaults::CONFIRM_OVERWRITE_CHANGED_FILE.set(false, cx));
        cx.dispatch_action(open.window.into(), workspace::Save { save_intent: None });
        until(cx, |cx| cx.has_pending_prompt() || !unsaved(&open, 0, cx));
        assert!(
            !cx.has_pending_prompt(),
            "only Tessera asks about disk revisions"
        );
        assert_eq!(
            std::fs::read_to_string(path).expect("disk"),
            "one more edit: mine original\n"
        );
    }

    #[gpui::test]
    async fn reload_checks_an_edit_after_our_save_publishes(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "original\n")], "yes", cx).await;
        let path = &open.paths[0];
        type_into(&open, 0, "mine ", cx);
        let landing = crate::fs::gate::hold_landings(path);
        cx.dispatch_action(open.window.into(), workspace::Save { save_intent: None });
        until(cx, |_| landing.reached() == 1);
        assert_eq!(
            std::fs::read_to_string(path).expect("disk"),
            "mine original\n"
        );
        change(path, "edited after publication\n");
        landing.open();
        until(cx, |cx| !unsaved(&open, 0, cx));

        reactivate(&open, cx);
        let message = answer(cx, "No");
        assert!(message.contains("Do you want to reload it?"), "{message}");
        assert_eq!(text(&open, 0, cx), "mine original\n");
        assert_eq!(
            std::fs::read_to_string(path).expect("disk"),
            "edited after publication\n"
        );
    }

    /// `auto`: a clean buffer reloads without a question; a dirty one is still asked, warned of
    /// its lost changes, with No first.
    #[gpui::test]
    async fn auto_reloads_clean_and_asks_dirty(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "auto", cx).await;
        change(&open.paths[0], "two\n");
        reactivate(&open, cx);
        assert!(!cx.has_pending_prompt());
        until(cx, |cx| text(&open, 0, cx) == "two\n");
        let buffer = buffer_of(&open, &open.paths[0], cx).expect("open");
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "mine ")], None, cx));
        change(&open.paths[0], "three\n");
        reactivate(&open, cx);
        let message = answer(cx, "No");
        assert!(message.contains("lose the changes"), "{message}");
        assert_eq!(text(&open, 0, cx), "mine two\n");
        assert!(unsaved(&open, 0, cx));
    }

    /// The user leaves the app and comes back, and the test steps the tasks one at a time until
    /// `started` holds: nothing after that has run yet.
    fn reactivate_until(
        open: &Open,
        cx: &mut TestAppContext,
        mut started: impl FnMut(&mut TestAppContext) -> bool,
    ) {
        settle(cx);
        VisualTestContext::from_window(open.window.into(), cx).deactivate_window();
        open.window
            .update(cx, |_, window, _| window.activate_window())
            .expect("window");
        for _ in 0..100_000 {
            if started(cx) {
                return;
            }
            if !cx.executor().tick() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        panic!("never started");
    }

    fn reloading(open: &Open, at: usize, cx: &mut TestAppContext) -> bool {
        let buffer = buffer_of(open, &open.paths[at], cx).expect("open");
        buffer.read_with(cx, |buffer, _| buffer.is_reloading())
    }

    fn type_into(open: &Open, at: usize, text: &str, cx: &mut TestAppContext) {
        let buffer = buffer_of(open, &open.paths[at], cx).expect("open");
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, text)], None, cx));
    }

    /// `autoOld`, two clean files changed: text typed into the second while the first reloads
    /// is not reloaded over; its turn asks the dirty question (`doReloadOrNot`,
    /// `Notepad_plus.cpp:2650-2668`), and No keeps it (review 5, P1).
    #[gpui::test]
    async fn a_queued_reload_asks_when_its_buffer_became_dirty(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "a\n"), ("b.txt", "b\n")], "autoOld", cx).await;
        change(&open.paths[0], "a2\n");
        change(&open.paths[1], "b2\n");
        let mut first = None;
        reactivate_until(&open, cx, |cx| {
            first = (0..2).find(|&at| reloading(&open, at, cx));
            first.is_some()
        });
        let second = 1 - first.expect("one reloads first");
        type_into(&open, second, "mine ", cx);
        until(cx, |cx| cx.has_pending_prompt());
        let message = answer(cx, "No");
        assert!(message.contains("lose the changes"), "{message}");
        let names = ["a", "b"];
        assert_eq!(text(&open, second, cx), format!("mine {}\n", names[second]));
        assert!(unsaved(&open, second, cx));
        assert_eq!(
            text(&open, first.expect("first"), cx),
            format!("{}2\n", names[1 - second])
        );
    }

    /// `auto`: text typed while the file is being read for its silent reload is kept, and the
    /// dirty question is asked; Yes then reloads (review 5, P1).
    #[gpui::test]
    async fn an_edit_during_its_own_reload_asks(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "auto", cx).await;
        change(&open.paths[0], "two\n");
        reactivate_until(&open, cx, |cx| reloading(&open, 0, cx));
        type_into(&open, 0, "mine ", cx);
        until(cx, |cx| cx.has_pending_prompt());
        assert_eq!(text(&open, 0, cx), "mine one\n");
        let message = answer(cx, "Yes");
        assert!(message.contains("lose the changes"), "{message}");
        until(cx, |cx| text(&open, 0, cx) == "two\n");
        assert!(!unsaved(&open, 0, cx));
    }

    /// `no`: nothing is checked.
    #[gpui::test]
    async fn no_never_checks(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "no", cx).await;
        change(&open.paths[0], "two\n");
        reactivate(&open, cx);
        assert!(!cx.has_pending_prompt());
        assert_eq!(text(&open, 0, cx), "one\n");
    }

    /// `Update2End`: asked, and Yes scrolls to the end (`performPostReload`).
    #[gpui::test]
    async fn update2end_asks_then_goes_to_the_end(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "Update2End", cx).await;
        change(&open.paths[0], "one\ntwo\nthree\n");
        reactivate(&open, cx);
        answer(cx, "Yes");
        until(cx, |cx| text(&open, 0, cx) == "one\ntwo\nthree\n");
        until(cx, |cx| caret_at_end(&open, cx));
    }

    /// `autoUpdate2End`: no question, and the end.
    #[gpui::test]
    async fn auto_update2end_reloads_to_the_end(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "autoUpdate2End", cx).await;
        change(&open.paths[0], "one\ntwo\n");
        reactivate(&open, cx);
        assert!(!cx.has_pending_prompt());
        until(cx, |cx| text(&open, 0, cx) == "one\ntwo\n");
        until(cx, |cx| caret_at_end(&open, cx));
    }

    /// The `…Old` values check every open file on activation, an inactive tab included;
    /// `yes` checks only the visible one.
    #[gpui::test]
    async fn old_values_check_every_file(cx: &mut TestAppContext) {
        for (setting, inactive_reloads) in [
            ("autoOld", true),
            ("autoUpdate2EndOld", true),
            ("auto", false),
        ] {
            let open = open(&[("a.txt", "a\n"), ("b.txt", "b\n")], setting, cx).await;
            let shown = shown_path(&open, cx);
            change(&open.paths[0], "a2\n");
            change(&open.paths[1], "b2\n");
            reactivate(&open, cx);
            until(cx, |cx| text(&open, shown, cx).ends_with("2\n"));
            settle(cx);
            assert_eq!(
                text(&open, 1 - shown, cx).ends_with("2\n"),
                inactive_reloads,
                "{setting}: the inactive tab"
            );
            open.window
                .update(cx, |_, window, _| window.remove_window())
                .expect("window");
            settle(cx);
        }
    }

    /// `yesOld` and `Update2EndOld` ask for every changed file in turn; tab activation alone
    /// checks nothing under them (Notepad_plus.cpp:7081-7088).
    #[gpui::test]
    async fn yes_old_asks_for_each_file(cx: &mut TestAppContext) {
        for setting in ["yesOld", "Update2EndOld"] {
            let open = open(&[("a.txt", "a\n"), ("b.txt", "b\n")], setting, cx).await;
            change(&open.paths[0], "a2\n");
            // Showing the other tab checks nothing.
            open.window
                .update(cx, |_, window, cx| {
                    open.workspace.update(cx, |workspace, cx| {
                        workspace.active_pane().update(cx, |pane, cx| {
                            let other = 1 - pane.active_item_index();
                            pane.activate_item(other, true, true, window, cx)
                        })
                    })
                })
                .expect("window");
            settle(cx);
            assert!(!cx.has_pending_prompt(), "{setting}: tab activation");
            change(&open.paths[1], "b2\n");
            reactivate(&open, cx);
            answer(cx, "Yes");
            answer(cx, "Yes");
            until(cx, |cx| {
                text(&open, 0, cx) == "a2\n" && text(&open, 1, cx) == "b2\n"
            });
            open.window
                .update(cx, |_, window, _| window.remove_window())
                .expect("window");
            settle(cx);
        }
    }

    /// `yes` checks the tab that becomes active (Notepad_plus.cpp:7081-7088).
    #[gpui::test]
    async fn tab_activation_checks_that_file(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "a\n"), ("b.txt", "b\n")], "yes", cx).await;
        // Zed opens the files concurrently, so the tabs' order is not the paths'.
        let inactive = 1 - open.workspace.read_with(cx, |workspace, cx| {
            workspace.active_pane().read(cx).active_item_index()
        });
        let hidden = open.workspace.read_with(cx, |workspace, cx| {
            let item = workspace
                .active_pane()
                .read(cx)
                .item_for_index(inactive)?
                .boxed_clone();
            let editor = item.act_as::<Editor>(cx)?;
            let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
            abs_path(&buffer, cx)
        });
        let at = open
            .paths
            .iter()
            .position(|path| Some(path) == hidden.as_ref())
            .expect("the inactive tab's file");
        change(&open.paths[at], "a2\n");
        settle(cx);
        open.window
            .update(cx, |_, window, cx| {
                open.workspace.update(cx, |workspace, cx| {
                    workspace.active_pane().update(cx, |pane, cx| {
                        pane.activate_item(inactive, true, true, window, cx)
                    })
                })
            })
            .expect("window");
        settle(cx);
        answer(cx, "Yes");
        until(cx, |cx| text(&open, at, cx) == "a2\n");
    }

    /// Deletion: the buffer becomes unsaved and "Keep this file in editor?" is asked; Yes keeps
    /// it, No closes it unasked (Notepad_plus.cpp:6896-6930).
    #[gpui::test]
    async fn a_deleted_file_is_kept_or_closed(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "a\n"), ("b.txt", "b\n")], "yes", cx).await;
        // The visible tab's file.
        let shown = open
            .workspace
            .read_with(cx, |workspace, cx| {
                active_buffer(workspace.active_pane(), cx)
            })
            .expect("a tab");
        let at = (0..2)
            .find(|&at| buffer_of(&open, &open.paths[at], cx).as_ref() == Some(&shown))
            .expect("shown");
        std::fs::remove_file(&open.paths[at]).expect("remove");
        reactivate(&open, cx);
        let message = answer(cx, "Yes");
        assert!(message.contains("doesn't exist anymore"), "{message}");
        assert!(unsaved(&open, at, cx), "kept, unsaved");
        reactivate(&open, cx);
        assert!(!cx.has_pending_prompt(), "still gone is no change");
        // Back from its grave: the dirty question.
        change(&open.paths[at], "b again\n");
        reactivate(&open, cx);
        let message = answer(cx, "No");
        assert!(message.contains("lose the changes"), "{message}");
        std::fs::remove_file(&open.paths[at]).expect("remove");
        reactivate(&open, cx);
        answer(cx, "No");
        until(cx, |cx| buffer_of(&open, &open.paths[at], cx).is_none());
        assert!(!cx.has_pending_prompt(), "closed without a save question");
    }

    /// A change of the read-only attribute alone changes the buffer's, with no question
    /// (Buffer.cpp:528-533).
    #[gpui::test]
    async fn the_read_only_attribute_follows_the_file(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;
        let open = open(&[("a.txt", "a\n")], "yes", cx).await;
        let path = open.paths[0].clone();
        let modified = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .expect("time");
        let set = |mode: u32| {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("mode");
            std::fs::File::open(&path)
                .and_then(|file| file.set_modified(modified))
                .expect("time");
        };
        let capability = |cx: &mut TestAppContext| {
            let buffer = buffer_of(&open, &open.paths[0], cx).expect("open");
            buffer.read_with(cx, |buffer, _| buffer.capability())
        };
        set(0o444);
        reactivate(&open, cx);
        assert!(!cx.has_pending_prompt());
        assert_eq!(capability(cx), Capability::Read);
        set(0o644);
        reactivate(&open, cx);
        assert_eq!(capability(cx), Capability::ReadWrite);
    }

    #[gpui::test]
    async fn stale_queue_guard_drop_does_not_remove_newer_generation(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "a\n")], "yes", cx).await;
        let workspace_id = open.workspace.entity_id();
        cx.update(|cx| {
            let queues = cx.default_global::<super::PromptQueues>();
            queues.by_workspace.insert(
                workspace_id,
                super::WorkspaceQueue::Running {
                    generation: 2,
                    pending: std::collections::VecDeque::new(),
                },
            );
            let stale_guard = super::QueueGuard {
                workspace: workspace_id,
                generation: 1,
                cx: cx.to_async(),
                disarmed: false,
            };
            drop(stale_guard);
        });
        cx.run_until_parked();
        let still_running = cx.read(|cx| {
            matches!(
                cx.global::<super::PromptQueues>()
                    .by_workspace
                    .get(&workspace_id),
                Some(super::WorkspaceQueue::Running { generation: 2, .. })
            )
        });
        assert!(
            still_running,
            "an old-generation QueueGuard must not remove a newer running queue"
        );
    }

    #[gpui::test]
    async fn manual_read_only_survives_external_reload(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "auto", cx).await;
        let buffer = buffer_of(&open, &open.paths[0], cx).expect("open");
        buffer.update(cx, |buffer, cx| buffer.set_capability(Capability::Read, cx));
        assert_eq!(
            buffer.read_with(cx, |buffer, _| buffer.capability()),
            Capability::Read
        );
        change(&open.paths[0], "two\n");
        reactivate(&open, cx);
        until(cx, |cx| text(&open, 0, cx) == "two\n");
        assert_eq!(
            buffer.read_with(cx, |buffer, _| buffer.capability()),
            Capability::Read,
            "manual Edit > Read-Only must survive an external file reload"
        );
    }

    #[gpui::test]
    async fn disk_read_only_clears_when_file_becomes_writable_on_reload(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;
        let open = open(&[("a.txt", "one\n")], "auto", cx).await;
        let path = open.paths[0].clone();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("chmod");
        reactivate(&open, cx);
        let buffer = buffer_of(&open, &path, cx).expect("open");
        assert_eq!(
            buffer.read_with(cx, |buffer, _| buffer.capability()),
            Capability::Read
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        change(&path, "two\n");
        reactivate(&open, cx);
        until(cx, |cx| text(&open, 0, cx) == "two\n");
        assert_eq!(
            buffer.read_with(cx, |buffer, _| buffer.capability()),
            Capability::ReadWrite,
            "a file read-only on disk must become writable after chmod +w and reload"
        );
    }

    #[gpui::test]
    async fn cleared_manual_read_only_stays_writable_on_external_reload(cx: &mut TestAppContext) {
        let open = open(&[("a.txt", "one\n")], "auto", cx).await;
        let buffer = buffer_of(&open, &open.paths[0], cx).expect("open");
        buffer.update(cx, |buffer, cx| buffer.set_capability(Capability::Read, cx));
        change(&open.paths[0], "two\n");
        buffer.update(cx, |buffer, cx| {
            buffer.set_capability(Capability::ReadWrite, cx);
        });
        reactivate(&open, cx);
        until(cx, |cx| text(&open, 0, cx) == "two\n");
        assert_eq!(
            buffer.read_with(cx, |buffer, _| buffer.capability()),
            Capability::ReadWrite,
            "clearing manual Edit > Read-Only must stay ReadWrite across external reload"
        );
    }
}
