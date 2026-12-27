//! MAC-PREF-1 settings with no corresponding field in Notepad++'s files.

use gpui::App;

#[derive(Clone, Copy)]
pub(crate) struct BoolSetting {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    default: bool,
}

pub(crate) const WARN_ON_LOSSY_SAVE: BoolSetting = BoolSetting {
    key: "warnOnLossySave",
    label: "Warn when saving would lose characters",
    default: true,
};

pub(crate) const CONFIRM_OVERWRITE_CHANGED_FILE: BoolSetting = BoolSetting {
    key: "confirmOverwriteChangedFile",
    label: "Confirm before overwriting a file changed on disk",
    default: true,
};

pub(crate) const RESCUE_DISCARDED_UNTITLED: BoolSetting = BoolSetting {
    key: "rescueDiscardedUntitled",
    label: "Keep discarded untitled documents",
    default: true,
};

pub(crate) const SAVE_UNTITLED_AT_QUIT: BoolSetting = BoolSetting {
    key: "saveUntitledAtQuit",
    label: "Save untitled documents at quit (in the Default Directory, else Documents/Tessera)",
    default: true,
};

pub(crate) const AUTO_WRAP_LONG_LINES: BoolSetting = BoolSetting {
    key: "autoWrapLongLines",
    label: "Auto-soft-wrap documents with very long lines (> 8,192 bytes)",
    default: true,
};

pub(crate) const HONOR_EDITORCONFIG_INDENT: BoolSetting = BoolSetting {
    key: "honorEditorConfigIndent",
    label: "Use .editorconfig indentation (tab size and spaces/tabs only)",
    default: false,
};

pub(crate) const SPELL_CHECK_AS_YOU_TYPE: BoolSetting = BoolSetting {
    key: "spellCheckAsYouType",
    label: "Check spelling as you type (macOS NSSpellChecker, up to 1 MiB)",
    default: false,
};

pub(crate) const TRANSPARENT_COMPRESSED_FILES: BoolSetting = BoolSetting {
    key: "transparentCompressedFiles",
    label: "Open .gz and .bz2 files transparently as read-only text (up to 64 MiB)",
    default: true,
};

/// Reads `transparentCompressedFiles` from any thread (used on background load threads).
#[cfg(not(test))]
pub(crate) fn transparent_compressed_enabled() -> bool {
    use objc2_foundation::{NSString, NSUserDefaults};

    let defaults = NSUserDefaults::standardUserDefaults();
    let key = NSString::from_str(TRANSPARENT_COMPRESSED_FILES.key);
    if defaults.objectForKey(&key).is_some() {
        defaults.boolForKey(&key)
    } else {
        TRANSPARENT_COMPRESSED_FILES.default
    }
}

#[cfg(test)]
pub(crate) fn transparent_compressed_enabled() -> bool {
    TRANSPARENT_COMPRESSED_FILES.default
}

pub(crate) const BOOLEAN_SETTINGS: &[BoolSetting] = &[
    WARN_ON_LOSSY_SAVE,
    CONFIRM_OVERWRITE_CHANGED_FILE,
    RESCUE_DISCARDED_UNTITLED,
    SAVE_UNTITLED_AT_QUIT,
    AUTO_WRAP_LONG_LINES,
    HONOR_EDITORCONFIG_INDENT,
    SPELL_CHECK_AS_YOU_TYPE,
    TRANSPARENT_COMPRESSED_FILES,
];

pub(crate) struct RetentionSetting {
    key: &'static str,
    pub(crate) label: &'static str,
    default: u32,
    range: std::ops::RangeInclusive<u32>,
}

pub(crate) const RESCUED_DOCUMENTS_DAYS: RetentionSetting = RetentionSetting {
    key: "rescuedDocumentsDays",
    label: "Keep rescued documents for (days, 1–365)",
    default: 7,
    range: 1..=365,
};

#[cfg(test)]
#[derive(Default)]
struct TestDefaults {
    flags: std::collections::HashMap<&'static str, bool>,
    durations: std::collections::HashMap<&'static str, u32>,
    window_display: Option<uuid::Uuid>,
}

#[cfg(test)]
impl gpui::Global for TestDefaults {}

impl BoolSetting {
    #[cfg(not(test))]
    pub(crate) fn get(self, _: &App) -> bool {
        use objc2_foundation::{NSString, NSUserDefaults};

        let defaults = NSUserDefaults::standardUserDefaults();
        let key = NSString::from_str(self.key);
        if defaults.objectForKey(&key).is_some() {
            defaults.boolForKey(&key)
        } else {
            self.default
        }
    }

