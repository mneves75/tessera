//! A note's saved versions (plan U18). Each save may keep a copy of the note as it was saved:
//! at most one every [`INTERVAL`] per note, never a copy equal to the last one, and the oldest
//! copies across the vault go first once the store passes its cap. The store sits in the app's
//! data folder, not the vault, so versions never sync or show up as notes.
//!
//! Layout: `<root>/<key>/<unix ms>.md`, where `<key>` is the SHA-256 of the note's
//! vault-relative path. A renamed note starts a new history.

use std::{
    io,
    os::unix::fs::DirBuilderExt as _,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use sha2::{Digest as _, Sha256};

use crate::NOTE_READ_LIMIT;

/// The least time between two versions of one note.
pub const INTERVAL: Duration = Duration::from_secs(5 * 60);
/// The store's default size cap, in bytes.
pub const DEFAULT_CAP: u64 = 200 * 1024 * 1024;

/// One kept version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub saved: SystemTime,
    pub bytes: u64,
    pub path: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum VersionError {
    #[error("a pasta de versões não pôde ser usada: {0}")]
    Io(#[from] io::Error),
    #[error("a versão não pôde ser gravada: {0}")]
    Save(#[from] safe_save::SaveError),
}

pub struct Versions {
    root: PathBuf,
    cap: u64,
}

impl Versions {
    pub fn new(root: PathBuf, cap: u64) -> Self {
        Self { root, cap }
    }

    /// Keeps `text` as a version of the note at vault-relative `note`, saved at `now`, unless the
    /// last version is newer than [`INTERVAL`] or holds the same bytes. Returns the new version.
    pub fn record(
        &self,
        note: &str,
        text: &[u8],
        now: SystemTime,
    ) -> Result<Option<Version>, VersionError> {
        let folder = self.folder(note);
        if let Some(last) = self.list(note)?.into_iter().next() {
            let recent = now
                .duration_since(last.saved)
                .is_ok_and(|age| age < INTERVAL);
            if recent || last.saved > now {
                return Ok(None);
            }
            let (kept, _) = safe_save::read_bound_at_most(&last.path, NOTE_READ_LIMIT)?;
            if kept == text {
                return Ok(None);
            }
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)?;
        let millis = now
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let path = folder.join(format!("{millis}.md"));
        let binding = safe_save::FileBinding::destination(&path)?;
        safe_save::write_atomically(&path, text, &binding)?;
        self.prune()?;
        Ok(Some(Version {
            saved: UNIX_EPOCH + Duration::from_millis(millis as u64),
            bytes: text.len() as u64,
            path,
        }))
    }

    /// The note's versions, newest first.
    pub fn list(&self, note: &str) -> Result<Vec<Version>, VersionError> {
        let mut found = read_folder(&self.folder(note))?;
        found.sort_by_key(|v| std::cmp::Reverse(v.saved));
        Ok(found)
    }

    /// A version's bytes, read as notes are read.
    pub fn read(&self, version: &Version) -> Result<Vec<u8>, VersionError> {
        // Resolved, so `..` or a link cannot point a forged version outside the store.
        let (path, root) = (version.path.canonicalize()?, self.root.canonicalize()?);
        if !path.starts_with(&root) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "fora das versões").into());
        }
        Ok(safe_save::read_bound_at_most(&version.path, NOTE_READ_LIMIT)?.0)
    }

    /// Deletes the oldest versions in the whole store until it fits the cap.
    fn prune(&self) -> Result<(), VersionError> {
        let mut all = Vec::new();
        for entry in std::fs::read_dir(&self.root)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                all.extend(read_folder(&entry.path())?);
            }
        }
        let mut total: u64 = all.iter().map(|v| v.bytes).sum();
        all.sort_by_key(|v| v.saved);
        for old in all {
            if total <= self.cap {
                break;
            }
            std::fs::remove_file(&old.path)?;
            total -= old.bytes;
        }
        Ok(())
    }

    fn folder(&self, note: &str) -> PathBuf {
        self.root.join(hex::encode(Sha256::digest(note.as_bytes())))
    }
}

