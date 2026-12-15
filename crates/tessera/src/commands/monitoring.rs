//! View › Monitoring (tail -f) (VIEW-MON-1 in docs/spec/03-editing.md; `IDM_VIEW_MONITORING`,
//! NppCommands.cpp:2908-2945).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use editor::Editor;
use gpui::{App, AsyncApp, Context, Entity, EntityId, Global, PromptLevel, WeakEntity, Window};
use language::{Buffer, Capability};
use workspace::{Item as _, Workspace};

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: Monitoring rereads the file on disk
/// (ADR 0021; `tessera-cli run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &["IDM_VIEW_MONITORING"];

/// `monitorFileOnChange`'s wait (NppIO.cpp:98, 250 ms), which is also its refresh limit
/// (`:127`).
const PERIOD: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MonitorCapability {
    AlreadyReadOnly,
    SetByMonitor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MonitorPhase {
    Active {
        generation: u64,
        capability: MonitorCapability,
    },
}

/// The monitored documents (`Buffer::_isMonitoringOn`, Buffer.h:395-408).
#[derive(Default)]
struct Monitoring {
    next_generation: u64,
    active: HashMap<EntityId, MonitorPhase>,
}

impl Global for Monitoring {}

pub(crate) fn run(
    _name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return super::done();
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return super::done();
    };
    if monitored(buffer.entity_id(), cx) {
        stop(&buffer, cx);
        return super::done();
    }
    let path = buffer
        .read(cx)
        .file()
        .and_then(|file| file.as_local())
        .map(|file| file.abs_path(cx))
        .filter(|path| path.exists());
    // NppCommands.cpp:2916-2944: the file must exist (`DocNoExistToMonitor`), and the document
    // must be saved (`DocTooDirtyToMonitor`).
    let refusal = match &path {
        None => Some((
            "DocNoExistToMonitor",
            "The file should exist to be monitored.",
        )),
        Some(_) if buffer.read(cx).has_unsaved_edits() => Some((
            "DocTooDirtyToMonitor",
            "The document is dirty. Please save the modification before monitoring it.",
        )),
        Some(_) => None,
    };
    if let Some((key, text)) = refusal {
        let (title, text) =
            crate::localization::message(cx, key, "Monitoring problem", text, 0, None);
        let answer = window.prompt(PromptLevel::Warning, &title, Some(&text), &["OK"], cx);
        return cx.spawn(async move |_, _| {
            answer.await.ok();
            Ok(())
        });
    }
    let Some(path) = path else {
        return super::done();
    };
    start(buffer, path, workspace, window, cx);
    super::done()
}

/// `-monitor` and `-monitoringMode` (`monitoringStartOrStopAndUpdateUI` and
/// `createMonitoringThread` at `Notepad_plus.cpp:7190-7194` and `NppIO.cpp:466-470`): `buffer`'s
/// file is monitored at once, without View › Monitoring's questions, unless it already is or has
/// no file.
pub(crate) fn monitor(
    buffer: Entity<Buffer>,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if monitored(buffer.entity_id(), cx) {
        return;
    }
    let path = buffer
        .read(cx)
        .file()
        .and_then(|file| file.as_local())
        .map(|file| file.abs_path(cx));
    if let Some(path) = path {
        start(buffer, path, workspace, window, cx);
    }
}

/// Whether `buffer` is monitored.
pub(crate) fn monitored(buffer: EntityId, cx: &App) -> bool {
    cx.try_global::<Monitoring>().is_some_and(|monitoring| {
        matches!(
            monitoring.active.get(&buffer),
            Some(MonitorPhase::Active { .. })
        )
    })
}

fn is_generation_active(buffer: EntityId, generation: u64, cx: &App) -> bool {
    cx.try_global::<Monitoring>().is_some_and(|monitoring| {
        matches!(
            monitoring.active.get(&buffer),
            Some(MonitorPhase::Active { generation: current, .. }) if *current == generation
        )
    })
}

