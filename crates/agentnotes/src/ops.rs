//! The library's file operations (plan U12): create, rename, move to the vault's Trash, and undo
//! each one. Every operation goes through `safe_save` with the binding `NotesFs` holds for an open
//! note, so a note another program changed or replaced is refused, never overwritten or moved.
//! Blocking: run them off the main thread. Errors are the pt-BR text the library shows.

use std::{
    io::ErrorKind,
    os::unix::fs::DirBuilderExt as _,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use safe_save::{FileBinding, Folder, RenameTarget, SaveError, Trashed};

use crate::fs::NotesFs;

/// The title of a note created from an empty search.
pub const UNTITLED: &str = "Sem título";
/// The vault's own Trash folder, which `notes_core` never lists.
const TRASH: &str = "Trash";
const EXTENSION: &str = "md";

/// What undoing the last operation takes.
#[derive(Debug)]
pub enum Undo {
    Created(PathBuf),
    Renamed { from: PathBuf, to: PathBuf },
    Trashed { path: PathBuf, trashed: Trashed },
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
        Ok(binding) => Ok(Some((path.to_path_buf(), binding))),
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
    fs.rebind(Some(path), path, written);
    Ok(())
}

/// Renames the note at `from` to the title `title` in the same folder, keeping its extension.
pub fn rename(fs: &NotesFs, from: &Path, title: &str) -> Result<PathBuf, String> {
    let mut name = file_name(title)?;
    if let Some(extension) = from.extension() {
        name = format!("{}.{}", title.trim(), extension.to_string_lossy());
        notes_core::check_name(&name).map_err(|_| "O nome é longo demais.".to_owned())?;
    }
    let to = from.with_file_name(name);
    if to == from {
        return Ok(to);
    }
    move_note(fs, from, &to)?;
    Ok(to)
}

fn move_note(fs: &NotesFs, from: &Path, to: &Path) -> Result<(), String> {
    let binding = fs.binding_for(from).map_err(|error| message(&error))?;
    let target = RenameTarget::open(to).map_err(|error| message(&error))?;
    let moved = safe_save::rename_bound(from, &binding, &target).map_err(|error| match error {
        SaveError::NameTaken { .. } => taken(to),
        error => message(&error),
    })?;
    fs.rebind(Some(from), to, moved);
    Ok(())
}

/// Moves the note at `path` into the vault's Trash folder.
pub fn trash(fs: &NotesFs, vault: &Path, path: &Path) -> Result<Trashed, String> {
    let folder = vault.join(TRASH);
    match std::fs::DirBuilder::new().mode(0o700).create(&folder) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("Não foi possível criar a pasta Trash ({error}).")),
    }
    let binding = fs.binding_for(path).map_err(|error| message(&error))?;
    let trashed =
        safe_save::trash_bound_into(path, &binding, &folder).map_err(|error| message(&error))?;
    fs.rebind(Some(path), path, FileBinding::Unknown);
    Ok(trashed)
}

/// Undoes `undo`, and returns the note to reopen, if any.
pub fn undo(fs: &NotesFs, vault: &Path, undo: Undo) -> Result<Option<PathBuf>, String> {
    match undo {
        // The new note goes to the Trash, never away, in case something was written in it.
        Undo::Created(path) => trash(fs, vault, &path).map(|_| None),
        Undo::Renamed { from, to } => move_note(fs, &to, &from).map(|()| Some(from)),
        Undo::Trashed { path, trashed } => match safe_save::restore_trashed(&trashed, &path) {
            Ok(()) => Ok(Some(path)),
            Err(libc::EEXIST) => Err(taken(&path)),
            Err(libc::ESTALE) => Err(
                "A nota no Lixo ou a pasta de onde ela saiu mudou; nada foi restaurado.".to_owned(),
            ),
            Err(code) => Err(format!(
                "A nota não pôde ser restaurada ({}).",
                std::io::Error::from_raw_os_error(code)
            )),
        },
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
/// after its undo is gone lands at the top; undo still puts it back where it was.
pub fn restore(fs: &NotesFs, vault: &Path, trashed: &Path) -> Result<PathBuf, String> {
    let folder = vault.join(TRASH);
    if trashed.parent() != Some(folder.as_path()) {
        return Err("Só uma nota do Lixo pode ser restaurada.".to_owned());
    }
    let name = trashed
        .file_name()
        .ok_or_else(|| "A nota do Lixo não tem nome.".to_owned())?;
    let to = vault.join(name);
    move_note(fs, trashed, &to)?;
    Ok(to)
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
            rename(&fs, &note, "Outra"),
            Err("Já existe uma nota “Outra”.".to_owned())
        );
        let renamed = rename(&fs, &note, "Nova").expect("rename");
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
        .expect("undo rename");
        assert_eq!(back.as_deref(), Some(note.as_path()));
        assert_eq!(std::fs::read_to_string(&note).expect("back"), "texto");

        let trashed = trash(&fs, &vault, &note).expect("trash");
        assert!(!note.exists());
        assert!(trashed.at.starts_with(vault.join("Trash")));
        let restored = undo(
            &fs,
            &vault,
            Undo::Trashed {
                path: note.clone(),
                trashed,
            },
        )
        .expect("undo trash");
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

        assert!(rename(&fs, &note, "Outro nome").is_err());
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
        let trashed = trash(&fs, &vault, &note).expect("trash");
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
        std::fs::remove_file(vault.join(&name)).expect("free the name");

        let back = restore(&fs, &vault, &trashed.at).expect("restore");
        assert_eq!(back, vault.join(&name));
        assert_eq!(std::fs::read_to_string(&back).expect("restored"), "ida");
        assert_eq!(trashed_notes(&vault), Ok(Vec::new()));
    }
}
