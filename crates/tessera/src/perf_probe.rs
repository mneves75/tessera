//! The lag probe, built only with the `perf-probe` feature (docs/specs/perf-hillclimb/spec.md,
//! "Round 2 harness"). With `TESSERA_PERF_SCRIPT` set, once the first document window shows its
//! file and the highlighter has gone idle, it replays the script's keystrokes and scroll events on
//! the main thread, one event per presented frame, writes one JSON object to `TESSERA_PERF_OUT`
//! and ends the process without saving or asking anything.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

use editor::{
    Editor, MultiBufferOffset, SelectionEffects,
    actions::{MoveToBeginning, MoveToEnd},
    scroll::Autoscroll,
};
use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, AsyncApp, Entity, Focusable as _, Keystroke, Modifiers, PlatformInput,
    Point, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, Window, point, px,
};
use serde::Deserialize;
use serde_json::{Value, json};
use workspace::MultiWorkspace;

/// How long the first document window may take to be ready before the probe gives up.
const READY_TIMEOUT: Duration = Duration::from_secs(150);
const READY_POLL: Duration = Duration::from_millis(50);

#[derive(Deserialize)]
struct Script {
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Step {
    Text {
        #[serde(rename = "type")]
        _kind: TextKind,
        text: String,
        count: usize,
    },
    Scroll {
        scroll: ScrollUnit,
        delta: f32,
        count: usize,
    },
    Wait {
        wait_ms: u64,
    },
    Goto {
        goto: Goto,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum TextKind {
    Text,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ScrollUnit {
    Lines,
    Pages,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Goto {
    End,
    Start,
    Middle,
}

/// Starts the probe when `TESSERA_PERF_SCRIPT` names a script; does nothing otherwise.
pub(crate) fn start(started: Instant, cx: &mut App) {
    let Some(script) = std::env::var_os("TESSERA_PERF_SCRIPT").map(PathBuf::from) else {
        return;
    };
    let Some(out) = std::env::var_os("TESSERA_PERF_OUT").map(PathBuf::from) else {
        eprintln!("perf probe: TESSERA_PERF_SCRIPT is set without TESSERA_PERF_OUT");
        std::process::exit(2);
    };
    cx.spawn(async move |cx| {
        let report = match run(&script, started, cx).await {
            Ok(report) => report,
            Err(error) => json!({ "error": format!("{error:#}") }),
        };
        let failed = report.get("error").is_some();
        if let Err(error) = std::fs::write(&out, format!("{report}\n")) {
            eprintln!("perf probe: writing {}: {error}", out.display());
            std::process::exit(2);
        }
        // A throwaway data folder: no save, no quit questions.
        std::process::exit(i32::from(failed));
    })
    .detach();
}

/// The busy wait at the start of each `BufferEdited` the highlighter handles, from
/// `TESSERA_PERF_INJECT_US`: active only during a scripted probe run (`TESSERA_PERF_SCRIPT` set).
pub(crate) fn inject_delay() {
    static DELAY: OnceLock<Option<Duration>> = OnceLock::new();
    let delay = DELAY.get_or_init(|| {
        std::env::var_os("TESSERA_PERF_SCRIPT")?;
        std::env::var("TESSERA_PERF_INJECT_US")
            .ok()
            .and_then(|us| us.parse().ok())
            .map(Duration::from_micros)
    });
    if let Some(delay) = *delay {
        let until = Instant::now() + delay;
        while Instant::now() < until {
            std::hint::spin_loop();
        }
    }
}

async fn run(script: &Path, started: Instant, cx: &mut AsyncApp) -> anyhow::Result<Value> {
    let script: Script = serde_json::from_slice(&std::fs::read(script)?)?;
    let (window, editor) = wait_until_ready(cx).await?;
    let ready_ms = started.elapsed().as_secs_f64() * 1e3;
    let window_active = window.update(cx, |_, window, cx| {
        let focus = editor.focus_handle(cx);
        if !focus.is_focused(window) {
            window.focus(&focus, cx);
        }
        window.is_window_active()
    })?;
    // One presented frame first, so the focus and the last paint are on screen.
    closed_loop(cx, window, 1, |_, _, _| {}).await?;
    let mut steps = Vec::new();
    for step in script.steps {
        steps.push(run_step(step, window, &editor, cx).await?);
    }
    Ok(json!({
        "binary": std::env::current_exe().ok(),
        "inject_us": std::env::var("TESSERA_PERF_INJECT_US").ok(),
        "ready_ms": ready_ms,
        "window_active": window_active,
        "steps": steps,
    }))
}

/// The first document window, once its active editor shows a file and that editor's paint is
/// settled.
async fn wait_until_ready(cx: &mut AsyncApp) -> anyhow::Result<(AnyWindowHandle, Entity<Editor>)> {
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        if let Some(ready) = cx.update(ready) {
            return Ok(ready);
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "no ready document window in {READY_TIMEOUT:?}"
        );
        cx.background_executor().timer(READY_POLL).await;
    }
}

fn ready(cx: &mut App) -> Option<(AnyWindowHandle, Entity<Editor>)> {
    let window = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<MultiWorkspace>())?;
    let editor = window
        .read(cx)
        .ok()?
        .workspace()
        .read(cx)
        .active_item_as::<Editor>(cx)?;
    let shown = editor.read(cx).mode().is_full()
        && editor.read(cx).last_bounds().is_some()
        && editor
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .is_some_and(|buffer| buffer.read(cx).file().is_some());
    (shown && crate::highlight::settled(editor.entity_id(), cx)).then(|| (window.into(), editor))
}

async fn run_step(
    step: Step,
    window: AnyWindowHandle,
    editor: &Entity<Editor>,
    cx: &mut AsyncApp,
) -> anyhow::Result<Value> {
    let before = Measure::take(window, cx)?;
    let (kind, events) = match step {
        Step::Text { text, count, .. } => {
            let keys: Vec<Keystroke> = text.chars().map(keystroke).collect();
            anyhow::ensure!(!keys.is_empty(), "a text step needs text");
            let events = closed_loop(cx, window, count, |i, window, cx| {
                window.dispatch_keystroke(keys[i % keys.len()].clone(), cx);
            })
            .await?;
            ("text", Some(events))
        }
        Step::Scroll {
            scroll,
            delta,
            count,
        } => {
            let (position, pixels) =
                window.update(cx, |_, _, cx| scroll_geometry(editor, scroll, cx))?;
            let pixels = pixels.ok_or_else(|| anyhow::anyhow!("the editor is not laid out"))?;
            let event = ScrollEvent {
                position,
                // Toward the end for a positive delta; pixels, so no acceleration applies.
                delta: ScrollDelta::Pixels(point(px(0.), px(-delta * pixels))),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            };
            let events = closed_loop(cx, window, count, |_, window, cx| {
                window.dispatch_event(PlatformInput::Scroll(event.clone()), cx);
            })
            .await?;
            let kind = match scroll {
                ScrollUnit::Lines => "scroll-lines",
                ScrollUnit::Pages => "scroll-pages",
            };
            (kind, Some(events))
        }
        Step::Wait { wait_ms } => {
            cx.background_executor()
                .timer(Duration::from_millis(wait_ms))
                .await;
            ("wait", None)
        }
        Step::Goto { goto } => {
            window.update(cx, |_, window, cx| move_caret(editor, goto, window, cx))?;
            // The caret's frame, so the next step starts from a drawn screen.
            closed_loop(cx, window, 1, |_, _, _| {}).await?;
            ("goto", None)
        }
    };
    let after = Measure::take(window, cx)?;
    let mut record = after.since(before);
    record["kind"] = json!(kind);
    record["buffer_len"] =
        json!(window.update(cx, |_, _, cx| editor.read(cx).buffer().read(cx).len(cx).0)?);
    if let Some(mut events) = events {
        let count = events.dispatch.len().max(1) as f64;
        record["count"] = json!(events.dispatch.len());
        record["no_frame_count"] = json!(events.no_frame_count);
        record["dispatch_us"] = spread_us(&mut events.dispatch);
        record["to_frame_us"] = spread_us(&mut events.to_frame);
        record["instructions_m_per_event"] =
            json!(record["instructions_m"].as_f64().map(|m| m / count));
        record["cpu_ms_per_event"] = json!(record["cpu_ms"].as_f64().map(|ms| ms / count));
    }
    Ok(record)
}

fn keystroke(c: char) -> Keystroke {
    let (key, shift) = match c {
        '\n' => ("enter".to_string(), false),
        ' ' => ("space".to_string(), false),
        '\t' => ("tab".to_string(), false),
        c if c.is_ascii_uppercase() => (c.to_ascii_lowercase().to_string(), true),
        c => (c.to_string(), false),
    };
    Keystroke {
        modifiers: Modifiers {
            shift,
            ..Modifiers::default()
        },
        key,
        // `dispatch_keystroke` fills it in as macOS would (`with_simulated_ime`).
        key_char: None,
    }
}

/// The editor's centre, and how many pixels one line or one page is.
fn scroll_geometry(
    editor: &Entity<Editor>,
    unit: ScrollUnit,
    cx: &App,
) -> (Point<gpui::Pixels>, Option<f32>) {
    let editor = editor.read(cx);
    let (Some(bounds), Some(lines)) = (editor.last_bounds(), editor.visible_line_count()) else {
        return (Point::default(), None);
    };
    let line = f32::from(bounds.size.height) / lines as f32;
    let pixels = match unit {
        ScrollUnit::Lines => line,
        ScrollUnit::Pages => line * lines.floor() as f32,
    };
    (bounds.center(), Some(pixels))
}

/// Moves the caret through the editor's own commands: Ctrl+Home and Ctrl+End, and Go To Line's
/// centred jump for the middle line.
fn move_caret(editor: &Entity<Editor>, goto: Goto, window: &mut Window, cx: &mut App) {
    match goto {
        Goto::Start => window.dispatch_action(Box::new(MoveToBeginning), cx),
        Goto::End => window.dispatch_action(Box::new(MoveToEnd), cx),
        Goto::Middle => editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let row = snapshot.max_point().row / 2;
            let at: MultiBufferOffset = snapshot.point_to_offset(text::Point::new(row, 0));
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::center()),
                window,
                cx,
                |selections| selections.select_ranges([at..at]),
            );
        }),
    }
}