    #[cfg(not(test))]
    pub(crate) fn set(self, value: bool, _: &mut App) {
        use objc2_foundation::{NSString, NSUserDefaults};

        NSUserDefaults::standardUserDefaults().setBool_forKey(value, &NSString::from_str(self.key));
    }

    #[cfg(test)]
    pub(crate) fn get(self, cx: &App) -> bool {
        cx.try_global::<TestDefaults>()
            .and_then(|defaults| defaults.flags.get(self.key).copied())
            .unwrap_or(self.default)
    }

    #[cfg(test)]
    pub(crate) fn set(self, value: bool, cx: &mut App) {
        if !cx.has_global::<TestDefaults>() {
            cx.set_global(TestDefaults::default());
        }
        cx.global_mut::<TestDefaults>()
            .flags
            .insert(self.key, value);
    }
}

impl RetentionSetting {
    #[cfg(not(test))]
    pub(crate) fn get(&self, _: &App) -> u32 {
        use objc2_foundation::{NSString, NSUserDefaults};

        let defaults = NSUserDefaults::standardUserDefaults();
        let key = NSString::from_str(self.key);
        if defaults.objectForKey(&key).is_none() {
            return self.default;
        }
        let min = isize::try_from(*self.range.start()).expect("a bounded retention interval");
        let max = isize::try_from(*self.range.end()).expect("a bounded retention interval");
        let days = defaults.integerForKey(&key).clamp(min, max);
        u32::try_from(days).unwrap_or(self.default)
    }

    #[cfg(test)]
    pub(crate) fn get(&self, cx: &App) -> u32 {
        cx.try_global::<TestDefaults>()
            .and_then(|defaults| defaults.durations.get(self.key).copied())
            .unwrap_or(self.default)
    }

    pub(crate) fn set(&self, days: u32, cx: &mut App) {
        if !self.range.contains(&days) {
            return;
        }
        #[cfg(not(test))]
        {
            use objc2_foundation::{NSString, NSUserDefaults};

            let _ = cx;
            let days = isize::try_from(days).expect("a bounded retention interval");
            NSUserDefaults::standardUserDefaults()
                .setInteger_forKey(days, &NSString::from_str(self.key));
        }
        #[cfg(test)]
        {
            if !cx.has_global::<TestDefaults>() {
                cx.set_global(TestDefaults::default());
            }
            cx.global_mut::<TestDefaults>()
                .durations
                .insert(self.key, days);
        }
    }
}

#[cfg(not(test))]
const WINDOW_DISPLAY_UUID_KEY: &str = "windowDisplayUuid";

/// The UUID of the display the front window last stood on (VIEW-POS-1 macOS multi-monitor support;
/// kept in `UserDefaults` so Notepad++'s `config.xml` schema stays unchanged).
#[cfg(not(test))]
pub(crate) fn window_display_uuid(_: &App) -> Option<uuid::Uuid> {
    use objc2_foundation::{NSString, NSUserDefaults};

    let defaults = NSUserDefaults::standardUserDefaults();
    let value = defaults.stringForKey(&NSString::from_str(WINDOW_DISPLAY_UUID_KEY))?;
    uuid::Uuid::parse_str(&value.to_string()).ok()
}

#[cfg(test)]
pub(crate) fn window_display_uuid(cx: &App) -> Option<uuid::Uuid> {
    cx.try_global::<TestDefaults>()
        .and_then(|defaults| defaults.window_display)
}

#[cfg(not(test))]
pub(crate) fn set_window_display_uuid(uuid: uuid::Uuid, _: &mut App) {
    use objc2_foundation::{NSString, NSUserDefaults};

    // SAFETY: `NSUserDefaults::setObject_forKey` accepts any property-list `NSString`.
    unsafe {
        NSUserDefaults::standardUserDefaults().setObject_forKey(
            Some(&*NSString::from_str(&uuid.to_string())),
            &NSString::from_str(WINDOW_DISPLAY_UUID_KEY),
        );
    }
}

#[cfg(test)]
pub(crate) fn set_window_display_uuid(uuid: uuid::Uuid, cx: &mut App) {
    if !cx.has_global::<TestDefaults>() {
        cx.set_global(TestDefaults::default());
    }
    cx.global_mut::<TestDefaults>().window_display = Some(uuid);
}
