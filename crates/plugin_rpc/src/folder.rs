//! The plugins folder (10-plugins.md, PLUG-DIR-1, PLUG-ENABLE-1): `<root>/<name>/plugin.toml`,
//! read with bounded reads and no symbolic link followed, and the enable record that says which
//! installed plugins the user enabled.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{ITEM_NAME_MAX, PROTOCOL};

/// The largest `plugin.toml` read.
pub const MANIFEST_MAX: u64 = 64 * 1024;
/// The largest enable record read.
pub const RECORD_MAX: u64 = 1024 * 1024;
/// The largest executable hashed.
pub const EXECUTABLE_MAX: u64 = 512 * 1024 * 1024;
/// Folders in `plugins/` that are never plugins (`PluginsManager.cpp:357-359`).
pub const RESERVED: &[&str] = &["Config", "disabled"];
/// The enable record, under `plugins/Config/`.
pub const RECORD: &str = "tessera-enabled.json";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    protocol: String,
    executable: String,
    #[serde(default)]
    description: String,
}

/// An installed plugin: a folder with a valid manifest whose executable is a regular file in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The folder's name, the plugin's identity in the enable record and in menus until it
    /// answers `getName`.
    pub folder: String,
    pub dir: PathBuf,
    pub executable: PathBuf,
    pub description: String,
}

#[derive(thiserror::Error, Debug)]
pub enum FolderError {
    #[error("{0} is a symbolic link")]
    Link(PathBuf),
    #[error("{0} is not a regular file")]
    NotFile(PathBuf),
    #[error("{} is over {limit} bytes", path.display())]
    TooBig { path: PathBuf, limit: u64 },
    #[error("{}: {reason}", path.display())]
    Manifest { path: PathBuf, reason: String },
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> FolderError + '_ {
    move |source| {
        if source.raw_os_error() == Some(libc::ELOOP) {
            FolderError::Link(path.to_owned())
        } else {
            FolderError::Io {
                path: path.to_owned(),
                source,
            }
        }
    }
}

/// Opens `path` for reading without following a link at its last component.
fn open_no_follow(path: &Path) -> Result<File, FolderError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(io_error(path))?;
    if !file.metadata().map_err(io_error(path))?.is_file() {
        return Err(FolderError::NotFile(path.to_owned()));
    }
    Ok(file)
}

/// Reads at most `limit` bytes of a regular file that is not a link.
pub fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, FolderError> {
    let file = open_no_follow(path)?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error(path))?;
    if bytes.len() as u64 > limit {
        return Err(FolderError::TooBig {
            path: path.to_owned(),
            limit,
        });
    }
    Ok(bytes)
}

/// A real directory, not a link to one.
fn real_dir(path: &Path) -> Result<(), FolderError> {
    let meta = fs::symlink_metadata(path).map_err(io_error(path))?;
    if meta.file_type().is_symlink() {
        return Err(FolderError::Link(path.to_owned()));
    }
    if !meta.is_dir() {
        return Err(FolderError::Io {
            path: path.to_owned(),
            source: io::Error::other("not a folder"),
        });
    }
    Ok(())
}

/// Reads one plugin folder.
pub fn read_plugin(dir: &Path) -> Result<Installed, FolderError> {
    real_dir(dir)?;
    let folder = dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    let path = dir.join("plugin.toml");
    let bad = |reason: String| FolderError::Manifest {
        path: path.clone(),
        reason,
    };
    if folder.is_empty() || folder.len() > ITEM_NAME_MAX {
        return Err(bad(format!(
            "the folder name must be 1 to {ITEM_NAME_MAX} bytes of UTF-8"
        )));
    }
    let text = String::from_utf8(read_bounded(&path, MANIFEST_MAX)?)
        .map_err(|_| bad("not UTF-8".into()))?;
    let manifest: Manifest = toml::from_str(&text).map_err(|e| bad(e.message().to_owned()))?;
    if manifest.protocol != PROTOCOL {
        return Err(bad(format!(
            "protocol {:?} is not {PROTOCOL:?}",
            manifest.protocol
        )));
    }
    // Inside the folder: plain names only, no `..`, no absolute path.
    let relative = Path::new(&manifest.executable);
    if manifest.executable.is_empty()
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(bad(format!(
            "executable {:?} must be a path inside the plugin's folder",
            manifest.executable
        )));
    }
    // No link anywhere between the folder and the executable.
    let mut at = dir.to_owned();
    let parts: Vec<_> = relative.components().collect();
    for (i, part) in parts.iter().enumerate() {
        at.push(part);
        if i + 1 < parts.len() {
            real_dir(&at)?;
        }
    }
    let file = open_no_follow(&at)?;
    let meta = file.metadata().map_err(io_error(&at))?;
    use std::os::unix::fs::PermissionsExt as _;
    if meta.permissions().mode() & 0o111 == 0 {
        return Err(bad(format!("{} is not executable", at.display())));
    }
    Ok(Installed {
        folder,
        dir: dir.to_owned(),
        executable: at,
        description: manifest.description,
    })
}

