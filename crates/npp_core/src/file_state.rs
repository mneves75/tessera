//! External change detection (docs/spec/03-editing.md, VIEW-EXT-1): `Buffer::checkFileState`
//! (`ScintillaComponent/Buffer.cpp:430-602`), the `Auto-detection` setting
//! (`Parameters.cpp:6169-6196`) and the reaction of `Notepad_plus::notifyBufferChanged`
//! (`Notepad_plus.cpp:6808-6935`), as data. The app stats the file and asks the questions.

use std::time::SystemTime;

/// `<GUIConfig name="Auto-detection">`: Notepad++'s `_fileAutoDetection` bits
/// (`cdEnabled4CurrentFile`, `cdEnabled4AllFiles`, `cdAutoUpdate`, `cdGo2end`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoDetection {
    /// Which files are checked; None is `no` (`cdDisabled`).
    pub scope: Option<Scope>,
    /// A clean buffer reloads without the question (`cdAutoUpdate`).
    pub silent: bool,
    /// A reload scrolls the views showing the buffer to its end (`cdGo2end`,
    /// `Notepad_plus.cpp:5313-5330`).
    pub to_end: bool,
}

/// What a check looks at (`FileManager::checkFilesystemChanges`, `Buffer.cpp:850-882`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The active buffer of each visible view (`yes` and its variants, the default).
    Current,
    /// Every open buffer (the `…Old` values).
    All,
}

impl Default for AutoDetection {
    /// `Parameters.h:747`: `cdEnabled4CurrentFile`, which an absent element keeps.
    fn default() -> Self {
        Self::parse("yes")
    }
}

impl AutoDetection {
    /// The element's text; anything not listed is `no` (`Parameters.cpp:6193-6194`).
    pub fn parse(value: &str) -> Self {
        let (scope, silent, to_end) = match value {
            "yesOld" => (Scope::All, false, false),
            "autoOld" => (Scope::All, true, false),
            "Update2EndOld" => (Scope::All, false, true),
            "autoUpdate2EndOld" => (Scope::All, true, true),
            "yes" => (Scope::Current, false, false),
            "auto" => (Scope::Current, true, false),
            "Update2End" => (Scope::Current, false, true),
            "autoUpdate2End" => (Scope::Current, true, true),
            _ => {
                return Self {
                    scope: None,
                    silent: false,
                    to_end: false,
                };
            }
        };
        Self {
            scope: Some(scope),
            silent,
            to_end,
        }
    }

    /// What app activation checks (`NPPM_INTERNAL_CHECKDOCSTATUS`, `NppBigSwitch.cpp:2492-2502`).
    pub fn on_activation(self) -> Option<Scope> {
        self.scope
    }

    /// Whether activating a tab checks its buffer: only with `cdEnabled4CurrentFile`
    /// (`Notepad_plus.cpp:7081-7088`), so never under the `…Old` values.
    pub fn on_tab_activation(self) -> bool {
        self.scope == Some(Scope::Current)
    }
}

/// The document's state against its file (`DocFileStatus`, `Buffer.h`), for a buffer with a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Status {
    /// The text is the file's as last read or written (`DOC_REGULAR`).
    #[default]
    Regular,
    /// The file changed since (`DOC_MODIFIED`).
    Modified,
    /// The file is gone (`DOC_DELETED`).
    Deleted,
}

/// What a check found on disk: None when no regular file is at the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnDisk {
    pub modified: SystemTime,
    pub read_only: bool,
}

/// What the buffer last knew of its file (`_currentStatus`, `_timeStamp`, `_isFileReadOnly`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Known {
    pub status: Status,
    /// Cleared when the file goes (`_timeStamp = {}`).
    pub modified: Option<SystemTime>,
    pub read_only: bool,
}

impl Known {
    /// The state a read or a write of the file leaves (`Buffer::updateTimeStamp`).
    pub fn read(on_disk: Option<OnDisk>) -> Self {
        match on_disk {
            Some(on_disk) => Self {
                status: Status::Regular,
                modified: Some(on_disk.modified),
                read_only: on_disk.read_only,
            },
            None => Self {
                status: Status::Deleted,
                modified: None,
                read_only: false,
            },
        }
    }
}

