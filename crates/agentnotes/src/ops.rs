//! The library's file operations (plan U12): create, rename, move to the vault's Trash, and undo
//! each one. Every operation goes through `safe_save` with the binding `NotesFs` holds for an open
//! note, so a note another program changed or replaced is refused, never overwritten or moved.
//! Every move of a note runs under the vault's lock with its exclusion from agents carried along
//! (`notes_core::NoteMove`): while a snapshot or an import holds the lock, the move is refused.
//! Blocking: run them off the main thread. Errors are the pt-BR text the library shows.

use std::{
    ffi::OsStr,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use notes_core::{NoteMove, PathList};
use safe_save::{FileBinding, Folder, RenameTarget, SaveError, Trashed};

use crate::fs::NotesFs;

/// The title of a note created from an empty search.
pub const UNTITLED: &str = "Sem título";
/// The vault's own Trash folder, which `notes_core` never lists.
const TRASH: &str = "Trash";
const EXTENSION: &str = "md";

/// A note [`rename`] or [`restore`] moved: where it is now, and the exclusion list as the move
/// left it on disk.
#[derive(Debug)]
pub struct Moved {
    pub to: PathBuf,
    pub excluded: PathList,
}

/// What undoing the last operation takes. The library keeps it while its undo runs, and offers it
/// again when that undo is [`Failed::refused`].
#[derive(Clone, Debug)]
pub enum Undo {
    Created(PathBuf),
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
    /// `was_excluded`: whether the note was excluded when it went to the Trash, which keeps no
    /// record of it, and whose old place's entry may move while it is away.
    Trashed {
        path: PathBuf,
        trashed: Trashed,
        was_excluded: bool,
    },
}

/// Why a file operation did not happen: the pt-BR text the library shows, and whether it was
/// refused before it changed anything.
#[derive(Debug)]
pub struct Failed {
    pub message: String,
    /// The vault is as it was (the vault's lock held elsewhere, a taken name, a list that cannot
    /// be saved, a move the system refused before anything moved, with any list entry the
    /// operation added taken out again), and the operation can be tried again as it stands.
    /// `false` whenever the failure may have changed the vault: a file moved, even if it was put
    /// back, a move whose outcome is unknown, or a list entry that could not be taken out.
    pub refused: bool,
}

impl Failed {
    fn refused(message: String) -> Self {
        Self {
            message,
            refused: true,
        }
    }
}

/// A failure that does not say it was refused is taken as having changed the vault.
impl From<String> for Failed {
    fn from(message: String) -> Self {
        Self {
            message,
            refused: false,
        }
    }
}

/// The file name for the title `input`: trimmed, checked as a whole name, `.md` added.
pub fn file_name(input: &str) -> Result<String, String> {
    let title = input.trim();
    if title.is_empty() {
        return Err("O nome não pode ficar vazio.".to_owned());
    }
    if title.starts_with('.') {
        return Err("O nome não pode começar com ponto.".to_owned());
    }
    if title.contains(['/', '\\', ':']) {
        return Err("O nome não pode ter “/”, “\\” nem “:”.".to_owned());
    }
    let name = format!("{title}.{EXTENSION}");
    notes_core::check_name(&name).map_err(|_| "O nome é longo demais.".to_owned())?;
    Ok(name)
}

/// The folder `relative` names inside `vault`, opened one step at a time: every step a visible
/// folder of its own, never a link, `..` or a hidden name.
pub fn vault_folder(vault: &Path, relative: &Path) -> Result<Arc<Folder>, String> {
    let mut folder = Folder::open(vault).map_err(|error| message(&error))?;
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return Err("O caminho precisa ser relativo dentro do cofre.".to_owned());
        };
        if name.as_encoded_bytes().starts_with(b".") {
            return Err("O caminho passa por uma pasta oculta.".to_owned());
        }
        folder = folder
            .real_sub_folder(name)
            .map_err(|error| message(&error))?
            .ok_or_else(|| "O caminho passa por um link simbólico.".to_owned())?;
    }
    Ok(folder)
}

/// Creates an empty note titled `title` in `folder`, refusing a taken name; an empty title takes
/// the first free "Sem título[ N]".
pub fn create(fs: &NotesFs, folder: &Path, title: &str) -> Result<PathBuf, String> {
    create_with_text(fs, folder, title, b"")
}

/// Creates a note titled `title` in `folder` holding `text`, refusing a taken name; an empty title
/// takes the first free "Sem título[ N]".
pub fn create_with_text(
    fs: &NotesFs,
    folder: &Path,
    title: &str,
    text: &[u8],
) -> Result<PathBuf, String> {
    let (path, binding) = create_raw(folder, title, text)?;
    fs.rebind(None, &path, binding);
    Ok(path)
}

/// Same as [`create_with_text`], for headless CLI commands without a `NotesFs`.
pub fn create_standalone(folder: &Path, title: &str, text: &[u8]) -> Result<PathBuf, String> {
    create_raw(folder, title, text).map(|(path, _)| path)
}

fn create_raw(folder: &Path, title: &str, text: &[u8]) -> Result<(PathBuf, FileBinding), String> {
    if !title.trim().is_empty() {
        let path = folder.join(file_name(title)?);
        return write_new(&path, text)?.ok_or_else(|| taken(&path));
    }
    for attempt in 1..=100 {
        let title = match attempt {
            1 => UNTITLED.to_owned(),
            n => format!("{UNTITLED} {n}"),
        };
        if let Some(created) = write_new(&folder.join(file_name(&title)?), text)? {
            return Ok(created);
        }
    }
    Err("Não há nome livre para uma nota nova.".to_owned())
}

/// `None` when the name is taken, now or by the time of the write.
fn write_new(path: &Path, text: &[u8]) -> Result<Option<(PathBuf, FileBinding)>, String> {
    let binding = FileBinding::destination(path).map_err(|error| message(&error))?;
    if matches!(binding, FileBinding::File { .. }) || path.symlink_metadata().is_ok() {
        return Ok(None);
    }
    match safe_save::write_atomically(path, text, &binding) {
        Ok(saved) => Ok(Some((path.to_path_buf(), saved.binding))),
        Err(SaveError::FileChangedOnDisk { .. } | SaveError::NameTaken { .. }) => Ok(None),
        Err(error) => Err(message(&error)),
    }
}

