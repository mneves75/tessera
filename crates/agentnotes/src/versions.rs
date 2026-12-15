//! Note version history modal (plan U18): lists saved snapshots for the active note from
//! `notes_core::Versions` and restores a chosen version atomically through `safe_save`.

use std::{
    path::PathBuf,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use editor::Editor;
use gpui::{
    App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, WeakEntity, Window, px,
};
use notes_core::{Version, Versions};
use theme::ActiveTheme as _;
use ui::{Button, ButtonStyle, Color, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{ModalView, Workspace};

use crate::fs::NotesFs;

pub struct VersionsView {
    workspace: WeakEntity<Workspace>,
    note: PathBuf,
    note_title: String,
    versions: Arc<Versions>,
    entries: Option<Result<Vec<Version>, String>>,
    error: Option<String>,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for VersionsView {}

impl Focusable for VersionsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for VersionsView {}

impl VersionsView {
    pub fn open_for_active(
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let Some(note) = active_note_path(workspace, cx) else {
            crate::app::show_notice(
                workspace,
                "Abra uma nota para ver o histórico de versões.".to_owned(),
                cx,
            );
            return;
        };
        let Some(versions) = cx.try_global::<NotesFs>().and_then(NotesFs::versions) else {
            crate::app::show_notice(
                workspace,
                "O histórico de versões não está disponível.".to_owned(),
                cx,
            );
            return;
        };
        let note_title = note
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| note.display().to_string());
        let weak = cx.entity().downgrade();
        workspace.toggle_modal(window, cx, |window, cx| {
            Self::new(weak, note, note_title, versions, window, cx)
        });
    }

    pub fn new(
        workspace: WeakEntity<Workspace>,
        note: PathBuf,
        note_title: String,
        versions: Arc<Versions>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let lookup_note = note.clone();
        let store = versions.clone();
        let task = cx.background_executor().spawn(async move {
            let Some(key) = NotesFs::version_key(&lookup_note) else {
                return Ok(Vec::new());
            };
            store.list(&key).map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.entries = Some(result);
                cx.notify();
            });
        })
        .detach();
        Self {
            workspace,
            note,
            note_title,
            versions,
            entries: None,
            error: None,
            focus: cx.focus_handle(),
        }
    }

    #[cfg(test)]
    pub fn entries(&self) -> Option<&[Version]> {
        self.entries.as_ref().and_then(|r| r.as_deref().ok())
    }

    pub fn restore(&mut self, version: Version, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fs) = cx.try_global::<NotesFs>().cloned() else {
            self.error = Some("Sistema de arquivos indisponível.".to_owned());
            cx.notify();
            return;
        };
        let store = self.versions.clone();
        let note = self.note.clone();
        let workspace = self.workspace.clone();
        let task = cx.background_executor().spawn(async move {
            let bytes = store.read(&version).map_err(|e| e.to_string())?;
            // Checked before the write, so a version the editor cannot show never replaces the note.
            let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
            std::str::from_utf8(text).map_err(|_| "A versão não está em UTF-8.".to_owned())?;
            crate::ops::restore_version(&fs, &note, &bytes)
        });
        cx.spawn_in(window, async move |this, cx| match task.await {
            Ok(()) => {
                let _ = workspace.update(cx, |workspace, cx| {
                    reload_open_editors(workspace, &this, cx);
                    crate::app::show_notice(workspace, "Versão restaurada.".to_owned(), cx);
                });
                let _ = this.update(cx, |_, cx| cx.emit(DismissEvent));
            }
            Err(message) => {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(message);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

/// Reloads the buffers open on the restored note from disk, through their bound file: the bytes
/// are adopted as written, BOM and line endings included, and the buffer matches the file again.
fn reload_open_editors(
    workspace: &mut Workspace,
    view: &WeakEntity<VersionsView>,
    cx: &mut Context<Workspace>,
) {
    let Some(target) = view.upgrade().map(|v| v.read(cx).note.clone()) else {
        return;
    };
    let target_real = target.canonicalize().unwrap_or(target);
    for pane in workspace.panes().to_vec() {
        let editors: Vec<_> = pane.read(cx).items_of_type::<Editor>().collect();
        for editor in editors {
            let matches = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .and_then(|buf| buf.read(cx).file().and_then(|f| f.as_local()))
                .is_some_and(|local| {
                    let abs = local.abs_path(cx);
                    abs.canonicalize().unwrap_or(abs) == target_real
                });
            if matches && let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() {
                buffer.update(cx, |buffer, cx| {
                    // The reload runs on the buffer's own task; nothing waits on its result.
                    drop(buffer.reload(cx));
                });
            }
        }
    }
}

fn active_note_path(workspace: &Workspace, cx: &App) -> Option<PathBuf> {
    if let Some(editor) = workspace
        .active_item(cx)
        .and_then(|item| item.act_as::<Editor>(cx))
        && let Some(buf) = editor.read(cx).buffer().read(cx).as_singleton()
        && let Some(local) = buf.read(cx).file().and_then(|f| f.as_local())
    {
        return Some(local.abs_path(cx));
    }
    let library = workspace.panel::<crate::library::Library>(cx)?;
    let lib = library.read(cx);
    let vault = lib.vault()?;
    let rel = lib.selected()?;
    Some(vault.join(rel))
}

fn format_timestamp(saved: SystemTime) -> String {
    let secs = saved
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // Civil date/time in UTC without external date crates (Howard Hinnant's algorithm).
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{day:02}/{month:02}/{year:04} {hour:02}:{minute:02} UTC")
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

impl Render for VersionsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let body = match &self.entries {
            None => Label::new("Carregando versões…")
                .color(Color::Muted)
                .into_any_element(),
            Some(Err(err)) => Label::new(err.clone())
                .color(Color::Error)
                .into_any_element(),
            Some(Ok(list)) if list.is_empty() => Label::new("Nenhuma versão salva para esta nota.")
                .color(Color::Muted)
                .into_any_element(),
            Some(Ok(list)) => {
                let mut rows = v_flex()
                    .id("versoes-lista")
                    .gap_2()
                    .max_h(px(320.0))
                    .overflow_y_scroll();
                for (ix, version) in list.iter().enumerate() {
                    let version_for_click = version.clone();
                    let label = format!(
                        "{} · {}",
                        format_timestamp(version.saved),
                        format_bytes(version.bytes)
                    );
                    rows = rows.child(
                        h_flex()
                            .justify_between()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .border_1()
                            .border_color(colors.border_variant)
                            .rounded_sm()
                            .child(Label::new(label))
                            .child(Button::new(("restaurar-versao", ix), "Restaurar").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.restore(version_for_click.clone(), window, cx);
                                }),
                            )),
                    );
                }
                rows.into_any_element()
            }
        };

        v_flex()
            .id("versoes-modal")
            .key_context("VersoesModal")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .w(px(460.0))
            .p_4()
            .gap_3()
            .bg(colors.elevated_surface_background)
            .border_1()
            .border_color(colors.border)
            .rounded_md()
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .child(Label::new("Histórico de versões").size(LabelSize::Large))
                            .child(
                                Label::new(self.note_title.clone())
                                    .size(LabelSize::Small)
                                    .color(Color::Muted),
                            ),
                    )
                    .child(
                        Button::new("fechar-versoes", "Fechar")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    ),
            )
            .child(body)
            .children(
                self.error
                    .as_ref()
                    .map(|e| Label::new(e.clone()).color(Color::Error)),
            )
    }
}