struct MonitorGuard {
    buffer: WeakEntity<Buffer>,
    id: EntityId,
    generation: u64,
    app: AsyncApp,
    disarmed: bool,
}

impl MonitorGuard {
    fn stop_now(&mut self, cx: &mut App) {
        self.disarmed = true;
        stop_for(&self.buffer, self.id, Some(self.generation), cx);
    }
}

impl Drop for MonitorGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let buffer = self.buffer.clone();
        let id = self.id;
        let generation = self.generation;
        self.app
            .spawn(async move |cx| {
                cx.update(|cx| stop_for(&buffer, id, Some(generation), cx));
            })
            .detach();
    }
}

/// `monitoringStartOrStopAndUpdateUI(buf, true)` and `createMonitoringThread`
/// (Notepad_plus.cpp:9218-9239): the document becomes read-only and its file is watched. A change
/// of its time or size reloads it through File › Reload's path (`Editor::reload`, the document
/// door's bound read; nothing is written) and puts every view of it at its end
/// (`SCI_DOCUMENTEND`, Notepad_plus.cpp:6882-6903). A file that is gone stops the monitoring
/// (NppIO.cpp:129-133), and so does closing the document's last tab (NppIO.cpp:912-916).
fn start(
    buffer: Entity<Buffer>,
    path: PathBuf,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let id = buffer.entity_id();
    let monitor_cap = buffer.update(cx, |buffer, cx| {
        if buffer.capability() == Capability::ReadWrite {
            buffer.set_capability(Capability::Read, cx);
            MonitorCapability::SetByMonitor
        } else {
            MonitorCapability::AlreadyReadOnly
        }
    });
    let monitoring = cx.default_global::<Monitoring>();
    monitoring.next_generation = monitoring.next_generation.wrapping_add(1);
    let generation = monitoring.next_generation;
    monitoring.active.insert(
        id,
        MonitorPhase::Active {
            generation,
            capability: monitor_cap,
        },
    );
    crate::menus::refresh(cx);
    let project = workspace.project().clone();
    let app = cx.to_async();
    let weak_buffer = buffer.downgrade();
    cx.spawn_in(window, async move |workspace, cx| {
        let mut guard = MonitorGuard {
            buffer: weak_buffer,
            id,
            generation,
            app: app.clone(),
            disarmed: false,
        };
        let mut seen = stamp(&path);
        loop {
            cx.background_executor().timer(PERIOD).await;
            if !app.update(|cx| is_generation_active(id, generation, cx)) {
                guard.disarmed = true;
                return;
            }
            let editors = workspace
                .read_with(cx, |workspace, cx| editors_of(workspace, &buffer, cx))
                .unwrap_or_default();
            let now = stamp(&path);
            if editors.is_empty() || now.is_none() {
                app.update(|cx| guard.stop_now(cx));
                return;
            }
            if now == seen {
                continue;
            }
            seen = now;
            let reloading = editors[0].update_in(cx, |editor, window, cx| {
                if let Some(documents) = crate::documents::global(cx) {
                    documents.arm_reload(id);
                }
                editor.reload(project.clone(), window, cx)
            });
            let Ok(reloading) = reloading else {
                app.update(|cx| guard.stop_now(cx));
                return;
            };
            let reloaded = reloading.await;
            if !app.update(|cx| is_generation_active(id, generation, cx)) {
                guard.disarmed = true;
                return;
            }
            if let Err(error) = reloaded {
                log::error!("monitoring {}: {error:#}", path.display());
                continue;
            }
            for editor in editors {
                editor
                    .update_in(cx, |editor, window, cx| {
                        editor.move_to_end(&editor::actions::MoveToEnd, window, cx)
                    })
                    .ok();
            }
        }
    })
    .detach();
}

/// `monitoringStartOrStopAndUpdateUI(buf, false)`: not monitored, and no longer read-only if
/// monitoring itself set it.
fn stop(buffer: &Entity<Buffer>, cx: &mut App) {
    stop_for(&buffer.downgrade(), buffer.entity_id(), None, cx);
}