/// Overwrites `path` with `bytes` from a saved version through `safe_save`, checking the bound
/// revision so an outside edit is never silently lost.
pub fn restore_version(fs: &NotesFs, path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs.check_save_place(path).map_err(|e| e.to_string())?;
    let binding = fs.binding_for(path).map_err(|error| message(&error))?;
    let revision = binding.revision();
    let written = safe_save::write_atomically_checking_revision(path, bytes, &binding, revision)
        .map_err(|error| message(&error))?;
    fs.rebind(Some(path), path, written.binding);
    Ok(())
}

/// Duplicates `from` in the same folder inside `vault` through `safe_save`
/// (MiaoYan `V4.12.0` `Controllers/ViewController+Action.swift:549`), naming the copy
/// `<stem> (cópia).md` or `<stem> (cópia N).md`. Reads and creates strictly through the validated
/// folder descriptor (`O_NOFOLLOW`) and carries over agent exclusion before the copy hits disk.
pub fn duplicate(fs: &NotesFs, vault: &Path, from: &Path) -> Result<Moved, String> {
    let rel = in_vault(vault, from)?;
    let parent_rel = Path::new(&rel).parent().unwrap_or_else(|| Path::new(""));
    let folder = vault_folder(vault, parent_rel)?;
    let file_name = from
        .file_name()
        .ok_or_else(|| "A nota selecionada não tem nome válido.".to_owned())?;
    let source_name = Path::new(file_name);
    let stem = source_name
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(UNTITLED);
    let ext = source_name
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .unwrap_or(EXTENSION);

    for attempt in 1..=100 {
        let suffix = match attempt {
            1 => format!(" (cópia).{ext}"),
            n => format!(" (cópia {n}).{ext}"),
        };
        let max_stem = notes_core::MAX_NAME_BYTES.saturating_sub(suffix.len());
        let mut trimmed_stem = stem;
        while trimmed_stem.len() > max_stem {
            let Some((idx, _)) = trimmed_stem.char_indices().next_back() else {
                break;
            };
            trimmed_stem = &trimmed_stem[..idx];
        }
        let name = format!("{trimmed_stem}{suffix}");
        if notes_core::check_name(&name).is_err() {
            continue;
        }
        let dest = folder.path().join(&name);
        if dest.symlink_metadata().is_ok() {
            continue;
        }
        let dest_rel = if parent_rel.as_os_str().is_empty() {
            name.clone()
        } else {
            format!("{}/{name}", parent_rel.to_string_lossy())
        };
        // Acquire the vault exclusion lock BEFORE reading source bytes so no concurrent rename can
        // move the exclusion off `rel` between read and publication.
        let mut moving = NoteMove::begin(vault, &rel)
            .map_err(|error| format!("A nota não foi duplicada. {error}"))?;
        let (bytes, source_binding) = folder
            .read_at_most(file_name, crate::fs::MAX_NOTE_BYTES)
            .map_err(|error| message(&error))?;
        moving
            .cover(&dest_rel)
            .map_err(|error| format!("A nota não foi duplicada. {error}"))?;
        match folder.create_like(OsStr::new(&name), &bytes, &source_binding) {
            Ok(saved) => {
                // Keep both the original and the copy covered when excluded.
                let excluded = moving.keep();
                fs.rebind(None, &dest, saved.binding);
                return Ok(Moved { to: dest, excluded });
            }
            Err(SaveError::NameTaken { .. } | SaveError::FileChangedOnDisk { .. }) => {
                moving.abort().map_err(|error| {
                    format!("A exclusão do destino não pôde ser desfeita ({error}).")
                })?;
                continue;
            }
            Err(error) => {
                let err_msg = message(&error);
                if let Err(rollback_error) = moving.abort() {
                    return Err(format!(
                        "{err_msg} Aviso: a exclusão do destino não pôde ser desfeita ({rollback_error})."
                    ));
                }
                return Err(err_msg);
            }
        }
    }
    Err("Não há nome livre para duplicar a nota.".to_owned())
}

/// Renames the note at `from` in `vault` to the title `title` in the same folder, keeping its
/// extension; `None` when the name is the same.
pub fn rename(
    fs: &NotesFs,
    vault: &Path,
    from: &Path,
    title: &str,
) -> Result<Option<Moved>, String> {
    let mut name = file_name(title)?;
    if let Some(extension) = from.extension() {
        name = format!("{}.{}", title.trim(), extension.to_string_lossy());
        notes_core::check_name(&name).map_err(|_| "O nome é longo demais.".to_owned())?;
    }
    let to = from.with_file_name(name);
    if to == from {
        return Ok(None);
    }
    let excluded = move_note(fs, vault, from, &to).map_err(|failed| failed.message)?;
    Ok(Some(Moved { to, excluded }))
}

/// `path` as the exclusion list names it: relative to `vault`.
fn in_vault(vault: &Path, path: &Path) -> Result<String, String> {
    path.strip_prefix(vault)
        .map(|rel| rel.to_string_lossy().into_owned())
        .map_err(|_| "A nota está fora do cofre.".to_owned())
}

/// A trashed note's place, relative to the vault. Its folder is the vault's Trash, which
/// `safe_save` names by its resolved path, so only its name is taken from it.
fn in_trash(trashed: &Trashed) -> Result<String, String> {
    let name = trashed
        .at
        .file_name()
        .ok_or_else(|| "A nota do Lixo não tem nome.".to_owned())?;
    Ok(format!("{TRASH}/{}", name.to_string_lossy()))
}

/// Starts a move of the note at `from` (vault-relative) under the vault's lock.
fn begin_move(vault: &Path, from: &str) -> Result<NoteMove, String> {
    NoteMove::begin(vault, from).map_err(|error| not_moved(&error))
}

/// Lists `to` (vault-relative) as excluded when the moving note is, before it goes there.
fn cover(moving: &mut NoteMove, to: &str) -> Result<(), String> {
    moving.cover(to).map_err(|error| not_moved(&error))
}

/// Ends a move that happened. An old path that could not be dropped stays excluded, which keeps
/// no note in. So does one whose move the system did not confirm (`synced` false): a power cut
/// could still put the note back there.
fn finish(moving: NoteMove, synced: bool) -> PathList {
    if !synced {
        return moving.keep();
    }
    let (list, dropped) = moving.finish();
    if let Err(error) = dropped {
        log::warn!("a note moved, and its old place stays excluded: {error}");
    }
    list
}

