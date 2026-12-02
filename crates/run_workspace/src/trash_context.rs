//! Where a note was, for the notes the vault's Trash holds. A trashed note's relative links
//! resolve against the folder it lived in, and the Trash walk no longer knows that folder. The
//! mapping is private to `.agentnotes/` and read by the snapshot's attachment scan, so an
//! attachment only the trashed note links stays out of later snapshots. A move into the Trash
//! writes it first, under the name the note will take there ([`reserve`]), and waits for it to
//! be durable, so no power cut leaves the note in the Trash without its folder; an entry no note
//! answers to only widens what is left out.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::dir::{Dir, has_allow_acl_fd};
use crate::exclude::{RelPath, TRASH};

/// The vault's own metadata folder, shared with the exclusion list.
const META: &str = ".agentnotes";
const FILE: &str = "trash-context.json";
/// A bound on the index: one vault's Trash is not a second copy of the vault.
const READ_LIMIT: u64 = 1024 * 1024;

/// Opens `.agentnotes` descriptor-relative without following symlinks. Returns `Ok(None)` when
/// `.agentnotes` does not exist.
fn open_meta_dir(vault: &Path) -> io::Result<Option<Dir>> {
    let vault_dir = Dir::open(vault)?;
    let dir = match vault_dir.folder(OsStr::new(META)) {
        Ok(Some(dir)) => dir,
        Ok(None) => return Err(invalid("o .agentnotes do cofre não é uma pasta real")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(Some(dir))
}

/// The folder each note in `Trash/` lived in, by its path relative to `Trash/` (for example
/// `Nota.md` or `Pasta/Nota.md`). The value is the vault-relative folder, empty for the root.
pub fn load(vault: &Path) -> io::Result<BTreeMap<String, String>> {
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    let euid = unsafe { libc::geteuid() };
    let Some(meta_dir) = open_meta_dir(vault)? else {
        return Ok(BTreeMap::new());
    };
    meta_dir
        .verify_private_dir()
        .map_err(|_| invalid("o .agentnotes do cofre não é exclusivo deste usuário"))?;
    let (file, meta) = match meta_dir.file(OsStr::new(FILE)) {
        Ok(Some(pair)) => pair,
        Ok(None) => {
            return Err(invalid(
                "o trash-context.json não é um arquivo deste usuário dentro do limite",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error),
    };
    if !meta.is_file()
        || meta.uid() != euid
        || meta.nlink() != 1
        || meta.mode() & 0o022 != 0
        || has_allow_acl_fd(file.as_raw_fd())?
        || meta.len() > READ_LIMIT
    {
        return Err(invalid(
            "o trash-context.json não é um arquivo deste usuário dentro do limite",
        ));
    }
    let mut bytes = Vec::new();
    file.take(READ_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > READ_LIMIT {
        return Err(invalid("o trash-context.json passou do limite"));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| invalid("o trash-context.json está danificado; corrija-o à mão"))
}

/// Records that the note `original` now lives at `trashed`, saving the index even when it
/// already says so, so that what it says is confirmed. `Ok` holds a failed sync of the index's
/// folders, as [`safe_save::Saved::unsynced`] does: the index is written all the same.
pub fn record(vault: &Path, trashed: &Path, original: &Path) -> io::Result<Option<String>> {
    let vault = fs::canonicalize(vault)?;
    let trashed = resolve_trash(&vault, trashed)?;
    let key = trash_key(&vault, &trashed)?;
    let folder = original_folder(&vault, original)?;
    let mut context = load(&vault)?;
    // A stale entry (the user emptied `Trash/` in Finder) must not keep an older folder for a
    // same-named note: the value on disk is what the scan will read.
    context.insert(key, folder);
    save(&vault, &context)
}

/// The entry [`reserve`] wrote for a note about to move into the Trash.
#[derive(Debug)]
#[must_use = "settle the reservation after the move, or cancel it when the move does not happen"]
pub struct Reserved {
    key: String,
    folder: String,
    original: PathBuf,
    /// The failed sync of the index's folders: the entry is written but not confirmed.
    pub unsynced: Option<String>,
}

/// Before the note `original` moves into the vault's `Trash/`, records its folder under the name
/// the move will give it: the first free one in `Trash/` ([`safe_save::trash_name`]). The caller
/// holds the vault's lock, so no other Agents Notes move takes that name first. Check
/// [`Reserved::unsynced`] before moving: the note must not go while its folder could be lost.
pub fn reserve(vault: &Path, original: &Path) -> io::Result<Reserved> {
    let vault = fs::canonicalize(vault)?;
    let folder = original_folder(&vault, original)?;
    let name = original
        .file_name()
        .ok_or_else(|| invalid("a nota não tem nome"))?;
    let trash = vault.join(TRASH);
    let mut free = None;
    for attempt in 1..=10_000 {
        let candidate = safe_save::trash_name(name, attempt);
        match fs::symlink_metadata(trash.join(&candidate)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                free = Some(candidate);
                break;
            }
            Err(error) => return Err(error),
            Ok(_) => {}
        }
    }
    let key = free
        .ok_or_else(|| invalid("o Lixo não tem nome livre para a nota"))?
        .into_string()
        .map_err(|_| invalid("o nome da nota no Lixo não é UTF-8"))?;
    let mut context = load(&vault)?;
    context.insert(key.clone(), folder.clone());
    let unsynced = save(&vault, &context)?;
    Ok(Reserved {
        key,
        folder,
        original: original.to_path_buf(),
        unsynced,
    })
}

impl Reserved {
    /// After the move: when the note took another name than the one reserved (something took
    /// that one in between), records it under the name it took and drops the reserved entry.
    /// `Ok` holds a failed sync, as [`record`]'s does. An error is the note in the Trash without
    /// its folder recorded; the caller puts it back.
    pub fn settle(self, vault: &Path, trashed: &Path) -> io::Result<Option<String>> {
        let vault = fs::canonicalize(vault)?;
        let key = trash_key(&vault, &resolve_trash(&vault, trashed)?)?;
        if key == self.key {
            return Ok(None);
        }
        let mut context = load(&vault)?;
        if context.get(&self.key) == Some(&self.folder) {
            context.remove(&self.key);
        }
        context.insert(key, original_folder(&vault, &self.original)?);
        save(&vault, &context)
    }

    /// When the move does not happen: drops the reserved entry. Best effort: an entry left
    /// behind names no note, and only widens what a snapshot leaves out.
    pub fn cancel(self, vault: &Path) {
        let Ok(vault) = fs::canonicalize(vault) else {
            return;
        };
        let Ok(mut context) = load(&vault) else {
            return;
        };
        if context.get(&self.key) == Some(&self.folder) {
            context.remove(&self.key);
            let _ = store(&vault, &context);
        }
    }
}

/// Forgets where a note in `Trash/` lived, once it is back in the vault. `Ok` holds a failed sync,
/// as [`record`]'s does; an entry that outlives its note only widens what is left out.
pub fn forget(vault: &Path, trashed: &Path) -> io::Result<Option<String>> {
    let vault = fs::canonicalize(vault)?;
    let trashed = resolve_trash(&vault, trashed)?;
    let key = trash_key(&vault, &trashed)?;
    let mut context = load(&vault)?;
    if context.remove(&key).is_none() {
        return Ok(None);
    }
    store(&vault, &context)
}

/// The index as `context`, removed when empty.
fn store(vault: &Path, context: &BTreeMap<String, String>) -> io::Result<Option<String>> {
    if !context.is_empty() {
        return save(vault, context);
    }
    let meta_dir = Dir::open(vault)?.private_folder(OsStr::new(META))?;
    match meta_dir.unlink_entry(OsStr::new(FILE)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(meta_dir.sync()),
    }
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.to_owned())
}

/// The note's path relative to `Trash/`, the index's key.
fn trash_key(vault: &Path, trashed: &Path) -> io::Result<String> {
    let rel = trashed
        .strip_prefix(vault.join(TRASH))
        .map_err(|_| invalid("a nota não está na pasta Trash deste cofre"))?;
    let text = rel
        .to_str()
        .ok_or_else(|| invalid("o nome da nota no Lixo não é UTF-8"))?;
    if text.is_empty() {
        return Err(invalid("a nota no Lixo não tem nome"));
    }
    Ok(text.to_owned())
}

/// The note's folder relative to the vault, the index's value.
fn original_folder(vault: &Path, original: &Path) -> io::Result<String> {
    let folder = original
        .parent()
        .ok_or_else(|| invalid("a nota não tem pasta"))?;
    let folder = fs::canonicalize(folder)?;
    let folder = folder
        .strip_prefix(vault)
        .map_err(|_| invalid("a pasta da nota não está neste cofre"))?;
    let text = folder
        .to_str()
        .ok_or_else(|| invalid("a pasta da nota não é UTF-8"))?;
    if text.is_empty() {
        return Ok(String::new());
    }
    // The snapshot cannot name this folder: refusing is safer than silently using the root.
    RelPath::new(text)
        .map(|path| path.as_str().to_owned())
        .map_err(|_| invalid("a pasta da nota não é um caminho que o snapshot aceite"))
}

/// `trashed` with its parent resolved, so a vault reached through a linked folder and the path
/// `safe_save` built from the resolved vault are the same key.
fn resolve_trash(vault: &Path, trashed: &Path) -> io::Result<PathBuf> {
    let parent = trashed
        .parent()
        .ok_or_else(|| invalid("a nota no Lixo não tem pasta"))?;
    let name = trashed
        .file_name()
        .ok_or_else(|| invalid("a nota no Lixo não tem nome"))?;
    let parent = fs::canonicalize(parent)?;
    if !parent.starts_with(vault.join(TRASH)) {
        return Err(invalid("a nota não está na pasta Trash deste cofre"));
    }
    Ok(parent.join(name))
}

/// Replaces the index atomically through the held `.agentnotes` descriptor: a reader sees the old
/// file or the new one, never a half one, and a renamed parent cannot redirect publication. Once
/// it is published, `.agentnotes` and the vault folder (which may have just gained
/// `.agentnotes`) are synced; `Ok` holds the first failure there, the index published all the
/// same.
fn save(vault: &Path, context: &BTreeMap<String, String>) -> io::Result<Option<String>> {
    let vault_dir = Dir::open(vault)?;
    let meta_dir = vault_dir.private_folder(OsStr::new(META))?;
    let bytes = serde_json::to_vec_pretty(context).map_err(io::Error::other)?;
    let mut attempt = 0u32;
    loop {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.subsec_nanos());
        let tmp_name = format!(".{FILE}.tmp-{}-{nanos}-{attempt}", std::process::id());
        let tmp = OsStr::new(&tmp_name);
        let mut file = match meta_dir.create_new_private_file(tmp) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && attempt < 10 => {
                attempt += 1;
                continue;
            }
            Err(error) => return Err(error),
        };
        let written = file.write_all(&bytes).and_then(|()| file.sync_all());
        drop(file);
        if let Err(error) = written {
            let _ = meta_dir.unlink_entry(tmp);
            return Err(error);
        }
        if let Err(error) = meta_dir.rename_entry(tmp, OsStr::new(FILE)) {
            let _ = meta_dir.unlink_entry(tmp);
            return Err(error);
        }
        let meta_unsynced = meta_dir.sync();
        let vault_unsynced = vault_dir.sync();
        return Ok(meta_unsynced.or(vault_unsynced));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault_with_note(folder: &str) -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = fs::canonicalize(tmp.path()).expect("canonical");
        fs::create_dir(vault.join(TRASH)).expect("Trash");
        if !folder.is_empty() {
            fs::create_dir(vault.join(folder)).expect("folder");
            fs::write(vault.join(folder).join("Nota.md"), "nota").expect("note");
        }
        fs::write(vault.join(TRASH).join("Nota.md"), "nota").expect("trashed note");
        (tmp, vault)
    }

    #[test]
    fn a_same_named_note_from_another_folder_replaces_the_stale_entry() {
        let (_tmp, vault) = vault_with_note("Pasta");
        let trashed = vault.join(TRASH).join("Nota.md");
        record(&vault, &trashed, &vault.join("Pasta/Nota.md")).expect("first");
        assert_eq!(
            load(&vault).expect("context").get("Nota.md"),
            Some(&"Pasta".to_owned())
        );

        // The user empties Trash/ in Finder; a note with the same name comes from elsewhere.
        fs::remove_file(&trashed).expect("empty");
        fs::create_dir(vault.join("Outra")).expect("folder");
        fs::write(vault.join("Outra/Nota.md"), "nota").expect("note");
        fs::write(&trashed, "nota").expect("trashed note");
        record(&vault, &trashed, &vault.join("Outra/Nota.md")).expect("second");

        assert_eq!(
            load(&vault).expect("context").get("Nota.md"),
            Some(&"Outra".to_owned()),
            "the stale entry was kept"
        );
    }

    #[test]
    fn a_vault_reached_through_a_link_records_under_its_real_path() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real = tmp.path().join("real");
        fs::create_dir(&real).expect("real");
        let real = fs::canonicalize(&real).expect("canonical");
        fs::create_dir(real.join("Pasta")).expect("folder");
        fs::write(real.join("Pasta/Nota.md"), "nota").expect("note");
        fs::create_dir(real.join(TRASH)).expect("Trash");
        fs::write(real.join(TRASH).join("Nota.md"), "nota").expect("trashed");
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("link");

        // The vault named through the link, the trashed path from the real one.
        record(
            &link,
            &real.join(TRASH).join("Nota.md"),
            &link.join("Pasta/Nota.md"),
        )
        .expect("record through the link");

        assert_eq!(
            load(&real).expect("context").get("Nota.md"),
            Some(&"Pasta".to_owned())
        );
    }

    /// A vault on a shared or noowners volume is a normal place for notes; the metadata folder
    /// is still this user's alone and the record works there.
    #[test]
    fn a_vault_in_a_shared_folder_still_records_the_context() {
        use std::os::unix::fs::PermissionsExt as _;

        let tmp = tempfile::tempdir().expect("tempdir");
        let shared = tmp.path().join("compartilhada");
        fs::create_dir(&shared).expect("shared");
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).expect("mode");
        let vault = shared.join("cofre");
        fs::create_dir(&vault).expect("vault");
        fs::create_dir(vault.join("Pasta")).expect("folder");
        fs::write(vault.join("Pasta/Nota.md"), "nota").expect("note");
        fs::create_dir(vault.join(TRASH)).expect("Trash");
        let trashed = vault.join(TRASH).join("Nota.md");
        fs::write(&trashed, "nota").expect("trashed");

        record(&vault, &trashed, &vault.join("Pasta/Nota.md")).expect("record");

        let mode = fs::metadata(vault.join(META))
            .expect("meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700, ".agentnotes is not owner-only");
    }

    #[test]
    fn a_context_file_past_the_limit_is_refused() {
        let (_tmp, vault) = vault_with_note("Pasta");
        let meta = vault.join(META);
        crate::create_private_dir(&meta).expect("meta");
        fs::write(meta.join(FILE), vec![b' '; (READ_LIMIT + 1) as usize]).expect("oversized");
        assert!(load(&vault).is_err(), "an oversized index was read");
    }

    #[test]
    fn a_damaged_context_file_is_refused() {
        let (_tmp, vault) = vault_with_note("Pasta");
        let meta = vault.join(META);
        crate::create_private_dir(&meta).expect("meta");
        fs::write(meta.join(FILE), b"not json").expect("damaged");
        assert!(load(&vault).is_err(), "a damaged index was accepted");
    }

    #[test]
    fn a_group_writable_context_file_is_refused() {
        use std::os::unix::fs::PermissionsExt as _;

        let (_tmp, vault) = vault_with_note("Pasta");
        let meta = vault.join(META);
        crate::create_private_dir(&meta).expect("meta");
        let file = meta.join(FILE);
        fs::write(&file, b"{\"Nota.md\":\"Pasta\"}").expect("write");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o660)).expect("mode");
        assert!(
            load(&vault).is_err(),
            "a group-writable index must fail closed"
        );
    }
}