struct Events {
    /// Each `dispatch_*` call with the effects it flushed: every subscriber's synchronous work.
    dispatch: Vec<Duration>,
    /// From just before each dispatch until a frame was actually drawn and presented.
    to_frame: Vec<Duration>,
    /// Events whose next-frame callback ran without GPUI recording a new drawn frame.
    no_frame_count: usize,
}

/// Sends `count` events closed loop: each after the previous one's frame was presented.
async fn closed_loop(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    count: usize,
    mut send: impl FnMut(usize, &mut Window, &mut App),
) -> anyhow::Result<Events> {
    let mut events = Events {
        dispatch: Vec::with_capacity(count),
        to_frame: Vec::with_capacity(count),
        no_frame_count: 0,
    };
    for i in 0..count {
        let (presented_tx, presented) = oneshot::channel();
        let sent = Instant::now();
        // The update flushes its effects before it returns, so subscribers run inside it.
        let draws_before = window.update(cx, |_, window, cx| {
            let before = window
                .frame_duration_snapshot()
                .draw_duration_histogram
                .len();
            send(i, window, cx);
            // Next-frame callbacks run inside the frame request, before that frame's draw and
            // present (`window.rs` `on_request_frame`); a task spawned there first runs after it.
            window.on_next_frame(move |_, cx| {
                cx.spawn(async move |_| presented_tx.send(Instant::now()).ok())
                    .detach();
            });
            before
        })?;
        events.dispatch.push(sent.elapsed());
        let presented = presented.await?;
        let draws_after = window.update(cx, |_, window, _| {
            window
                .frame_duration_snapshot()
                .draw_duration_histogram
                .len()
        })?;
        if draws_after > draws_before {
            events
                .to_frame
                .push(presented.saturating_duration_since(sent));
        } else {
            events.no_frame_count += 1;
        }
    }
    Ok(events)
}