fn not_moved(error: &notes_core::MetaError) -> String {
    format!("A nota não foi movida. {error}")
}

/// Ends a move that did not happen: takes out any entry it listed. A move refused before
/// anything moved stays refused only when that take-out is saved too.
fn abort_with(moving: NoteMove, failed: Failed) -> Failed {
    match moving.abort() {
        Ok(_) => failed,
        Err(rollback_error) => format!(
            "{} Aviso: a exclusão do destino não pôde ser desfeita ({rollback_error}).",
            failed.message
        )
        .into(),
    }
}

/// A failed `safe_save` move as the library shows it, refused when nothing moved
/// ([`SaveError::left_in_place`]).
fn move_failed(error: &SaveError, text: String) -> Failed {
    Failed {
        message: text,
        refused: error.left_in_place(),
    }
}

/// Moves the note at `from` to `to` in `vault`, its exclusion along; returns the list as saved.
fn move_note(fs: &NotesFs, vault: &Path, from: &Path, to: &Path) -> Result<PathList, Failed> {
    let moving = prepare_move(vault, from, to).map_err(Failed::refused)?;
    match move_bound(fs, from, to) {
        Err(failed) => Err(abort_with(moving, failed)),
        Ok(synced) => Ok(finish(moving, synced)),
    }
}

/// What [`move_note`] does before the file moves: takes the vault's lock, refuses a taken name,
/// and lists `to` when the note is excluded. A failure here changed nothing.
fn prepare_move(vault: &Path, from: &Path, to: &Path) -> Result<NoteMove, String> {
    let mut moving = begin_move(vault, &in_vault(vault, from)?)?;
    // A taken name is refused before it is listed, which would exclude the note there.
    match to.symlink_metadata() {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Ok(_) => return Err(taken(to)),
        Err(error) => return Err(format!("A nota não pôde ser movida ({error}).")),
    }
    cover(&mut moving, &in_vault(vault, to)?)?;
    Ok(moving)
}

/// Moves the bound note; returns whether the system confirmed the move (its folders' sync).
fn move_bound(fs: &NotesFs, from: &Path, to: &Path) -> Result<bool, Failed> {
    let binding = fs
        .binding_for(from)
        .map_err(|error| Failed::refused(message(&error)))?;
    let target = RenameTarget::open(to).map_err(|error| Failed::refused(message(&error)))?;
    let moved = safe_save::rename_bound(from, &binding, &target).map_err(|error| match error {
        SaveError::NameTaken { .. } => Failed::refused(taken(to)),
        error => move_failed(&error, message(&error)),
    })?;
    if let Some(reason) = &moved.unsynced {
        log::warn!(
            "a note moved, but its folders' sync failed, so its old place stays excluded: {reason}"
        );
    }
    fs.rebind(Some(from), to, moved.binding);
    Ok(moved.unsynced.is_none())
}

/// Moves the note at `path` into the vault's Trash folder; returns where it went, whether it was
/// excluded, and the exclusion list as saved. No snapshot takes the Trash, and the list names
/// nothing there: an excluded note's old place stays excluded, [`undo`] lists it again if that
/// entry moved meanwhile, and [`restore`] excludes every note it puts back at the top.
pub fn trash(fs: &NotesFs, vault: &Path, path: &Path) -> Result<(Trashed, bool, PathList), Failed> {
    let (folder, binding, moving) = prepare_trash(fs, vault, path).map_err(Failed::refused)?;
    // The snapshot resolves a trashed note's links from the folder it lived in, which the Trash
    // no longer shows: that folder is recorded first, under the name the note will take there,
    // and confirmed on disk, so no power cut leaves the note in the Trash without it.
    let reserved = run_workspace::trash_context::reserve(vault, path).map_err(|error| {
        Failed::refused(format!(
            "A nota não foi para o Lixo: a pasta dela não pôde ser registrada ({error})."
        ))
    })?;
    if let Some(reason) = reserved.unsynced.clone() {
        reserved.cancel(vault);
        return Err(Failed::refused(format!(
            "A nota não foi para o Lixo: o registro da pasta dela não foi confirmado no disco \
             ({reason})."
        )));
    }
    let trashed = match safe_save::trash_bound_into(path, &binding, &folder) {
        Ok(trashed) => trashed,
        Err(error) => {
            if error.left_in_place() {
                reserved.cancel(vault);
            }
            return Err(move_failed(&error, message(&error)));
        }
    };
    if let Some(reason) = &trashed.unsynced {
        log::warn!("a note went to the Trash, but its folders' sync failed: {reason}");
    }
    // The note took another name than the one reserved: record that one, or put the note back.
    match reserved.settle(vault, &trashed.at) {
        Ok(None) => {}
        Ok(Some(reason)) => {
            log::warn!("a trashed note's folder is recorded, but its sync failed: {reason}");
        }
        Err(error) => {
            return Err(match safe_save::restore_trashed(&trashed, path) {
                Ok(_) => format!(
                    "A nota não foi para o Lixo: a pasta dela não pôde ser registrada ({error})."
                ),
                Err(code) => format!(
                    "A nota não foi para o Lixo e não pôde voltar ao lugar (erro {code}); a pasta \
                     dela não foi registrada ({error})."
                ),
            }
            .into());
        }
    }
    fs.rebind(Some(path), path, FileBinding::Unknown);
    let was_excluded = moving.excluded();
    Ok((trashed, was_excluded, moving.keep()))
}

/// What [`trash`] does before the note moves: makes the Trash folder ready, takes the note's
/// binding and the vault's lock. A failure here changed no note and no list.
fn prepare_trash(
    fs: &NotesFs,
    vault: &Path,
    path: &Path,
) -> Result<(PathBuf, FileBinding, NoteMove), String> {
    // `run_workspace::private_trash` creates the folder (or opens the one already there) without
    // following a link, refuses it unless this user owns it, and leaves it `0700` with no ACL: a
    // private note must not land where another local user can read it.
    let (folder, unsynced) = run_workspace::private_trash(vault)
        .map_err(|error| format!("Não foi possível preparar a pasta Trash ({error})."))?;
    if let Some(reason) = unsynced {
        log::warn!("the Trash folder is ready, but the vault folder's sync failed: {reason}");
    }
    let binding = fs.binding_for(path).map_err(|error| message(&error))?;
    let moving = begin_move(vault, &in_vault(vault, path)?)?;
    Ok((folder, binding, moving))
}

