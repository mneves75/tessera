//! `<GUIConfig name="AppPosition">` (VIEW-POS-1; `npp_core::app_position`): the first window
//! opens at its frame, maximized when `isMaximized`, kept on a screen
//! (`Notepad_plus_Window.cpp:129-153, 201`), or at `-x` and `-y` with its size and never
//! maximized when both are given (`:129-131, 198-199`), and the exit write takes the front window's normal
//! frame back (`saveGUIParams`, `Notepad_plus.cpp:995-1003`).
//!
//! Zed opens a window without saved bounds of its own at the last bounds it recorded (its
//! `default_window_bounds` key). Tessera records AppPosition there once, before the first
//! window, so only that window takes it, as only Notepad++'s main window does; Zed records over
//! it as windows move, so later windows keep Zed's rule.
//!
//! AppPosition is `rcNormalPosition`, the whole window with its title bar and frame
//! (`Notepad_plus_Window.cpp:147-153`, `Notepad_plus.cpp:995-1002`). GPUI opens a window at a
//! content rect (`initWithContentRect:`): Tessera opens it [`title_bar`] shorter and writes its
//! content with the title bar back, so a round trip keeps the numbers.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use gpui::{App, Bounds, Global, Pixels, Task, Window, WindowBounds, WindowId};
use npp_core::app_position::AppPosition;
use workspace::Workspace;

use crate::preferences::Preferences;

/// Zed's key for the bounds a window without its own opens at (`workspace::persistence`).
const DEFAULT_WINDOW_BOUNDS_KEY: &str = "default_window_bounds";

/// How long after the last move or resize Tessera flushes `AppPosition` to `config.xml`, so a
/// crash or force-quit does not lose the window's location and dimensions.
const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

/// The front window's placement as it last stood: its normal frame, whether it was maximized,
/// and the display UUID it stood on, kept after the window closes as `GetWindowPlacement` reads
/// the hidden window's.
#[derive(Default)]
struct Placement {
    position: Option<AppPosition>,
    display: Option<uuid::Uuid>,
    save_task: Option<Task<()>>,
    /// Each window's last normal (unzoomed) frame, the one its record takes while it is zoomed.
    normal: HashMap<WindowId, Bounds<Pixels>>,
    /// The windows last recorded zoomed. Native fullscreen keeps, as its restore frame, the frame
    /// the window had on entering it (`window_will_enter_fullscreen`), the screen's for a zoomed one.
    zoomed: HashSet<WindowId>,
    /// The frame the first window opens at (AppPosition, kept on a screen): the normal frame of
    /// a window that opens zoomed.
    seed: Option<Bounds<Pixels>>,
}

impl Global for Placement {}

/// A window's frame as a record sees it.
#[derive(Clone, Copy)]
enum Seen {
    /// Fullscreen, at its restore frame, or maximized.
    Full(Bounds<Pixels>),
    /// Zoomed. Zed reports a zoomed window `Windowed` at the screen's frame (`gpui_macos`
    /// `window.rs`), which is not its normal frame.
    Zoomed(Bounds<Pixels>),
    /// The outer frame, title bar included, as `GetWindowPlacement` reads it.
    Normal(Bounds<Pixels>),
}

impl Placement {
    /// AppPosition once `window` is recorded as `seen`.
    fn place(&mut self, window: WindowId, seen: Seen) -> AppPosition {
        let (frame, maximized) = match seen {
            Seen::Full(frame) if !self.zoomed.contains(&window) => (frame, true),
            Seen::Full(screen) | Seen::Zoomed(screen) => {
                self.zoomed.insert(window);
                let normal = self.normal.get(&window).copied().or(self.seed);
                (normal.unwrap_or(screen), true)
            }
            Seen::Normal(frame) => {
                self.zoomed.remove(&window);
                self.normal.insert(window, frame);
                (frame, false)
            }
        };
        let position = AppPosition {
            x: points(frame.origin.x),
            y: points(frame.origin.y),
            width: points(frame.size.width),
            height: points(frame.size.height),
            maximized,
        };
        self.position = Some(position);
        position
    }
}

