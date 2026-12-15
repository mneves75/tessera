//! MAC-SAVE-2. The modification time acknowledged by the reload question is separate from
//! the revision of the bound file whose text Tessera actually read or wrote.

use std::path::{Path, PathBuf};

use editor::Editor;
use gpui::{App, AsyncWindowContext, Entity, EntityId, PromptLevel};
use language::Buffer;
use safe_save::{FileBinding, FileRevision};
use workspace::{Pane, SaveIntent, item::ItemHandle};

use super::{
    Bound, Document, Documents, NamedSaveEncoding, Refusal, SaveRevision, editors_of, global,
    same_entry,
};
use crate::tessera_defaults::CONFIRM_OVERWRITE_CHANGED_FILE;

#[derive(Clone, Copy)]
pub(super) enum Check {
    Bound,
    Approved(FileRevision),
}

pub(super) struct Approval {
    buffer: EntityId,
    path: PathBuf,
    base_stamp: u64,
    revision: FileRevision,
}

pub(super) fn ticket_check(
    approval: Option<&Approval>,
    document: &Document,
    buffer: EntityId,
    path: &Path,
    save_as: bool,
    cx: &App,
) -> Result<Option<Check>, Refusal> {
    if save_as {
        return Ok(None);
    }
    if let Some(approval) = approval.filter(|p| p.buffer == buffer && p.path == path) {
        if !document.binding.as_ref().is_some_and(|bound| {
            bound.stamp == approval.base_stamp && bound.binding.revision().is_some()
        }) {
            return Err(Refusal::Stale(path.to_path_buf()));
        }
        return Ok(Some(Check::Approved(approval.revision)));
    }
    Ok(CONFIRM_OVERWRITE_CHANGED_FILE
        .get(cx)
        .then_some(Check::Bound))
}

struct Pending {
    path: PathBuf,
    base: Bound,
    text: SaveRevision,
}

impl Pending {
    fn capture(documents: &Documents, buffer: &Entity<Buffer>, cx: &App) -> Option<Self> {
        if !CONFIRM_OVERWRITE_CHANGED_FILE.get(cx) {
            return None;
        }
        let snapshot = buffer.read(cx).text_snapshot();
        let state = documents.lock();
        let document = state.documents.get(&buffer.entity_id())?;
        let base = document.binding.as_ref()?;
        base.binding.revision()?;
        let path = document.path.clone()?;
        Some(Self {
            text: SaveRevision {
                format: document.format_at(&snapshot)?,
                path: Some(path.clone()),
                snapshot,
            },
            path,
            base: base.clone(),
        })
    }

    fn remains_current(&self, documents: &Documents, buffer: &Entity<Buffer>, cx: &App) -> bool {
        let snapshot = buffer.read(cx).text_snapshot();
        let state = documents.lock();
        state
            .documents
            .get(&buffer.entity_id())
            .is_some_and(|document| {
                document.binding.as_ref().is_some_and(|bound| {
                    bound.stamp == self.base.stamp && same_entry(&bound.binding, &self.base.binding)
                }) && document.format_at(&snapshot).is_some_and(|format| {
                    self.text
                        .matches(&snapshot, &format, document.path.as_deref())
                })
            })
    }
}

