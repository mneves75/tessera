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

pub(crate) const BOOLEAN_SETTINGS: &[BoolSetting] = &[WARN_ON_LOSSY_SAVE];

#[cfg(test)]
#[derive(Default)]
struct TestDefaults(std::collections::HashMap<&'static str, bool>);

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
            .and_then(|defaults| defaults.0.get(self.key).copied())
            .unwrap_or(self.default)
    }

    #[cfg(test)]
    pub(crate) fn set(self, value: bool, cx: &mut App) {
        if !cx.has_global::<TestDefaults>() {
            cx.set_global(TestDefaults::default());
        }
        cx.global_mut::<TestDefaults>().0.insert(self.key, value);
    }
}
