//! `<GUIConfig name="AppPosition">` (VIEW-POS-1; `npp_core::app_position`): the first window
//! opens at its frame, maximized when `isMaximized`, kept on a screen
//! (`Notepad_plus_Window.cpp:129-153, 201`), and the exit write takes the front window's normal
//! frame back (`saveGUIParams`, `Notepad_plus.cpp:995-1003`).
//!
//! Zed opens a window without saved bounds of its own at the last bounds it recorded (its
//! `default_window_bounds` key). Tessera records AppPosition there once, before the first
//! window, so only that window takes it, as only Notepad++'s main window does; Zed records over
//! it as windows move, so later windows keep Zed's rule.

use gpui::{App, Bounds, Global, Pixels, Window, WindowBounds};
use npp_core::app_position::AppPosition;
use workspace::Workspace;

use crate::preferences::Preferences;

/// Zed's key for the bounds a window without its own opens at (`workspace::persistence`).
const DEFAULT_WINDOW_BOUNDS_KEY: &str = "default_window_bounds";

/// The front window's placement as it last stood: its normal frame and whether it was
/// maximized, kept after the window closes, as `GetWindowPlacement` reads the hidden window's.
#[derive(Default)]
struct Placement(Option<AppPosition>);

impl Global for Placement {}

/// Before the first window: AppPosition becomes the bounds it opens at, and every workspace
/// window's frame is followed for the exit write.
pub(crate) fn init(cx: &mut App) {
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
    let Some(json) = first_window_bounds(cx) else {
        return;
    };
    let kvp = db::kvp::KeyValueStore::global(cx);
    let written = cx
        .foreground_executor()
        .block_on(kvp.write_kvp(DEFAULT_WINDOW_BOUNDS_KEY.to_string(), json));
    if let Err(error) = written {
        log::error!("AppPosition: {error:#}");
    }
}

/// Zed's record of AppPosition kept on the primary display, where a Tessera window opens: the
/// display's id and the frame, `Maximized` when `isMaximized` (GPUI zooms such a window).
fn first_window_bounds(cx: &App) -> Option<String> {
    let preferences = cx.try_global::<Preferences>()?;
    let display = cx.primary_display();
    let screens: Vec<[i32; 4]> = display
        .iter()
        .map(|display| {
            let area = display.visible_bounds();
            [area.left(), area.top(), area.right(), area.bottom()].map(|at| at.as_f32() as i32)
        })
        .collect();
    let position = AppPosition::read(&preferences.config).on_screen(&screens);
    let uuid = display
        .and_then(|display| display.uuid().ok())
        .unwrap_or_default();
    let frame = serde_json::json!({
        "x": position.x,
        "y": position.y,
        "width": position.width,
        "height": position.height,
    });
    let kind = if position.maximized {
        "Maximized"
    } else {
        "Windowed"
    };
    Some(serde_json::json!([uuid.to_string(), { kind: frame }]).to_string())
}

fn record(window: &Window, cx: &mut App) {
    let previous = cx
        .try_global::<Placement>()
        .and_then(|placement| placement.0);
    let (frame, maximized) = match window.window_bounds() {
        WindowBounds::Fullscreen(frame) | WindowBounds::Maximized(frame) => (frame, true),
        WindowBounds::Windowed(frame) if window.is_maximized() => (
            // A zoomed window's own frame is the screen's; its normal frame is the last one.
            previous.map_or(frame, |previous| bounds_of(previous)),
            true,
        ),
        WindowBounds::Windowed(frame) => (frame, false),
    };
    cx.set_global(Placement(Some(AppPosition {
        x: frame.origin.x.as_f32() as i32,
        y: frame.origin.y.as_f32() as i32,
        width: frame.size.width.as_f32() as i32,
        height: frame.size.height.as_f32() as i32,
        maximized,
    })));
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

/// Before the exit write (`NppBigSwitch.cpp:3019-3021`, `saveGUIParams`): the front window's
/// placement, when a window stood this run.
pub(crate) fn before_quit(cx: &mut App) {
    let Some(position) = cx
        .try_global::<Placement>()
        .and_then(|placement| placement.0)
    else {
        return;
    };
    if let Some(preferences) = cx.try_global::<Preferences>()
        && AppPosition::read(&preferences.config) != position
    {
        position.write(&mut cx.global_mut::<Preferences>().config);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, px, size};
    use npp_core::app_position::AppPosition;

    use crate::preferences::Preferences;

    /// `Notepad_plus_Window.cpp:129-153`: the first window opens at AppPosition's frame;
    /// `Notepad_plus.cpp:995-1003`: the exit write takes the frame the window last had.
    #[gpui::test]
    async fn the_first_window_opens_at_app_position_and_quit_writes_it(cx: &mut TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let saved = AppPosition {
            x: 50,
            y: 60,
            width: 800,
            height: 500,
            maximized: false,
        };
        cx.update(|cx| {
            saved.write(&mut cx.global_mut::<Preferences>().config);
            super::init(cx);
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
        assert_eq!(bounds.size, size(px(800.), px(500.)));

        cx.simulate_window_resize(window.into(), size(px(640.), px(480.)));
        cx.run_until_parked();
        cx.update(super::before_quit);
        let written = cx.update(|cx| AppPosition::read(&cx.global::<Preferences>().config));
        assert_eq!(
            written,
            AppPosition {
                width: 640,
                height: 480,
                ..saved
            }
        );
    }
}