/// Every plugin folder in `root`, sorted by name; a folder that is not a valid plugin is an error
/// in the list, so Plugins Admin can name it. A missing `root` has none.
pub fn discover(root: &Path) -> Result<Vec<Result<Installed, FolderError>>, FolderError> {
    match fs::symlink_metadata(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        _ => real_dir(root)?,
    }
    let mut names: Vec<_> = fs::read_dir(root)
        .map_err(io_error(root))?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name())
        .filter(|name| {
            let name = name.to_string_lossy();
            !name.starts_with('.')
                && !RESERVED
                    .iter()
                    .any(|reserved| reserved.eq_ignore_ascii_case(&name))
        })
        .collect();
    names.sort();
    Ok(names
        .into_iter()
        .map(|name| read_plugin(&root.join(name)))
        .collect())
}

/// The SHA-256 of `path`'s bytes, lowercase hex; the file must not be a link.
pub fn executable_hash(path: &Path) -> Result<String, FolderError> {
    let mut file = open_no_follow(path)?.take(EXECUTABLE_MAX + 1);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buffer).map_err(io_error(path))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buffer[..n]);
    }
    if total > EXECUTABLE_MAX {
        return Err(FolderError::TooBig {
            path: path.to_owned(),
            limit: EXECUTABLE_MAX,
        });
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Which plugins the user enabled: folder name → the executable's SHA-256 when enabled
/// (PLUG-ENABLE-1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Enabled(BTreeMap<String, String>);

impl Enabled {
    fn path(root: &Path) -> PathBuf {
        root.join("Config").join(RECORD)
    }

    /// The record in `root`; none when it is missing. A damaged record enables nothing.
    pub fn load(root: &Path) -> Enabled {
        let path = Self::path(root);
        match read_bounded(&path, RECORD_MAX) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Enabled)
                .unwrap_or_else(|e| {
                    log::warn!("{}: {e}; no plugin is enabled", path.display());
                    Enabled::default()
                }),
            Err(FolderError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                Enabled::default()
            }
            Err(e) => {
                log::warn!("{e}; no plugin is enabled");
                Enabled::default()
            }
        }
    }

    /// Writes the record: a new file renamed over the old one, so a reader sees one or the other.
    pub fn save(&self, root: &Path) -> Result<(), FolderError> {
        let dir = root.join("Config");
        fs::create_dir_all(&dir).map_err(io_error(&dir))?;
        real_dir(root)?;
        real_dir(&dir)?;
        let path = Self::path(root);
        let staged = dir.join(format!(".{RECORD}.{}", std::process::id()));
        let json = serde_json::to_vec_pretty(&self.0).map_err(|e| FolderError::Io {
            path: path.clone(),
            source: io::Error::other(e),
        })?;
        let write = || -> io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&staged)?;
            file.write_all(&json)?;
            file.sync_all()?;
            fs::rename(&staged, &path)
        };
        write().map_err(|source| {
            fs::remove_file(&staged).ok();
            FolderError::Io { path, source }
        })
    }

    /// Whether `plugin` may start: enabled, and its executable is the one that was enabled.
    pub fn allows(&self, plugin: &Installed) -> bool {
        self.0.get(&plugin.folder).is_some_and(|enabled| {
            executable_hash(&plugin.executable).is_ok_and(|now| &now == enabled)
        })
    }

    /// Whether `folder` has an entry, whatever its executable is now.
    pub fn lists(&self, folder: &str) -> bool {
        self.0.contains_key(folder)
    }

    pub fn enable(&mut self, plugin: &Installed) -> Result<(), FolderError> {
        let hash = executable_hash(&plugin.executable)?;
        self.0.insert(plugin.folder.clone(), hash);
        Ok(())
    }

    pub fn disable(&mut self, folder: &str) {
        self.0.remove(folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    fn plugin(root: &Path, name: &str, manifest: &str) -> PathBuf {
        let dir = root.join(name);
        fs::create_dir_all(&dir).expect("dir");
        fs::write(dir.join("plugin.toml"), manifest).expect("manifest");
        let exe = dir.join("run");
        fs::write(&exe, "#!/bin/sh\n").expect("exe");
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod");
        dir
    }

    const GOOD: &str = "protocol = \"tessera-plugin/1\"\nexecutable = \"run\"\n";

    /// PLUG-DIR-1: one folder per plugin, `Config` and `disabled` skipped, sorted.
    #[test]
    fn discover_reads_each_folder_and_skips_reserved_ones() {
        let root = tempfile::tempdir().expect("tmp");
        plugin(root.path(), "b", GOOD);
        plugin(root.path(), "a", GOOD);
        plugin(root.path(), "Config", GOOD);
        plugin(root.path(), "disabled", GOOD);
        let found = discover(root.path()).expect("discover");
        let names: Vec<_> = found
            .iter()
            .map(|p| p.as_ref().expect("valid").folder.clone())
            .collect();
        assert_eq!(names, ["a", "b"]);
        assert!(
            discover(&root.path().join("missing"))
                .expect("ok")
                .is_empty()
        );
    }

    /// Red team R4: links, escapes, oversized or foreign manifests are refused.
    #[test]
    fn folder_tricks_are_refused() {
        let root = tempfile::tempdir().expect("tmp");
        let outside = tempfile::tempdir().expect("tmp");
        let real = plugin(outside.path(), "real", GOOD);
        symlink(&real, root.path().join("linked")).expect("link");
        let dir = plugin(root.path(), "linked-exe", GOOD);
        fs::remove_file(dir.join("run")).expect("rm");
        symlink(real.join("run"), dir.join("run")).expect("link");
        let dir = plugin(root.path(), "linked-manifest", GOOD);
        fs::remove_file(dir.join("plugin.toml")).expect("rm");
        symlink(real.join("plugin.toml"), dir.join("plugin.toml")).expect("link");
        plugin(
            root.path(),
            "escape",
            "protocol = \"tessera-plugin/1\"\nexecutable = \"../escape/run\"\n",
        );
        plugin(
            root.path(),
            "absolute",
            "protocol = \"tessera-plugin/1\"\nexecutable = \"/bin/sh\"\n",
        );
        plugin(
            root.path(),
            "old",
            "protocol = \"tessera-plugin/0\"\nexecutable = \"run\"\n",
        );
        let big = format!("{GOOD}description = \"{}\"\n", "x".repeat(70_000));
        plugin(root.path(), "big", &big);
        let dir = plugin(root.path(), "noexec", GOOD);
        fs::set_permissions(dir.join("run"), fs::Permissions::from_mode(0o644)).expect("chmod");
        for result in discover(root.path()).expect("discover") {
            let error = result.expect_err("every folder here is refused");
            let text = error.to_string();
            match &error {
                FolderError::Link(_)
                | FolderError::TooBig { .. }
                | FolderError::Manifest { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
            assert!(!text.is_empty());
        }
        assert_eq!(discover(root.path()).expect("discover").len(), 8);
    }

    /// PLUG-ENABLE-1 and red team R3: installed is not enabled; a replaced executable is not the
    /// one the user enabled; the record survives a reload.
    #[test]
    fn enabling_binds_the_executable() {
        let root = tempfile::tempdir().expect("tmp");
        plugin(root.path(), "p", GOOD);
        let installed = read_plugin(&root.path().join("p")).expect("valid");
        let mut enabled = Enabled::load(root.path());
        assert!(!enabled.allows(&installed), "installed is not enabled");
        enabled.enable(&installed).expect("enable");
        enabled.save(root.path()).expect("save");
        let reloaded = Enabled::load(root.path());
        assert!(reloaded.allows(&installed));
        fs::write(&installed.executable, "#!/bin/sh\necho swapped\n").expect("swap");
        assert!(
            !reloaded.allows(&installed),
            "a swapped binary does not start"
        );
        assert!(reloaded.lists("p"));
        let mut reloaded = reloaded;
        reloaded.disable("p");
        assert!(!reloaded.lists("p"));
    }

    #[test]
    fn a_damaged_record_enables_nothing() {
        let root = tempfile::tempdir().expect("tmp");
        fs::create_dir_all(root.path().join("Config")).expect("dir");
        fs::write(root.path().join("Config").join(RECORD), "{not json").expect("write");
        assert_eq!(Enabled::load(root.path()), Enabled::default());
    }
}
