# AppPosition debounce and quit write: `AppPosition.tla`

## Promise

`app_position.rs` header (:1-15) and :28-30: AppPosition is the front window's normal frame
(`rcNormalPosition`, with `isMaximized`), as `GetWindowPlacement` reads it (Notepad++
`Notepad_plus.cpp:995-1003`). It is flushed to config.xml 500 ms after the last move or resize,
"so a crash or force-quit does not lose the window's location and dimensions", and written again
at quit.

## State

| Variable | Code |
|---|---|
| `normal[w]`, `zoomed[w]` | a window's unzoomed frame; `Window::is_maximized` (NSWindow zoomed) |
| `pos`, `owner` | `Placement.position` (the last record, any window's) and which window made it |
| `task` | `Placement.save_task` (the debounce `Task`): "none" / "pending" |
| `prefs`, `disk` | `Preferences.config`'s AppPosition in memory; config.xml |
| `lastOwn` | the fix only: each window's own last normal frame |
| `moves`, `quit` | bound; quit happened |

## Transitions

| Action | Rust | file:line |
|---|---|---|
| Init | `init`: `Placement::default()` (never seeded from config.xml) :47; the first window opens at AppPosition, zoomed when `isMaximized` (:134-139); `observe_new` records it at once | app_position.rs:45-71, :49-50 |
| `Record` | `record`: zoomed `Windowed(frame)` → **the previous record's frame** (:153-157); else the outer frame (:160-164); changed → a new `SAVE_DEBOUNCE` task replaces the old (:180-193); unchanged → the pending task kept (:194-195) | app_position.rs:142-204 |
| `Move`, `ToggleZoom` | `observe_window_bounds` → `record` (on the active window) | app_position.rs:51-52 |
| `Activate` | `observe_window_activation` → `record` | app_position.rs:53-57 |
| `Flush` | the task's timer: `flush_to_preferences` reads the **current** `Placement.position`, and saves when it changed | app_position.rs:186-193, :282-296, preferences.rs:199-207 |
| `Quit` | `on_app_quit`: `before_quit` drops the task and flushes, then `save` | preferences.rs:189-195, app_position.rs:300-312 |

Zed never reports `WindowBounds::Maximized` on macOS. A zoomed window comes back as `Windowed`
with the screen frame (gpui_macos window.rs:965-973 at the pinned Zed), so the zoom arm is :153.
Fullscreen returns its restore bounds and is right.

## Abstracted, and why

- Frames are two symbols (`a`, `b`), plus `screen` for a zoomed window's own frame. Points,
  title bar and on-screen fitting are pure functions with their own tests.
- Time: the 500 ms timer becomes a fair `Flush`. A record that arrives before it fires replaces
  or keeps the task in the same step, which is what the GPUI foreground executor does.
- `launch_flags::hidden` (:143) and the missing-settings-root branch (:180-185) are not modeled.
  Without a root nothing is ever saved.
- The display UUID (:173-178) is not modeled. It is a separate `UserDefaults` write.
- **Not modeled:** a crash itself. `NoLostRecord` states the crash promise as "with no task
  pending, config.xml holds the last record".

## Commands and results

```
everystate -workers auto -json -config <cfg> AppPosition.tla      # everystate 0.4.12
```

| cfg | Checks | Expected | Exit | generated / distinct | depth / trace |
|---|---|---|---|---|---|
| AppPosition.cfg (2 windows, 4 moves) | TypeOK NoLostRecord QuitWritesFront, FlushHappens | 0 | 0 | 2680 / 856 | 10 |
| AppPositionZoom.cfg (finding APPPOS-ZOOM, switching windows) | ZoomKeepsOwnNormal | 12 | 12 | 146 / 109 | trace 4 |
| AppPositionOpenZoomed.cfg (APPPOS-ZOOM, opened maximized) | ZoomKeepsOwnNormal | 12 | 12 (at Init) | 1 / 1 | trace 1 |
| AppPositionFixed.cfg (per-window normal frame, opened zoomed) | all | 0 | 0 | 2214 / 700 | 8 |
| AppPositionDropTask.cfg (negative: an unchanged record drops the task) | NoLostRecord | 12 | 12 | 54 / 43 | trace 3 |

APPPOS-ZOOM trace (AppPositionZoom):

1. Window 1 is at `a` and window 2 at `b`. Window 1 zooms, and the record is `a`, maximized.
2. Window 2 activates, and the record is `b`.
3. Window 1 activates again. It is still zoomed, so `record` takes the previous record's frame,
   `b`, and AppPosition becomes `b`, maximized.
