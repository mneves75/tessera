//! The user's preferences, `config.xml` (M7; chapter `docs/spec/02-formats/config.md`,
//! CFG-LOAD-1, CFG-DEV-3): read and written only through the settings door, from this one place,
//! so a dialog change and the exit write never interleave.

use std::path::Path;

use gpui::{App, BorrowAppContext as _};
use npp_core::formats::{MAX_FILE_BYTES, config::Config};
use safe_save::settings::{self as door, Root};

use crate::themes::{Notices, Themes};

/// The file's name in the settings folder (`Parameters.cpp:1497-1498`).
pub const CONFIG: &str = "config.xml";

/// `config.xml` as Tessera holds it.
pub struct Preferences {
    pub config: Config,
    /// Whether the file may be written. False while the file on disk is one Tessera could not
    /// read, until the user changes a preference: Notepad++ keeps its defaults and its exit write
    /// replaces the file (`Parameters.cpp:1508-1513`, `NppBigSwitch.cpp:3019-3026`); Tessera
    /// never destroys it silently (CFG-DEV-3).
    writable: bool,
}

impl gpui::Global for Preferences {}

impl Preferences {
    /// Reads `config.xml` through `root`, to at most `MAX_FILE_BYTES` (CFG-LOAD-1). A missing file
    /// gives the defaults (`NppGUI`'s members: v8.9.9 ships no `config.model.xml`). A file the
    /// door refuses or that does not parse gives the defaults and a notice naming it.
    pub fn load(root: &Root, notices: &mut Notices) -> Preferences {
        let rel = Path::new(CONFIG);
        let bytes = match root.read(rel, MAX_FILE_BYTES) {
            Ok(bytes) => bytes,
            Err(error) if error.is_not_found() => return Preferences::fresh(),
            Err(error) => {
                notices.refused(&error);
                return Preferences::unreadable();
            }
        };
        match Config::parse(&bytes) {
            Ok(config) => Preferences {
                config,
                writable: true,
            },
            Err(error) => {
                notices.push(format!(
                    "“{}” could not be read ({error}); the default preferences are used, and the file is kept until a preference changes.",
                    root.path().join(rel).display()
                ));
                Preferences::unreadable()
            }
        }
    }

    fn fresh() -> Preferences {
        Preferences {
            config: Config::default(),
            writable: true,
        }
    }

    fn unreadable() -> Preferences {
        Preferences {
            config: Config::default(),
            writable: false,
        }
    }

    /// A preference the user changed, as the reader would read `raw` from the file. From then on
    /// the file may be written. Returns whether the field exists.
    #[cfg_attr(not(test), expect(dead_code, reason = "the Preferences dialog, M7 ticket 5"))]
    pub fn change(&mut self, entry: &str, attr: Option<&str>, raw: &str) -> bool {
        let known = self.config.set(entry, attr, raw);
        self.writable |= known;
        known
    }

    /// Writes `config.xml` through `root`, as Notepad++'s exit write does (`saveConfig_xml`,
    /// `Parameters.cpp:1973`). Returns false, writing nothing, while the file on disk is one
    /// Tessera could not read and no preference has changed.
    pub fn save(&self, root: &Root) -> door::Result<bool> {
        if !self.writable {
            return Ok(false);
        }
        root.write(Path::new(CONFIG), &self.config.to_bytes())?;
        Ok(true)
    }
}

/// Reads the preferences from the settings folder the themes opened, its notices joining theirs
/// for the first window, and writes them back at quit (`NppBigSwitch.cpp:3019-3026`). With no
/// folder, the defaults are used and nothing is written.
pub fn init(cx: &mut App) {
    let preferences = cx.update_global::<Themes, _>(|themes, _| match &themes.root {
        Some(root) => Preferences::load(root, &mut themes.notices),
        None => Preferences::unreadable(),
    });
    cx.set_global(preferences);
    cx.on_app_quit(|cx| {
        save(cx);
        async {}
    })
    .detach();
}

