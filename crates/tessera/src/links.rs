//! Clickable links (03-editing, EDIT-URL-1): Notepad++'s URL indicator and its double click
//! (`Notepad_plus::addHotSpot`, `Notepad_plus.cpp:3700-3790`; `SCN_DOUBLECLICK`,
//! `NppNotification.cpp:376-430`) over `npp_core::url`, with config.xml's `URL` and
//! `uriCustomizedSchemes`. Zed's own finder is off ([`NoUrlFinder`]), so Cmd-click, a force click
//! and Open URL take no link; only a plain double click opens one, and only a web, file transfer
//! or mail link opens without a question (CFG-DEV-8).

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use editor::display_map::{DisplayRow, HighlightKey};
use editor::hover_links::{DoubleClickHook, NoUrlFinder};
use editor::{DisplayPoint, Editor, EditorEvent, MultiBufferOffset};
use gpui::{
    App, Context, EntityId, Global, HighlightStyle, PromptLevel, UnderlineStyle, Window, px,
};
use npp_core::url::{self, UrlMode};
use text::{Bias, BufferSnapshot, Point};

/// The underline's layer: above the 256 keys the lexer styles own (`highlight.rs` clears only
/// those), numbered after `URL_INDIC` (8).
pub(crate) const URL_KEY: HighlightKey = HighlightKey::ConsoleAnsiHighlight(0x1_0008);

/// The rows marked past the last one shown when the editor has not been laid out yet.
const UNLAID_ROWS: f64 = 100.;

/// The columns assumed when the editor has not been laid out yet.
const UNLAID_COLS: f64 = 200.;

/// Lines longer than this are scanned only around the viewport's visible columns.
const LONG_LINE_BYTES: usize = 64 * 1024;

/// Extra bytes scanned on each side of the viewport on a line longer than [`LONG_LINE_BYTES`].
const LONG_LINE_PAD: usize = 2 * 1024;

#[derive(Clone)]
struct CachedMark {
    buffer: EntityId,
    snapshot: BufferSnapshot,
    ranges: Vec<(std::ops::Range<usize>, usize)>,
    underlined: bool,
    clickable: bool,
    schemes: String,
}

#[derive(Default)]
struct Marked(HashMap<EntityId, CachedMark>);

impl Global for Marked {}

pub fn init(cx: &mut App) {
    cx.set_global(NoUrlFinder);
    cx.set_global(DoubleClickHook(Arc::new(double_click)));
    cx.observe_new(|editor: &mut Editor, window, cx| {
        if !editor.mode().is_full() {
            return;
        }
        let Some(window) = window else { return };
        // `addHotSpot` runs after an edit and a vertical scroll (`NppNotification.cpp:447-452`,
        // `:596-603`).
        cx.subscribe_in(&cx.entity(), window, |editor, _, event, window, cx| {
            if matches!(
                event,
                EditorEvent::BufferEdited | EditorEvent::ScrollPositionChanged { .. }
            ) {
                mark(editor, window, cx);
            }
        })
        .detach();
        crate::highlight::repaint_on_layout(window, cx, |editor, window, cx| {
            editor.update(cx, |editor, cx| mark(editor, window, cx));
        });
        let editor_id = cx.entity_id();
        cx.on_release(move |_, cx| {
            if cx.has_global::<Marked>() {
                cx.global_mut::<Marked>().0.remove(&editor_id);
            }
        })
        .detach();
        mark(editor, window, cx);
    })
    .detach();
}

/// config.xml's `URL` and `uriCustomizedSchemes`, or the defaults without preferences.
fn settings(cx: &App) -> (UrlMode, String) {
    let config = cx
        .try_global::<crate::preferences::Preferences>()
        .map(|preferences| &preferences.config);
    let mode = UrlMode::from_config(config.and_then(|config| config.value("URL", None)));
    let schemes = config
        .and_then(|config| config.value("uriCustomizedSchemes", None))
        .unwrap_or(npp_core::formats::config::DEFAULT_URI_SCHEMES)
        .to_owned();
    (mode, schemes)
}