/// Undoes `undo`; returns the note to reopen, if any, and the exclusion list as saved. A
/// [`Failed::refused`] undo left the vault as it was and can be tried again.
pub fn undo(fs: &NotesFs, vault: &Path, undo: Undo) -> Result<(Option<PathBuf>, PathList), Failed> {
    match undo {
        // The new note goes to the Trash, never away, in case something was written in it.
        Undo::Created(path) => trash(fs, vault, &path).map(|(_, _, excluded)| (None, excluded)),
        Undo::Renamed { from, to } => {
            move_note(fs, vault, &to, &from).map(|excluded| (Some(from), excluded))
        }
        Undo::Trashed {
            path,
            trashed,
            was_excluded,
        } => {
            let moving =
                prepare_untrash(vault, &trashed, &path, was_excluded).map_err(Failed::refused)?;
            let synced = match restore_trashed(&trashed, &path) {
                Ok(synced) => synced,
                Err(failed) => return Err(abort_with(moving, failed)),
            };
            // The folder record stays while the move back is unconfirmed: a power cut could put
            // the note back in the Trash, where its links still resolve from that folder.
            if synced {
                let _ = run_workspace::trash_context::forget(vault, &trashed.at);
            }
            Ok((Some(path), finish(moving, synced)))
        }
    }
}

/// What undoing a move to the Trash does before the note moves back: takes the vault's lock and,
/// for a note that was excluded, lists its old place again (a re-import under a new title may
/// have moved that entry while it was away). A failure here changed nothing.
fn prepare_untrash(
    vault: &Path,
    trashed: &Trashed,
    path: &Path,
    was_excluded: bool,
) -> Result<NoteMove, String> {
    let mut moving = begin_move(vault, &in_trash(trashed)?)?;
    if was_excluded {
        moving
            .exclude(&in_vault(vault, path)?)
            .map_err(|error| not_moved(&error))?;
    }
    Ok(moving)
}

/// Puts a trashed note back. Only a taken name (EEXIST, from the exclusive rename's check) is
/// known to leave the vault as it was: ESTALE also comes after an entry was moved and moved back,
/// and file systems return other errnos (EIO, EROFS from a journal abort, ENOENT on inconsistent
/// metadata) after changing both folders, so any other errno is taken as a possible change.
/// Returns whether the system confirmed the move back.
fn restore_trashed(trashed: &Trashed, path: &Path) -> Result<bool, Failed> {
    let failed = |message: String, code: i32| Failed {
        message,
        refused: code == libc::EEXIST,
    };
    match safe_save::restore_trashed(trashed, path) {
        Ok(unsynced) => {
            if let Some(reason) = &unsynced {
                log::warn!(
                    "a note came back from the Trash, but its folders' sync failed: {reason}"
                );
            }
            Ok(unsynced.is_none())
        }
        Err(libc::EEXIST) => Err(failed(taken(path), libc::EEXIST)),
        Err(libc::ESTALE) => Err(failed(
            "A nota no Lixo ou a pasta de onde ela saiu mudou; nada foi restaurado.".to_owned(),
            libc::ESTALE,
        )),
        Err(code) => Err(failed(
            format!(
                "A nota não pôde ser restaurada ({}).",
                std::io::Error::from_raw_os_error(code)
            ),
            code,
        )),
    }
}

fn taken(path: &Path) -> String {
    format!("Já existe uma nota “{}”.", display_title(path))
}