/// Before the first window: AppPosition becomes the bounds it opens at, and every workspace
/// window's frame is followed for the exit write.
pub(crate) fn init(point: Option<(i32, i32)>, cx: &mut App) {
    cx.set_global(Placement::default());
    cx.observe_new(|_: &mut Workspace, window, cx| {
        let Some(window) = window else { return };
        record(window, cx);
        cx.observe_window_bounds(window, |_, window, cx| record(window, cx))
            .detach();
        cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                record(window, cx);
            }
        })
        .detach();
    })
    .detach();
    let Some((seed, json)) = first_window_bounds(point, cx) else {
        return;
    };
    cx.global_mut::<Placement>().seed = Some(seed);
    let kvp = db::kvp::KeyValueStore::global(cx);
    let written = cx
        .foreground_executor()
        .block_on(kvp.write_kvp(DEFAULT_WINDOW_BOUNDS_KEY.to_string(), json));
    if let Err(error) = written {
        log::error!("AppPosition: {error:#}");
    }
}

/// Zed's record of AppPosition kept on the display the frame belongs to (falling back to the
/// primary display): the display's id and the frame, `Maximized` when `isMaximized` (GPUI zooms
/// such a window), with the frame as AppPosition counts it.
fn first_window_bounds(point: Option<(i32, i32)>, cx: &App) -> Option<(Bounds<Pixels>, String)> {
    let preferences = cx.try_global::<Preferences>()?;
    let displays = cx.displays();
    let screens: Vec<[i32; 4]> = displays
        .iter()
        .map(|display| {
            let area = display.visible_bounds();
            [area.left(), area.top(), area.right(), area.bottom()].map(points)
        })
        .collect();
    let saved = AppPosition::read(&preferences.config);
    let saved_display = point
        .is_none()
        .then(|| crate::tessera_defaults::window_display_uuid(cx))
        .flatten()
        .and_then(|uuid| {
            displays
                .iter()
                .position(|display| display.uuid().ok() == Some(uuid))
        });
    // Notepad_plus_Window.cpp:129-131, 198-199: `-x` and `-y` beat AppPosition: the window at
    // that point with AppPosition's size (`::MoveWindow`), shown normal, never maximized.
    let (position, display) = match (point, saved_display) {
        (Some((x, y)), _) => {
            let pos = AppPosition {
                x,
                y,
                maximized: false,
                ..saved
            }
            .fitted(&screens);
            let display = pick_screen_index(pos, &screens)
                .and_then(|index| displays.get(index).cloned())
                .or_else(|| cx.primary_display());
            (pos, display)
        }
        (None, Some(index)) => (
            saved.on_screen(&[screens[index]]),
            displays.get(index).cloned(),
        ),
        (None, None) => {
            let pos = saved.on_screen(&screens);
            let display = pick_screen_index(pos, &screens)
                .and_then(|index| displays.get(index).cloned())
                .or_else(|| cx.primary_display());
            (pos, display)
        }
    };
    let uuid = display
        .and_then(|display| display.uuid().ok())
        .unwrap_or_default();
    // GPUI places the frame's top left at the point and takes the size as the content's.
    let frame = serde_json::json!({
        "x": position.x,
        "y": position.y,
        "width": position.width,
        "height": position.height.saturating_sub(title_bar()).max(0),
    });
    let kind = if position.maximized {
        "Maximized"
    } else {
        "Windowed"
    };
    Some((
        bounds_of(position),
        serde_json::json!([uuid.to_string(), { kind: frame }]).to_string(),
    ))
}

