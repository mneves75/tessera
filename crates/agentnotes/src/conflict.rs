//! AE1: an open note with unsaved edits that changes on disk keeps both versions.
//!
//! Zed would leave the buffer in conflict, skip its autosave, and on an explicit save ask
//! "Overwrite / Discard Edits". Agents Notes settles it at once instead: the edits go to a copy next
//! to the note ("<nome> (conflito).md"), written through `safe_save` under a free name, the note is
//! reloaded from disk, and a notice names the copy. Neither version is lost, and no prompt can
//! discard one.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use editor::Editor;
use gpui::{App, Context, Entity, EntityId, Global, Window};
use language::{Buffer, BufferEvent};
use safe_save::{FileBinding, SaveError};

/// The buffers whose conflict is being settled, so a note open in two editors is copied once.
#[derive(Default)]
struct Settling(HashSet<EntityId>);

impl Global for Settling {}

pub fn init(cx: &mut App) {
    cx.set_global(Settling::default());
    cx.observe_new(|editor: &mut Editor, window, cx| {
        let Some(window) = window else { return };
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            return;
        };
        cx.subscribe_in(&buffer, window, |editor, buffer, event, window, cx| {
            if matches!(event, BufferEvent::FileHandleChanged) && buffer.read(cx).has_conflict() {
                keep_both(editor, buffer.clone(), window, cx);
            }
        })
        .detach();
    })
    .detach();
}

fn keep_both(
    editor: &mut Editor,
    buffer: Entity<Buffer>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let id = buffer.entity_id();
    if !cx.global_mut::<Settling>().0.insert(id) {
        return;
    }
    let (path, bytes) = {
        let buffer = buffer.read(cx);
        let Some(file) = buffer.file().and_then(|file| file.as_local()) else {
            cx.global_mut::<Settling>().0.remove(&id);
            return;
        };
        let bytes = crate::fs::note_bytes(buffer.as_rope(), buffer.line_ending(), buffer.has_bom());
        (file.abs_path(cx), bytes)
    };
    let workspace = editor.workspace();
    let fs = cx.try_global::<crate::fs::NotesFs>().cloned();
    cx.spawn_in(window, async move |_, cx| {
        let note = path.clone();
        let ours = match &fs {
            Some(fs) => {
                let (fs, note) = (fs.clone(), path.clone());
                smol::unblock(move || fs.holds_bound_file(&note)).await
            }
            None => false,
        };
        if ours {
            // The change is Agents Notes' own save, not another program's.
            cx.update(|_, cx| cx.global_mut::<Settling>().0.remove(&id)).ok();
            return;
        }
        let copy = smol::unblock(move || -> anyhow::Result<PathBuf> {
            // The copy lands beside the note: in a folder that links outside the vault, nowhere.
            if let Some(fs) = &fs {
                fs.check_save_place(&note)?;
            }
            Ok(write_copy(&note, &bytes)?)
        })
        .await;
        let message = match &copy {
            Ok(copy) => {
                let reloaded = buffer.update(cx, |buffer, cx| buffer.reload(cx));
                reloaded.await.ok();
                format!(
                    "“{}” mudou fora do Agents Notes. A versão de fora está aberta; suas edições estão em “{}”.",
                    display_name(&path),
                    display_name(copy)
                )
            }
            // The edits stay in the editor, unsaved: still both versions.
            Err(error) => format!(
                "“{}” mudou fora do Agents Notes e suas edições não puderam ser copiadas ({error}). Elas continuam no editor, sem salvar.",
                display_name(&path)
            ),
        };
        cx.update(|_, cx| {
            cx.global_mut::<Settling>().0.remove(&id);
            if let Some(workspace) = workspace {
                workspace.update(cx, |workspace, cx| {
                    crate::app::show_notice(workspace, message, cx);
                });
            }
        })
        .ok();
    })
    .detach();
}

/// Writes `bytes` beside `note` under the first free name "<stem> (conflito[ N]).<ext>". A name
/// taken meanwhile is refused by `safe_save` (`RENAME_EXCL`), never replaced.
fn write_copy(note: &Path, bytes: &[u8]) -> Result<PathBuf, SaveError> {
    let name = note
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name.as_str(), String::new()),
    };
    // The copy is never more readable than the note it comes from.
    let permissions = match FileBinding::destination(note)? {
        FileBinding::File { permissions, .. } => Some(permissions),
        FileBinding::Absent { previous, .. } => previous,
        FileBinding::Unknown => None,
    };
    let mut last = None;
    for attempt in 1..=100 {
        let suffix = if attempt == 1 {
            String::new()
        } else {
            format!(" {attempt}")
        };
        let copy = note.with_file_name(format!("{stem} (conflito{suffix}){extension}"));
        match FileBinding::destination(&copy)? {
            FileBinding::File { .. } => continue,
            FileBinding::Absent { folder, previous } => {
                let binding = FileBinding::Absent {
                    folder,
                    previous: permissions.clone().or(previous),
                };
                match safe_save::write_atomically(&copy, bytes, &binding) {
                    Ok(_) => return Ok(copy),
                    Err(error @ SaveError::FileChangedOnDisk { .. }) => last = Some(error),
                    Err(error) => return Err(error),
                }
            }
            binding @ FileBinding::Unknown => {
                match safe_save::write_atomically(&copy, bytes, &binding) {
                    Ok(_) => return Ok(copy),
                    Err(error @ SaveError::FileChangedOnDisk { .. }) => last = Some(error),
                    Err(error) => return Err(error),
                }
            }
        }
    }
    Err(last.unwrap_or(SaveError::FileChangedOnDisk {
        path: note.to_path_buf(),
    }))
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_takes_the_first_free_name() {
        let dir = tempfile::tempdir().expect("dir");
        let note = dir.path().join("Ideias.md");
        std::fs::write(&note, "x").expect("note");
        let first = write_copy(&note, b"um").expect("first copy");
        let second = write_copy(&note, b"dois").expect("second copy");
        assert_eq!(first.file_name(), Some("Ideias (conflito).md".as_ref()));
        assert_eq!(second.file_name(), Some("Ideias (conflito 2).md".as_ref()));
        assert_eq!(std::fs::read(&first).expect("first"), b"um");
        assert_eq!(std::fs::read(&second).expect("second"), b"dois");
    }

    #[test]
    fn a_copy_is_no_more_readable_than_its_note() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("dir");
        let note = dir.path().join("Privada.md");
        std::fs::write(&note, "x").expect("note");
        std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        let copy = write_copy(&note, b"edits").expect("copy");
        let mode = std::fs::metadata(&copy).expect("copy").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
