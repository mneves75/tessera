//! Large-file mode (docs/spec/03-editing.md, VIEW-LARGE-1): `<GUIConfig name="largeFileRestriction">`
//! (`Parameters.cpp:6919-6934`, defaults `Parameters.h:703-716`), the flag a load sets
//! (`Buffer.cpp:975-1001`) and the gates that read it (`Buffer.cpp:796-819`).

use crate::formats::config::Config;

/// `NPP_STYLING_FILESIZE_LIMIT_DEFAULT` (`MISC/Common/NppConstants.h:293`): 200 MiB.
pub const DEFAULT_SIZE: u64 = 200 * 1024 * 1024;

/// Notepad++'s `LargeFileRestriction`, as config.xml gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Restriction {
    /// A file this size or larger is large (`_largeFileSizeDefInByte`).
    pub size: u64,
    pub enabled: bool,
    pub allow_auto_completion: bool,
    pub allow_brace_match: bool,
    pub allow_smart_hilite: bool,
    pub allow_clickable_link: bool,
    pub deactivate_word_wrap: bool,
    pub suppress_2gb_warning: bool,
}

impl Default for Restriction {
    fn default() -> Self {
        Self {
            size: DEFAULT_SIZE,
            enabled: true,
            allow_auto_completion: false,
            allow_brace_match: false,
            allow_smart_hilite: false,
            allow_clickable_link: false,
            deactivate_word_wrap: true,
            suppress_2gb_warning: false,
        }
    }
}

impl Restriction {
    /// `Parameters.cpp:6921-6934`: `fileSizeMB` in 1..=4096 or the default; each flag `yes` or
    /// `no`, anything else its default.
    pub fn from_config(config: &Config) -> Self {
        let defaults = Self::default();
        let attr = |name: &str| config.value("largeFileRestriction", Some(name));
        let flag = |name: &str, default: bool| match attr(name) {
            Some("yes") => true,
            Some("no") => false,
            _ => default,
        };
        let size = attr("fileSizeMB")
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .filter(|mb| (1..=4096).contains(mb))
            .map_or(defaults.size, |mb| mb * 1024 * 1024);
        Self {
            size,
            enabled: flag("isEnabled", defaults.enabled),
            allow_auto_completion: flag("allowAutoCompletion", false),
            allow_brace_match: flag("allowBraceMatch", false),
            allow_smart_hilite: flag("allowSmartHilite", false),
            allow_clickable_link: flag("allowClickableLink", false),
            deactivate_word_wrap: flag("deactivateWordWrap", defaults.deactivate_word_wrap),
            suppress_2gb_warning: flag("suppress2GBWarning", false),
        }
    }

    /// `Buffer.cpp:981-983`: the flag a file of `file_size` bytes gets at load.
    pub fn is_large(&self, file_size: u64) -> bool {
        self.enabled && file_size >= self.size
    }

    /// `Buffer.cpp:2274-2275`: content detection of the language looks only at the size, even
    /// with the restriction off.
    pub fn detects_language(&self, file_size: u64) -> bool {
        file_size < self.size
    }

    /// `Buffer.cpp:796-819`: a gate is open for a buffer that is not large, when its `allow…`
    /// is set, or when the restriction is off.
    fn allows(&self, large: bool, allowed: bool) -> bool {
        !large || allowed || !self.enabled
    }

    /// `allowBraceMach`. Its caller would be T1's brace matching (`tessera/src/matching.rs`,
    /// `NppNotification.cpp:469`).
    pub fn allow_brace_match(&self, large: bool) -> bool {
        self.allows(large, self.allow_brace_match)
    }

    /// `allowAutoCompletion`. Its caller would be T3's `tessera/src/autocomplete.rs`
    /// (`NppNotification.cpp:601,666`).
    pub fn allow_auto_completion(&self, large: bool) -> bool {
        self.allows(large, self.allow_auto_completion)
    }

    /// `allowSmartHilite`. Its caller would be T1's `tessera/src/smart_highlight.rs`
    /// (`NppNotification.cpp:448,458`).
    pub fn allow_smart_hilite(&self, large: bool) -> bool {
        self.allows(large, self.allow_smart_hilite)
    }