#[cfg(test)]
thread_local! {
    static SCAN_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SCANNED_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn clear_disabled_mark(
    editor: &mut Editor,
    underlined: bool,
    clickable: bool,
    schemes: String,
    cx: &mut Context<Editor>,
) {
    let editor_id = cx.entity_id();
    let already_off = cx
        .try_global::<Marked>()
        .and_then(|marked| marked.0.get(&editor_id))
        .is_some_and(|cached| !cached.underlined || !cached.clickable);
    if already_off {
        return;
    }
    editor.clear_highlights(URL_KEY, cx);
    if let Some(buffer) = editor.buffer().read(cx).as_singleton() {
        let snapshot = buffer.read(cx).text_snapshot();
        let id = buffer.entity_id();
        cx.default_global::<Marked>().0.insert(
            editor_id,
            CachedMark {
                buffer: id,
                snapshot,
                ranges: Vec::new(),
                underlined,
                clickable,
                schemes,
            },
        );
    }
}

#[derive(Clone, Copy)]
struct ViewportWindow {
    first_drow: u32,
    last_vis_drow: u32,
    left_col: u32,
    right_col: u32,
    window_bytes: usize,
}

fn long_line_scan_ranges(
    display: &editor::display_map::DisplaySnapshot,
    buffer: &editor::MultiBufferSnapshot,
    row: u32,
    line_start: usize,
    line_end: usize,
    viewport: ViewportWindow,
    scan_ranges: &mut Vec<(std::ops::Range<usize>, usize)>,
) {
    // The pieces of this row each display row shows between its fold placeholders, each
    // within one window of the screen edge or placeholder it starts at, or of the edge it
    // ends at: never the folded bytes between two pieces.
    let mut pieces: Vec<(usize, usize)> = Vec::new();
    for drow in viewport.first_drow..=viewport.last_vis_drow {
        let at = |col| {
            let point = DisplayPoint::new(DisplayRow(drow), col);
            display.clip_point(point, Bias::Left).to_point(display)
        };
        let (p0, p1) = (at(viewport.left_col), at(viewport.right_col));
        for segment in crate::highlight::visible_segments(display, p0..p1) {
            if segment.start.row != row {
                continue;
            }
            let (s, e) = (
                buffer.point_to_offset(segment.start).0,
                buffer.point_to_offset(segment.end).0,
            );
            pieces.push(if segment.end == p1 {
                (s.max(e.saturating_sub(viewport.window_bytes)), e)
            } else {
                (s, e.min(s + viewport.window_bytes))
            });
        }
    }
    if pieces.is_empty() {
        pieces.push((line_start, line_start));
    }
    pieces.sort_unstable();
    let mut slices: Vec<(usize, usize)> = Vec::new();
    for (vis_start, vis_end) in pieces {
        let slice_start = buffer
            .clip_offset(
                MultiBufferOffset(vis_start.saturating_sub(LONG_LINE_PAD).max(line_start)),
                Bias::Left,
            )
            .0;
        let slice_end = buffer
            .clip_offset(
                MultiBufferOffset(vis_end.saturating_add(LONG_LINE_PAD).min(line_end)),
                Bias::Right,
            )
            .0;
        match slices.last_mut() {
            Some(last) if slice_start <= last.1 => last.1 = last.1.max(slice_end),
            _ => slices.push((slice_start, slice_end)),
        }
    }
    for (slice_start, slice_end) in slices {
        // One character before a mid-line `slice_start` keeps delimiter checks exact.
        let probe_start = if slice_start > line_start {
            buffer
                .clip_offset(MultiBufferOffset(slice_start - 1), Bias::Left)
                .0
        } else {
            slice_start
        };
        if probe_start < slice_end {
            scan_ranges.push((probe_start..slice_end, slice_start));
        }
    }
}

fn collect_scan_ranges(
    editor: &Editor,
    cx: &mut Context<Editor>,
) -> (
    editor::display_map::DisplaySnapshot,
    Vec<(std::ops::Range<usize>, usize)>,
) {
    let scroll = editor.scroll_position(cx);
    let top = scroll.y.max(0.);
    let rows = editor.visible_line_count().unwrap_or(UNLAID_ROWS);
    let cols = editor.visible_column_count().unwrap_or(UNLAID_COLS);
    let left_col = scroll.x.max(0.).floor() as u32;
    let right_col = (scroll.x.max(0.) + cols).ceil() as u32;
    let display = editor.display_snapshot(cx);
    let last_drow = display.max_point().row().0;
    let first_drow = (top.floor() as u32).min(last_drow);
    let last_vis_drow = ((top + rows).ceil() as u32).min(last_drow);
    let shown = crate::highlight::shown_rows(&display, first_drow, last_vis_drow - first_drow);
    let buffer = display.buffer_snapshot();
    // The most bytes one display row's columns can show: a character is at most 4 bytes.
    let viewport = ViewportWindow {
        first_drow,
        last_vis_drow,
        left_col,
        right_col,
        window_bytes: (right_col.saturating_sub(left_col) as usize + 1) * 4,
    };

    // Build `(scan_range, min_match_offset)` pieces: consecutive normal lines coalesce; lines
    // longer than 64 KiB scan only the viewport columns plus 2 KiB each side.
    let mut scan_ranges: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
    let mut normal_span: Option<std::ops::Range<usize>> = None;
    let flush_normal = |normal: &mut Option<std::ops::Range<usize>>,
                        out: &mut Vec<(std::ops::Range<usize>, usize)>| {
        if let Some(span) = normal.take() {
            out.push((span.clone(), span.start));
        }
    };
    for rows in &shown {
        flush_normal(&mut normal_span, &mut scan_ranges);
        for row in rows.clone() {
            let line_start = buffer.point_to_offset(Point::new(row, 0)).0;
            let line_end = buffer
                .point_to_offset(buffer.clip_point(Point::new(row, u32::MAX), Bias::Left))
                .0;
            if line_end - line_start <= LONG_LINE_BYTES {
                match normal_span.as_mut() {
                    Some(span) => span.end = line_end,
                    None => normal_span = Some(line_start..line_end),
                }
                continue;
            }
            flush_normal(&mut normal_span, &mut scan_ranges);
            long_line_scan_ranges(
                &display,
                buffer,
                row,
                line_start,
                line_end,
                viewport,
                &mut scan_ranges,
            );
        }
    }
    flush_normal(&mut normal_span, &mut scan_ranges);
    (display, scan_ranges)
}

/// `addHotSpot` (`Notepad_plus.cpp:3696-3778`): the links of the rows shown, from the start of
/// the first to the end of the last (`getVisibleStartAndEndPosition`,
/// `ScintillaEditView.cpp:2798-2810`), underlined unless the mode hides the mark.
/// Cached per buffer version and visible scan range; the rows a fold hides are not scanned, and
/// lines over 64 KiB scan only the viewport's columns plus 2 KiB each side.
fn mark(editor: &mut Editor, _window: &mut Window, cx: &mut Context<Editor>) {
    let (mode, schemes) = settings(cx);
    let underlined = mode.underlined();
    let clickable = clickable(editor, cx);
    let editor_id = cx.entity_id();
    if !underlined || !clickable {
        clear_disabled_mark(editor, underlined, clickable, schemes, cx);
        return;
    }

    let (display, scan_ranges) = collect_scan_ranges(editor, cx);
    let buffer = display.buffer_snapshot();
    let singleton = editor.buffer().read(cx).as_singleton().map(|b| {
        let snap = b.read(cx).text_snapshot();
        (b.entity_id(), snap)
    });
    if let Some((buf_id, ref snapshot)) = singleton {
        let hit = cx
            .try_global::<Marked>()
            .and_then(|marked| marked.0.get(&editor_id))
            .is_some_and(|cached| {
                cached.buffer == buf_id
                    && cached.snapshot.version() == snapshot.version()
                    && cached.underlined == underlined
                    && cached.clickable == clickable
                    && cached.schemes == schemes
                    && cached.ranges == scan_ranges
            });
        if hit {
            return;
        }
    }

    editor.clear_highlights(URL_KEY, cx);
    let mut ranges = Vec::new();
    for (scan, min_start) in &scan_ranges {
        let text: String = buffer
            .text_for_range(MultiBufferOffset(scan.start)..MultiBufferOffset(scan.end))
            .collect();
        #[cfg(test)]
        {
            SCAN_CALLS.with(|c| c.set(c.get() + 1));
            SCANNED_BYTES.with(|b| b.set(b.get() + text.len()));
        }
        for range in url::find(&text, &schemes) {
            let abs_start = scan.start + range.start;
            if abs_start >= *min_start {
                let abs_end = scan.start + range.end;
                ranges.push(
                    buffer.anchor_after(MultiBufferOffset(abs_start))
                        ..buffer.anchor_before(MultiBufferOffset(abs_end)),
                );
            }
        }
    }
    if let Some((buf_id, snapshot)) = singleton {
        cx.default_global::<Marked>().0.insert(
            editor_id,
            CachedMark {
                buffer: buf_id,
                snapshot,
                ranges: scan_ranges,
                underlined,
                clickable,
                schemes,
            },
        );
    }
    if ranges.is_empty() {
        return;
    }
    let underline = UnderlineStyle {
        thickness: px(1.),
        color: None,
        wavy: false,
    };
    editor.highlight_text_key(
        URL_KEY,
        ranges,
        HighlightStyle {
            underline: Some(underline),
            ..Default::default()
        },
        false,
        cx,
    );
}

/// `allowClickableLink` (VIEW-LARGE-1, `Notepad_plus.cpp:3722`): a large document gets no
/// underline, and a double click, which looks for it (`NppNotification.cpp:381-383`), no link.
fn clickable(editor: &Editor, cx: &App) -> bool {
    editor
        .buffer()
        .read(cx)
        .as_singleton()
        .is_none_or(|buffer| {
            crate::documents::large_file::allows(
                buffer.entity_id(),
                crate::documents::Documents::allow_clickable_link,
                cx,
            )
        })
}

/// `SCN_DOUBLECLICK` with no modifier (`NppNotification.cpp:376-430`): on a link, the caret goes
/// where the click was and the link opens with the system; anywhere else Zed selects the word.
fn double_click(
    editor: &mut Editor,
    offset: MultiBufferOffset,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(link) = link_at(editor, offset, cx) else {
        return false;
    };
    editor.change_selections(Default::default(), window, cx, |selections| {
        selections.select_ranges([offset..offset])
    });
    // CFG-DEV-8: only the web, file transfer and mail open on the click; a link to a folder, an
    // application, a program or a file that launches or redirects is refused; every other link
    // is asked about under Tessera's own title, the link shown in printable ASCII.
    if url::opens_on_click(&link) {
        cx.open_url(&link);
    } else {
        let shown = shown(&link);
        let mut detail = shown.text;
        match link_parts(&link) {
            Some((scheme, host)) => {
                detail.push_str(&format!("\n\nScheme: {}", ascii_shown(&scheme).0));
                if let Some(host) = host {
                    detail.push_str(&format!("\nHost: {}", ascii_shown(&host).0));
                }
            }
            None => detail.push_str("\n\nThis link could not be parsed."),
        }
        if shown.hidden {
            detail.push_str("\n\nThe link contains hidden characters, shown encoded.");
        }
        if shown.shortened {
            detail.push_str("\n\nThis link was shortened.");
        }
        // The file system is asked off the UI thread, before the question and again after Open,
        // so a volume that does not answer leaves the editor responsive. Each answer goes only to
        // the editor and workspace that asked: one the window no longer shows gets none.
        let executor = cx.background_executor().clone();
        let check = move |link: &str| {
            let link = link.to_owned();
            executor.spawn(async move { checked_file_target(&link) })
        };
        let origin = editor.workspace().map(|workspace| workspace.downgrade());
        cx.spawn_in(window, async move |this, cx| {
            let asked = |window: &Window, cx: &App| {
                this.upgrade().is_some()
                    && origin
                        .as_ref()
                        .is_none_or(|origin| still_shown(origin, window, cx))
            };
            if is_file_link(&link)
                && let Err(what) = check(&link).await
            {
                let _ = cx.update(|window, cx| {
                    if asked(window, cx) {
                        show_refusal(&link, what, window, cx)
                    }
                });
                return;
            }
            let Ok(Some(answer)) = cx.update(|window, cx| {
                asked(window, cx).then(|| {
                    window.prompt(
                        PromptLevel::Info,
                        "Open this link?",
                        Some(&detail),
                        &["Open", "Cancel"],
                        cx,
                    )
                })
            }) else {
                return;
            };
            if answer.await != Ok(0) {
                return;
            }
            let checked = if is_file_link(&link) {
                check(&link).await.and_then(|path| {
                    path.and_then(|path| ::url::Url::from_file_path(path).ok())
                        .map(String::from)
                        .ok_or(UNVERIFIED)
                })
            } else {
                Ok(link.clone())
            };
            let _ = cx.update(|window, cx| match checked {
                _ if !asked(window, cx) => {}
                Ok(target) => cx.open_url(&target),
                Err(what) => show_refusal(&link, what, window, cx),
            });
        })
        .detach();
    }
    true
}

/// Whether `window` still shows `workspace`: a check that outlived it reports to no one.
pub(crate) fn still_shown(
    workspace: &gpui::WeakEntity<workspace::Workspace>,
    window: &Window,
    cx: &App,
) -> bool {
    window
        .root::<workspace::MultiWorkspace>()
        .flatten()
        .is_some_and(|multi| multi.read(cx).workspace().entity_id() == workspace.entity_id())
}

fn show_refusal(link: &str, what: &str, window: &mut Window, cx: &mut App) {
    let detail = format!("{}\n\nThe link leads to {what}.", shown(link).text);
    let answer = window.prompt(
        PromptLevel::Warning,
        "Tessera does not open this link.",
        Some(&detail),
        &["OK"],
        cx,
    );
    cx.background_executor().spawn(answer).detach();
}

/// [`show_refusal`] for a path, shown as its `file://` URL.
pub(crate) fn show_refusal_path(
    path: &std::path::Path,
    what: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let target = ::url::Url::from_file_path(path)
        .map(String::from)
        .unwrap_or_else(|()| path.to_string_lossy().into_owned());
    show_refusal(&target, what, window, cx);
}

/// The longest link or path a question shows whole; a longer one shows its first [`SHOWN_HEAD`]
/// and last [`SHOWN_TAIL`] characters.
const SHOWN_MAX: usize = 300;
const SHOWN_HEAD: usize = 200;
const SHOWN_TAIL: usize = 80;

/// Text a prompt shows when the text comes from a document or a plugin (CFG-DEV-8, spoofing):
/// printable ASCII (0x21-0x7E) as it is, every other character percent-encoded byte by byte, so
/// no mark, filler, blank, bidi override or line break can make it read as something else. The
/// flag says whether anything was encoded.
pub(crate) fn ascii_shown(text: &str) -> (String, bool) {
    let mut shown = String::with_capacity(text.len());
    let mut hidden = false;
    for c in text.chars() {
        if ('\u{21}'..='\u{7E}').contains(&c) {
            shown.push(c);
        } else {
            hidden = true;
            let mut bytes = [0; 4];
            for byte in c.encode_utf8(&mut bytes).bytes() {
                shown.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    (shown, hidden)
}

/// A link, or a path a plugin names, as a question shows it.
pub(crate) struct Shown {
    /// [`ascii_shown`], with its middle cut when longer than [`SHOWN_MAX`].
    pub(crate) text: String,
    /// Something was encoded.
    pub(crate) hidden: bool,
    /// The middle was cut.
    pub(crate) shortened: bool,
}

pub(crate) fn shown(link: &str) -> Shown {
    let (text, hidden) = ascii_shown(link);
    let count = text.chars().count();
    if count <= SHOWN_MAX {
        return Shown {
            text,
            hidden,
            shortened: false,
        };
    }
    let head: String = text.chars().take(SHOWN_HEAD).collect();
    let tail: String = text.chars().skip(count - SHOWN_TAIL).collect();
    Shown {
        text: format!("{head} … {tail}"),
        hidden,
        shortened: true,
    }
}

/// The scheme and host a link names, as the URL standard's parser reads it (`url::Url`, the
/// reading macOS applies): the host after any userinfo and without a port, punycode for an
/// internationalized name, `None` for a link without one. `None` when the link does not parse.
fn link_parts(link: &str) -> Option<(String, Option<String>)> {
    let url = ::url::Url::parse(link).ok()?;
    Some((url.scheme().to_owned(), url.host_str().map(str::to_owned)))
}

/// The link a plain double click at `offset` opens, if any: links are on (`URL` not 0) and one
/// covers the offset on its line (`Notepad_plus.cpp:3696-3778`). The word selection
/// (EDIT-WORD-1) leaves such a double click to the link (`NppNotification.cpp:376-430`).
pub(crate) fn link_at(editor: &Editor, offset: MultiBufferOffset, cx: &App) -> Option<String> {
    let (mode, schemes) = settings(cx);
    if !mode.enabled() || !editor.mode().is_full() || !clickable(editor, cx) {
        return None;
    }
    let buffer = editor.buffer().read(cx).snapshot(cx);
    let row = buffer.offset_to_point(offset).row;
    let start = buffer.point_to_offset(Point::new(row, 0));
    let end = buffer.point_to_offset(buffer.clip_point(Point::new(row, u32::MAX), Bias::Left));
    let line: String = buffer.text_for_range(start..end).collect();
    let link = url::at(&line, offset.0 - start.0, &schemes)?;
    Some(line[link].to_string())
}

/// The macOS file types that launch something or redirect elsewhere when opened (CFG-DEV-8):
/// scripts Terminal runs, location files Finder follows, installers, AppleScripts, Automator
/// workflows and actions, preference panes, Java archives and application bundles.
const LAUNCHING: &[&str] = &[
    "command",
    "tool",
    "terminal",
    "webloc",
    "inetloc",
    "fileloc",
    "app",
    "pkg",
    "mpkg",
    "scpt",
    "scptd",
    "applescript",
    "workflow",
    "action",
    "prefPane",
    "jar",
];

/// What a `file://` link (or Open in Default Viewer) leads to when Tessera refuses it, after
/// resolving symbolic links: a folder, an application bundle, a file of a [`LAUNCHING`] type (the
/// path or a folder above it ends with one, in any case), a Finder alias (`NSURLIsAliasFileKey`)
/// or an executable file; a file whose alias lookup fails is refused as one that could not be
/// verified. A path that cannot be resolved is not refused here; `double_click` asks
/// about it and re-checks, and Open in Default Viewer refuses it.
pub(crate) fn checked_file_path(path: &std::path::Path) -> Result<Option<PathBuf>, &'static str> {
    let Some((real, metadata)) = path.canonicalize().ok().and_then(|real| {
        let metadata = real.metadata().ok()?;
        Some((real, metadata))
    }) else {
        return Ok(None);
    };
    let typed = |types: &[&str]| {
        real.ancestors().any(|folder| {
            folder
                .extension()
                .is_some_and(|extension| types.iter().any(|t| extension.eq_ignore_ascii_case(t)))
        })
    };
    use std::os::unix::fs::PermissionsExt as _;
    if typed(&["app"]) {
        Err("an application")
    } else if typed(LAUNCHING) {
        Err("a file macOS runs or follows when it is opened")
    } else if metadata.is_dir() {
        Err("a folder")
    } else {
        match is_finder_alias(&real) {
            Some(true) => Err("a Finder alias"),
            None => Err(UNVERIFIED),
            Some(false)
                if metadata.permissions().mode() & 0o111 != 0 || effective_executable(&real) =>
            {
                Err("a program")
            }
            Some(false) => Ok(Some(real)),
        }
    }
}

/// What a refused path is called when its file cannot be checked.
pub(crate) const UNVERIFIED: &str = "a file whose location could not be verified";

pub(crate) fn checked_file_target(link: &str) -> Result<Option<PathBuf>, &'static str> {
    if !is_file_link(link) {
        return Ok(None);
    }
    let Some(path) = ::url::Url::parse(link)
        .ok()
        .and_then(|url| url.to_file_path().ok())
    else {
        return Ok(None);
    };
    checked_file_path(&path)
}

/// Whether `path` (already canonicalized so symlinks are resolved) is a Finder alias file;
/// `None` when Foundation cannot say.
fn is_finder_alias(path: &std::path::Path) -> Option<bool> {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::NSURLIsAliasFileKey;
    use std::os::unix::ffi::OsStrExt as _;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `c_path` is a valid NUL-terminated path; `NSURL` selectors match Foundation's
    // declared signatures and outlive the call within the autorelease pool.
    autoreleasepool(|_| unsafe {
        let url: Retained<AnyObject> = msg_send![
            class!(NSURL),
            fileURLWithFileSystemRepresentation: c_path.as_ptr(),
            isDirectory: Bool::NO,
            relativeToURL: std::ptr::null::<AnyObject>()
        ];
        let mut value: *mut AnyObject = std::ptr::null_mut();
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let ok: Bool = msg_send![
            &*url,
            getResourceValue: &mut value,
            forKey: NSURLIsAliasFileKey,
            error: &mut error
        ];
        if !ok.as_bool() || value.is_null() {
            return None;
        }
        let is_alias: Bool = msg_send![value, boolValue];
        Some(is_alias.as_bool())
    })
}

/// Whether the current user has effective execute permission on `path` (including macOS ACLs).
fn effective_executable(path: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c_path` is a valid NUL-terminated path for the duration of `access`.
    unsafe { libc::access(c_path.as_ptr(), libc::X_OK) == 0 }
}

pub(crate) fn is_file_link(link: &str) -> bool {
    link.split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("file"))
}

#[cfg(test)]
pub(crate) mod tests {
    use editor::Editor;
    use gpui::{
        AppContext as _, BorrowAppContext as _, Entity, Modifiers, MouseButton, Pixels, Point,
        TestAppContext, VisualTestContext,
    };

    use super::URL_KEY;

    fn refused(link: &str) -> Option<&'static str> {
        super::checked_file_target(link).err()
    }

    struct Opened {
        _folder: tempfile::TempDir,
        editor: Entity<Editor>,
        /// A point at the middle of the editor's first row: on the link, whatever the gutter's
        /// width, since the line is one long link.
        on_link: Point<Pixels>,
        cx: VisualTestContext,
    }

    /// A document whose first line is `link` followed by 300 `a`s, so the line is one long link.
    async fn link_document(link: &str, url_mode: &str, cx: &mut TestAppContext) -> Opened {
        line_document(&format!("{link}{}", "a".repeat(300)), url_mode, cx).await
    }

    /// A document whose first line is `line`, which must be long enough for the editor's middle.
    async fn line_document(line: &str, url_mode: &str, cx: &mut TestAppContext) -> Opened {
        crate::tests::isolate_zed_folders();
        let text = format!("{line}\nplain words here\n");
        let (folder, _path, window, _buffer) =
            crate::tests::one_document("links.txt", text.as_bytes(), cx).await;
        cx.update(|cx| {
            cx.update_global::<crate::preferences::Preferences, _>(|preferences, _| {
                assert!(preferences.change("URL", None, url_mode));
            })
        });
        let editor = window
            .read_with(cx, |multi, cx| {
                multi.workspace().read(cx).active_item_as::<Editor>(cx)
            })
            .expect("window")
            .expect("an editor");
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        // A scroll marks the rows shown again (`addHotSpot` on SC_UPDATE_V_SCROLL), now with the
        // mode set above.
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_scroll_position(gpui::point(0., 0.5), window, cx);
                editor.set_scroll_position(gpui::point(0., 0.), window, cx);
            })
        });
        cx.run_until_parked();
        let bounds = editor
            .read_with(&cx, |editor, _| editor.last_bounds().copied())
            .expect("the editor is laid out");
        let on_link = gpui::point(
            bounds.origin.x + bounds.size.width * 0.5,
            bounds.origin.y + gpui::px(4.),
        );
        Opened {
            _folder: folder,
            editor,
            on_link,
            cx,
        }
    }

    fn double_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
        for click_count in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count,
            });
        }
        cx.run_until_parked();
    }

    fn selection(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> std::ops::Range<usize> {
        editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            let newest = editor
                .selections
                .newest::<editor::MultiBufferOffset>(&display);
            newest.start.0..newest.end.0
        })
    }

    fn underlined(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<String> {
        editor.update(cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).snapshot(cx);
            editor
                .text_highlights(URL_KEY, cx)
                .map(|(style, ranges)| {
                    assert!(style.underline.is_some(), "the mark is an underline");
                    ranges
                        .iter()
                        .map(|range| buffer.text_for_range(range.clone()).collect())
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    /// EDIT-URL-1: Notepad++ rejects a port that is not a number (`Notepad_plus.cpp:3657-3661`),
    /// so no click opens it and it is not underlined; Zed's own finder (Cmd-hover, Cmd-click)
    /// took it.
    #[gpui::test]
    async fn a_link_notepad_plus_plus_rejects_opens_on_no_click(cx: &mut TestAppContext) {
        let mut opened = link_document("http://host:abc/", "2", cx).await;
        let (on_link, cx) = (opened.on_link, &mut opened.cx);
        cx.simulate_mouse_move(on_link, None, Modifiers::command());
        cx.run_until_parked();
        cx.simulate_click(on_link, Modifiers::command());
        cx.run_until_parked();
        double_click(cx, on_link);
        assert_eq!(cx.opened_url(), None);
        assert_eq!(underlined(&opened.editor, cx), Vec::<String>::new());
    }

    /// `SCN_DOUBLECLICK` with no modifier (`NppNotification.cpp:376-430`): the link opens and the
    /// caret goes where the click was, with nothing selected; the link is underlined
    /// (`urlUnderLineFg`, the default, `INDIC_PLAIN`).
    #[gpui::test]
    async fn a_double_click_opens_an_accepted_link(cx: &mut TestAppContext) {
        let mut opened = link_document("http://example.com/", "2", cx).await;
        let link = format!("http://example.com/{}", "a".repeat(300));
        let (on_link, editor, cx) = (opened.on_link, opened.editor.clone(), &mut opened.cx);
        assert_eq!(underlined(&editor, cx), std::slice::from_ref(&link));
        double_click(cx, on_link);
        assert_eq!(cx.opened_url(), Some(link.clone()));
        let caret = selection(&editor, cx);
        assert!(
            caret.is_empty() && caret.start > 0 && caret.start <= link.len(),
            "{caret:?}"
        );
    }

    /// VIEW-LARGE-1 (`allowClickableLink`, `Notepad_plus.cpp:3722`): in a large document the
    /// link is neither underlined nor opened by a double click, which looks for the underline
    /// (`NppNotification.cpp:381-383`), until `largeFileRestriction` allows clickable links.
    #[gpui::test]
    async fn a_large_document_has_no_clickable_link(cx: &mut TestAppContext) {
        let mut opened = link_document("http://example.com/", "2", cx).await;
        let (on_link, editor, cx) = (opened.on_link, opened.editor.clone(), &mut opened.cx);
        let buffer = editor
            .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
            .expect("one buffer");
        let documents = cx
            .update(|_, cx| crate::documents::global(cx))
            .expect("documents");
        documents.make_large(buffer.entity_id());
        let rescroll = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.set_scroll_position(gpui::point(0., 0.5), window, cx);
                    editor.set_scroll_position(gpui::point(0., 0.), window, cx);
                })
            });
            cx.run_until_parked();
        };
        rescroll(cx);
        assert_eq!(
            underlined(&editor, cx),
            Vec::<String>::new(),
            "no underline"
        );
        double_click(cx, on_link);
        assert_eq!(cx.opened_url(), None, "no link opens");
        cx.update(|_, cx| {
            cx.update_global::<crate::preferences::Preferences, _>(|preferences, _| {
                assert!(preferences.change(
                    "largeFileRestriction",
                    Some("allowClickableLink"),
                    "yes"
                ));
            })
        });
        rescroll(cx);
        assert_eq!(underlined(&editor, cx).len(), 1, "allowed: underlined");
    }

    /// Only the double click opens a link: a click or a Cmd-click on it opens nothing.
    #[gpui::test]
    async fn a_click_or_cmd_click_opens_no_link(cx: &mut TestAppContext) {
        let mut opened = link_document("https://example.com/", "2", cx).await;
        let (on_link, cx) = (opened.on_link, &mut opened.cx);
        cx.simulate_click(on_link, Modifiers::none());
        cx.simulate_mouse_move(on_link, None, Modifiers::command());
        cx.run_until_parked();
        cx.simulate_click(on_link, Modifiers::command());
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
    }

    /// `URL` 0 (`urlDisable`): nothing is marked and a double click selects the word, as on any
    /// text (`Notepad_plus.cpp:3722-3726`).
    #[gpui::test]
    async fn a_disabled_link_is_text(cx: &mut TestAppContext) {
        let mut opened = link_document("http://example.com/", "0", cx).await;
        let (on_link, editor, cx) = (opened.on_link, opened.editor.clone(), &mut opened.cx);
        assert_eq!(underlined(&editor, cx), Vec::<String>::new());
        double_click(cx, on_link);
        assert_eq!(cx.opened_url(), None);
        assert!(!selection(&editor, cx).is_empty(), "the word is selected");
    }

    /// `URL` 1 (`urlNoUnderLineFg`): the mark is hidden (`INDIC_HIDDEN`, `:3703`), and a double
    /// click still opens the link.
    #[gpui::test]
    async fn a_link_without_underline_still_opens(cx: &mut TestAppContext) {
        let mut opened = link_document("ftp://example.com/", "1", cx).await;
        let (on_link, editor, cx) = (opened.on_link, opened.editor.clone(), &mut opened.cx);
        assert_eq!(underlined(&editor, cx), Vec::<String>::new());
        double_click(cx, on_link);
        assert_eq!(
            cx.opened_url(),
            Some(format!("ftp://example.com/{}", "a".repeat(300)))
        );
    }

    /// CFG-DEV-8: folders, bundles and executables are refused after links are resolved; a plain
    /// file, a missing one and another scheme are not.
    #[test]
    fn file_links_to_folders_applications_and_programs_are_refused() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let app = root.join("Some App.app");
        std::fs::create_dir_all(app.join("Contents")).expect("bundle");
        std::fs::write(app.join("Contents/Info.plist"), "").expect("seed");
        let (text, program) = (root.join("notes.txt"), root.join("tool"));
        std::fs::write(&text, "").expect("seed");
        std::fs::write(&program, "").expect("seed");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        let link = root.join("link");
        std::os::unix::fs::symlink(&program, &link).expect("symlink");
        let url = |path: &std::path::Path| {
            format!(
                "file://{}",
                urlencoding::encode(&path.to_string_lossy()).replace("%2F", "/")
            )
        };
        assert_eq!(refused(&url(&root)), Some("a folder"));
        assert_eq!(refused(&url(&app)), Some("an application"));
        assert_eq!(
            refused(&url(&app.join("Contents/Info.plist"))),
            Some("an application")
        );
        assert_eq!(refused(&url(&program)), Some("a program"));
        assert_eq!(refused(&url(&link)), Some("a program"), "through a link");
        assert_eq!(
            refused(&format!("FILE://localhost{}?x#y", program.display())),
            Some("a program")
        );
        assert_eq!(refused(&url(&text)), None);
        assert_eq!(refused(&url(&root.join("gone"))), None);
        assert_eq!(refused("svn://example.com/x"), None);
        // Mode 0600 with a macOS ACL granting execute permission is also refused as a program.
        let acl_exec = root.join("acl_exec");
        std::fs::write(&acl_exec, "#!/bin/sh\n").expect("seed");
        std::fs::set_permissions(&acl_exec, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        if std::process::Command::new("/bin/chmod")
            .args(["+a", "everyone allow execute"])
            .arg(&acl_exec)
            .status()
            .is_ok_and(|s| s.success())
        {
            assert_eq!(refused(&url(&acl_exec)), Some("a program"), "ACL execute");
        }
    }

    /// CFG-DEV-8: macOS file types that launch or redirect when opened are refused whatever their
    /// mode, matched case-insensitively on the resolved path, inside a bundle folder too; the
    /// name of the link that points at one does not matter.
    #[test]
    fn file_links_to_types_that_launch_or_redirect_are_refused() {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let url = |path: &std::path::Path| {
            format!(
                "file://{}",
                urlencoding::encode(&path.to_string_lossy()).replace("%2F", "/")
            )
        };
        for extension in [
            "command",
            "tool",
            "terminal",
            "webloc",
            "inetloc",
            "fileloc",
            "app",
            "pkg",
            "mpkg",
            "scpt",
            "scptd",
            "applescript",
            "workflow",
            "action",
            "prefPane",
            "jar",
        ] {
            for name in [
                format!("x.{extension}"),
                format!("y.{}", extension.to_uppercase()),
            ] {
                let file = root.join(&name);
                std::fs::write(&file, "").expect("seed");
                assert!(refused(&url(&file)).is_some(), "{name}");
            }
        }
        let bundle = root.join("Do.workflow").join("Contents");
        std::fs::create_dir_all(&bundle).expect("bundle");
        std::fs::write(bundle.join("document.wflow"), "").expect("seed");
        assert!(refused(&url(&bundle.join("document.wflow"))).is_some());
        let link = root.join("notes.txt");
        std::os::unix::fs::symlink(root.join("x.command"), &link).expect("symlink");
        assert!(refused(&url(&link)).is_some(), "through a link");
        let named = root.join("plain.command.txt");
        std::fs::write(root.join("plain.txt"), "").expect("seed");
        std::os::unix::fs::symlink(root.join("plain.txt"), &named).expect("symlink");
        assert_eq!(refused(&url(&named)), None, "the target decides");
    }

    /// CFG-DEV-8: the question's title is Tessera's own; the link is detail, with a bidi override
    /// percent-encoded so it cannot reverse what the user reads, its scheme named on a line of
    /// its own, and a line saying it holds hidden characters.
    #[gpui::test]
    async fn the_open_question_shows_hidden_characters_encoded(cx: &mut TestAppContext) {
        let mut opened = link_document("svn://example.com/\u{202E}gpj.exe/", "2", cx).await;
        let (on_link, cx) = (opened.on_link, &mut opened.cx);
        double_click(cx, on_link);
        let (message, detail) = cx.pending_prompt().expect("a question");
        assert_eq!(message, "Open this link?");
        assert!(!detail.contains('\u{202E}'), "{detail:?}");
        assert!(
            detail.starts_with("svn://example.com/%E2%80%AEgpj.exe/aaa"),
            "{detail:?}"
        );
        assert!(detail.contains("\n\nScheme: svn"), "{detail:?}");
        assert!(detail.contains("\nHost: example.com"), "{detail:?}");
        assert!(detail.contains("This link was shortened."), "{detail:?}");
        assert!(detail.contains("hidden characters"), "{detail:?}");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
    }

    /// The shown link: printable ASCII as it is, every other character percent-encoded byte by
    /// byte (combining marks, fillers, braille blanks, variation selectors, bidi overrides,
    /// spaces); a link over [`super::SHOWN_MAX`] keeps its start and its end.
    #[test]
    fn a_shown_link_encodes_everything_but_printable_ascii() {
        let shown = |link: &str| {
            let shown = super::shown(link);
            (shown.text, shown.hidden, shown.shortened)
        };
        assert_eq!(
            shown("svn://a/b?c=d#e~"),
            ("svn://a/b?c=d#e~".to_owned(), false, false)
        );
        assert_eq!(
            shown("x://a\u{202E}b\u{200B}c d\u{2028}e\u{7}"),
            (
                "x://a%E2%80%AEb%E2%80%8Bc%20d%E2%80%A8e%07".to_owned(),
                true,
                false
            )
        );
        for (link, encoded) in [
            ("x://e\u{301}", "x://e%CC%81"),
            ("x://a\u{3164}b", "x://a%E3%85%A4b"),
            ("x://a\u{2800}b", "x://a%E2%A0%80b"),
            ("x://a\u{FE0F}b", "x://a%EF%B8%8Fb"),
            ("x://caf\u{E9}", "x://caf%C3%A9"),
        ] {
            assert_eq!(shown(link), (encoded.to_owned(), true, false), "{link:?}");
        }
        let long = format!("x://{}{}", "a".repeat(400), "TAIL");
        let (text, hidden, shortened) = shown(&long);
        assert!(shortened && !hidden);
        assert!(
            text.starts_with("x://aaa") && text.ends_with("aaTAIL"),
            "{text}"
        );
        assert!(text.contains(" … "), "{text}");
        assert!(text.chars().count() < long.chars().count());
    }

    /// The Scheme and Host lines come from the URL standard's parser (`url::Url`), as macOS
    /// reads the link: a backslash ends a special scheme's host, a link with no authority has no
    /// host, an internationalized name is punycode; a link that does not parse has neither.
    #[test]
    fn the_scheme_and_host_are_what_the_url_parser_reads() {
        let parts = |link: &str| super::link_parts(link);
        let some =
            |scheme: &str, host: Option<&str>| Some((scheme.to_owned(), host.map(str::to_owned)));
        assert_eq!(
            parts("http://evil.example\\@good.example/"),
            some("http", Some("evil.example"))
        );
        assert_eq!(parts("steam:x://good.example"), some("steam", None));
        assert_eq!(
            parts("svn://user:pw@example.com:3690/x"),
            some("svn", Some("example.com"))
        );
        assert_eq!(parts("x://[::1]:80/"), some("x", Some("[::1]")));
        assert_eq!(
            parts("http://b\u{FC}cher.example/"),
            some("http", Some("xn--bcher-kva.example"))
        );
        assert_eq!(parts("mailto:a@b.c"), some("mailto", None));
        assert_eq!(parts("file:///tmp/x"), some("file", None));
        assert_eq!(parts("http://[::1/"), None);
    }

    /// CFG-DEV-8: a `.command` file opens in Terminal and runs, so its link is refused, not
    /// asked about.
    #[gpui::test]
    async fn a_file_link_to_a_command_file_is_refused(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let deep = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("d".repeat(200))
            .join("e".repeat(200));
        std::fs::create_dir_all(&deep).expect("folders");
        let script = deep.join("run.command");
        std::fs::write(&script, "echo hi\n").expect("seed");
        let mut opened = line_document(&format!("file://{}", script.display()), "2", cx).await;
        let (on_link, cx) = (opened.on_link, &mut opened.cx);
        double_click(cx, on_link);
        let (message, _) = cx.pending_prompt().expect("a prompt");
        assert_eq!(message, "Tessera does not open this link.");
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
    }

    /// CFG-DEV-8: a `file://` link to a program is refused with a message and never opened; on
    /// macOS opening it would launch it. Notepad++ hands every link to `ShellExecute`.
    #[gpui::test]
    async fn a_file_link_to_a_program_is_refused(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let deep = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("d".repeat(200))
            .join("e".repeat(200));
        std::fs::create_dir_all(&deep).expect("folders");
        let program = deep.join("run");
        std::fs::write(&program, "#!/bin/sh\n").expect("seed");
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let mut opened = line_document(&format!("file://{}", program.display()), "2", cx).await;
        let (on_link, cx) = (opened.on_link, &mut opened.cx);
        double_click(cx, on_link);
        assert_eq!(cx.opened_url(), None, "the program was opened");
        assert!(cx.has_pending_prompt(), "the refusal is shown");
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
    }

    #[gpui::test]
    async fn a_file_link_is_checked_again_after_confirmation(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let deep = folder.path().join("d".repeat(180));
        std::fs::create_dir(&deep).expect("folder");
        let path = deep.join("notes.txt");
        std::fs::write(&path, "notes").expect("seed");
        let url = ::url::Url::from_file_path(&path).expect("file URL");
        let mut opened = line_document(url.as_str(), "2", cx).await;
        let (on_link, cx) = (opened.on_link, &mut opened.cx);
        double_click(cx, on_link);
        assert_eq!(
            cx.pending_prompt().expect("confirmation").0,
            "Open this link?"
        );
        std::fs::remove_file(&path).expect("remove file");
        std::fs::create_dir(&path).expect("replace with folder");
        cx.simulate_prompt_answer("Open");
        cx.run_until_parked();
        assert_eq!(
            cx.pending_prompt().expect("refusal").0,
            "Tessera does not open this link."
        );
        assert_eq!(cx.opened_url(), None);
        cx.simulate_prompt_answer("OK");
    }

    /// Writes at `alias` a Finder alias file to `original`, through NSURL bookmark data.
    fn make_finder_alias(original: &std::path::Path, alias: &std::path::Path) {
        use objc2::rc::{Retained, autoreleasepool};
        use objc2::runtime::{AnyObject, Bool};
        use objc2::{class, msg_send};
        use std::os::unix::ffi::OsStrExt as _;
        // SAFETY: `orig_c` and `alias_c` are valid NUL-terminated paths; `NSURL` selectors match
        // Foundation's declared signatures within the autorelease pool.
        autoreleasepool(|_| unsafe {
            let orig_c = std::ffi::CString::new(original.as_os_str().as_bytes()).expect("cstr");
            let alias_c = std::ffi::CString::new(alias.as_os_str().as_bytes()).expect("cstr");
            let orig_url: Retained<AnyObject> = msg_send![
                class!(NSURL),
                fileURLWithFileSystemRepresentation: orig_c.as_ptr(),
                isDirectory: Bool::NO,
                relativeToURL: std::ptr::null::<AnyObject>()
            ];
            let alias_url: Retained<AnyObject> = msg_send![
                class!(NSURL),
                fileURLWithFileSystemRepresentation: alias_c.as_ptr(),
                isDirectory: Bool::NO,
                relativeToURL: std::ptr::null::<AnyObject>()
            ];
            // NSURLBookmarkCreationSuitableForBookmarkFile = 1 << 10.
            let options: usize = 1 << 10;
            let mut err: *mut AnyObject = std::ptr::null_mut();
            let data: Option<Retained<AnyObject>> = msg_send![
                &*orig_url,
                bookmarkDataWithOptions: options,
                includingResourceValuesForKeys: std::ptr::null::<AnyObject>(),
                relativeToURL: std::ptr::null::<AnyObject>(),
                error: &mut err
            ];
            let data = data.expect("bookmark data");
            let ok: Bool = msg_send![
                class!(NSURL),
                writeBookmarkData: &*data,
                toURL: &*alias_url,
                options: 0usize,
                error: &mut err
            ];
            assert!(ok.as_bool(), "writeBookmarkData");
        });
    }

    #[test]
    fn file_links_to_finder_aliases_are_refused() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let command = root.join("run.command");
        std::fs::write(&command, "#!/bin/sh\n").expect("seed");
        std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let alias = root.join("notes");
        make_finder_alias(&command, &alias);
        std::fs::set_permissions(&alias, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let url = |path: &std::path::Path| {
            ::url::Url::from_file_path(path)
                .expect("file URL")
                .to_string()
        };
        assert!(
            refused(&url(&alias)).is_some(),
            "Finder alias must be refused"
        );
        // Positive control: a symlink to an ordinary text file is not refused.
        let plain = root.join("plain.txt");
        std::fs::write(&plain, "ok").expect("seed");
        let link = root.join("sym.txt");
        std::os::unix::fs::symlink(&plain, &link).expect("symlink");
        assert_eq!(refused(&url(&link)), None);
    }

    #[gpui::test]
    async fn a_finder_alias_link_is_refused_before_and_after_confirmation(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let command = root.join("run.command");
        std::fs::write(&command, "#!/bin/sh\n").expect("seed");
        std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let alias = root.join("notes");
        make_finder_alias(&command, &alias);
        std::fs::set_permissions(&alias, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let alias_url = ::url::Url::from_file_path(&alias).expect("file URL");
        let mut opened = line_document(alias_url.as_str(), "2", cx).await;
        double_click(&mut opened.cx, opened.on_link);
        assert_eq!(
            opened.cx.pending_prompt().expect("refusal before prompt").0,
            "Tessera does not open this link."
        );
        assert_eq!(opened.cx.opened_url(), None);
        opened.cx.simulate_prompt_answer("OK");
        opened.cx.run_until_parked();

        // Post-confirmation: swap a plain text file for a Finder alias while the prompt is open.
        let swap = root.join("swap.txt");
        std::fs::write(&swap, "safe").expect("seed");
        let swap_url = ::url::Url::from_file_path(&swap).expect("file URL");
        let mut opened = line_document(swap_url.as_str(), "2", cx).await;
        double_click(&mut opened.cx, opened.on_link);
        assert_eq!(
            opened.cx.pending_prompt().expect("confirmation").0,
            "Open this link?"
        );
        std::fs::remove_file(&swap).expect("remove");
        make_finder_alias(&command, &swap);
        opened.cx.simulate_prompt_answer("Open");
        opened.cx.run_until_parked();
        assert_eq!(
            opened.cx.pending_prompt().expect("refusal after prompt").0,
            "Tessera does not open this link."
        );
        assert_eq!(opened.cx.opened_url(), None);
        opened.cx.simulate_prompt_answer("OK");
    }

    /// Audit 0.6.0 review: a file link's path is checked off the UI thread before the question;
    /// the click returns with nothing shown, and the refusal follows once the check is back.
    #[gpui::test]
    async fn a_file_link_is_checked_off_the_ui_thread(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let command = root.join("run.command");
        std::fs::write(&command, "#!/bin/sh\n").expect("seed");
        let command_url = ::url::Url::from_file_path(&command).expect("file URL");
        let mut opened = line_document(command_url.as_str(), "2", cx).await;
        let editor = opened.editor.clone();
        opened.cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                assert!(super::double_click(
                    editor,
                    editor::MultiBufferOffset(1),
                    window,
                    cx
                ));
            })
        });
        assert!(
            !opened.cx.has_pending_prompt(),
            "the link's path was checked on the UI thread"
        );
        opened.cx.run_until_parked();
        assert_eq!(
            opened.cx.pending_prompt().expect("refusal").0,
            "Tessera does not open this link."
        );
        assert_eq!(opened.cx.opened_url(), None);
        opened.cx.simulate_prompt_answer("OK");
    }

    /// Puts a new workspace in `window` in place of the one it shows, as opening a folder there
    /// can.
    pub(crate) fn replace_workspace(window: &mut gpui::Window, cx: &mut gpui::App) {
        let multi = window
            .root::<workspace::MultiWorkspace>()
            .flatten()
            .expect("a workspace window");
        multi.update(cx, |multi, cx| {
            let (project, app_state) = {
                let workspace = multi.workspace().read(cx);
                (workspace.project().clone(), workspace.app_state().clone())
            };
            let replacement =
                cx.new(|cx| workspace::Workspace::new(None, project, app_state, window, cx));
            multi.activate(replacement, None, window, cx);
        });
    }

    /// Audit 0.6.0 review: a file link's checks report only to the workspace that asked. Replaced
    /// before the first check is back, it gets no refusal; replaced while Open is asked, nothing
    /// opens.
    #[gpui::test]
    async fn a_file_link_result_is_dropped_when_its_workspace_is_replaced(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let command = root.join("run.command");
        std::fs::write(&command, "#!/bin/sh\n").expect("seed");
        let command_url = ::url::Url::from_file_path(&command).expect("file URL");
        let mut opened = line_document(command_url.as_str(), "2", cx).await;
        let editor = opened.editor.clone();
        opened.cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                assert!(super::double_click(
                    editor,
                    editor::MultiBufferOffset(1),
                    window,
                    cx
                ));
            });
            replace_workspace(window, cx);
        });
        opened.cx.run_until_parked();
        assert!(
            !opened.cx.has_pending_prompt(),
            "a refusal reached the workspace that replaced the one that asked"
        );

        let plain = root.join("plain.txt");
        std::fs::write(&plain, "safe").expect("seed");
        let plain_url = ::url::Url::from_file_path(&plain).expect("file URL");
        let mut opened = line_document(plain_url.as_str(), "2", cx).await;
        double_click(&mut opened.cx, opened.on_link);
        assert_eq!(
            opened.cx.pending_prompt().expect("confirmation").0,
            "Open this link?"
        );
        opened.cx.update(replace_workspace);
        opened.cx.simulate_prompt_answer("Open");
        opened.cx.run_until_parked();
        assert_eq!(
            opened.cx.opened_url(),
            None,
            "the link opened for a workspace the window no longer shows"
        );
        assert!(!opened.cx.has_pending_prompt());
    }

    /// EDIT-URL-1: Cmd-hover over an absolute path looks nothing up. Zed's `find_file` would ask
    /// the project's file system about the path under the pointer; with `NoUrlFinder` set it
    /// returns before that, so the fake file system sees no `metadata` call and nothing is
    /// highlighted.
    #[gpui::test]
    async fn cmd_hover_over_abs_path_runs_no_file_lookup(cx: &mut TestAppContext) {
        // One path with no space, longer than the editor's first row, so its middle is on it.
        let target = format!("/elsewhere/{}/{}/hosts", "a".repeat(150), "b".repeat(150));
        let text = format!("{target}\nplain words here\n");
        let files = [("hover.txt", text.as_str())];
        let fs = crate::commands::file::tests::fake_fs(cx, &files).await;
        let parent = std::path::Path::new(&target).parent().expect("a folder");
        fs::Fs::create_dir(fs.as_ref(), parent)
            .await
            .expect("folders");
        fs.insert_file(&target, b"127.0.0.1 localhost\n".to_vec())
            .await;
        let (window, workspace) =
            crate::commands::file::tests::window_on(cx, fs.clone(), &files).await;
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an editor");
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        let bounds = editor
            .read_with(&cx, |editor, _| editor.last_bounds().copied())
            .expect("the editor is laid out");
        let on_path = gpui::point(
            bounds.origin.x + bounds.size.width * 0.5,
            bounds.origin.y + gpui::px(4.),
        );
        let before = fs.metadata_call_count();
        cx.simulate_mouse_move(on_path, None, Modifiers::command());
        cx.run_until_parked();
        assert_eq!(
            fs.metadata_call_count(),
            before,
            "Cmd-hover asked the file system about the path"
        );
        let highlighted = editor.update(&mut cx, |editor, cx| {
            editor
                .text_highlights(editor::display_map::HighlightKey::HoveredLinkState, cx)
                .is_some()
        });
        assert!(!highlighted, "Cmd-hover took the path as a link");
    }

    /// CFG-DEV-8: a link of a scheme other than http, https, ftp, ftps, sftp and mailto (here
    /// `svn://`, from `uriCustomizedSchemes`) opens only after Tessera's question is answered Open.
    #[gpui::test]
    async fn a_custom_scheme_link_asks_first(cx: &mut TestAppContext) {
        let mut opened = link_document("svn://example.com/", "2", cx).await;
        let link = format!("svn://example.com/{}", "a".repeat(300));
        let (on_link, cx) = (opened.on_link, &mut opened.cx);
        double_click(cx, on_link);
        assert_eq!(cx.opened_url(), None, "opened without asking");
        assert!(cx.has_pending_prompt(), "a question first");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
        double_click(cx, on_link);
        assert!(cx.has_pending_prompt(), "asked again");
        cx.simulate_prompt_answer("Open");
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), Some(link));
    }

    /// A line longer than 64 KiB that a fold hides is never scanned: marking reads only the rows
    /// on screen.
    #[gpui::test]
    async fn a_folded_long_line_is_not_scanned(cx: &mut TestAppContext) {
        let long = format!("http://hidden.example/ {}", "x".repeat(200_000));
        let mut opened = line_document(
            &format!("a\nb\n{long}\nc\nhttp://shown.example/ d"),
            "2",
            cx,
        )
        .await;
        let (editor, cx) = (opened.editor.clone(), &mut opened.cx);
        super::SCANNED_BYTES.with(|b| b.set(0));
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                let hidden = text::Point::new(1, 0)..text::Point::new(3, 0);
                editor.fold_ranges(vec![hidden], false, window, cx);
                editor.set_scroll_position(gpui::point(0., 0.5), window, cx);
                editor.set_scroll_position(gpui::point(0., 0.), window, cx);
            })
        });
        cx.run_until_parked();
        let bytes = super::SCANNED_BYTES.with(|b| b.get());
        assert!(
            bytes < 1_000,
            "scanned {bytes} bytes with the long line folded"
        );
        assert_eq!(underlined(&editor, cx), ["http://shown.example/"]);
    }

    /// A fold in the middle of a 1 MB line leaves its two ends on one display row: only the text
    /// shown on each side of the placeholder is scanned, with its 2 KiB pad outward (the fold side's
    /// pad reaches into the folded text), never the folded megabyte between them.
    #[gpui::test]
    async fn a_fold_inside_a_long_line_scans_only_its_shown_ends(cx: &mut TestAppContext) {
        let filler = "x".repeat(500_000);
        let long = format!(
            "http://start.example/ {filler} http://hidden.example/ {filler} https://end.example/"
        );
        let len = long.len() as u32;
        let mut opened = line_document(&long, "2", cx).await;
        let (editor, cx) = (opened.editor.clone(), &mut opened.cx);
        super::SCANNED_BYTES.with(|b| b.set(0));
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                // 60 bytes each side of the placeholder: the row's 121 columns all show.
                let hidden = text::Point::new(0, 60)..text::Point::new(0, len - 60);
                editor.fold_ranges(vec![hidden], false, window, cx);
                editor.set_scroll_position(gpui::point(0., 0.5), window, cx);
                editor.set_scroll_position(gpui::point(0., 0.), window, cx);
            })
        });
        cx.run_until_parked();
        let bytes = super::SCANNED_BYTES.with(|b| b.get());
        assert!(
            bytes <= 2 * (60 + super::LONG_LINE_PAD) + 64,
            "scanned {bytes} bytes of a 1 MB line folded to 120"
        );
        assert_eq!(
            underlined(&editor, cx),
            ["http://start.example/", "https://end.example/"]
        );
    }

    /// Scrolling inside the same visible lines hits the mark cache without rescanning, and a line
    /// longer than 64 KiB scans only its visible part plus 2 KiB each side.
    #[gpui::test]
    async fn scroll_in_same_lines_uses_cache_and_long_line_scans_window_only(
        cx: &mut TestAppContext,
    ) {
        let body = format!("http://example.com/{}plain\n", "x".repeat(40));
        let mut opened = line_document(&body.repeat(200), "2", cx).await;
        let (editor, cx) = (opened.editor.clone(), &mut opened.cx);
        super::SCAN_CALLS.with(|c| c.set(0));
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_scroll_position(gpui::point(0., 0.25), window, cx);
            })
        });
        cx.run_until_parked();
        let calls = super::SCAN_CALLS.with(|c| c.get());
        assert_eq!(
            calls, 0,
            "scrolling inside the same visible lines must recompute nothing"
        );

        let long_line = format!(
            "http://start.example/ {} https://end.example/",
            "x".repeat(100_000)
        );
        let mut opened = line_document(&long_line, "2", cx).await;
        let (editor, cx) = (opened.editor.clone(), &mut opened.cx);
        assert_eq!(underlined(&editor, cx), ["http://start.example/"]);
        // Zed folds a long line into display rows of a bounded width, so the screen shows
        // `rows` of them; the scan may cover those, the pads, and one probe character.
        let (rows, drows) = cx.update(|_, cx| {
            editor.update(cx, |editor, cx| {
                let rows = editor.visible_line_count().expect("laid out");
                (rows, editor.display_snapshot(cx).max_point().row().0 + 1)
            })
        });
        assert!(drows > 20, "the line spans many display rows");
        // The two short rows after the long line are its last two display rows.
        let long_rows = drows - 2;
        let per_row = long_line.len().div_ceil(long_rows as usize);
        let bound = (rows.ceil() as usize + 2) * per_row + 2 * super::LONG_LINE_PAD + 8;
        assert!(
            bound < long_line.len() / 2,
            "the bound is far below the line"
        );
        for (top, expected) in [
            (f64::from(long_rows / 2), &[][..]),
            // The long line's last rows at the top of the screen, its end link on screen.
            (f64::from(long_rows - 2), &["https://end.example/"][..]),
        ] {
            super::SCANNED_BYTES.with(|b| b.set(0));
            cx.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.set_scroll_position(gpui::point(0., top), window, cx);
                })
            });
            cx.run_until_parked();
            let bytes = super::SCANNED_BYTES.with(|b| b.get());
            let scrolled =
                cx.update(|_, cx| editor.update(cx, |editor, cx| editor.scroll_position(cx)));
            assert!(
                0 < bytes && bytes <= bound,
                "a >64 KiB line scans only the visible part and 2 KiB each side: \
                 scanned {bytes} of {} bytes, bound {bound}, at {top} of {drows} display rows \
                 ({rows} shown), scrolled to {scrolled:?}",
                long_line.len()
            );
            assert_eq!(underlined(&editor, cx), expected, "at display row {top}");
        }
    }
}