/// The versions in one note's folder; a missing folder has none, and stray files are skipped.
fn read_folder(folder: &Path) -> Result<Vec<Version>, VersionError> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(millis) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".md"))
            .and_then(|n| n.parse::<u64>().ok())
        else {
            continue;
        };
        let meta = entry.metadata()?;
        if meta.is_file() {
            found.push(Version {
                saved: UNIX_EPOCH + Duration::from_millis(millis),
                bytes: meta.len(),
                path: entry.path(),
            });
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000 + minutes * 60)
    }

    fn store(cap: u64) -> (tempfile::TempDir, Versions) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().join("versoes");
        std::fs::create_dir(&root).expect("root");
        (scratch, Versions::new(root, cap))
    }

    #[test]
    fn a_version_every_five_minutes_and_none_unchanged() {
        let (_scratch, versions) = store(DEFAULT_CAP);
        let note = "Pasta/Primeira.md";
        assert!(
            versions
                .record(note, b"um", at(0))
                .expect("record")
                .is_some()
        );
        assert!(
            versions
                .record(note, b"dois", at(4))
                .expect("record")
                .is_none(),
            "too soon"
        );
        assert!(
            versions
                .record(note, b"um", at(6))
                .expect("record")
                .is_none(),
            "unchanged"
        );
        assert!(
            versions
                .record(note, b"dois", at(6))
                .expect("record")
                .is_some()
        );
        assert!(
            versions
                .record(note, b"tres", at(1))
                .expect("record")
                .is_none(),
            "clock went back"
        );
        let kept = versions.list(note).expect("list");
        assert_eq!(kept.len(), 2);
        assert_eq!(
            versions.read(&kept[0]).expect("read"),
            b"dois",
            "newest first"
        );
        assert_eq!(versions.read(&kept[1]).expect("read"), b"um");
        assert!(
            versions.list("Outra.md").expect("list").is_empty(),
            "notes keep apart"
        );
    }

    #[test]
    fn the_oldest_versions_go_first_past_the_cap() {
        let (_scratch, versions) = store(25);
        versions.record("a.md", &[b'a'; 10], at(0)).expect("a0");
        versions.record("b.md", &[b'b'; 10], at(1)).expect("b1");
        versions.record("a.md", &[b'A'; 10], at(10)).expect("a10");
        assert_eq!(
            versions.list("a.md").expect("a").len(),
            1,
            "a's first version went"
        );
        assert_eq!(
            versions.list("b.md").expect("b").len(),
            1,
            "b's newer one stays"
        );
        assert_eq!(
            versions
                .read(&versions.list("a.md").expect("a")[0])
                .expect("read"),
            [b'A'; 10]
        );
    }

    #[test]
    fn only_versions_in_the_store_are_read_and_stray_files_are_skipped() {
        let (scratch, versions) = store(DEFAULT_CAP);
        versions.record("a.md", b"x", at(0)).expect("a");
        let folder = versions.folder("a.md");
        std::fs::write(folder.join("notas.txt"), "x").expect("stray");
        std::fs::write(folder.join("abc.md"), "x").expect("stray");
        assert_eq!(versions.list("a.md").expect("list").len(), 1);
        let outside = scratch.path().join("segredo.md");
        std::fs::write(&outside, "segredo").expect("outside");
        let forged = Version {
            saved: at(0),
            bytes: 7,
            path: outside,
        };
        assert!(versions.read(&forged).is_err());
        let dotted = Version {
            path: folder.join("../../segredo.md"),
            ..forged
        };
        assert!(versions.read(&dotted).is_err(), "`..` stays out");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&folder)
                .expect("folder")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700, "the store stays private");
        }
    }
}
