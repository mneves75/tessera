//! The user-defined languages Tessera reads (M4 ticket 8; chapter `docs/spec/02-formats/udl.md`,
//! UDL-LOC-1, -2): `userDefineLang.xml`, then every `*.xml` of `userDefineLangs/`, in the settings
//! folder (`Parameters.cpp:1570-1615`).

use std::path::{Path, PathBuf};

use npp_core::udl::{self, UserLang};

/// The two UDLs Notepad++ ships (`PowerEditor/bin/userDefineLangs/` at v8.9.9), unchanged.
const SHIPPED: [(&str, &[u8]); 2] = [
    (
        "markdown._preinstalled.udl.xml",
        include_bytes!(
            "../../npp_core/tests/fixtures/userDefineLangs/markdown._preinstalled.udl.xml"
        ),
    ),
    (
        "markdown._preinstalled_DM.udl.xml",
        include_bytes!(
            "../../npp_core/tests/fixtures/userDefineLangs/markdown._preinstalled_DM.udl.xml"
        ),
    ),
];

/// The settings folder's UDL folder, as Notepad++ names it.
pub const FOLDER: &str = "userDefineLangs";

/// The shipped UDLs' languages, in file-name order.
pub fn shipped() -> Vec<UserLang> {
    let mut langs = Vec::new();
    for (_, bytes) in SHIPPED {
        let file = udl::read(bytes, langs.len()).expect("shipped UDL reads");
        langs.extend(file.langs);
    }
    langs
}

/// The UDL folder of the settings `folder`.
pub fn folder_of(folder: &Path) -> PathBuf {
    folder.join(FOLDER)
}

/// UDL-LOC-1, -2: the languages of `userDefineLang.xml` and then of each `*.xml` in
/// `userDefineLangs/` by name, at most `MAX_USER_LANGS` in all. The folder is made, holding the
/// shipped Markdown UDLs, when it does not exist: Notepad++'s installer puts them there. A file
/// that cannot be read or is not a UDL file is logged and skipped (`:1580-1615`).
pub fn load(folder: &Path) -> Vec<UserLang> {
    let udls = folder_of(folder);
    if !udls.exists() {
        if let Err(error) = std::fs::create_dir_all(&udls) {
            log::error!("making {}: {error}", udls.display());
        }
        for (name, bytes) in SHIPPED {
            if let Err(error) = std::fs::write(udls.join(name), bytes) {
                log::error!("seeding {name}: {error}");
            }
        }
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&udls)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| {
                    path.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let mut langs = Vec::new();
    for path in std::iter::once(folder.join("userDefineLang.xml")).chain(files) {
        if !path.exists() {
            continue;
        }
        match read(&path, langs.len()) {
            Some(file) => langs.extend(file.langs),
            None => log::error!("Load \"{}\" failed: not a UDL file", path.display()),
        }
    }
    langs.truncate(udl::MAX_USER_LANGS);
    langs
}

/// One UDL file: a regular file, read to at most `MAX_FILE_BYTES` (UDL limits).
fn read(path: &Path, loaded: usize) -> Option<udl::UdlFile> {
    let bytes = crate::themes::read_limited(path, npp_core::api::MAX_FILE_BYTES).ok()?;
    udl::read(&bytes, loaded)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UDL-LOC-1: a `userDefineLangs/*.xml` that is no regular file (a link to `/dev/zero`) is
    /// skipped at once, and the other UDLs still load.
    #[test]
    fn udl_reads_are_bounded() {
        let folder = tempfile::tempdir().expect("folder");
        let udls = folder_of(folder.path());
        std::fs::create_dir_all(&udls).expect("udls");
        for (name, bytes) in SHIPPED {
            std::fs::write(udls.join(name), bytes).expect("seed");
        }
        std::os::unix::fs::symlink("/dev/zero", udls.join("zero.xml")).expect("link");
        let path = folder.path().to_owned();
        let langs = crate::themes::tests::within_seconds(move || load(&path));
        assert_eq!(langs.len(), shipped().len());
    }
}
