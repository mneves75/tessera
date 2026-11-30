//! The library's file operations (plan U12): create, rename, move to the vault's Trash, and undo
//! each one. Every operation goes through `safe_save` with the binding `NotesFs` holds for an open
//! note, so a note another program changed or replaced is refused, never overwritten or moved.
//! Every move of a note runs under the vault's lock with its exclusion from agents carried along
//! (`notes_core::NoteMove`): while a snapshot or an import holds the lock, the move is refused.
//! Blocking: run them off the main thread. Errors are the pt-BR text the library shows.

use std::{
    io::ErrorKind,
    os::unix::fs::DirBuilderExt as _,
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

/// What undoing the last operation takes.
#[derive(Debug)]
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
    let excluded = move_note(fs, vault, from, &to)?;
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
/// no note in.
fn finish(moving: NoteMove) -> PathList {
    let (list, dropped) = moving.finish();
    if let Err(error) = dropped {
        log::warn!("a note moved, and its old place stays excluded: {error}");
    }
    list
}

fn not_moved(error: &notes_core::MetaError) -> String {
    format!("A nota não foi movida. {error}")
}

/// Moves the note at `from` to `to` in `vault`, its exclusion along; returns the list as saved.
fn move_note(fs: &NotesFs, vault: &Path, from: &Path, to: &Path) -> Result<PathList, String> {
    let mut moving = begin_move(vault, &in_vault(vault, from)?)?;
    cover(&mut moving, &in_vault(vault, to)?)?;
    move_bound(fs, from, to)?;
    Ok(finish(moving))
}

fn move_bound(fs: &NotesFs, from: &Path, to: &Path) -> Result<(), String> {
    let binding = fs.binding_for(from).map_err(|error| message(&error))?;
    let target = RenameTarget::open(to).map_err(|error| message(&error))?;
    let moved = safe_save::rename_bound(from, &binding, &target).map_err(|error| match error {
        SaveError::NameTaken { .. } => taken(to),
        error => message(&error),
    })?;
    fs.rebind(Some(from), to, moved);
    Ok(())
}

/// Moves the note at `path` into the vault's Trash folder; returns where it went, whether it was
/// excluded, and the exclusion list as saved. No snapshot takes the Trash, and the list names
/// nothing there: an excluded note's old place stays excluded, [`undo`] lists it again if that
/// entry moved meanwhile, and [`restore`] excludes every note it puts back at the top.
pub fn trash(fs: &NotesFs, vault: &Path, path: &Path) -> Result<(Trashed, bool, PathList), String> {
    let folder = vault.join(TRASH);
    match std::fs::DirBuilder::new().mode(0o700).create(&folder) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("Não foi possível criar a pasta Trash ({error}).")),
    }
    let binding = fs.binding_for(path).map_err(|error| message(&error))?;
    let moving = begin_move(vault, &in_vault(vault, path)?)?;
    let trashed =
        safe_save::trash_bound_into(path, &binding, &folder).map_err(|error| message(&error))?;
    fs.rebind(Some(path), path, FileBinding::Unknown);
    let was_excluded = moving.excluded();
    Ok((trashed, was_excluded, moving.keep()))
}

/// Undoes `undo`; returns the note to reopen, if any, and the exclusion list as saved.
pub fn undo(fs: &NotesFs, vault: &Path, undo: Undo) -> Result<(Option<PathBuf>, PathList), String> {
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
            let mut moving = begin_move(vault, &in_trash(&trashed)?)?;
            // Its old place's entry may have moved while it was away (a re-import under a new
            // title moves it), so it is listed again before the note goes back.
            if was_excluded {
                moving
                    .exclude(&in_vault(vault, &path)?)
                    .map_err(|error| not_moved(&error))?;
            }
            restore_trashed(&trashed, &path)?;
            Ok((Some(path), finish(moving)))
        }
    }
}

fn restore_trashed(trashed: &Trashed, path: &Path) -> Result<(), String> {
    match safe_save::restore_trashed(trashed, path) {
        Ok(()) => Ok(()),
        Err(libc::EEXIST) => Err(taken(path)),
        Err(libc::ESTALE) => {
            Err("A nota no Lixo ou a pasta de onde ela saiu mudou; nada foi restaurado.".to_owned())
        }
        Err(code) => Err(format!(
            "A nota não pôde ser restaurada ({}).",
            std::io::Error::from_raw_os_error(code)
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

/// The notes in the vault's Trash, by name, for the Lixo list.
pub fn trashed_notes(vault: &Path) -> Result<Vec<PathBuf>, String> {
    let folder = vault.join(TRASH);
    let entries = match std::fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("O Lixo não pôde ser lido ({error}).")),
    };
    let mut notes = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_note = entry.file_type().is_ok_and(|kind| kind.is_file())
            && path.extension().is_some_and(|e| e == EXTENSION)
            && !entry.file_name().to_string_lossy().starts_with('.');
        if is_note {
            notes.push(path);
        }
    }
    notes.sort();
    Ok(notes)
}

/// Moves `trashed` (a note in the vault's Trash) back to the vault's top folder under its own
/// name, refusing a taken name. The Trash keeps no record of the old folder, so a note restored
/// after its undo is gone lands at the top; undo still puts it back where it was. Nor does it
/// keep one of the note's exclusion (a run's Aplicar trashes without one), so the note's new
/// place is excluded, under the vault's lock, before it moves.
pub fn restore(fs: &NotesFs, vault: &Path, trashed: &Path) -> Result<Moved, String> {
    let folder = vault.join(TRASH);
    if trashed.parent() != Some(folder.as_path()) {
        return Err("Só uma nota do Lixo pode ser restaurada.".to_owned());
    }
    let name = trashed
        .file_name()
        .ok_or_else(|| "A nota do Lixo não tem nome.".to_owned())?;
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
    move_bound(fs, trashed, &to)?;
    Ok(Moved {
        to,
        excluded: finish(moving),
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
}
