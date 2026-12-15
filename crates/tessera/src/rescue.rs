//! MAC-RESCUE-1. Untitled text discarded with No stays briefly behind the settings door.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, ensure};
use editor::Editor;
use gpui::{
    App, AsyncApp, Context, DismissEvent, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
    Global, Render, Task, WeakEntity, Window,
};
use language::{Buffer, BufferEvent};
use safe_save::settings::{FileStamp, Root, Seeded};
use text::BufferSnapshot;
use ui::{Button, Label, prelude::*};
use uuid::Uuid;
use workspace::{ModalView, Workspace, notifications::DetachAndPromptErr as _};

gpui::actions!(tessera, [RescuedDocuments]);

const FOLDER: &str = "rescued";
const PREFIX: &str = "untitled-";
const TEXT_LIMIT: usize = 256 << 20;

struct State {
    store: Option<Arc<Store>>,
    recovered: HashMap<EntityId, Recovery>,
}

impl Global for State {}

struct Store {
    settings: Arc<Root>,
    folder: Mutex<Option<Arc<Root>>>,
}

#[derive(Clone)]
struct Record {
    name: PathBuf,
    stamp: FileStamp,
}

#[derive(Clone)]
struct Recovery {
    record: Record,
    original: BufferSnapshot,
}

impl Store {
    fn folder(&self, create: bool) -> Result<Option<Arc<Root>>> {
        let mut cached = self
            .folder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cached.is_none() {
            let name = Path::new(FOLDER);
            if !create {
                match self.settings.list(name) {
                    Err(error) if error.is_not_found() => return Ok(None),
                    result => result?,
                };
            }
            *cached = Some(Arc::new(self.settings.open_private_dir(name)?));
        }
        Ok(cached.clone())
    }

    fn records(&self) -> Result<Vec<Record>> {
        let Some(folder) = self.folder(false)? else {
            return Ok(Vec::new());
        };
        let mut records = Vec::new();
        for name in folder.list_own()?.files {
            let name = PathBuf::from(name);
            if rescue_id(&name).is_some() {
                match folder.file_stamp(&name) {
                    Ok(stamp) => records.push(Record { name, stamp }),
                    Err(error) if error.is_not_found() => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        records.sort_by_key(|record| std::cmp::Reverse(record.stamp.modified()));
        Ok(records)
    }

    fn expire(&self, days: u32) -> Result<()> {
        let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
        let cutoff = now - i64::from(days) * 24 * 60 * 60;
        let expired = self
            .records()?
            .into_iter()
            .filter(|record| record.stamp.modified() < cutoff);
        self.remove(expired)
    }

    fn write(&self, texts: Vec<BufferSnapshot>) -> Result<Vec<Record>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let folder = self
            .folder(true)?
            .context("the rescue folder is unavailable")?;
        let mut written = Vec::with_capacity(texts.len());
        let result = (|| -> Result<()> {
            for text in texts {
                ensure!(
                    text.len() <= TEXT_LIMIT,
                    "the untitled text is too large to rescue"
                );
                let name = PathBuf::from(format!("{PREFIX}{}.txt", Uuid::new_v4()));
                ensure!(
                    folder.seed_private(&name, text.text().as_bytes())? == Seeded::Written,
                    "a rescue file with the same name already exists"
                );
                let stamp = folder.file_stamp(&name)?;
                written.push(Record { name, stamp });
            }
            Ok(())
        })();
        if let Err(error) = result {
            if let Err(cleanup) = self.remove(written) {
                log::error!("discarded-document rescue cleanup: {cleanup:#}");
            }
            return Err(error);
        }
        Ok(written)
    }

    fn read(&self, record: &Record) -> Result<String> {
        let folder = self
            .folder(false)?
            .context("the rescue folder is unavailable")?;
        let (bytes, stamp) = folder.read_with_stamp(&record.name, TEXT_LIMIT)?;
        ensure!(
            stamp == record.stamp && folder.file_stamp(&record.name)? == stamp,
            "the rescue has changed. Open the list again"
        );
        let text = String::from_utf8(bytes).context("the rescue is not UTF-8 text")?;
        ensure!(!text.is_empty(), "the rescue is empty");
        Ok(text)
    }

    fn remove(&self, records: impl IntoIterator<Item = Record>) -> Result<()> {
        if let Some(folder) = self.folder(false)? {
            let mut result = Ok(());
            for record in records {
                if let Err(error) = folder.remove_observed(&record.name, record.stamp) {
                    result = Err(error.into());
                }
            }
            return result;
        }
        Ok(())
    }
}

fn rescue_id(name: &Path) -> Option<Uuid> {
    let name = name.file_name()?.to_str()?;
    let id = name.strip_prefix(PREFIX)?.strip_suffix(".txt")?;
    let parsed = Uuid::parse_str(id).ok()?;
    (parsed.get_version_num() == 4 && parsed.hyphenated().to_string() == id).then_some(parsed)
}

pub(crate) fn init(settings: Option<Arc<Root>>, cx: &mut App) {
    let store = settings.map(|settings| {
        Arc::new(Store {
            settings,
            folder: Mutex::default(),
        })
    });
    cx.set_global(State {
        store: store.clone(),
        recovered: HashMap::new(),
    });
    if let Some(store) = store {
        let days = crate::tessera_defaults::RESCUED_DOCUMENTS_DAYS.get(cx);
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = store.expire(days) {
                    log::error!("discarded-document rescue expiry: {error:#}");
                }
            })
            .detach();
    }
}