/// nearest-rank p50, p95, p99 and max, in µs.
fn spread_us(samples: &mut [Duration]) -> Value {
    if samples.is_empty() {
        return Value::Null;
    }
    samples.sort_unstable();
    let n = samples.len();
    let at = |q: f64| {
        let rank = ((q * n as f64).ceil() as usize).clamp(1, n);
        samples[rank - 1].as_secs_f64() * 1e6
    };
    json!({ "p50": at(0.5), "p95": at(0.95), "p99": at(0.99), "max": at(1.0) })
}

/// The samples a GPUI histogram (nanoseconds) gained between two snapshots, as p50, p95, p99, max
/// and count in µs. A macro because GPUI does not export the histogram's type.
macro_rules! gained_us {
    ($after:expr, $before:expr) => {{
        let mut gained = $after;
        // A window's histograms only grow, so the earlier snapshot is part of the later one.
        match gained.subtract(&$before) {
            Ok(()) => {
                let us = |ns: u64| ns as f64 / 1e3;
                json!({
                    "p50": us(gained.value_at_quantile(0.5)),
                    "p95": us(gained.value_at_quantile(0.95)),
                    "p99": us(gained.value_at_quantile(0.99)),
                    "max": us(gained.max()),
                    "count": gained.len(),
                })
            }
            Err(error) => json!({ "error": format!("{error:?}") }),
        }
    }};
}