/// What one check changed. `status` is the new status when it "changed": Notepad++ reports a
/// modification every time the time differs, even from modified to modified.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Changed {
    pub status: Option<Status>,
    pub read_only: Option<bool>,
    /// The buffer is now unsaved: its file went (`_isDirty = true`, `Buffer.cpp:507`).
    pub dirty: bool,
}

/// `Buffer::checkFileState` (`Buffer.cpp:430-602`) on a buffer with a path. Only the last-write
/// time is compared, in either direction (`CompareFileTime`, `:540-575`); size is not.
pub fn check(known: &mut Known, on_disk: Option<OnDisk>) -> Changed {
    let mut changed = Changed::default();
    match (known.status, on_disk) {
        (Status::Deleted, None) => {}
        (_, None) => {
            // `:494-508`: read-only changes only if it was read-only before.
            if known.read_only {
                known.read_only = false;
                changed.read_only = Some(false);
            }
            known.status = Status::Deleted;
            known.modified = None;
            changed.status = Some(Status::Deleted);
            changed.dirty = true;
        }
        (Status::Deleted, Some(on_disk)) => {
            // `:509-521`: back from its grave.
            if on_disk.read_only != known.read_only {
                changed.read_only = Some(on_disk.read_only);
            }
            *known = Known {
                status: Status::Modified,
                modified: Some(on_disk.modified),
                read_only: on_disk.read_only,
            };
            changed.status = Some(Status::Modified);
        }
        (_, Some(on_disk)) => {
            if on_disk.read_only != known.read_only {
                known.read_only = on_disk.read_only;
                changed.read_only = Some(on_disk.read_only);
            }
            if known.modified != Some(on_disk.modified) {
                known.modified = Some(on_disk.modified);
                known.status = Status::Modified;
                changed.status = Some(Status::Modified);
            }
        }
    }
    changed
}

/// What `notifyBufferChanged` does with a status change (`Notepad_plus.cpp:6830-6935`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reaction {
    Nothing,
    /// Reload without asking; `to_end` scrolls the views showing it to its end.
    Reload {
        to_end: bool,
    },
    /// `doReloadOrNot` (`Notepad_plus.cpp:2650-2668`): Yes reloads (then `to_end`), No keeps the
    /// text, marked unsaved. A dirty buffer's question warns of the lost changes and defaults to
    /// No (`MB_DEFBUTTON2`).
    AskReload {
        dirty: bool,
        to_end: bool,
    },
    /// `doCloseOrNot` (`:2669-2678`): Yes keeps the buffer, No closes it in both views unasked.
    AskKeep,
}