    /// `allowClickableLink`. Its caller would be T1's `tessera/src/links.rs`
    /// (`NppNotification.cpp:213,477`).
    pub fn allow_clickable_link(&self, large: bool) -> bool {
        self.allows(large, self.allow_clickable_link)
    }

    /// `FileManager::loadFileData` (`Buffer.cpp:2042-2084`): on x64 a file whose load buffer
    /// passes `INT_MAX` asks `WantToOpenHugeFile` first, unless `suppress2GBWarning`.
    pub fn asks_before_opening(&self, file_size: u64) -> bool {
        !self.suppress_2gb_warning && needs_huge_buffer(file_size)
    }
}

/// `fileSize + min(1 MiB, fileSize / 6) > INT_MAX` (`Buffer.cpp:2044-2049`).
pub fn needs_huge_buffer(file_size: u64) -> bool {
    file_size.saturating_add((1 << 20).min(file_size / 6)) > i32::MAX as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(attributes: &str) -> Config {
        let xml = format!(
            "<NotepadPlus><GUIConfigs><GUIConfig name=\"largeFileRestriction\" {attributes}/></GUIConfigs></NotepadPlus>"
        );
        Config::parse(xml.as_bytes()).expect("config")
    }

    /// Parameters.cpp:6921-6934 and Parameters.h:703-716.
    #[test]
    fn reads_every_field() {
        assert_eq!(
            Restriction::from_config(&config("")),
            Restriction::default()
        );
        let all = Restriction::from_config(&config(
            "fileSizeMB=\"5\" isEnabled=\"no\" allowAutoCompletion=\"yes\" allowBraceMatch=\"yes\" \
             allowSmartHilite=\"yes\" allowClickableLink=\"yes\" deactivateWordWrap=\"no\" \
             suppress2GBWarning=\"yes\"",
        ));
        assert_eq!(
            all,
            Restriction {
                size: 5 * 1024 * 1024,
                enabled: false,
                allow_auto_completion: true,
                allow_brace_match: true,
                allow_smart_hilite: true,
                allow_clickable_link: true,
                deactivate_word_wrap: false,
                suppress_2gb_warning: true,
            }
        );
        for bad in ["0", "4097", "-1", "big"] {
            let parsed = Restriction::from_config(&config(&format!("fileSizeMB=\"{bad}\"")));
            assert_eq!(parsed.size, DEFAULT_SIZE, "{bad}");
        }
        assert_eq!(
            Restriction::from_config(&config("fileSizeMB=\"4096\"")).size,
            4096 * 1024 * 1024
        );
        assert!(Restriction::from_config(&config("isEnabled=\"maybe\"")).enabled);
    }

    /// Buffer.cpp:981-983 and 796-819: the flag at the threshold, and the gates.
    #[test]
    fn flag_and_gates() {
        let restriction = Restriction {
            size: 100,
            ..Restriction::default()
        };
        assert!(!restriction.is_large(99));
        assert!(restriction.is_large(100));
        assert!(!restriction.allow_brace_match(true));
        assert!(restriction.allow_brace_match(false));
        let allowed = Restriction {
            allow_brace_match: true,
            allow_auto_completion: true,
            ..restriction
        };
        assert!(allowed.allow_brace_match(true));
        assert!(allowed.allow_auto_completion(true));
        assert!(!allowed.allow_smart_hilite(true));
        assert!(!allowed.allow_clickable_link(true));
        let off = Restriction {
            enabled: false,
            ..restriction
        };
        assert!(!off.is_large(1000));
        assert!(off.allow_smart_hilite(true), "off opens every gate");
        assert!(
            !off.detects_language(100),
            "detection looks at the size only"
        );
        assert!(off.detects_language(99));
    }

    /// Buffer.cpp:2044-2049.
    #[test]
    fn the_2gb_question() {
        let limit = i32::MAX as u64;
        assert!(!needs_huge_buffer(limit - (1 << 20)));
        assert!(needs_huge_buffer(limit - (1 << 20) + 1));
        assert!(!needs_huge_buffer(0));
        let restriction = Restriction::default();
        assert!(restriction.asks_before_opening(limit));
        let suppressed = Restriction {
            suppress_2gb_warning: true,
            ..restriction
        };
        assert!(!suppressed.asks_before_opening(limit));
    }
}