struct Discard {
    buffer: Entity<Buffer>,
    snapshot: BufferSnapshot,
    recovery: Option<Record>,
    preserve: bool,
}

#[derive(Default)]
enum BatchPhase {
    #[default]
    Prepared,
    Preserved {
        written: Vec<Record>,
    },
    Settled,
}

#[derive(Default)]
pub(crate) struct Batch {
    store: Option<Arc<Store>>,
    discards: Vec<Discard>,
    phase: BatchPhase,
}

impl Batch {
    pub(crate) fn prepare(buffers: Vec<Entity<Buffer>>, cx: &App) -> Result<Self> {
        let Some(state) = cx.try_global::<State>() else {
            return Ok(Self::default());
        };
        let enabled = crate::tessera_defaults::RESCUE_DISCARDED_UNTITLED.get(cx);
        let mut discards = Vec::new();
        let mut seen = HashSet::new();
        for buffer in buffers {
            if !seen.insert(buffer.entity_id()) || buffer.read(cx).file().is_some() {
                continue;
            }
            let snapshot = buffer.read(cx).text_snapshot();
            let recovery = state.recovered.get(&buffer.entity_id());
            let preserve = enabled
                && !snapshot.is_empty()
                && buffer.read(cx).has_unsaved_edits()
                && recovery.is_none_or(|rec| rec.original.version() != snapshot.version());
            if preserve || recovery.is_some() {
                discards.push(Discard {
                    buffer,
                    snapshot,
                    recovery: recovery.map(|rec| rec.record.clone()),
                    preserve,
                });
            }
        }
        ensure!(
            discards.is_empty() || state.store.is_some(),
            "the rescue folder is unavailable"
        );
        Ok(Self {
            store: state.store.clone(),
            discards,
            phase: BatchPhase::Prepared,
        })
    }

    pub(crate) async fn preserve(&mut self, cx: &AsyncApp) -> Result<()> {
        if matches!(self.phase, BatchPhase::Prepared)
            && self.discards.iter().any(|discard| discard.preserve)
            && let Some(store) = &self.store
        {
            let store = store.clone();
            let texts = self
                .discards
                .iter()
                .filter(|discard| discard.preserve)
                .map(|discard| discard.snapshot.clone())
                .collect();
            let written = cx
                .background_executor()
                .spawn(async move { store.write(texts) })
                .await?;
            self.phase = BatchPhase::Preserved { written };
        }
        Ok(())
    }

    pub(crate) fn check_current(
        &self,
        survivors: impl FnOnce() -> HashSet<EntityId>,
        cx: &App,
    ) -> Result<()> {
        if self.discards.is_empty() {
            return Ok(());
        }
        let survivors = survivors();
        for discard in &self.discards {
            let current = discard.buffer.read(cx);
            ensure!(
                current.file().is_none()
                    && current.text_snapshot().version() == discard.snapshot.version()
                    && !survivors.contains(&discard.buffer.entity_id()),
                "an untitled document changed while it was being rescued"
            );
        }
        Ok(())
    }

    pub(crate) async fn roll_back(mut self, cx: &AsyncApp) {
        let BatchPhase::Preserved { written } =
            std::mem::replace(&mut self.phase, BatchPhase::Settled)
        else {
            return;
        };
        if written.is_empty() {
            return;
        }
        if let Some(store) = self.store.take()
            && let Err(error) = cx
                .background_executor()
                .spawn(async move { store.remove(written) })
                .await
        {
            log::error!("discarded-document rescue cleanup: {error:#}");
        }
    }

    /// Run after the approved tabs have closed. The returned IDs can be omitted from session.xml.
    pub(crate) fn committed(mut self, cx: &mut App) -> (HashSet<EntityId>, Task<()>) {
        self.phase = BatchPhase::Settled;
        let mut ids = HashSet::new();
        let mut old = Vec::new();
        for discard in std::mem::take(&mut self.discards) {
            let id = discard.buffer.entity_id();
            ids.insert(id);
            if let Some(record) = discard.recovery {
                cx.global_mut::<State>().recovered.remove(&id);
                old.push(record);
            }
        }
        let retirement = self
            .store
            .take()
            .map_or_else(|| Task::ready(()), |store| retire(store, old, cx));
        (ids, retirement)
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        let BatchPhase::Preserved { written } =
            std::mem::replace(&mut self.phase, BatchPhase::Settled)
        else {
            return;
        };
        if written.is_empty() {
            return;
        }
        if let Some(store) = self.store.take()
            && let Err(error) = store.remove(written)
        {
            log::error!("discarded-document rescue cleanup: {error:#}");
        }
    }
}