/// Writes the preferences through the themes' settings door; a failure is logged.
pub fn save(cx: &App) {
    let Some(root) = &cx.global::<Themes>().root else {
        return;
    };
    if let Err(error) = cx.global::<Preferences>().save(root) {
        log::error!("{error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_root() -> (tempfile::TempDir, Root) {
        let dir = tempfile::tempdir().expect("temp dir");
        let real = std::fs::canonicalize(dir.path()).expect("real path");
        let root = Root::open(&real).expect("opened");
        (dir, root)
    }

    const MINIMAL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus>\n    <GUIConfigs>\n        <GUIConfig name=\"TabSetting\" replaceBySpace=\"yes\" size=\"2\" />\n    </GUIConfigs>\n</NotepadPlus>\n";

    #[test]
    fn a_missing_file_gives_the_defaults_and_is_written() {
        let (_dir, root) = settings_root();
        let mut notices = Notices::default();
        let preferences = Preferences::load(&root, &mut notices);
        assert!(notices.0.is_empty());
        assert_eq!(preferences.config.value("TabSetting", Some("size")), Some("4"));
        assert_eq!(preferences.save(&root).expect("saved"), true);
        let written = root.read(Path::new(CONFIG), MAX_FILE_BYTES).expect("read");
        assert_eq!(written, Config::default().to_bytes());
    }

    #[test]
    fn a_file_is_read_through_the_door() {
        let (_dir, root) = settings_root();
        root.write(Path::new(CONFIG), MINIMAL.as_bytes()).expect("seeded");
        let mut notices = Notices::default();
        let preferences = Preferences::load(&root, &mut notices);
        assert!(notices.0.is_empty());
        assert_eq!(preferences.config.value("TabSetting", Some("size")), Some("2"));
        assert_eq!(
            preferences.config.value("TabSetting", Some("replaceBySpace")),
            Some("yes")
        );
    }

    /// CFG-DEV-3: a malformed file gives the defaults and a notice naming it, and the exit write
    /// leaves it until a preference changes.
    #[test]
    fn a_broken_file_is_noticed_and_kept_until_a_change() {
        let (_dir, root) = settings_root();
        let broken = b"<NotepadPlus><GUIConfigs><GUIConfig name=\"TabSetting\" size=\"2\"";
        root.write(Path::new(CONFIG), broken).expect("seeded");
        let mut notices = Notices::default();
        let mut preferences = Preferences::load(&root, &mut notices);
        assert_eq!(notices.0.len(), 1, "{:?}", notices.0);
        assert!(notices.0[0].contains(CONFIG), "{}", notices.0[0]);
        assert_eq!(preferences.config.value("TabSetting", Some("size")), Some("4"));
        assert_eq!(preferences.save(&root).expect("save"), false);
        assert_eq!(
            root.read(Path::new(CONFIG), MAX_FILE_BYTES).expect("read"),
            broken
        );

        assert!(!preferences.change("NoSuchEntry", Some("x"), "1"));
        assert_eq!(preferences.save(&root).expect("save"), false);

        assert!(preferences.change("TabSetting", Some("size"), "8"));
        assert_eq!(preferences.save(&root).expect("save"), true);
        let written = root.read(Path::new(CONFIG), MAX_FILE_BYTES).expect("read");
        let reread = Config::parse(&written).expect("parses");
        assert_eq!(reread.value("TabSetting", Some("size")), Some("8"));
    }

    /// A `config.xml` that is a link is refused by the door, noticed, and never written over.
    #[test]
    fn a_linked_file_is_refused_and_kept() {
        let (dir, root) = settings_root();
        let outside = dir.path().join("outside.xml");
        std::fs::write(&outside, MINIMAL).expect("outside");
        std::os::unix::fs::symlink(&outside, root.path().join(CONFIG)).expect("link");
        let mut notices = Notices::default();
        let preferences = Preferences::load(&root, &mut notices);
        assert_eq!(notices.0.len(), 1, "{:?}", notices.0);
        assert_eq!(preferences.config.value("TabSetting", Some("size")), Some("4"));
        assert_eq!(preferences.save(&root).expect("save"), false);
        assert!(
            std::fs::symlink_metadata(root.path().join(CONFIG))
                .expect("still there")
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&outside).expect("outside"), MINIMAL);
    }

    /// A file over the bound is refused before it is parsed.
    #[test]
    fn reads_are_bounded() {
        let (_dir, root) = settings_root();
        let mut big = MINIMAL.as_bytes().to_vec();
        big.resize(MAX_FILE_BYTES + 1, b' ');
        root.write(Path::new(CONFIG), &big).expect("seeded");
        let mut notices = Notices::default();
        let preferences = Preferences::load(&root, &mut notices);
        assert_eq!(notices.0.len(), 1, "{:?}", notices.0);
        assert_eq!(preferences.save(&root).expect("save"), false);
    }

    /// The module reaches `config.xml` only through the door: no direct file calls.
    #[test]
    fn config_is_reached_only_through_the_door() {
        let source = include_str!("preferences.rs");
        let code = source.split("#[cfg(test)]").next().expect("code");
        for call in ["std::fs", "File::", "OpenOptions", "::fs::Fs"] {
            assert!(!code.contains(call), "preferences.rs calls {call}");
        }
    }
}
