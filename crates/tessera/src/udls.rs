//! The user-defined languages Tessera reads (M4 ticket 8; chapter `docs/spec/02-formats/udl.md`,
//! UDL-LOC-1, -2): `userDefineLang.xml`, then every `*.xml` of `userDefineLangs/`, in the settings
//! folder (`Parameters.cpp:1570-1615`).

use std::path::{Path, PathBuf};

use npp_core::udl::{self, UserLang};
use safe_save::settings::{self as door, Root};

use crate::themes::Notices;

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

/// The UDL folder of the settings `folder`, as a path for the Finder.
pub fn folder_of(folder: &Path) -> PathBuf {
    folder.join(FOLDER)
}

/// UDL-LOC-1, -2: the languages of `userDefineLang.xml` and then of each `*.xml` in
/// `userDefineLangs/` by name, at most `MAX_USER_LANGS` in all, every one read through the
/// settings door. The folder is made, holding the shipped Markdown UDLs, when it does not exist:
/// Notepad++'s installer puts them there. They are seeded only into a folder this call made, and
/// only where no entry is. A file that is not a UDL file is logged and skipped (`:1580-1615`); one
/// the door refuses (a link, no regular file, too large) is skipped and kept for the notice.
pub fn load(root: &Root, notices: &mut Notices) -> Vec<UserLang> {
    let folder = Path::new(FOLDER);
    match root.create_dir(folder) {
        Ok(true) => {
            for (name, bytes) in SHIPPED {
                if let Err(error) = root.seed(&folder.join(name), bytes) {
                    notices.refused(&error);
                }
            }
        }
        Ok(false) => {}
        Err(error) => notices.refused(&error),
    }
    let files = match root.list(folder) {
        Ok(listing) => {
            for link in listing.links {
                notices.refused(&door::Error::Link(root.path().join(FOLDER).join(link)));
            }
            listing
                .files
                .into_iter()
                .filter(|name| {
                    Path::new(name)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
                })
                .map(|name| folder.join(name))
                .collect()
        }
        Err(error) => {
            notices.refused(&error);
            Vec::new()
        }
    };
    let mut langs = Vec::new();
    for rel in std::iter::once(PathBuf::from("userDefineLang.xml")).chain(files) {
        match root.read(&rel, npp_core::api::MAX_FILE_BYTES) {
            Ok(bytes) => match udl::read(&bytes, langs.len()) {
                Some(file) => langs.extend(file.langs),
                None => log::error!(
                    "Load \"{}\" failed: not a UDL file",
                    root.path().join(&rel).display()
                ),
            },
            Err(error) => notices.refused(&error),
        }
    }
    langs.truncate(udl::MAX_USER_LANGS);
    langs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UDL-LOC-1: a `userDefineLangs/*.xml` that is a link (here to `/dev/zero`) is skipped at
    /// once and noticed, and the other UDLs still load.
    #[test]
    fn udl_reads_are_bounded() {
        let (_dir, real) = crate::themes::tests::real_temp();
        let udls = folder_of(&real);
        std::fs::create_dir_all(&udls).expect("udls");
        for (name, bytes) in SHIPPED {
            std::fs::write(udls.join(name), bytes).expect("seed");
        }
        std::os::unix::fs::symlink("/dev/zero", udls.join("zero.xml")).expect("link");
        let (langs, notices) = crate::themes::tests::within_seconds(move || {
            let root = Root::open(&real).expect("opened");
            let mut notices = Notices::default();
            (load(&root, &mut notices), notices.0)
        });
        assert_eq!(langs.len(), shipped().len());
        assert!(
            notices.iter().any(|n| n.contains("zero.xml")),
            "{notices:?}"
        );
    }

    /// UDL-LOC-1: the shipped UDLs are seeded only into a folder start-up made; a folder that is
    /// already there, even empty, gets none, and one that cannot be made (a link) gets none
    /// through it.
    #[test]
    fn seeding_needs_a_folder_it_made() {
        let (_dir, real) = crate::themes::tests::real_temp();
        let root = Root::open(&real).expect("opened");
        let mut notices = Notices::default();
        assert_eq!(load(&root, &mut notices).len(), shipped().len());
        for (name, _) in SHIPPED {
            std::fs::remove_file(folder_of(&real).join(name)).expect("remove");
        }
        assert!(load(&root, &mut notices).is_empty(), "not seeded again");
        std::fs::remove_dir(folder_of(&real)).expect("remove");
        let (_elsewhere, elsewhere) = crate::themes::tests::real_temp();
        std::os::unix::fs::symlink(&elsewhere, folder_of(&real)).expect("link");
        assert!(load(&root, &mut notices).is_empty());
        assert_eq!(
            std::fs::read_dir(&elsewhere).expect("list").count(),
            0,
            "nothing seeded through the link"
        );
        assert!(!notices.0.is_empty());
    }
}