fn retire(store: Arc<Store>, records: Vec<Record>, cx: &App) -> Task<()> {
    if records.is_empty() {
        return Task::ready(());
    }
    cx.background_executor().spawn(async move {
        if let Err(error) = store.remove(records) {
            log::error!("discarded-document rescue retirement: {error:#}");
        }
    })
}

pub(crate) fn register(workspace: &mut Workspace) {
    workspace.register_action(show);
}

fn show(
    workspace: &mut Workspace,
    _: &RescuedDocuments,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(store) = cx
        .try_global::<State>()
        .and_then(|state| state.store.clone())
    else {
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            "Rescued Documents",
            Some("The rescue folder is unavailable."),
            &["OK"],
            cx,
        );
        cx.background_executor().spawn(answer).detach();
        return;
    };
    let task = cx.background_executor().spawn({
        let store = store.clone();
        async move { store.records() }
    });
    let workspace_handle = cx.entity().downgrade();
    workspace.toggle_modal::<RescueList, _>(window, cx, |window, cx| {
        cx.spawn_in(window, async move |modal, cx| {
            let records = task.await;
            modal.update(cx, |modal, cx| {
                modal.records = Some(records.map_err(|error| error.to_string()));
                cx.notify();
            })
        })
        .detach();
        RescueList {
            workspace: workspace_handle,
            store,
            focus: cx.focus_handle(),
            records: None,
        }
    });
}

struct RescueList {
    workspace: WeakEntity<Workspace>,
    store: Arc<Store>,
    focus: FocusHandle,
    records: Option<Result<Vec<Record>, String>>,
}

impl EventEmitter<DismissEvent> for RescueList {}

impl Focusable for RescueList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for RescueList {}

impl RescueList {
    fn open(&self, record: Record, window: &mut Window, cx: &mut Context<Self>) {
        let pending = cx.background_executor().spawn({
            let (store, record) = (self.store.clone(), record.clone());
            async move { store.read(&record) }
        });
        let (workspace, store) = (self.workspace.clone(), self.store.clone());
        cx.spawn_in(window, async move |_, cx| {
            let text = pending.await?;
            let editor = workspace.update_in(cx, Editor::new_in_workspace)?.await?;
            cx.update(|_, cx| {
                let buffer = editor
                    .read(cx)
                    .buffer()
                    .read(cx)
                    .as_singleton()
                    .context("the recovered tab has no text buffer")?;
                ensure!(
                    buffer.read(cx).is_empty(),
                    "the new buffer was already edited"
                );
                buffer.update(cx, |buffer, cx| buffer.edit([(0..0, text)], None, cx));
                let id = buffer.entity_id();
                let original = buffer.read(cx).text_snapshot();
                cx.global_mut::<State>()
                    .recovered
                    .insert(id, Recovery { record, original });
                cx.subscribe(&buffer, move |buffer, event, cx| {
                    if let BufferEvent::Saved = event
                        && buffer.read(cx).file().is_some()
                        && let Some(recovered) = cx.global_mut::<State>().recovered.remove(&id)
                    {
                        retire(store.clone(), vec![recovered.record], cx).detach();
                    }
                })
                .detach();
                cx.observe_release(&buffer, move |_, cx| {
                    cx.global_mut::<State>().recovered.remove(&id);
                })
                .detach();
                Result::<()>::Ok(())
            })??;
            Ok(())
        })
        .detach_and_prompt_err(
            "Could not reopen the rescued document",
            window,
            cx,
            |_, _, _| None,
        );
        cx.emit(DismissEvent);
    }
}

impl Render for RescueList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = v_flex()
            .id("rescued-documents-list")
            .flex_1()
            .min_h_0()
            .gap_1()
            .overflow_y_scroll();
        match &self.records {
            None => list = list.child(Label::new("Loading…")),
            Some(Err(error)) => {
                list = list.child(Label::new(error.to_owned()).color(ui::Color::Error))
            }
            Some(Ok(records)) if records.is_empty() => {
                list = list.child(Label::new("No rescued documents"));
            }
            Some(Ok(records)) => {
                list = list.children(records.iter().cloned().filter_map(|record| {
                    let id = rescue_id(&record.name)?;
                    let time = crate::lifecycle::local_time_at(record.stamp.modified()).ok()?;
                    let label = format!(
                        "Untitled — {:04}-{:02}-{:02} {:02}:{:02}:{:02} · {}",
                        time.year,
                        time.month,
                        time.day,
                        time.hour,
                        time.minute,
                        time.second,
                        &id.to_string()[..8]
                    );
                    Some(
                        Button::new(id.to_string(), label)
                            .full_width()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open(record.clone(), window, cx)
                            })),
                    )
                }));
            }
        }
        crate::dialog::panel_frame(
            "RescuedDocuments",
            "Rescued Documents",
            gpui::size(px(480.), px(360.)),
            window,
            cx,
        )
        .track_focus(&self.focus)
        .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
        .child(list)
        .child(h_flex().justify_end().child(
            Button::new("done", "Done").on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
        ))
    }
}