fn stop_for(
    buffer: &WeakEntity<Buffer>,
    id: EntityId,
    expected_generation: Option<u64>,
    cx: &mut App,
) {
    let Some(monitoring) = cx.try_global::<Monitoring>() else {
        return;
    };
    let Some(MonitorPhase::Active {
        generation,
        capability,
    }) = monitoring.active.get(&id).copied()
    else {
        return;
    };
    if expected_generation.is_some_and(|expected| expected != generation) {
        return;
    }
    cx.default_global::<Monitoring>().active.remove(&id);
    if capability == MonitorCapability::SetByMonitor
        && let Some(buffer) = buffer.upgrade()
    {
        buffer.update(cx, |buffer, cx| {
            if buffer.capability() == Capability::Read {
                buffer.set_capability(Capability::ReadWrite, cx);
            }
        });
    }
    crate::menus::refresh(cx);
}

/// The file's modification time and size, what `CReadFileChanges` compares (ReadFileChanges.cpp).
fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

fn editors_of(workspace: &Workspace, buffer: &Entity<Buffer>, cx: &App) -> Vec<Entity<Editor>> {
    workspace
        .items_of_type::<Editor>(cx)
        .filter(|editor| editor.read(cx).buffer().read(cx).as_singleton().as_ref() == Some(buffer))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::time::Duration;

    use editor::{Editor, ToOffset as _};
    use gpui::{Entity, TestAppContext, WindowHandle};
    use language::{Buffer, Capability};
    use workspace::MultiWorkspace;

    fn run(cx: &mut TestAppContext, window: WindowHandle<MultiWorkspace>) {
        window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    crate::commands::run("IDM_VIEW_MONITORING", workspace, window, cx)
                        .expect("performed")
                        .detach();
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
        for _ in 0..500 {
            // The poll's timer runs on the test executor's clock.
            cx.executor().advance_clock(super::PERIOD);
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("condition never held");
    }

    fn capability(cx: &mut TestAppContext, buffer: &Entity<Buffer>) -> Capability {
        buffer.read_with(cx, |buffer, _| buffer.capability())
    }

    fn caret_at_end(cx: &mut TestAppContext, window: WindowHandle<MultiWorkspace>) -> bool {
        window
            .read_with(cx, |multi, cx| {
                let editor = multi
                    .workspace()
                    .read(cx)
                    .active_item_as::<Editor>(cx)
                    .expect("an editor");
                let editor = editor.read(cx);
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let head = editor
                    .selections
                    .newest_anchor()
                    .head()
                    .to_offset(&snapshot);
                head.0 == snapshot.len().0
            })
            .expect("window")
    }

    /// NppCommands.cpp:2908-2945 and `monitorFileOnChange` (NppIO.cpp:66-158): monitoring makes
    /// the document read-only; a change on disk reloads it and goes to its end
    /// (Notepad_plus.cpp:6882-6903); turning it off clears the read-only flag. Nothing is written.
    #[gpui::test]
    async fn monitoring_reloads_read_only_to_end(cx: &mut TestAppContext) {
        let (_folder, path, window, buffer) =
            crate::tests::one_document("log.txt", b"one\n", cx).await;
        run(cx, window);
        assert_eq!(capability(cx, &buffer), Capability::Read);
        assert!(cx.read(|cx| super::monitored(buffer.entity_id(), cx)));
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open")
            .write_all(b"two\nthree\n")
            .expect("append");
        until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text()) == "one\ntwo\nthree\n"
        });
        until(cx, |cx| caret_at_end(cx, window));
        assert_eq!(capability(cx, &buffer), Capability::Read);
        assert_eq!(std::fs::read(&path).expect("read"), b"one\ntwo\nthree\n");
        run(cx, window);
        assert_eq!(capability(cx, &buffer), Capability::ReadWrite);
        assert!(!cx.read(|cx| super::monitored(buffer.entity_id(), cx)));
    }

    /// NppCommands.cpp:2920-2926: a dirty document is refused with Notepad++'s message
    /// (`DocTooDirtyToMonitor`).
    #[gpui::test]
    async fn a_dirty_document_is_not_monitored(cx: &mut TestAppContext) {
        let (_folder, _path, window, buffer) =
            crate::tests::one_document("log.txt", b"one\n", cx).await;
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "x")], None, cx));
        run(cx, window);
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let (title, text) = cx.pending_prompt().expect("a message");
        assert_eq!(title, "Monitoring problem");
        assert_eq!(
            text,
            "The document is dirty. Please save the modification before monitoring it."
        );
        cx.simulate_prompt_answer("OK");
        assert!(!cx.read(|cx| super::monitored(buffer.entity_id(), cx)));
        assert_eq!(
            buffer.read_with(cx, |buffer, _| buffer.capability()),
            Capability::ReadWrite
        );
    }

    /// `monitorFileOnChange` (NppIO.cpp:129-133): a deleted file stops the monitoring
    /// (`NPPM_INTERNAL_STOPMONITORING`, NppBigSwitch.cpp:2512-2517), and its read-only flag goes.
    #[gpui::test]
    async fn a_deleted_file_stops_the_monitoring(cx: &mut TestAppContext) {
        let (_folder, path, window, buffer) =
            crate::tests::one_document("log.txt", b"one\n", cx).await;
        run(cx, window);
        assert!(cx.read(|cx| super::monitored(buffer.entity_id(), cx)));
        std::fs::remove_file(&path).expect("delete");
        until(cx, |cx| {
            !cx.read(|cx| super::monitored(buffer.entity_id(), cx))
        });
        assert_eq!(capability(cx, &buffer), Capability::ReadWrite);
    }

    #[gpui::test]
    async fn closing_window_while_monitoring_restores_capability_and_stops(
        cx: &mut TestAppContext,
    ) {
        let (_folder, _path, window, buffer) =
            crate::tests::one_document("log.txt", b"one\n", cx).await;
        run(cx, window);
        assert!(cx.read(|cx| super::monitored(buffer.entity_id(), cx)));
        assert_eq!(capability(cx, &buffer), Capability::Read);

        window
            .update(cx, |_, window, _| window.remove_window())
            .expect("remove window");
        until(cx, |cx| {
            !cx.read(|cx| super::monitored(buffer.entity_id(), cx))
        });
        assert_eq!(
            capability(cx, &buffer),
            Capability::ReadWrite,
            "closing the monitored window must not leave Capability::Read stuck"
        );
    }

    #[gpui::test]
    async fn rapid_toggle_does_not_let_stale_task_interfere(cx: &mut TestAppContext) {
        let (_folder, path, window, buffer) =
            crate::tests::one_document("log.txt", b"one\n", cx).await;
        run(cx, window);
        // Stop and immediately restart before PERIOD elapses so the old task is still sleeping.
        run(cx, window);
        run(cx, window);
        let generation = cx.read(|cx| {
            match cx
                .global::<super::Monitoring>()
                .active
                .get(&buffer.entity_id())
            {
                Some(super::MonitorPhase::Active { generation, .. }) => *generation,
                None => 0,
            }
        });
        assert!(generation >= 2);
        // Advance past PERIOD: the stale gen-1 task exits without stopping gen-2.
        cx.executor().advance_clock(super::PERIOD);
        cx.run_until_parked();
        assert!(cx.read(|cx| super::monitored(buffer.entity_id(), cx)));
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open")
            .write_all(b"two\n")
            .expect("append");
        until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text()) == "one\ntwo\n"
        });
        assert_eq!(capability(cx, &buffer), Capability::Read);
        run(cx, window);
        assert!(!cx.read(|cx| super::monitored(buffer.entity_id(), cx)));
        assert_eq!(capability(cx, &buffer), Capability::ReadWrite);
    }
}
