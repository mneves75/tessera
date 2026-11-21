//! `<GUIConfig name="AppPosition">` (`Parameters.cpp:6441-6470`, written at `:7775-7784`): where
//! the main window opens and whether it opens maximized (`Notepad_plus_Window.cpp:129-153, 201`),
//! taken back from the window at exit (`saveGUIParams`, `Notepad_plus.cpp:995-1003`).
//!
//! Notepad++ keeps Windows virtual-screen pixels. Tessera keeps macOS points in the space GPUI
//! places a window in: the top left of the display it opens on (an adaptation, VIEW-POS-1).

use crate::formats::config::Config;

/// The window's normal frame (`_appPos`: left, top, width, height) and `_isMaximized`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppPosition {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

const AP: &str = "AppPosition";

impl AppPosition {
    /// The values as the reader took them; the group's all-or-nothing rule (`:6443-6467`) and
    /// `std::stoi`'s `int` range are the reader's (`Rule::Stoi`). A negative width or height is
    /// none: Windows gives the inverted rectangle no size.
    pub fn read(config: &Config) -> AppPosition {
        let number = |attr| {
            config
                .value(AP, Some(attr))
                .and_then(|value| value.parse().ok())
                .unwrap_or(0)
        };
        AppPosition {
            x: number("x"),
            y: number("y"),
            width: number("width").max(0),
            height: number("height").max(0),
            maximized: config.value(AP, Some("isMaximized")) == Some("yes"),
        }
    }

    /// The exit write (`Parameters.cpp:7775-7784`).
    pub fn write(&self, config: &mut Config) {
        for (attr, value) in [
            ("x", self.x),
            ("y", self.y),
            ("width", self.width),
            ("height", self.height),
        ] {
            config.set(AP, Some(attr), &value.to_string());
        }
        config.set(
            AP,
            Some("isMaximized"),
            if self.maximized { "yes" } else { "no" },
        );
    }

    /// The frame on screens whose usable areas are `screens` (`[left, top, right, bottom]`).
    /// Notepad++ checks nothing itself: it hands the frame to `SetWindowPlacement`, which "will
    /// take care of situations, where saved position was in no longer available monitor"
    /// (`Notepad_plus_Window.cpp:152`). Windows moves a frame only when it would be completely off
    /// the screen, onto the nearest monitor's work area (Microsoft's `SetWindowPlacement`
    /// reference). So a frame that overlaps a screen is kept; any other moves into the nearest
    /// screen, its size cut to that screen's.
    pub fn on_screen(self, screens: &[[i32; 4]]) -> AppPosition {
        let fitted = self.fitted(screens);
        let (left, top) = (fitted.x, fitted.y);
        let (right, bottom) = (
            left.saturating_add(fitted.width),
            top.saturating_add(fitted.height),
        );
        let overlaps = |s: &[i32; 4]| left < s[2] && right > s[0] && top < s[3] && bottom > s[1];
        if screens.is_empty() || screens.iter().any(overlaps) {
            return fitted;
        }
        // In i64: a frame at the end of the `int` range is ~2^31 away from every screen.
        let distance = |s: &&[i32; 4]| {
            let dx = (i64::from(left.max(s[0])) - i64::from(right.min(s[2]))).max(0);
            let dy = (i64::from(top.max(s[1])) - i64::from(bottom.min(s[3]))).max(0);
            dx * dx + dy * dy
        };
        let Some(&[s_left, s_top, s_right, s_bottom]) = screens.iter().min_by_key(distance) else {
            return fitted;
        };
        let width = fitted.width.min(s_right - s_left);
        let height = fitted.height.min(s_bottom - s_top);
        AppPosition {
            x: left.clamp(s_left, s_right - width),
            y: top.clamp(s_top, s_bottom - height),
            width,
            height,
            maximized: self.maximized,
        }
    }