/// Returns the encoding choice for the normal pane save. A handled or canceled save returns None.
pub(super) async fn handle(
    project: &Entity<project::Project>,
    pane: &Entity<Pane>,
    item: &dyn ItemHandle,
    intent: SaveIntent,
    encoding: NamedSaveEncoding,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<Option<NamedSaveEncoding>> {
    if matches!(intent, SaveIntent::SaveAs | SaveIntent::Skip) {
        return Ok(Some(encoding));
    }
    let buffer = cx.update(|_, cx| {
        let buffer = item
            .act_as::<Editor>(cx)?
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()?;
        if !item.can_save(cx)
            || intent == SaveIntent::SaveAll && !buffer.read(cx).has_unsaved_edits()
        {
            return None;
        }
        Some(buffer)
    })?;
    let Some(buffer) = buffer else {
        return Ok(Some(encoding));
    };
    let remains_open = |cx: &App| {
        pane.read(cx).index_for_item(item).is_some()
            && item
                .act_as::<Editor>(cx)
                .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                .as_ref()
                == Some(&buffer)
    };
    review(project, &buffer, remains_open, encoding, cx).await
}

/// Encoding conversion temporarily locks the editor and saves its named buffer directly.
pub(super) async fn handle_buffer(
    project: &Entity<project::Project>,
    buffer: &Entity<Buffer>,
    encoding: NamedSaveEncoding,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<Option<NamedSaveEncoding>> {
    let id = buffer.entity_id();
    review(
        project,
        buffer,
        |cx| !editors_of(id, cx).is_empty(),
        encoding,
        cx,
    )
    .await
}

async fn review(
    project: &Entity<project::Project>,
    buffer: &Entity<Buffer>,
    is_open: impl Fn(&App) -> bool,
    encoding: NamedSaveEncoding,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<Option<NamedSaveEncoding>> {
    let pending = cx.update(|_, cx| {
        let documents = global(cx)?;
        let pending = Pending::capture(&documents, buffer, cx)?;
        Some((documents, pending))
    })?;
    let Some((documents, pending)) = pending else {
        return Ok(Some(encoding));
    };
    let path = pending.path.clone();
    let Ok(found) = smol::unblock(move || FileBinding::destination(&path)).await else {
        return Ok(Some(encoding));
    };
    let Some(revision) = found.revision().filter(|revision| {
        same_entry(&found, &pending.base.binding)
            && Some(*revision) != pending.base.binding.revision()
    }) else {
        return Ok(Some(encoding));
    };
    let ready = |cx: &App| is_open(cx) && pending.remains_current(&documents, buffer, cx);
    let answer = cx.update(|window, cx| {
        ready(cx).then(|| {
            window.prompt(
                PromptLevel::Warning,
                "File changed on disk",
                Some(&format!("Overwrite “{}”?", pending.path.display())),
                &["Cancel", "Overwrite"],
                cx,
            )
        })
    })?;
    let Some(answer) = answer else {
        return Ok(None);
    };
    if answer.await.ok() != Some(1) {
        return Ok(None);
    }
    let save = cx.update(|_, cx| {
        if !ready(cx) || documents.lock().overwrite.is_some() {
            return None;
        }
        let pending_encoding = encoding.arm(cx)?;
        let mut state = documents.lock();
        state.overwrite = Some(Approval {
            buffer: buffer.entity_id(),
            path: pending.path.clone(),
            base_stamp: pending.base.stamp,
            revision,
        });
        drop(state);
        // BufferWriter freezes the ticket inside this update, before its write awaits the door.
        let _approval = ApprovalScope(&documents);
        let task = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        Some((task, pending_encoding))
    })?;
    if let Some((save, _pending_encoding)) = save {
        save.await?;
    }
    Ok(None)
}

struct ApprovalScope<'a>(&'a Documents);

impl Drop for ApprovalScope<'_> {
    fn drop(&mut self) {
        self.0.lock().overwrite = None;
    }
}

pub(super) struct Deletion {
    buffer: EntityId,
    path: PathBuf,
    base: Bound,
}

impl Deletion {
    pub(super) fn capture(documents: &Documents, buffer: EntityId, path: &Path) -> Option<Self> {
        let state = documents.lock();
        let document = state.documents.get(&buffer)?;
        let base = document.binding.as_ref()?;
        let FileBinding::File { name, .. } = &base.binding else {
            return None;
        };
        (document.path.as_deref() == Some(path) && path.file_name() == Some(name.as_os_str())).then(
            || Self {
                buffer,
                path: path.to_path_buf(),
                base: base.clone(),
            },
        )
    }

    pub(super) async fn acknowledge(self, documents: &Documents) {
        let absent = self.base.binding.after_deletion();
        let path = self.path.clone();
        let Ok(found) = smol::unblock(move || FileBinding::destination(&path)).await else {
            return;
        };
        if !same_entry(&absent, &found) {
            return;
        }
        let mut state = documents.lock();
        if let Some(document) = state.documents.get_mut(&self.buffer)
            && document.path.as_deref() == Some(self.path.as_path())
            && let Some(bound) = &mut document.binding
            && bound.stamp == self.base.stamp
        {
            bound.binding = absent;
        }
    }
}
