//! Backup on save (docs/spec/03-editing.md, FILE-BACKUP-1): `<GUIConfig name="Backup">`'s
//! `action`, `useCustumDir` and `dir` (`Parameters.cpp:6751-6762`) and the copy
//! `Notepad_plus::fileSave` makes of the file before a Save writes it (`NppIO.cpp:1794-1877`).

use std::path::{Path, PathBuf};

use crate::{formats::config::Config, snapshot::LocalTime};

/// `BackupFeature` (`Parameters.h`): `bak_none`, `bak_simple`, `bak_verbose`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Action {
    #[default]
    None,
    Simple,
    Verbose,
}

/// What config.xml asks of a Save.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Backup {
    pub action: Action,
    pub use_dir: bool,
    pub dir: String,
}

impl Backup {
    /// `action` 0..=2, else its default 0 (`getRangeDefaultAttribute`); `useCustumDir` `yes`.
    pub fn from_config(config: &Config) -> Self {
        let attr = |name: &str| config.value("Backup", Some(name));
        let action = match attr("action").and_then(|raw| raw.trim().parse::<i64>().ok()) {
            Some(1) => Action::Simple,
            Some(2) => Action::Verbose,
            _ => Action::None,
        };
        Self {
            action,
            use_dir: attr("useCustumDir") == Some("yes"),
            dir: attr("dir").unwrap_or_default().to_owned(),
        }
    }

    /// Where the copy of `file` goes (`NppIO.cpp:1800-1857`): the custom folder when it is set
    /// and not empty, else the file's folder, with `nppBackup` under it in verbose mode; named
    /// `<name>.bak`, or `<name>.<%Y-%m-%d_%H%M%S>.bak` in verbose mode. `%NAME%` in the custom
    /// folder takes the environment's value (`ExpandEnvironmentStrings`). None with no backup.
    pub fn target(
        &self,
        file: &Path,
        at: LocalTime,
        env: impl Fn(&str) -> Option<String>,
    ) -> Option<PathBuf> {
        if self.action == Action::None {
            return None;
        }
        let name = file.file_name()?.to_string_lossy();
        let folder = if self.use_dir && !self.dir.is_empty() {
            PathBuf::from(expand(&self.dir, env))
        } else {
            let parent = file.parent()?.to_path_buf();
            match self.action {
                Action::Verbose => parent.join("nppBackup"),
                _ => parent,
            }
        };
        let file_name = match self.action {
            Action::Verbose => format!(
                "{name}.{:04}-{:02}-{:02}_{:02}{:02}{:02}.bak",
                at.year, at.month, at.day, at.hour, at.minute, at.second
            ),
            _ => format!("{name}.bak"),
        };
        Some(folder.join(file_name))
    }
}

/// `ExpandEnvironmentStrings`: each `%NAME%` with a value is replaced; an unknown one, or a lone
/// `%`, stays as written.
pub fn expand(text: &str, env: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                match (!name.is_empty()).then(|| env(name)).flatten() {
                    Some(value) => out.push_str(&value),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: LocalTime = LocalTime {
        year: 2026,
        month: 11,
        day: 20,
        hour: 9,
        minute: 5,
        second: 7,
    };

    fn config(attributes: &str) -> Config {
        let xml = format!(
            "<NotepadPlus><GUIConfigs><GUIConfig name=\"Backup\" {attributes}/></GUIConfigs></NotepadPlus>"
        );
        Config::parse(xml.as_bytes()).expect("config")
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    /// Parameters.cpp:6751-6762.
    #[test]
    fn reads_the_three_fields() {
        assert_eq!(Backup::from_config(&config("")), Backup::default());
        assert_eq!(
            Backup::from_config(&config("action=\"2\" useCustumDir=\"yes\" dir=\"/b\"")),
            Backup {
                action: Action::Verbose,
                use_dir: true,
                dir: "/b".into()
            }
        );
        assert_eq!(
            Backup::from_config(&config("action=\"1\"")).action,
            Action::Simple
        );
        for bad in ["3", "-1", "x"] {
            let action = Backup::from_config(&config(&format!("action=\"{bad}\""))).action;
            assert_eq!(action, Action::None, "{bad}");
        }
    }

    /// NppIO.cpp:1800-1857: simple and verbose names and folders, and the custom folder.
    #[test]
    fn names_and_folders() {
        let file = Path::new("/docs/a.txt");
        let simple = Backup {
            action: Action::Simple,
            ..Backup::default()
        };
        assert_eq!(
            simple.target(file, AT, no_env),
            Some("/docs/a.txt.bak".into())
        );
        let verbose = Backup {
            action: Action::Verbose,
            ..Backup::default()
        };
        assert_eq!(
            verbose.target(file, AT, no_env),
            Some("/docs/nppBackup/a.txt.2026-11-20_090507.bak".into())
        );
        let custom = Backup {
            action: Action::Verbose,
            use_dir: true,
            dir: "%HOME%/backups".into(),
        };
        let env = |name: &str| (name == "HOME").then(|| "/Users/me".to_owned());
        assert_eq!(
            custom.target(file, AT, env),
            Some("/Users/me/backups/a.txt.2026-11-20_090507.bak".into())
        );
        let empty_dir = Backup {
            dir: String::new(),
            ..custom
        };
        assert_eq!(
            empty_dir.target(file, AT, no_env),
            Some("/docs/nppBackup/a.txt.2026-11-20_090507.bak".into()),
            "an empty custom folder is the file's"
        );
        assert_eq!(Backup::default().target(file, AT, no_env), None);
    }

    #[test]
    fn expands_known_names_only() {
        let env = |name: &str| (name == "A").then(|| "x".to_owned());
        assert_eq!(expand("%A%/%B%/50%", env), "x/%B%/50%");
        assert_eq!(expand("%%", env), "%%");
        assert_eq!(expand("plain", env), "plain");
    }
}