/// The process counters and the window's GPUI histograms at one moment.
struct Measure {
    at: Instant,
    usage: Option<Usage>,
    latency: gpui::InputLatencySnapshot,
    frames: gpui::FrameDurationSnapshot,
}

impl Measure {
    fn take(window: AnyWindowHandle, cx: &mut AsyncApp) -> anyhow::Result<Self> {
        let (latency, frames) = window.update(cx, |_, window, _| {
            (
                window.input_latency_snapshot(),
                window.frame_duration_snapshot(),
            )
        })?;
        Ok(Self {
            at: Instant::now(),
            usage: Usage::now(),
            latency,
            frames,
        })
    }

    fn since(self, before: Self) -> Value {
        let (instructions_m, cpu_ms) = match (self.usage, before.usage) {
            (Some(after), Some(before)) => (
                Some(after.instructions.saturating_sub(before.instructions) as f64 / 1e6),
                Some(ticks_to_ms(
                    after.cpu_ticks.saturating_sub(before.cpu_ticks),
                )),
            ),
            _ => (None, None),
        };
        json!({
            "wall_ms": self.at.saturating_duration_since(before.at).as_secs_f64() * 1e3,
            "instructions_m": instructions_m,
            "cpu_ms": cpu_ms,
            "gpui_input_latency_us": gained_us!(self.latency.latency_histogram, before.latency.latency_histogram),
            "gpui_draw_us": gained_us!(self.frames.draw_duration_histogram, before.frames.draw_duration_histogram),
            "gpui_dirty_to_present_us": gained_us!(
                self.frames.dirty_to_present_histogram,
                before.frames.dirty_to_present_histogram
            ),
        })
    }
}

/// This process's retired instructions and CPU time, from `proc_pid_rusage`.
struct Usage {
    instructions: u64,
    /// User plus system time, in Mach absolute-time ticks.
    cpu_ticks: u64,
}

impl Usage {
    fn now() -> Option<Self> {
        // SAFETY: `rusage_info_v4` holds only integers, for which all zeroes is a valid value.
        let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
        // SAFETY: the RUSAGE_INFO_V4 flavor writes one `rusage_info_v4`, which `info` is, and the
        // pid is this process's own.
        let status = unsafe {
            libc::proc_pid_rusage(
                std::process::id() as libc::c_int,
                libc::RUSAGE_INFO_V4,
                (&raw mut info).cast::<libc::rusage_info_t>(),
            )
        };
        (status == 0).then_some(Self {
            instructions: info.ri_instructions,
            cpu_ticks: info.ri_user_time + info.ri_system_time,
        })
    }
}

#[expect(
    deprecated,
    reason = "libc points to the mach2 crate, which Tessera does not link"
)]
fn ticks_to_ms(ticks: u64) -> f64 {
    let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
    // SAFETY: `mach_timebase_info` only fills the struct it is given.
    let status = unsafe { libc::mach_timebase_info(&mut base) };
    if status != 0 || base.denom == 0 {
        return f64::NAN;
    }
    ticks as f64 * f64::from(base.numer) / f64::from(base.denom) / 1e6
}