    /// The frame with its size cut to the box around `screens`, as Windows limits a window to its
    /// largest tracking size, the virtual screen's (`WM_GETMINMAXINFO`'s `ptMaxTrackSize`), for
    /// `SetWindowPlacement` and `-x`/`-y`'s `MoveWindow` alike. No screen, no cut.
    pub fn fitted(self, screens: &[[i32; 4]]) -> AppPosition {
        let span = |low: usize, high: usize| {
            let from = screens.iter().map(|s| s[low]).min()?;
            let to = screens.iter().map(|s| s[high]).max()?;
            Some(to.saturating_sub(from))
        };
        AppPosition {
            width: span(0, 2).map_or(self.width, |most| self.width.min(most)),
            height: span(1, 3).map_or(self.height, |most| self.height.min(most)),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Parameters.cpp:6441-6470`, `:7775-7784`: the five fields are read and written back.
    #[test]
    fn app_position_is_read_and_written() {
        let mut config = Config::parse(
            br#"<NotepadPlus><GUIConfigs><GUIConfig name="AppPosition" x="40" y="-20"
                width="900" height="600" isMaximized="yes" /></GUIConfigs></NotepadPlus>"#,
        )
        .expect("config");
        let read = AppPosition::read(&config);
        assert_eq!(
            read,
            AppPosition {
                x: 40,
                y: -20,
                width: 900,
                height: 600,
                maximized: true
            }
        );
        let moved = AppPosition {
            x: 7,
            maximized: false,
            ..read
        };
        moved.write(&mut config);
        assert_eq!(AppPosition::read(&config), moved);
        assert_eq!(config.value(AP, Some("isMaximized")), Some("no"));
    }

    /// `Notepad_plus_Window.cpp:152`: a frame on a screen is kept, even in part; one off every
    /// screen goes into the nearest, cut to its size.
    #[test]
    fn a_frame_off_every_screen_moves_to_the_nearest() {
        let screens = [[0, 25, 1440, 900], [1440, 0, 3360, 1080]];
        let at = |x, y, width, height| AppPosition {
            x,
            y,
            width,
            height,
            maximized: false,
        };
        assert_eq!(
            at(1300, 100, 400, 300).on_screen(&screens),
            at(1300, 100, 400, 300)
        );
        assert_eq!(
            at(-2000, 100, 400, 300).on_screen(&screens),
            at(0, 100, 400, 300)
        );
        assert_eq!(
            at(5000, 2000, 400, 300).on_screen(&screens),
            at(2960, 780, 400, 300)
        );
        assert_eq!(
            at(100, 5000, 3000, 2000).on_screen(&screens),
            at(1440, 0, 1920, 1080)
        );
        assert_eq!(
            at(-2000, 100, 400, 300).on_screen(&[]),
            at(-2000, 100, 400, 300)
        );
    }

    /// `std::stoi` takes any `int` (`Parameters.cpp:6449-6460`) and Notepad++ adds them unchecked
    /// (`Notepad_plus_Window.cpp:146-147`): the ends of the range neither panic nor wrap. A
    /// negative size is none, and a size larger than every screen together is cut to them, as
    /// Windows limits a window to its largest tracking size.
    #[test]
    fn extreme_values_neither_panic_nor_wrap() {
        let read = |x: &str, width: &str| {
            AppPosition::read(
                &Config::parse(
                    format!(
                        r#"<NotepadPlus><GUIConfigs><GUIConfig name="AppPosition" x="{x}"
                        y="0" width="{width}" height="600" isMaximized="no" /></GUIConfigs>
                        </NotepadPlus>"#
                    )
                    .as_bytes(),
                )
                .expect("config"),
            )
        };
        let screens = [[0, 25, 1440, 900], [1440, 0, 3360, 1080]];
        let at = |x, y, width, height| AppPosition {
            x,
            y,
            width,
            height,
            maximized: false,
        };
        assert_eq!(read("-2147483648", "400").x, i32::MIN);
        assert_eq!(
            read("-2147483648", "400").on_screen(&screens),
            at(0, 25, 400, 600)
        );
        assert_eq!(
            read("2147483647", "2147483647").on_screen(&screens),
            at(1440, 0, 1920, 600)
        );
        assert_eq!(read("0", "-2147483648").width, 0);
        assert_eq!(read("10", "2147483647").on_screen(&screens).width, 3360);
        assert_eq!(read("10", "2147483647").fitted(&screens).width, 3360);
        assert_eq!(read("10", "2147483647").fitted(&[]).width, i32::MAX);
    }
}
