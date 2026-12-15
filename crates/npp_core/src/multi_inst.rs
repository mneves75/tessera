//! Preferences › Multi-Instance & Date (`<GUIConfig name="multiInst" setting>`,
//! `Parameters.cpp:6948-6951`, written at `:8121-8126`; `MultiInstSetting`,
//! `MISC/Common/NppConstants.h:214-219`), as Tessera's instance model reads it: a window stands
//! for an instance (VIEW-INST-2).

use crate::formats::config::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MultiInst {
    /// 0, "Mono-instance": a later launch hands its files to the running one.
    Mono,
    /// 1, "Open session in a new instance".
    OnSession,
    /// 2, "Always in multi-instance mode".
    Always,
}

impl MultiInst {
    pub fn read(config: &Config) -> MultiInst {
        match config.value("multiInst", Some("setting")) {
            Some("1") => MultiInst::OnSession,
            Some("2") => MultiInst::Always,
            _ => MultiInst::Mono,
        }
    }

    /// Whether a later launch is an instance of its own (`winmain.cpp:841-849`): Always makes
    /// every launch one, so it never hands its files to the running instance (`:871`).
    pub fn launch_is_new_instance(self) -> bool {
        self == MultiInst::Always
    }

    /// Whether Load Session, or opening a session file, starts a new instance with the session
    /// (`-multiInst -nosession -openSession`) instead of loading it here: under OnSession and
    /// Always, unless this instance is empty, one clean untitled tab per view
    /// (`fileLoadSession`, `NppIO.cpp:2880-2901`).
    pub fn session_in_new_instance(self, empty: bool) -> bool {
        !empty && self != MultiInst::Mono
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `NppConstants.h:214-219`, `winmain.cpp:843`, `NppIO.cpp:2891`.
    #[test]
    fn the_setting_decides_where_launches_and_sessions_open() {
        let read = |raw: &str| {
            let mut config = Config::default();
            config.set("multiInst", Some("setting"), raw);
            MultiInst::read(&config)
        };
        assert_eq!(MultiInst::read(&Config::default()), MultiInst::Mono);
        let (mono, session, always) = (read("0"), read("1"), read("2"));
        assert_eq!((session, always), (MultiInst::OnSession, MultiInst::Always));
        assert!(!mono.launch_is_new_instance() && !session.launch_is_new_instance());
        assert!(always.launch_is_new_instance());
        assert!(!mono.session_in_new_instance(false));
        assert!(session.session_in_new_instance(false) && always.session_in_new_instance(false));
        assert!(!session.session_in_new_instance(true));
    }
}