/// `notifyBufferChanged` for `status`; a monitored (tail -f) buffer reloads by its own timer
/// (`:6842-6844`).
pub fn reaction(status: Status, dirty: bool, monitored: bool, setting: AutoDetection) -> Reaction {
    match status {
        Status::Regular => Reaction::Nothing,
        Status::Modified if monitored => Reaction::Nothing,
        Status::Modified if setting.silent && !dirty => Reaction::Reload {
            to_end: setting.to_end,
        },
        Status::Modified => Reaction::AskReload {
            dirty,
            to_end: setting.to_end,
        },
        Status::Deleted => Reaction::AskKeep,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(seconds: u64) -> OnDisk {
        OnDisk {
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
            read_only: false,
        }
    }

    /// Parameters.cpp:6178-6194, each value; an unknown one is `no`.
    #[test]
    fn every_auto_detection_value() {
        use Scope::{All, Current};
        let cases = [
            ("no", None, false, false),
            ("yes", Some(Current), false, false),
            ("auto", Some(Current), true, false),
            ("Update2End", Some(Current), false, true),
            ("autoUpdate2End", Some(Current), true, true),
            ("yesOld", Some(All), false, false),
            ("autoOld", Some(All), true, false),
            ("Update2EndOld", Some(All), false, true),
            ("autoUpdate2EndOld", Some(All), true, true),
            ("Yes", None, false, false),
            ("", None, false, false),
        ];
        for (value, scope, silent, to_end) in cases {
            let parsed = AutoDetection::parse(value);
            assert_eq!(
                parsed,
                AutoDetection {
                    scope,
                    silent,
                    to_end
                },
                "{value}"
            );
            assert_eq!(parsed.on_activation(), scope, "{value}");
            assert_eq!(
                parsed.on_tab_activation(),
                scope == Some(Current),
                "{value}"
            );
        }
        assert_eq!(AutoDetection::default(), AutoDetection::parse("yes"));
    }

    /// Buffer.cpp:540-575: any time difference, earlier or later, is a modification, every time.
    #[test]
    fn a_new_time_either_way_is_a_modification() {
        let mut known = Known::read(Some(at(10)));
        assert_eq!(check(&mut known, Some(at(10))), Changed::default());
        let later = check(&mut known, Some(at(20)));
        assert_eq!(later.status, Some(Status::Modified));
        assert!(!later.dirty);
        assert_eq!(known.modified, Some(at(20).modified));
        assert_eq!(
            check(&mut known, Some(at(5))).status,
            Some(Status::Modified)
        );
        assert_eq!(
            check(&mut known, Some(at(5))),
            Changed::default(),
            "recorded"
        );
    }

    /// Buffer.cpp:494-521: a deletion dirties the buffer and clears its time; the file coming
    /// back is a modification with its read-only attribute.
    #[test]
    fn deletion_and_return() {
        let mut known = Known::read(Some(OnDisk {
            read_only: true,
            ..at(10)
        }));
        let gone = check(&mut known, None);
        assert_eq!(
            gone,
            Changed {
                status: Some(Status::Deleted),
                read_only: Some(false),
                dirty: true
            }
        );
        assert_eq!(known.modified, None);
        assert_eq!(check(&mut known, None), Changed::default(), "still gone");
        let back = check(
            &mut known,
            Some(OnDisk {
                read_only: true,
                ..at(30)
            }),
        );
        assert_eq!(back.status, Some(Status::Modified));
        assert_eq!(back.read_only, Some(true));
        assert!(known.read_only);
    }

    /// Buffer.cpp:528-533: the read-only attribute alone changes no status.
    #[test]
    fn read_only_attribute_alone() {
        let mut known = Known::read(Some(at(10)));
        let changed = check(
            &mut known,
            Some(OnDisk {
                read_only: true,
                ..at(10)
            }),
        );
        assert_eq!(
            changed,
            Changed {
                status: None,
                read_only: Some(true),
                dirty: false
            }
        );
    }

    /// Notepad_plus.cpp:6842-6865 and 6896-6930, for every setting that checks.
    #[test]
    fn reactions() {
        let yes = AutoDetection::parse("yes");
        let auto = AutoDetection::parse("auto");
        let to_end = AutoDetection::parse("Update2End");
        let both = AutoDetection::parse("autoUpdate2EndOld");
        assert_eq!(
            reaction(Status::Regular, false, false, auto),
            Reaction::Nothing
        );
        assert_eq!(
            reaction(Status::Modified, false, false, yes),
            Reaction::AskReload {
                dirty: false,
                to_end: false
            }
        );
        assert_eq!(
            reaction(Status::Modified, false, false, auto),
            Reaction::Reload { to_end: false }
        );
        assert_eq!(
            reaction(Status::Modified, true, false, auto),
            Reaction::AskReload {
                dirty: true,
                to_end: false
            },
            "a dirty buffer is always asked"
        );
        assert_eq!(
            reaction(Status::Modified, false, false, to_end),
            Reaction::AskReload {
                dirty: false,
                to_end: true
            }
        );
        assert_eq!(
            reaction(Status::Modified, false, false, both),
            Reaction::Reload { to_end: true }
        );
        assert_eq!(
            reaction(Status::Modified, false, true, auto),
            Reaction::Nothing,
            "monitoring reloads by itself"
        );
        assert_eq!(
            reaction(Status::Deleted, false, false, auto),
            Reaction::AskKeep
        );
    }
}