fn record(window: &Window, cx: &mut App) {
    if crate::commands::launch_flags::hidden(cx) {
        return;
    }
    let seen = match window.window_bounds() {
        WindowBounds::Fullscreen(frame) | WindowBounds::Maximized(frame) => Seen::Full(frame),
        WindowBounds::Windowed(frame) if window.is_maximized() => Seen::Zoomed(frame),
        // The content and the title bar above it.
        WindowBounds::Windowed(frame) => {
            let content = window.viewport_size();
            let outer = gpui::size(content.width, content.height + gpui::px(title_bar() as f32));
            Seen::Normal(Bounds::new(frame.origin, outer))
        }
    };
    let display = window.display(cx).and_then(|screen| screen.uuid().ok());
    let placement = cx.default_global::<Placement>();
    let previous = placement.position;
    let previous_display = std::mem::replace(&mut placement.display, display);
    let position = placement.place(window.window_handle().window_id(), seen);
    if display != previous_display
        && let Some(uuid) = display
    {
        crate::tessera_defaults::set_window_display_uuid(uuid, cx);
    }
    // Unchanged, a pending flush stays; changed, a new one replaces it.
    if previous != Some(position)
        && cx
            .try_global::<crate::themes::Themes>()
            .and_then(|t| t.root.as_ref())
            .is_some()
    {
        let save_task = cx.spawn(async move |cx| {
            cx.background_executor().timer(SAVE_DEBOUNCE).await;
            cx.update(|cx| {
                if flush_to_preferences(cx) {
                    crate::preferences::save(cx);
                }
            });
        });
        cx.global_mut::<Placement>().save_task = Some(save_task);
    }
}

/// A GPUI length as config.xml's whole points: the fraction dropped, a length past the `int`
/// range saturated to its end, NaN 0. Rust's float-to-int `as` is defined to do exactly this,
/// and no `TryFrom` exists for floats.
fn points(length: Pixels) -> i32 {
    length.as_f32() as i32
}

/// Index of the screen with the largest positive overlap with `position`.
fn pick_screen_index(position: AppPosition, screens: &[[i32; 4]]) -> Option<usize> {
    let left = i64::from(position.x);
    let top = i64::from(position.y);
    let right = left + i64::from(position.width);
    let bottom = top + i64::from(position.height);
    screens
        .iter()
        .enumerate()
        .filter_map(|(index, &[s_left, s_top, s_right, s_bottom])| {
            let w = (right.min(i64::from(s_right)) - left.max(i64::from(s_left))).max(0);
            let h = (bottom.min(i64::from(s_bottom)) - top.max(i64::from(s_top))).max(0);
            let area = w * h;
            (area > 0).then_some((index, area))
        })
        .max_by_key(|&(index, area)| (area, std::cmp::Reverse(index)))
        .map(|(index, _)| index)
}

/// The height, in points, of the title bar macOS puts above the content of a window of GPUI's
/// default style (titled, closable, miniaturizable, resizable; `WindowOptions::default`): the
/// non-client area Windows counts in `rcNormalPosition`.
pub(crate) fn title_bar() -> i32 {
    use objc2::encode::{Encode, Encoding};
    use objc2::{class, msg_send};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }
    // SAFETY: CGRect on 64-bit macOS is a CGPoint and a CGSize of two doubles each, in this order.
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct(
            "CGRect",
            &[
                Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]),
                Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]),
            ],
        );
    }
    /// `NSWindowStyleMaskTitled | Closable | Miniaturizable | Resizable`.
    const STYLE: usize = 1 | 2 | 4 | 8;
    let content = Rect {
        x: 0.0,
        y: 0.0,
        width: 1000.0,
        height: 1000.0,
    };
    // SAFETY: an AppKit class method taking an NSRect and an NSWindowStyleMask (NSUInteger) and
    // returning an NSRect; it opens no window.
    let frame: Rect =
        unsafe { msg_send![class!(NSWindow), frameRectForContentRect: content, styleMask: STYLE] };
    (frame.height - content.height).round() as i32
}

fn bounds_of(position: AppPosition) -> Bounds<Pixels> {
    Bounds::new(
        gpui::point(gpui::px(position.x as f32), gpui::px(position.y as f32)),
        gpui::size(
            gpui::px(position.width as f32),
            gpui::px(position.height as f32),
        ),
    )
}

fn flush_to_preferences(cx: &mut App) -> bool {
    let Some(position) = cx
        .try_global::<Placement>()
        .and_then(|placement| placement.position)
    else {
        return false;
    };
    if let Some(preferences) = cx.try_global::<Preferences>()
        && AppPosition::read(&preferences.config) != position
    {
        position.write(&mut cx.global_mut::<Preferences>().config);
        return true;
    }
    false
}