fn display_title(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn message(error: &SaveError) -> String {
    match error {
        SaveError::FileChangedOnDisk { path } | SaveError::FileModifiedOnDisk { path } => format!(
            "“{}” mudou fora do Agents Notes; nada foi feito.",
            display_title(path)
        ),
        SaveError::NameTaken { path } => taken(path),
        error => format!("A operação falhou: {error}"),
    }
}

/// Opens the vault's real `Trash` folder without following symlinks and verifies ownership and
/// an unshared ancestor chain. Returns `Ok(None)` when `Trash` does not exist, and refuses a
/// symlinked or foreign `Trash`.
fn open_real_trash(vault: &Path) -> Result<Option<std::sync::Arc<safe_save::Folder>>, String> {
    let vault_dir = safe_save::Folder::open(vault)
        .map_err(|error| format!("O Lixo não pôde ser lido ({error})."))?;
    vault_dir
        .verify_unshared_parent()
        .map_err(|error| format!("O cofre não é exclusivo deste usuário ({error})."))?;
    if !vault_dir
        .has_entry(std::ffi::OsStr::new(TRASH))
        .map_err(|error| format!("O Lixo não pôde ser lido ({error})."))?
    {
        return Ok(None);
    }
    let Some(trash_dir) = vault_dir
        .real_sub_folder(std::ffi::OsStr::new(TRASH))
        .map_err(|error| format!("O Lixo não pôde ser lido ({error})."))?
    else {
        return Err("A pasta Trash do cofre é um link simbólico.".to_owned());
    };
    trash_dir.verify_owner().map_err(|error| {
        format!("A pasta Trash do cofre não pertence a este usuário ({error}).")
    })?;
    Ok(Some(trash_dir))
}

/// The notes in the vault's Trash, by name, for the Lixo list. Lists entries strictly from the
/// verified `Trash` directory descriptor without following symlinks so external directories can
/// never be listed or restored into the vault.
pub fn trashed_notes(vault: &Path) -> Result<Vec<PathBuf>, String> {
    let Some(trash_dir) = open_real_trash(vault)? else {
        return Ok(Vec::new());
    };
    let folder = vault.join(TRASH);
    let names = trash_dir
        .regular_file_names()
        .map_err(|error| format!("O Lixo não pôde ser lido ({error})."))?;
    let mut notes = Vec::new();
    for name in names {
        let path = folder.join(&name);
        let is_note = path.extension().is_some_and(|e| e == EXTENSION)
            && !name.to_string_lossy().starts_with('.');
        if is_note {
            notes.push(path);
        }
    }
    notes.sort();
    Ok(notes)
}

/// Moves `trashed` (a note in the vault's Trash) back to the vault's top folder under its own
/// name, refusing a taken name or a symlinked `Trash`/entry. The Trash keeps no record of the old
/// folder, so a note restored after its undo is gone lands at the top; undo still puts it back
/// where it was. Nor does it keep one of the note's exclusion (a run's Aplicar trashes without
/// one), so the note's new place is excluded, under the vault's lock, before it moves.
pub fn restore(fs: &NotesFs, vault: &Path, trashed: &Path) -> Result<Moved, String> {
    let folder = vault.join(TRASH);
    if trashed.parent() != Some(folder.as_path()) {
        return Err("Só uma nota do Lixo pode ser restaurada.".to_owned());
    }
    let Some(trash_dir) = open_real_trash(vault)? else {
        return Err("O Lixo do cofre não existe.".to_owned());
    };
    let name = trashed
        .file_name()
        .ok_or_else(|| "A nota do Lixo não tem nome.".to_owned())?;
    let is_regular = trash_dir
        .is_regular_file(name)
        .map_err(|error| format!("A nota no Lixo não pôde ser lida ({error})."))?;
    if !is_regular {
        return Err("A entrada no Lixo não é um arquivo regular.".to_owned());
    }
    let entry_path = trash_dir.path().join(name);
    let to = vault.join(name);
    let mut moving = begin_move(vault, &in_vault(vault, trashed)?)?;
    // A taken name is refused before it is listed, which would exclude the note there.
    match to.symlink_metadata() {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Ok(_) => return Err(taken(&to)),
        Err(error) => return Err(format!("A nota não pôde ser restaurada ({error}).")),
    }
    moving
        .exclude(&in_vault(vault, &to)?)
        .map_err(|error| not_moved(&error))?;
    let synced = match move_bound(fs, &entry_path, &to) {
        Ok(synced) => synced,
        Err(failed) => return Err(abort_with(moving, failed).message),
    };
    // Kept while the move back is unconfirmed, as in [`undo`].
    if synced {
        let _ = run_workspace::trash_context::forget(vault, &entry_path);
    }
    Ok(Moved {
        to,
        excluded: finish(moving, synced),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fs(cx: &gpui::TestAppContext) -> NotesFs {
        NotesFs::new(
            ::fs::RealFs::new(None, cx.executor()),
            Vec::<PathBuf>::new(),
        )
    }

    #[test]
    fn bad_names_are_refused_in_portuguese() {
        assert!(file_name("").is_err());
        assert!(file_name("   ").is_err());
        assert_eq!(
            file_name(".oculta"),
            Err("O nome não pode começar com ponto.".to_owned())
        );
        assert!(file_name("a/b").is_err());
        assert!(file_name(&"x".repeat(253)).is_err());
        assert_eq!(file_name("  Ideias  "), Ok("Ideias.md".to_owned()));
        assert_eq!(file_name(&"x".repeat(252)).map(|n| n.len()), Ok(255));
    }

    #[gpui::test]
    fn a_new_note_never_takes_a_used_name(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("dir");
        let fs = fs(cx);
        let first = create(&fs, dir.path(), "").expect("untitled");
        let second = create(&fs, dir.path(), " ").expect("untitled 2");
        assert_eq!(first.file_name(), Some("Sem título.md".as_ref()));
        assert_eq!(second.file_name(), Some("Sem título 2.md".as_ref()));
        std::fs::write(dir.path().join("Ideias.md"), "minha").expect("note");
        assert_eq!(
            create(&fs, dir.path(), "Ideias"),
            Err("Já existe uma nota “Ideias”.".to_owned())
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Ideias.md")).expect("kept"),
            "minha"
        );
    }

    #[gpui::test]
    fn rename_and_trash_undo_back_to_where_they_were(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real");
        let fs = fs(cx);
        let note = vault.join("Velha.txt");
        std::fs::write(&note, "texto").expect("note");
        std::fs::write(vault.join("Outra.txt"), "outra").expect("other");

        assert_eq!(
            rename(&fs, &vault, &note, "Outra").map(|moved| moved.map(|moved| moved.to)),
            Err("Já existe uma nota “Outra”.".to_owned())
        );
        let renamed = rename(&fs, &vault, &note, "Nova")
            .expect("rename")
            .expect("a new name")
            .to;
        assert_eq!(renamed, vault.join("Nova.txt"));
        assert!(!note.exists());
        let back = undo(
            &fs,
            &vault,
            Undo::Renamed {
                from: note.clone(),
                to: renamed.clone(),
            },
        )
        .expect("undo rename")
        .0;
        assert_eq!(back.as_deref(), Some(note.as_path()));
        assert_eq!(std::fs::read_to_string(&note).expect("back"), "texto");

        let (trashed, _, _) = trash(&fs, &vault, &note).expect("trash");
        assert!(!note.exists());
        assert!(trashed.at.starts_with(vault.join("Trash")));
        let restored = undo(
            &fs,
            &vault,
            Undo::Trashed {
                path: note.clone(),
                trashed,
                was_excluded: false,
            },
        )
        .expect("undo trash")
        .0;
        assert_eq!(restored.as_deref(), Some(note.as_path()));
        assert_eq!(std::fs::read_to_string(&note).expect("restored"), "texto");
    }

    #[gpui::test]
    fn a_note_replaced_since_it_was_read_is_not_moved(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real");
        let fs = fs(cx);
        let note = vault.join("Lida.md");
        std::fs::write(&note, "lida").expect("note");
        fs.rebind(
            None,
            &note,
            FileBinding::destination(&note).expect("binding"),
        );
        let outside = vault.join("fora.tmp");
        std::fs::write(&outside, "de fora").expect("outside");
        std::fs::rename(&outside, &note).expect("replace");

        assert!(rename(&fs, &vault, &note, "Outro nome").is_err());
        assert!(trash(&fs, &vault, &note).is_err());
        assert_eq!(std::fs::read_to_string(&note).expect("kept"), "de fora");
    }

    #[gpui::test]
    fn a_trashed_note_is_listed_and_restored_to_the_top(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real");
        let fs = fs(cx);
        assert_eq!(
            trashed_notes(&vault),
            Ok(Vec::new()),
            "no Trash yet, nothing in it"
        );
        std::fs::create_dir(vault.join("Pasta")).expect("folder");
        let note = vault.join("Pasta/Ida.md");
        std::fs::write(&note, "ida").expect("note");
        let (trashed, _, _) = trash(&fs, &vault, &note).expect("trash");
        std::fs::write(vault.join(TRASH).join(".oculta.md"), "x").expect("hidden");
        std::fs::write(vault.join(TRASH).join("solto.txt"), "x").expect("stray");

        let listed = trashed_notes(&vault).expect("list");
        assert_eq!(
            listed,
            vec![trashed.at.clone()],
            "only notes, never hidden or stray files"
        );

        assert!(
            restore(&fs, &vault, &note).is_err(),
            "only a note in the Trash"
        );
        assert!(restore(&fs, &vault, &vault.join("Trash/../Pasta/Ida.md")).is_err());

        let name = trashed.at.file_name().expect("name").to_owned();
        std::fs::write(vault.join(&name), "outra").expect("taken");
        assert!(
            restore(&fs, &vault, &trashed.at).is_err(),
            "a taken name is refused"
        );
        assert_eq!(
            std::fs::read_to_string(vault.join(&name)).expect("kept"),
            "outra"
        );
        let listed = |vault: &Path| {
            PathList::agent_exclude_checked(vault)
                .expect("list")
                .contains(&name.to_string_lossy())
        };
        assert!(!listed(&vault), "the note holding the name was excluded");
        std::fs::remove_file(vault.join(&name)).expect("free the name");

        let back = restore(&fs, &vault, &trashed.at).expect("restore").to;
        assert_eq!(back, vault.join(&name));
        assert!(listed(&vault), "a restored note comes back excluded");
        assert_eq!(std::fs::read_to_string(&back).expect("restored"), "ida");
        assert_eq!(trashed_notes(&vault), Ok(Vec::new()));
    }

    /// An excluded note moves only under the vault's lock, its exclusion along: while another
    /// holds the lock nothing moves, and when the list cannot take the new place the note stays.
    /// The Trash takes no entry: the old place stays listed, which covers undo, and a restore to
    /// the vault's top lists its new place whatever the note's history.
    #[gpui::test]
    fn an_excluded_note_moves_only_with_its_exclusion(cx: &mut gpui::TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real");
        let fs = fs(cx);
        std::fs::create_dir(vault.join("Pasta")).expect("folder");
        let note = vault.join("Pasta/Segredo.md");
        std::fs::write(&note, "segredo").expect("note");
        let mut list = PathList::agent_exclude_checked(&vault).expect("list");
        list.set("Pasta/Segredo.md", true);
        list.save(&vault).expect("save");

        let held = notes_core::VaultLock::acquire(&vault).expect("another holder's lock");
        assert!(rename(&fs, &vault, &note, "Aberta").is_err());
        assert!(trash(&fs, &vault, &note).is_err());
        drop(held);
        assert!(note.exists(), "nothing moved while the lock was held");

        let meta = vault.join(".agentnotes");
        let mode = |bits| {
            std::fs::set_permissions(&meta, std::fs::Permissions::from_mode(bits)).expect("mode")
        };
        mode(0o500);
        let renamed = rename(&fs, &vault, &note, "Aberta");
        mode(0o700);
        assert!(renamed.is_err(), "{renamed:?}");
        assert!(note.exists(), "the note stays where its exclusion is");
        assert!(!vault.join("Pasta/Aberta.md").exists());

        let (trashed, was_excluded, excluded) = trash(&fs, &vault, &note).expect("trash");
        let in_trash = |list: &PathList| list.paths().any(|path| path.starts_with("Trash/"));
        assert!(!in_trash(&excluded), "the Trash took an exclusion entry");
        assert!(
            excluded.contains("Pasta/Segredo.md"),
            "its old place stays excluded"
        );
        assert!(was_excluded);
        let undone = Undo::Trashed {
            path: note.clone(),
            trashed,
            was_excluded,
        };
        let (open, excluded) = undo(&fs, &vault, undone).expect("undo");
        assert_eq!(open.as_deref(), Some(note.as_path()));
        let on_disk = PathList::agent_exclude_checked(&vault).expect("list");
        assert!(
            on_disk.contains("Pasta/Segredo.md"),
            "undo brought it back unexcluded"
        );
        assert!(!in_trash(&on_disk));
        assert_eq!(excluded, on_disk);
    }

    /// A snapshot leaves out every note under an excluded folder. A note leaving the folder
    /// through the Trash and back to the vault's top must stay excluded there.
    #[gpui::test]
    fn a_note_leaving_an_excluded_folder_stays_excluded(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real");
        let fs = fs(cx);
        std::fs::create_dir(vault.join("Pasta")).expect("folder");
        let note = vault.join("Pasta/Segredo.md");
        std::fs::write(&note, "segredo").expect("note");
        let mut list = PathList::agent_exclude_checked(&vault).expect("list");
        list.set("Pasta", true);
        list.save(&vault).expect("save");

        let (trashed, _, _) = trash(&fs, &vault, &note).expect("trash");
        let back = restore(&fs, &vault, &trashed.at).expect("restore");
        assert_eq!(back.to, vault.join("Segredo.md"));
        assert!(
            back.excluded.contains("Segredo.md"),
            "the note left its excluded folder unexcluded: {:?}",
            back.excluded.paths().collect::<Vec<_>>()
        );
    }

    /// The Library Trash records the folder a nested note lived in, and its undo forgets it.
    #[gpui::test]
    fn trashing_a_nested_note_records_where_it_lived(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real");
        let fs = fs(cx);
        std::fs::create_dir(vault.join("Pasta")).expect("folder");
        let note = vault.join("Pasta/Segredo.md");
        std::fs::write(&note, "segredo").expect("note");

        let (trashed, was_excluded, _) = trash(&fs, &vault, &note).expect("trash");
        let context = run_workspace::trash_context::load(&vault).expect("context");
        assert_eq!(
            context.get("Segredo.md").map(String::as_str),
            Some("Pasta"),
            "{context:?}"
        );

        undo(
            &fs,
            &vault,
            Undo::Trashed {
                path: note.clone(),
                trashed,
                was_excluded,
            },
        )
        .expect("undo");
        let context = run_workspace::trash_context::load(&vault).expect("context");
        assert!(context.is_empty(), "{context:?}");
    }

    /// A Trash folder left looser than `0700` is narrowed before a note moves into it.
    #[gpui::test]
    fn trashing_narrows_a_permissive_trash(cx: &mut gpui::TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real");
        let fs = fs(cx);
        let folder = vault.join("Trash");
        std::fs::create_dir(&folder).expect("trash");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let note = vault.join("Segredo.md");
        std::fs::write(&note, "segredo").expect("note");

        trash(&fs, &vault, &note).expect("trash");

        let mode = std::fs::metadata(&folder)
            .expect("meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700, "the note landed in a Trash others can read");
    }

    /// The Trash keeps no exclusion entry, so undoing a trash must not count on the old place's:
    /// a re-import under a new title moves it while the note is away. An excluded note comes
    /// back excluded and out of the next snapshot; a note that was not stays as it was, and one
    /// its folder covers gains no entry of its own.
    #[gpui::test]
    fn undoing_a_trash_brings_an_excluded_note_back_excluded(cx: &mut gpui::TestAppContext) {
        use run_workspace::{ExcludeSet, RelPath, RunWorkspace, Scope};

        let dir = tempfile::tempdir().expect("dir");
        let runs = tempfile::tempdir().expect("runs");
        let vault = dir.path().canonicalize().expect("real");
        let fs = fs(cx);
        std::fs::create_dir(vault.join("Pasta")).expect("folder");
        let notes = ["Segredo.md", "Livre.md", "Pasta/Funda.md"];
        for note in notes {
            std::fs::write(vault.join(note), note).expect("note");
        }
        let mut list = PathList::agent_exclude_checked(&vault).expect("list");
        list.set("Segredo.md", true);
        list.set("Pasta", true);
        list.save(&vault).expect("save");

        let undos: Vec<Undo> = notes
            .iter()
            .map(|note| {
                let path = vault.join(note);
                let (trashed, was_excluded, _) = trash(&fs, &vault, &path).expect("trash");
                Undo::Trashed {
                    path,
                    trashed,
                    was_excluded,
                }
            })
            .collect();
        // What a re-import of the first note under a new title does while it is away.
        let mut list = PathList::agent_exclude_checked(&vault).expect("list");
        assert!(list.rename("Segredo.md", "Novo.md"));
        list.save(&vault).expect("save");
        for undone in undos {
            undo(&fs, &vault, undone).expect("undo");
        }

        let on_disk = PathList::agent_exclude_checked(&vault).expect("list");
        assert!(
            on_disk.contains("Segredo.md"),
            "undo brought an excluded note back within agents' reach"
        );
        assert!(
            !on_disk.contains("Livre.md"),
            "undo excluded a note that was not"
        );
        assert!(
            !on_disk.contains("Pasta/Funda.md"),
            "a note its folder covers gained an entry of its own"
        );
        let rel = |path: &str| RelPath::new(path).expect("path");
        let set = ExcludeSet::new(on_disk.paths().map(rel));
        let (run, _) = RunWorkspace::from_vault(runs.path(), "undo", &vault, &Scope::Vault, &set)
            .expect("snapshot");
        assert!(!run.snapshot_dir().join("Segredo.md").exists());
        assert!(run.snapshot_dir().join("Livre.md").exists());
    }

    /// What a move carries an exclusion for (`PathList::covers`, in notes_core) and what a
    /// snapshot leaves out (in run_workspace) are one rule written twice, the crates sharing no
    /// code: on one real tree, with a nested excluded folder and an alias, they must agree.
    #[test]
    fn a_move_and_a_snapshot_agree_on_what_is_excluded() {
        use run_workspace::{ExcludeSet, RelPath, RunWorkspace, Scope};

        let dir = tempfile::tempdir().expect("dir");
        let runs = tempfile::tempdir().expect("runs");
        let vault = dir.path().canonicalize().expect("real");
        std::fs::create_dir_all(vault.join("Arquivo/Fundo/Sub")).expect("folders");
        for note in [
            "Arquivo/Fundo/Sub/Neta.md",
            "Arquivo/Fora.md",
            "Segredo.md",
            "Livre.md",
        ] {
            std::fs::write(vault.join(note), note).expect("note");
        }
        std::fs::hard_link(vault.join("Segredo.md"), vault.join("Copia.md")).expect("alias");
        let mut list = PathList::agent_exclude_checked(&vault).expect("list");
        for path in ["Arquivo/Fundo", "Segredo.md"] {
            list.set(path, true);
        }
        let rel = |path: &str| RelPath::new(path).expect("path");
        let set = ExcludeSet::new(list.paths().map(rel));
        let (_, report) =
            RunWorkspace::from_vault(runs.path(), "parity", &vault, &Scope::Vault, &set)
                .expect("snapshot");
        for (path, excluded) in [
            ("Arquivo/Fundo/Sub/Neta.md", true),
            ("Arquivo/Fora.md", false),
            ("Segredo.md", true),
            ("Copia.md", true),
            ("Livre.md", false),
        ] {
            assert_eq!(
                report.excluded.contains(&rel(path)),
                excluded,
                "snapshot: {path}"
            );
            assert_eq!(
                list.covers(&vault, path).expect("lookup"),
                excluded,
                "move: {path}"
            );
        }
    }

    /// A snapshot refuses an exclusion entry it cannot look up (other than one naming nothing),
    /// since it cannot tell what that entry leaves out. A move must refuse it too, not treat
    /// the note as not excluded.
    #[gpui::test]
    fn an_exclusion_that_cannot_be_looked_up_refuses_a_move(cx: &mut gpui::TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real");
        let fs = fs(cx);
        std::fs::create_dir(vault.join("Fechada")).expect("folder");
        std::fs::write(vault.join("Fechada/x.md"), "x").expect("note");
        let note = vault.join("Nota.md");
        std::fs::write(&note, "nota").expect("note");
        let mut list = PathList::agent_exclude_checked(&vault).expect("list");
        list.set("Fechada/x.md", true);
        list.save(&vault).expect("save");

        let closed = vault.join("Fechada");
        let mode = |bits| {
            std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(bits)).expect("mode")
        };
        mode(0o000);
        let renamed = rename(&fs, &vault, &note, "Outra");
        mode(0o700);
        assert!(
            renamed.is_err(),
            "the move went on without knowing what the list excludes"
        );
        assert!(note.exists());
    }

    /// Residual 25: renaming an excluded note onto an existing unexcluded note must refuse the
    /// rename without excluding the note already holding the destination name, and a move that
    /// fails after `cover` must roll back any destination entry it added.
    #[gpui::test]
    fn refused_rename_onto_taken_name_never_excludes_existing_note(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real");
        let fs = fs(cx);
        let secret = vault.join("Segredo.md");
        let existing = vault.join("Publica.md");
        std::fs::write(&secret, "segredo").expect("secret");
        std::fs::write(&existing, "publica").expect("existing");
        let mut list = PathList::agent_exclude_checked(&vault).expect("list");
        list.set("Segredo.md", true);
        list.save(&vault).expect("save");

        let refused = rename(&fs, &vault, &secret, "Publica").map(|m| m.map(|m| m.to));
        assert_eq!(refused, Err("Já existe uma nota “Publica”.".to_owned()));
        let after = PathList::agent_exclude_checked(&vault).expect("list");
        assert!(after.contains("Segredo.md"));
        assert!(
            !after.contains("Publica.md"),
            "refused rename added the existing note to agent-exclude.json"
        );

        // If `secret` was replaced on disk after binding so `move_bound` fails after `cover`,
        // the newly added destination entry must be rolled back.
        fs.rebind(
            None,
            &secret,
            FileBinding::destination(&secret).expect("binding"),
        );
        let tmp = vault.join("fora.tmp");
        std::fs::write(&tmp, "trocada").expect("tmp");
        std::fs::rename(&tmp, &secret).expect("replace");
        let raced = rename(&fs, &vault, &secret, "Livre");
        assert!(raced.is_err());
        let after_race = PathList::agent_exclude_checked(&vault).expect("list");
        assert!(after_race.contains("Segredo.md"));
        assert!(
            !after_race.contains("Livre.md"),
            "failed move left destination excluded"
        );
    }

    #[gpui::test]
    fn symlinked_trash_is_never_listed_or_restored(cx: &mut gpui::TestAppContext) {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("dir");
        let outside = tempfile::tempdir().expect("outside");
        let vault = dir.path().canonicalize().expect("real");
        let outside_note = outside.path().join("Fora.md");
        std::fs::write(&outside_note, "fora").expect("outside note");
        symlink(outside.path(), vault.join("Trash")).expect("ln -s");

        let listed = trashed_notes(&vault);
        assert!(
            listed.is_err(),
            "symlinked Trash must fail closed: {listed:?}"
        );

        let fs = fs(cx);
        let restored = restore(&fs, &vault, &vault.join("Trash/Fora.md"));
        assert!(
            restored.is_err(),
            "restore through symlinked Trash must fail closed: {restored:?}"
        );
        assert!(outside_note.exists(), "outside file must remain untouched");
        assert!(
            !vault.join("Fora.md").exists(),
            "outside file must not be moved into the vault"
        );
    }

    #[gpui::test]
    fn duplicate_checks_the_lock_before_reading_and_keeps_folder_mode(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("vault");
        let vault = dir.path().canonicalize().expect("real path");
        let fs = fs(cx);
        let folder = vault.join("Notas");
        std::fs::create_dir(&folder).expect("folder");
        let source = folder.join("A.md");
        let lock = notes_core::VaultLock::acquire(&vault).expect("lock");
        // A read before the lock would report a missing source.
        let busy = notes_core::MetaError::Busy.to_string();
        assert!(duplicate(&fs, &vault, &source).is_err_and(|e| e.contains(&busy)));
        drop(lock);
        assert!(duplicate(&fs, &vault, &source).is_err_and(|e| !e.contains(&busy)));
        std::fs::write(&source, "A").expect("source");
        for mode in [0o700, 0o750, 0o755] {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).expect("mode");
            let copy = duplicate(&fs, &vault, &source).expect("copy");
            assert_eq!(copy.to.parent(), Some(folder.as_path()));
            assert_eq!(
                folder.metadata().expect("folder").permissions().mode() & 0o777,
                mode
            );
        }
    }

    #[gpui::test]
    fn duplicate_creates_numbered_copies_and_refuses_symlinks(cx: &mut gpui::TestAppContext) {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real");
        let note = vault.join("Café.md");
        std::fs::write(&note, "# Café\nConteúdo.\n").expect("write");

        let fs = fs(cx);
        let first = duplicate(&fs, &vault, &note).expect("first copy");
        assert_eq!(first.to, vault.join("Café (cópia).md"));
        assert_eq!(
            std::fs::read_to_string(&first.to).expect("read copy"),
            "# Café\nConteúdo.\n"
        );

        let second = duplicate(&fs, &vault, &note).expect("second copy");
        assert_eq!(second.to, vault.join("Café (cópia 2).md"));

        // Excluded private (0600) notes carry both their agent exclusion and restrictive
        // permissions over to the copy before creation.
        use std::os::unix::fs::PermissionsExt;
        let secret = vault.join("Segredo.md");
        std::fs::write(&secret, "confidencial").expect("write secret");
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        let mut list = PathList::agent_exclude(&vault);
        list.set("Segredo.md", true);
        list.save(&vault).expect("save exclude");
        let secret_copy = duplicate(&fs, &vault, &secret).expect("excluded copy");
        assert_eq!(secret_copy.to, vault.join("Segredo (cópia).md"));
        assert_eq!(
            std::fs::symlink_metadata(&secret_copy.to)
                .expect("copy meta")
                .permissions()
                .mode()
                & 0o777,
            0o600,
            "duplicate of 0600 note must never broaden local read permissions"
        );
        assert!(secret_copy.excluded.contains("Segredo.md"));
        assert!(secret_copy.excluded.contains("Segredo (cópia).md"));
        let reloaded = PathList::agent_exclude_checked(&vault).expect("reload exclude");
        assert!(reloaded.contains("Segredo.md"));
        assert!(reloaded.contains("Segredo (cópia).md"));

        let link = vault.join("Atalho.md");
        symlink(&note, &link).expect("ln -s");
        assert!(
            duplicate(&fs, &vault, &link).is_err(),
            "symlinked note must never be duplicated"
        );
    }
}