/// Before the exit write (`NppBigSwitch.cpp:3019-3021`, `saveGUIParams`): the front window's
/// placement, when a window stood this run.
pub(crate) fn before_quit(cx: &mut App) {
    let display = if cx.has_global::<Placement>() {
        let placement = cx.global_mut::<Placement>();
        placement.save_task.take();
        placement.display
    } else {
        None
    };
    if let Some(uuid) = display {
        crate::tessera_defaults::set_window_display_uuid(uuid, cx);
    }
    flush_to_preferences(cx);
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, px, size};
    use npp_core::app_position::AppPosition;

    use crate::preferences::Preferences;

    #[test]
    fn points_saturate_at_the_int_range() {
        assert_eq!(super::points(px(-12.75)), -12);
        assert_eq!(super::points(px(1e12)), i32::MAX);
        assert_eq!(super::points(px(-1e12)), i32::MIN);
        assert_eq!(super::points(px(f32::NAN)), 0);
    }

    fn frame(x: f32, y: f32, width: f32, height: f32) -> gpui::Bounds<gpui::Pixels> {
        gpui::Bounds::new(gpui::point(px(x), px(y)), size(px(width), px(height)))
    }

    /// APPPOS-ZOOM (`docs/formal/FINDINGS-rpc.md` §3): a zoomed window records its own normal
    /// frame (`rcNormalPosition`, `Notepad_plus.cpp:995-1003`), not another window's or the
    /// screen's; a window that opens zoomed has the AppPosition frame it opened at.
    #[test]
    fn a_zoomed_window_records_its_own_normal_frame() {
        use super::{Placement, Seen};
        let screen = frame(0., 25., 1440., 875.);
        let (one, two) = (gpui::WindowId::from(1), gpui::WindowId::from(2));
        let a = AppPosition {
            x: 10,
            y: 40,
            width: 800,
            height: 600,
            maximized: true,
        };
        let mut placement = Placement::default();
        placement.place(one, Seen::Normal(frame(10., 40., 800., 600.)));
        assert_eq!(
            placement.place(one, Seen::Zoomed(screen)),
            a,
            "window 1 zooms"
        );
        placement.place(two, Seen::Normal(frame(300., 200., 640., 480.)));
        assert_eq!(
            placement.place(one, Seen::Zoomed(screen)),
            a,
            "window 1, still zoomed, comes back to the front"
        );
        assert_eq!(
            placement.place(one, Seen::Full(screen)),
            a,
            "window 1 goes full screen from zoomed, its restore frame the screen's"
        );
        assert_eq!(
            placement.place(two, Seen::Full(frame(300., 200., 640., 480.))),
            AppPosition {
                x: 300,
                y: 200,
                width: 640,
                height: 480,
                maximized: true,
            },
            "window 2 goes full screen from its normal frame"
        );

        let mut opened = Placement {
            seed: Some(frame(50., 60., 800., 500.)),
            ..Placement::default()
        };
        assert_eq!(
            opened.place(one, Seen::Zoomed(screen)),
            AppPosition {
                x: 50,
                y: 60,
                width: 800,
                height: 500,
                maximized: true,
            },
            "a window opened zoomed"
        );
    }

    /// A store of Zed's state for this test alone. Without one every test app shares one
    /// (`AppDatabase::global`'s fallback), and any test's window records its bounds as Zed's
    /// first-window bounds (`Workspace::save_window_bounds`), which a window of another test
    /// reads and writes back, so AppPosition's record could be overwritten between its write
    /// and the window that reads it.
    fn own_store(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
    }

    /// `Notepad_plus_Window.cpp:129-153`: the first window opens at AppPosition's frame;
    /// `Notepad_plus.cpp:995-1003`: the exit write takes the frame the window last had. Both are
    /// the outer frame, `rcNormalPosition`: the content opens a title bar shorter, and the write
    /// adds the title bar back, so an unchanged window writes AppPosition's own numbers.
    #[gpui::test]
    async fn the_first_window_opens_at_app_position_and_quit_writes_it(cx: &mut TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        own_store(cx);
        let saved = AppPosition {
            x: 50,
            y: 60,
            width: 800,
            height: 500,
            maximized: false,
        };
        cx.update(|cx| {
            saved.write(&mut cx.global_mut::<Preferences>().config);
            super::init(None, cx);
        });
        cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
            .await
            .expect("window");
        cx.run_until_parked();
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let bounds = window
            .update(cx, |_, window, _| window.bounds())
            .expect("window");
        assert_eq!(
            (bounds.origin.x, bounds.origin.y),
            (px(50.), px(60.)),
            "{bounds:?}"
        );
        let bar = super::title_bar();
        assert!(bar > 0, "a titled window has a title bar: {bar}");
        // The test platform's window is all content; macOS's frame is that and the title bar.
        assert_eq!(bounds.size, size(px(800.), px((500 - bar) as f32)));
        cx.update(super::before_quit);
        let written = cx.update(|cx| AppPosition::read(&cx.global::<Preferences>().config));
        assert_eq!(written, saved, "a round trip keeps the numbers");

        cx.simulate_window_resize(window.into(), size(px(640.), px(480.)));
        cx.run_until_parked();
        cx.update(super::before_quit);
        let written = cx.update(|cx| AppPosition::read(&cx.global::<Preferences>().config));
        assert_eq!(
            written,
            AppPosition {
                width: 640,
                height: 480 + bar,
                ..saved
            }
        );
    }

    /// `Notepad_plus_Window.cpp:129-131, 198-199`: `-x` and `-y` beat AppPosition, so the first
    /// window opens at that point with AppPosition's size, never maximized (`SW_SHOW`, not
    /// `SW_MAXIMIZE`); `Notepad_plus.cpp:995-1003`: quit writes that placement back.
    #[gpui::test]
    async fn x_and_y_beat_app_position_and_quit_writes_them(cx: &mut TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        own_store(cx);
        let saved = AppPosition {
            x: 50,
            y: 60,
            width: 800,
            height: 500,
            maximized: true,
        };
        cx.update(|cx| {
            saved.write(&mut cx.global_mut::<Preferences>().config);
            super::init(Some((30, 40)), cx);
        });
        cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
            .await
            .expect("window");
        cx.run_until_parked();
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let bounds = window
            .update(cx, |_, window, _| window.window_bounds())
            .expect("window");
        assert_eq!(
            bounds,
            gpui::WindowBounds::Windowed(gpui::Bounds::new(
                gpui::point(px(30.), px(40.)),
                size(px(800.), px((500 - super::title_bar()) as f32))
            ))
        );
        cx.update(super::before_quit);
        let written = cx.update(|cx| AppPosition::read(&cx.global::<Preferences>().config));
        assert_eq!(
            written,
            AppPosition {
                x: 30,
                y: 40,
                width: 800,
                height: 500,
                maximized: false,
            }
        );
    }

    /// Moving or resizing a window persists `AppPosition` to `config.xml` after the debounce
    /// window without waiting for quit, and `window_options` targets the saved display UUID.
    #[gpui::test]
    async fn resize_persists_app_position_after_debounce_and_resolves_display(
        cx: &mut TestAppContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        own_store(cx);
        let settings = tempfile::tempdir().expect("settings");
        let settings_dir = settings.path().canonicalize().expect("real settings");
        let root = safe_save::settings::Root::open(&settings_dir).expect("root");
        let display_uuid = cx.update(|cx| {
            cx.global_mut::<crate::themes::Themes>().root = Some(root);
            super::init(None, cx);
            cx.primary_display().and_then(|d| d.uuid().ok())
        });
        if let Some(uuid) = display_uuid {
            let resolved = cx.update(|cx| crate::window_options(Some(uuid), cx).display_id);
            assert!(resolved.is_some(), "saved display UUID must resolve");
        }
        cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
            .await
            .expect("window");
        cx.run_until_parked();
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        cx.simulate_window_resize(window.into(), size(px(720.), px(540.)));
        cx.executor()
            .advance_clock(super::SAVE_DEBOUNCE + std::time::Duration::from_millis(50));
        cx.run_until_parked();

        let bytes = std::fs::read(settings.path().join("config.xml")).expect("config.xml written");
        let parsed = npp_core::formats::config::Config::parse(&bytes).expect("valid config.xml");
        let persisted = AppPosition::read(&parsed);
        assert_eq!(persisted.width, 720);
        assert_eq!(persisted.height, 540 + super::title_bar());
    }
}
