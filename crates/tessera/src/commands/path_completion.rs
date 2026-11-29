//! Edit › Auto-Completion › Path Completion (`NppCommands.cpp:3882-3884`,
//! `AutoCompletion::showPathCompletion`; docs/spec/06-commands.md, EDIT-PATHC-1). The path before
//! the caret and the folder to list are `npp_core::path_completion`'s; this module reads that
//! folder's listing, nothing else, and shows it in Zed's completion menu.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use editor::{CompletionContext, CompletionProvider, Editor, MultiBufferOffset};
use gpui::{Context, Entity, EntityId, Global, Task, Window};
use language::{Buffer, CodeLabel};
use npp_core::path_completion::{
    Kind, entries, folder_to_list, listing_prefix, lookbehind, raw_path, selected,
};
use project::{Completion, CompletionResponse, CompletionSource};
use workspace::Workspace;

/// At most 4,096 directory entries inspected per Path Completion listing.
const MAX_READ_ENTRIES: usize = 4_096;

/// Maximum time spent resolving and listing the folder off the UI thread.
const LISTING_LIMIT: Duration = Duration::from_millis(250);

/// How long a lookup's thread counts as running: one still in a file-system call after this is
/// stuck (an unresponsive mount), and the next request starts a lookup of its own.
const STUCK_AFTER: Duration = Duration::from_secs(2);

/// The most lookup threads alive at once, stuck ones included; past it a request lists nothing.
const MAX_THREADS: usize = 4;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: a directory listing (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &["IDM_EDIT_AUTOCOMPLETE_PATH"];

pub(crate) fn run(
    _: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    match workspace.active_item_as::<Editor>(cx) {
        Some(editor) => editor.update(cx, |editor, cx| show(editor, window, cx)),
        None => super::done(),
    }
}

/// `path` on disk: a leading `~` is the home folder (macOS adaptation, EDIT-PATHC-1).
fn on_disk(path: &str) -> std::path::PathBuf {
    match path.strip_prefix('~') {
        Some(rest) => {
            let home = std::env::var_os("HOME").unwrap_or_default();
            std::path::PathBuf::from(format!("{}{rest}", home.to_string_lossy()))
        }
        None => path.into(),
    }
}

/// What `path` names on disk, following links as `GetFileAttributes` does.
fn kind(path: &str) -> Option<Kind> {
    let metadata = std::fs::metadata(on_disk(path)).ok()?;
    Some(if metadata.is_dir() {
        Kind::Folder
    } else {
        Kind::File
    })
}

#[cfg(test)]
thread_local! {
    /// The limits the tests run under, the request's wait and the thread's deadline apart: wide,
    /// so a loaded machine does not time out a listing, except where a test sets one.
    static TEST_LISTING_LIMIT: Cell<Duration> = const { Cell::new(Duration::from_secs(60)) };
    static TEST_THREAD_LIMIT: Cell<Duration> = const { Cell::new(Duration::from_secs(60)) };
}

/// How long a request waits for its listing: [`LISTING_LIMIT`], or in the tests their limit.
fn listing_limit() -> Duration {
    #[cfg(test)]
    let limit = TEST_LISTING_LIMIT.with(Cell::get);
    #[cfg(not(test))]
    let limit = LISTING_LIMIT;
    limit
}

/// How long a lookup's thread lists before it gives up: [`LISTING_LIMIT`], or in the tests
/// their limit.
fn thread_limit() -> Duration {
    #[cfg(test)]
    let limit = TEST_THREAD_LIMIT.with(Cell::get);
    #[cfg(not(test))]
    let limit = LISTING_LIMIT;
    limit
}

/// The app's Path Completion lookups. Each runs on a thread of its own, so a folder that stalls
/// holds that thread and never the shared executor. One runs at a time: a request while the
/// newest runs lists nothing, until it has run [`STUCK_AFTER`], and at most [`MAX_THREADS`]
/// threads live, stuck ones included. Only each editor's latest request shows its listing.
#[derive(Default)]
struct Lookups {
    /// The lookup threads alive.
    threads: Arc<AtomicUsize>,
    /// When the newest lookup started, on the executor's clock, and whether its thread ended.
    newest: Option<(Instant, Arc<AtomicBool>)>,
    latest: HashMap<EntityId, u64>,
    next: u64,
    #[cfg(test)]
    probe: Probe,
}

impl Global for Lookups {}

/// Counts the lookup's thread out of [`Lookups`] when it ends, a panic included.
struct Running {
    threads: Arc<AtomicUsize>,
    ended: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Release);
        self.threads.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Zed's id of the completion menu `editor` shows, if one shows.
fn menu_shown(editor: &Editor) -> Option<usize> {
    if !editor.has_visible_completions_menu() {
        return None;
    }
    match editor.context_menu().borrow().as_ref() {
        Some(editor::code_context_menus::CodeContextMenu::Completions(menu)) => Some(menu.id),
        _ => None,
    }
}

/// What the tests see of the lookup threads and requests, and the gate that holds the lookups
/// started while it is closed before the file system.
#[cfg(test)]
#[derive(Clone, Default)]
struct Probe {
    spawned: Arc<AtomicUsize>,
    started: Arc<AtomicUsize>,
    /// Requests whose wait for a listing is over, answered or not.
    settled: Arc<AtomicUsize>,
    gate: Arc<std::sync::Mutex<Option<Arc<Gate>>>>,
    ended: Arc<(std::sync::Mutex<usize>, std::sync::Condvar)>,
}

/// Whether a gate is closed, and its wake-up.
#[cfg(test)]
type Gate = (std::sync::Mutex<bool>, std::sync::Condvar);

#[cfg(test)]
impl Probe {
    const WAIT: Duration = Duration::from_secs(30);

    /// Closes a new gate for the lookups started from now on, or opens the closed one.
    fn hold(&self, held: bool) {
        let mut gate = self.gate.lock().expect("gate");
        if held {
            *gate = Some(Arc::new((
                std::sync::Mutex::new(true),
                std::sync::Condvar::new(),
            )));
        } else if let Some(gate) = gate.take() {
            Self::open(&gate);
        }
    }

    /// Lets the lookups started from now on pass, and keeps the gate of those held, to open.
    fn keep_held(&self) -> Arc<Gate> {
        self.gate
            .lock()
            .expect("gate")
            .take()
            .expect("a closed gate")
    }

    fn open(gate: &Gate) {
        let (lock, wake) = gate;
        *lock.lock().expect("gate") = false;
        wake.notify_all();
    }

    /// The gate a lookup started now waits at.
    fn gate(&self) -> Option<Arc<Gate>> {
        self.gate.lock().expect("gate").clone()
    }

    fn wait_released(gate: Option<&Gate>) {
        let Some((lock, wake)) = gate else { return };
        let (_gate, timeout) = wake
            .wait_timeout_while(lock.lock().expect("gate"), Self::WAIT, |held| *held)
            .expect("gate");
        assert!(!timeout.timed_out(), "a held lookup was never released");
    }

    fn end(&self) {
        let (lock, wake) = &*self.ended;
        *lock.lock().expect("ended") += 1;
        wake.notify_all();
    }

    fn wait_ended(&self, count: usize) {
        let (lock, wake) = &*self.ended;
        let (_ended, timeout) = wake
            .wait_timeout_while(lock.lock().expect("ended"), Self::WAIT, |ended| {
                *ended < count
            })
            .expect("ended");
        assert!(!timeout.timed_out(), "{count} lookups never ended");
    }

    fn wait_started(&self, count: usize) {
        let since = Instant::now();
        while self.started.load(Ordering::SeqCst) < count {
            assert!(
                since.elapsed() < Self::WAIT,
                "{count} lookups never started"
            );
            std::thread::yield_now();
        }
    }
}

/// `folder`'s entries, each with whether it is a folder; `None` when it cannot be read, where
/// `FindFirstFile` fails and Notepad++ shows nothing (`AutoCompletion.cpp:666-667`), or when
/// `deadline` expires.
fn listing(folder: &str, deadline: Instant) -> Option<Vec<(String, bool)>> {
    let read = std::fs::read_dir(on_disk(&listing_prefix(folder))).ok()?;
    inspect(
        read.map(|entry| {
            let entry = entry.ok()?;
            let folder = std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir());
            Some((entry.file_name().to_string_lossy().into_owned(), folder))
        }),
        deadline,
    )
}

/// The entries of the first [`MAX_READ_ENTRIES`] of `entries`, a failed one (`None`) skipped, at
/// most `MAX_ENTRIES` of them; `None` once `deadline` passes.
fn inspect(
    entries: impl Iterator<Item = Option<(String, bool)>>,
    deadline: Instant,
) -> Option<Vec<(String, bool)>> {
    let mut out = Vec::new();
    for entry in entries.take(MAX_READ_ENTRIES) {
        if Instant::now() >= deadline {
            return None;
        }
        let Some(entry) = entry else {
            continue;
        };
        out.push(entry);
        if out.len() >= npp_core::path_completion::MAX_ENTRIES {
            break;
        }
    }
    Some(out)
}

/// Resolves `raw`'s directory listing, giving up at `deadline`.
fn resolve_listing(raw: &str, deadline: Instant) -> Option<(String, Vec<String>, usize)> {
    let folder = folder_to_list(raw, kind)?;
    if Instant::now() >= deadline {
        return None;
    }
    let names = listing(folder, deadline)?;
    let prefix = listing_prefix(folder);
    let lines = entries(folder, names);
    let chosen = selected(&lines, raw)?;
    Some((prefix, lines, chosen))
}

/// Opens the menu of the paths that complete the one before the caret, on the first entry that
/// starts with the typed path; nothing when there is none, it names a file, its folder cannot be
/// listed, or no entry starts with it. Choosing an entry replaces the typed path, as
/// `showAutoCompletion(rawPath.length(), …)` does (674). The listing runs on its own thread, one
/// at a time ([`Lookups`]), with at most 4,096 entries read and a 250 ms limit.
fn show(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> super::Done {
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return super::done();
    };
    let snapshot = editor.display_snapshot(cx);
    let caret = editor
        .selections
        .newest::<MultiBufferOffset>(&snapshot)
        .head()
        .0;
    let buffer_id = buffer.entity_id();
    let version = buffer.read(cx).version();
    let snapshot = buffer.read(cx).snapshot();
    let start = caret.saturating_sub(npp_core::path_completion::LOOKBEHIND + 3);
    let start = snapshot.clip_offset(start, text::Bias::Right);
    let before: String = snapshot.text_for_range(start..caret).collect();
    let Some(raw) = raw_path(lookbehind(&before, before.len())) else {
        return super::done();
    };
    let raw_start = snapshot.anchor_before(caret - raw.len());
    let end = snapshot.anchor_after(caret);
    let raw = raw.to_owned();
    let editor_id = cx.entity_id();
    let now = cx.background_executor().now();
    let lookups = cx.default_global::<Lookups>();
    let newest_runs = lookups.newest.as_ref().is_some_and(|(started, ended)| {
        !ended.load(Ordering::Acquire) && now.saturating_duration_since(*started) < STUCK_AFTER
    });
    if newest_runs || lookups.threads.load(Ordering::Acquire) >= MAX_THREADS {
        return super::done();
    }
    let ended = Arc::new(AtomicBool::new(false));
    lookups.threads.fetch_add(1, Ordering::AcqRel);
    let running = Running {
        threads: lookups.threads.clone(),
        ended: ended.clone(),
    };
    lookups.newest = Some((now, ended));
    lookups.next += 1;
    let request = lookups.next;
    lookups.latest.insert(editor_id, request);
    #[cfg(test)]
    let probe = lookups.probe.clone();
    #[cfg(test)]
    probe.spawned.fetch_add(1, Ordering::SeqCst);
    #[cfg(test)]
    let gate = probe.gate();
    let deadline = Instant::now() + thread_limit();
    let (answer, found) = futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("Path Completion".into())
        .spawn(move || {
            #[cfg(test)]
            {
                probe.started.fetch_add(1, Ordering::SeqCst);
                Probe::wait_released(gate.as_deref());
            }
            answer.send(resolve_listing(&raw, deadline)).ok();
            drop(running);
            #[cfg(test)]
            probe.end();
        });
    if spawned.is_err() {
        return super::done();
    }
    // Any change to the completion menu shown, an open, a close or another menu, while the
    // lookup runs.
    let menu = menu_shown(editor);
    let menu_changed = Rc::new(Cell::new(false));
    let changed = menu_changed.clone();
    let watch = cx.observe_self(move |editor, _| {
        if menu_shown(editor) != menu {
            changed.set(true);
        }
    });
    let limit = cx.background_executor().timer(listing_limit());
    #[cfg(test)]
    let settled = cx.global::<Lookups>().probe.settled.clone();
    cx.spawn_in(window, async move |editor, cx| {
        let found = smol::future::or(async { found.await.ok().flatten() }, async {
            limit.await;
            None
        })
        .await;
        #[cfg(test)]
        settled.fetch_add(1, Ordering::SeqCst);
        let Some((prefix, lines, chosen)) = found else {
            return Ok(());
        };
        let _ = editor.update_in(cx, |editor, window, cx| {
            // The answer belongs to this editor's latest request, with the menu as it was then.
            let latest = cx
                .try_global::<Lookups>()
                .and_then(|lookups| lookups.latest.get(&editor_id).copied());
            drop(watch);
            if latest != Some(request) || menu_changed.get() || menu_shown(editor) != menu {
                return;
            }
            let Some(current) = editor.buffer().read(cx).as_singleton() else {
                return;
            };
            if current.entity_id() != buffer_id || current.read(cx).version() != version {
                return;
            }
            let display = editor.display_snapshot(cx);
            let now_caret = editor
                .selections
                .newest::<MultiBufferOffset>(&display)
                .head()
                .0;
            if now_caret != caret {
                return;
            }
            let completions = lines
                .into_iter()
                .map(|line| Completion {
                    replace_range: raw_start..end,
                    label: CodeLabel {
                        filter_range: prefix.len()..line.len(),
                        text: line.clone(),
                        runs: Vec::new(),
                    },
                    new_text: line,
                    documentation: None,
                    source: CompletionSource::Custom,
                    icon_path: None,
                    icon_color: None,
                    match_start: None,
                    snippet_deduplication_key: None,
                    insert_text_mode: None,
                    confirm: None,
                    group: None,
                })
                .collect();
            let fallback = editor
                .project()
                .map(|project| Rc::new(project.clone()) as Rc<dyn CompletionProvider>);
            editor.set_completion_provider(Some(Rc::new(PathCompletions {
                pending: RefCell::new(Some(completions)),
                fallback,
            })));
            editor.show_completions(&editor::actions::ShowCompletions, window, cx);
            // Zed builds the menu on its first item; once it shows, move to the chosen one.
            let watch: Rc<RefCell<Option<gpui::Subscription>>> = Rc::default();
            let slot = watch.clone();
            let this = cx.entity();
            *watch.borrow_mut() =
                Some(cx.observe_in(&this, window, move |editor, _, window, cx| {
                    if !editor.has_visible_completions_menu() {
                        return;
                    }
                    if slot.borrow_mut().take().is_some() {
                        for _ in 0..chosen {
                            editor.context_menu_next(&editor::actions::ContextMenuNext, window, cx);
                        }
                    }
                }));
        });
        Ok(())
    })
}

/// Zed's project provider with one path listing waiting: the next menu opened shows the listing,
/// in its order and unfiltered, as Scintilla's box lists every entry; every later one is the
/// project's again.
struct PathCompletions {
    pending: RefCell<Option<Vec<Completion>>>,
    fallback: Option<Rc<dyn CompletionProvider>>,
}

impl CompletionProvider for PathCompletions {
    fn completions(
        &self,
        buffer: &Entity<Buffer>,
        buffer_position: text::Anchor,
        trigger: CompletionContext,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Task<Result<Vec<CompletionResponse>>> {
        if let Some(completions) = self.pending.borrow_mut().take() {
            return Task::ready(Ok(vec![CompletionResponse {
                completions,
                display_options: Default::default(),
                is_incomplete: false,
            }]));
        }
        match &self.fallback {
            Some(fallback) => fallback.completions(buffer, buffer_position, trigger, window, cx),
            None => Task::ready(Ok(Vec::new())),
        }
    }

    fn resolve_completions(
        &self,
        buffer: Entity<Buffer>,
        completion_indices: Vec<usize>,
        completions: Rc<RefCell<Box<[Completion]>>>,
        cx: &mut Context<Editor>,
    ) -> Task<Result<bool>> {
        match &self.fallback {
            Some(fallback) => {
                fallback.resolve_completions(buffer, completion_indices, completions, cx)
            }
            None => Task::ready(Ok(false)),
        }
    }

    fn apply_additional_edits_for_completion(
        &self,
        buffer: Entity<Buffer>,
        completions: Rc<RefCell<Box<[Completion]>>>,
        completion_index: usize,
        push_to_history: bool,
        all_commit_ranges: Vec<std::ops::Range<language::Anchor>>,
        cx: &mut Context<Editor>,
    ) -> Task<Result<Option<language::Transaction>>> {
        let custom = completions
            .borrow()
            .get(completion_index)
            .is_some_and(|completion| matches!(completion.source, CompletionSource::Custom));
        match &self.fallback {
            Some(fallback) if !custom => fallback.apply_additional_edits_for_completion(
                buffer,
                completions,
                completion_index,
                push_to_history,
                all_commit_ranges,
                cx,
            ),
            _ => Task::ready(Ok(None)),
        }
    }

    fn is_completion_trigger(
        &self,
        buffer: &Entity<Buffer>,
        position: language::Anchor,
        text: &str,
        trigger_in_words: bool,
        cx: &mut Context<Editor>,
    ) -> bool {
        self.fallback.as_ref().is_some_and(|fallback| {
            fallback.is_completion_trigger(buffer, position, text, trigger_in_words, cx)
        })
    }

    fn sort_completions(&self) -> bool {
        self.pending.borrow().is_none()
            && self
                .fallback
                .as_ref()
                .is_none_or(|fallback| fallback.sort_completions())
    }

    fn filter_completions(&self) -> bool {
        self.pending.borrow().is_none()
            && self
                .fallback
                .as_ref()
                .is_none_or(|fallback| fallback.filter_completions())
    }

    fn show_snippets(&self) -> bool {
        self.pending.borrow().is_none()
            && self
                .fallback
                .as_ref()
                .is_some_and(|fallback| fallback.show_snippets())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use gpui::VisualTestContext;

    use crate::commands::edit::tests::{editor_window, send};

    /// The lookup threads' probe, shared with the app.
    fn probe(cx: &mut VisualTestContext) -> super::Probe {
        cx.update(|_, cx| cx.default_global::<super::Lookups>().probe.clone())
    }

    /// Waits for every lookup thread started to end, then for their answers to be shown.
    fn settle(cx: &mut VisualTestContext) {
        let probe = probe(cx);
        probe.wait_ended(probe.spawned.load(Ordering::SeqCst));
        cx.run_until_parked();
    }

    /// The path before the caret lists its folder: full paths, folders with a trailing `/`, and
    /// choosing one replaces the typed path (`AutoCompletion.cpp:607-676`). A file's path shows
    /// nothing (583-586).
    #[gpui::test]
    async fn path_completion_lists_the_folder_and_replaces_the_path(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        std::fs::write(root.join("notes.txt"), b"x").expect("write");
        std::fs::create_dir(root.join("Apps")).expect("mkdir");
        let root = root.to_string_lossy().into_owned();

        let typed = format!("open {root}/no");
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text(typed.clone(), window, cx)
        });
        editor.update_in(cx, |editor, window, cx| {
            editor.move_to_end(&editor::actions::MoveToEnd, window, cx)
        });
        send("IDM_EDIT_AUTOCOMPLETE_PATH", &workspace, cx);
        settle(cx);
        let shown: Vec<String> = editor.read_with(cx, |editor, _| {
            editor
                .current_completions()
                .expect("the menu is open")
                .iter()
                .map(|completion| completion.new_text.clone())
                .collect()
        });
        assert_eq!(
            shown,
            [format!("{root}/Apps/"), format!("{root}/notes.txt")]
        );
        editor.update_in(cx, |editor, window, cx| {
            editor
                .confirm_completion(&editor::actions::ConfirmCompletion::default(), window, cx)
                .expect("confirmed")
                .detach()
        });
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            format!("open {root}/notes.txt")
        );

        editor.update_in(cx, |editor, window, cx| {
            editor.move_to_end(&editor::actions::MoveToEnd, window, cx)
        });
        send("IDM_EDIT_AUTOCOMPLETE_PATH", &workspace, cx);
        settle(cx);
        assert!(!editor.read_with(cx, |editor, _| editor.has_visible_completions_menu()));
    }

    /// Types `text`, asks for Path Completion and gives what Enter puts in, or None when no menu
    /// opens.
    async fn complete(
        text: &str,
        workspace: &gpui::Entity<workspace::Workspace>,
        editor: &gpui::Entity<editor::Editor>,
        cx: &mut VisualTestContext,
    ) -> Option<String> {
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text(text.to_owned(), window, cx);
            editor.move_to_end(&editor::actions::MoveToEnd, window, cx)
        });
        send("IDM_EDIT_AUTOCOMPLETE_PATH", workspace, cx);
        settle(cx);
        if !editor.read_with(cx, |editor, _| editor.has_visible_completions_menu()) {
            return None;
        }
        editor.update_in(cx, |editor, window, cx| {
            editor
                .confirm_completion(&editor::actions::ConfirmCompletion::default(), window, cx)
                .expect("confirmed")
                .detach()
        });
        cx.run_until_parked();
        Some(editor.read_with(cx, |editor, cx| editor.text(cx)))
    }

    /// Scintilla's box lists every entry and opens on the first that starts with the typed
    /// path, ignoring case; with none it hides (`AutoCompletion.cpp:671-674`). Not a fuzzy
    /// match: `ps` is inside `Apps` but starts nothing.
    #[gpui::test]
    async fn the_menu_opens_on_the_first_prefix_match(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        for name in ["a.md", "b.txt"] {
            std::fs::write(root.join(name), b"x").expect("write");
        }
        std::fs::create_dir(root.join("Apps")).expect("mkdir");
        let root = root.to_string_lossy().into_owned();
        assert_eq!(
            complete(&format!("{root}/aP"), &workspace, &editor, cx).await,
            Some(format!("{root}/Apps/"))
        );
        assert_eq!(
            complete(&format!("{root}/B"), &workspace, &editor, cx).await,
            Some(format!("{root}/b.txt"))
        );
        assert_eq!(
            complete(&format!("{root}/ps"), &workspace, &editor, cx).await,
            None
        );
    }

    /// `~/` names the home folder and stays `~/` in the entries (macOS adaptation, EDIT-PATHC-1).
    #[gpui::test]
    async fn a_tilde_path_lists_the_home_folder(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME"));
        let first = super::entries(
            "~",
            std::fs::read_dir(&home).expect("home").filter_map(|entry| {
                let entry = entry.ok()?;
                let folder = std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir());
                Some((entry.file_name().to_string_lossy().into_owned(), folder))
            }),
        )
        .into_iter()
        .next()
        .expect("a home entry");
        assert_eq!(
            complete("open ~/", &workspace, &editor, cx).await,
            Some(format!("open {first}"))
        );
    }

    /// The lookup runs on its own thread and the command returns while it is held before the
    /// file system; a second request while it runs starts no other; an answer shows only for its
    /// editor's latest request with the completion menu unchanged since, not after a menu opened,
    /// opened and closed, dismissed and opened again, or replaced while it showed; a FIFO shows
    /// nothing, and a request stops waiting at the 250 ms limit while its thread is still held.
    #[gpui::test]
    async fn a_lookup_runs_alone_off_the_ui_thread_and_answers_only_its_request(
        cx: &mut gpui::TestAppContext,
    ) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        std::fs::write(root.join("alpha.txt"), b"x").expect("write");
        let fifo = root.join("pipe");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo");
        assert!(status.success());
        let probe = probe(cx);
        let spawned = || probe.spawned.load(Ordering::SeqCst);
        let request = |typed: &str, cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.set_text(typed.to_owned(), window, cx);
                editor.move_to_end(&editor::actions::MoveToEnd, window, cx);
            });
            workspace.update_in(cx, |workspace, window, cx| {
                crate::commands::run("IDM_EDIT_AUTOCOMPLETE_PATH", workspace, window, cx)
                    .expect("performed")
                    .detach();
            });
        };
        // Path Completion again, at the same caret in the same text.
        let again = |cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                crate::commands::run("IDM_EDIT_AUTOCOMPLETE_PATH", workspace, window, cx)
                    .expect("performed")
                    .detach();
            });
        };
        let dismiss = |cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.dismiss_menus_and_popups(true, window, cx);
            });
        };
        let menu = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| {
                editor
                    .current_completions()
                    .filter(|_| editor.has_visible_completions_menu())
                    .map(|completions| completions.len())
            })
        };
        let first = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| {
                editor
                    .current_completions()
                    .filter(|_| editor.has_visible_completions_menu())
                    .map(|completions| completions[0].label.text.clone())
            })
        };
        // Another completion menu, of one entry, at the caret.
        let open_other = |entry: &str, cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                let buffer = editor.buffer().read(cx).as_singleton().expect("one buffer");
                let at = buffer.read(cx).snapshot().anchor_before(0usize);
                let other = vec![project::Completion {
                    replace_range: at..at,
                    label: language::CodeLabel {
                        filter_range: 0..entry.len(),
                        text: entry.into(),
                        runs: Vec::new(),
                    },
                    new_text: entry.into(),
                    documentation: None,
                    source: project::CompletionSource::Custom,
                    icon_path: None,
                    icon_color: None,
                    match_start: None,
                    snippet_deduplication_key: None,
                    insert_text_mode: None,
                    confirm: None,
                    group: None,
                }];
                editor.set_completion_provider(Some(std::rc::Rc::new(super::PathCompletions {
                    pending: std::cell::RefCell::new(Some(other)),
                    fallback: None,
                })));
                editor.show_completions(&editor::actions::ShowCompletions, window, cx);
            });
            cx.run_until_parked();
        };
        let listed = format!("open {}/", root.display());

        // 1. Held before the file system: the command has returned, and nothing shows until the
        //    lookup ends. A second request meanwhile starts no second lookup.
        probe.hold(true);
        request(&listed, cx);
        probe.wait_started(1);
        cx.run_until_parked();
        assert_eq!(menu(cx), None, "the held lookup has not answered");
        again(cx);
        assert_eq!(spawned(), 1, "one lookup at a time");
        probe.hold(false);
        settle(cx);
        assert_eq!(menu(cx), Some(2), "the held lookup answers once it ends");

        // 2. An answer that arrives after a later request of its editor is not shown.
        dismiss(cx);
        request(&listed, cx);
        probe.wait_ended(2);
        probe.hold(true);
        again(cx);
        probe.wait_started(3);
        cx.run_until_parked();
        assert_eq!(menu(cx), None, "the superseded answer is dropped");
        probe.hold(false);
        settle(cx);
        assert_eq!(menu(cx), Some(2), "the latest request answers");

        // 3. An answer is not shown over a menu opened after its request, nor after one opened
        //    and closed, nor over one dismissed and opened again at the same caret.
        dismiss(cx);
        probe.hold(true);
        request(&listed, cx);
        probe.wait_started(4);
        open_other("other", cx);
        assert_eq!(menu(cx), Some(1), "the other menu is open");
        probe.hold(false);
        settle(cx);
        assert_eq!(menu(cx), Some(1), "the late answer leaves the other menu");

        dismiss(cx);
        probe.hold(true);
        request(&listed, cx);
        probe.wait_started(5);
        open_other("other", cx);
        dismiss(cx);
        probe.hold(false);
        settle(cx);
        assert_eq!(
            menu(cx),
            None,
            "a menu opened and closed meanwhile drops the answer"
        );

        request(&listed, cx);
        settle(cx);
        open_other("other", cx);
        probe.hold(true);
        again(cx);
        probe.wait_started(7);
        dismiss(cx);
        open_other("other", cx);
        assert_eq!(menu(cx), Some(1), "the other menu is open again");
        probe.hold(false);
        settle(cx);
        assert_eq!(
            menu(cx),
            Some(1),
            "a menu opened again meanwhile keeps the answer out"
        );

        // A shown menu replaced at the same caret. Zed keeps a complete menu for the same word
        // and hides any menu where no word precedes the caret, so the word is `al` and the menus
        // are incomplete, as a language server's list can be. Zed notifies while it swaps the
        // menus (`completions.rs:767`, `code_context_menus.rs:659`), which the visibility watch
        // sees; its snippet choices swap them at once (`editor.rs:5008`), with only a new id.
        let incomplete = |cx: &mut VisualTestContext| {
            editor.update(cx, |editor, _| {
                if let Some(editor::code_context_menus::CodeContextMenu::Completions(menu)) =
                    editor.context_menu().borrow_mut().as_mut()
                {
                    menu.is_incomplete = true;
                }
            });
        };
        dismiss(cx);
        request(&format!("{listed}al"), cx);
        settle(cx);
        dismiss(cx);
        open_other("alias", cx);
        incomplete(cx);
        probe.hold(true);
        again(cx);
        probe.wait_started(9);
        assert_eq!(first(cx).as_deref(), Some("alias"), "the menu shows");
        open_other("alibi", cx);
        incomplete(cx);
        assert_eq!(first(cx).as_deref(), Some("alibi"), "the menu is replaced");
        probe.hold(false);
        settle(cx);
        assert_eq!(
            first(cx).as_deref(),
            Some("alibi"),
            "a menu replaced meanwhile keeps the answer out"
        );

        dismiss(cx);
        open_other("alias", cx);
        incomplete(cx);
        probe.hold(true);
        again(cx);
        probe.wait_started(10);
        assert_eq!(first(cx).as_deref(), Some("alias"), "the menu shows again");
        editor.update(cx, |editor, cx| {
            if let Some(editor::code_context_menus::CodeContextMenu::Completions(menu)) =
                editor.context_menu().borrow_mut().as_mut()
            {
                menu.id += 1_000;
            }
            cx.notify();
        });
        probe.hold(false);
        settle(cx);
        assert_eq!(
            first(cx).as_deref(),
            Some("alias"),
            "a menu swapped at once keeps the answer out"
        );

        // 4. A FIFO's stat and listing run on the lookup's thread, and no menu opens.
        dismiss(cx);
        request(&format!("open {}", fifo.display()), cx);
        settle(cx);
        assert_eq!(menu(cx), None);

        // 5. The request stops waiting at the 250 ms limit while its thread is still held, with
        //    the thread's own deadline far away; the answer the thread then gives shows nothing.
        super::TEST_LISTING_LIMIT.with(|limit| limit.set(super::LISTING_LIMIT));
        probe.hold(true);
        request(&listed, cx);
        probe.wait_started(12);
        let settled = probe.settled.load(Ordering::SeqCst);
        cx.executor().advance_clock(super::LISTING_LIMIT);
        cx.run_until_parked();
        assert_eq!(
            probe.settled.load(Ordering::SeqCst),
            settled + 1,
            "the request no longer waits"
        );
        assert_eq!(probe.started.load(Ordering::SeqCst), 12);
        probe.wait_ended(11);
        probe.hold(false);
        settle(cx);
        super::TEST_LISTING_LIMIT.with(|limit| limit.set(std::time::Duration::from_secs(60)));
        assert_eq!(menu(cx), None, "a listing past the limit opens no menu");
    }

    /// A lookup stuck in the file system (an unresponsive mount) counts as running for 2 s: a
    /// request then lists another folder on a thread of its own; at most 4 threads live, stuck
    /// ones included once their request stopped waiting at 250 ms, and past them a request
    /// starts none.
    #[gpui::test]
    async fn a_stuck_lookup_stops_blocking_path_completion_after_two_seconds(
        cx: &mut gpui::TestAppContext,
    ) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let stuck_folder = tempfile::tempdir().expect("folder");
        let healthy = tempfile::tempdir().expect("folder");
        let healthy = healthy.path().canonicalize().expect("canonical");
        std::fs::write(healthy.join("beta.txt"), b"x").expect("write");
        let probe = probe(cx);
        let spawned = || probe.spawned.load(Ordering::SeqCst);
        let request = |typed: &str, cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.dismiss_menus_and_popups(true, window, cx);
                editor.set_text(typed.to_owned(), window, cx);
                editor.move_to_end(&editor::actions::MoveToEnd, window, cx);
            });
            workspace.update_in(cx, |workspace, window, cx| {
                crate::commands::run("IDM_EDIT_AUTOCOMPLETE_PATH", workspace, window, cx)
                    .expect("performed")
                    .detach();
            });
        };
        let menu = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| {
                editor
                    .current_completions()
                    .filter(|_| editor.has_visible_completions_menu())
                    .map(|completions| completions.len())
            })
        };
        let stuck = format!("open {}/", stuck_folder.path().display());
        super::TEST_LISTING_LIMIT.with(|limit| limit.set(super::LISTING_LIMIT));
        let mut gates = Vec::new();
        // A lookup held in the file system, its request past the 250 ms wait.
        let stick = |cx: &mut VisualTestContext, gates: &mut Vec<_>| {
            probe.hold(true);
            request(&stuck, cx);
            probe.wait_started(spawned());
            gates.push(probe.keep_held());
            cx.run_until_parked();
            let settled = probe.settled.load(Ordering::SeqCst);
            cx.executor().advance_clock(super::LISTING_LIMIT);
            cx.run_until_parked();
            assert_eq!(
                probe.settled.load(Ordering::SeqCst),
                settled + 1,
                "the request stops waiting"
            );
        };

        stick(cx, &mut gates);
        request(&format!("open {}/", healthy.display()), cx);
        assert_eq!(spawned(), 1, "the stuck lookup still runs");
        cx.executor().advance_clock(super::STUCK_AFTER);
        request(&format!("open {}/", healthy.display()), cx);
        assert_eq!(spawned(), 2, "past 2 s, another lookup starts");
        probe.wait_ended(1);
        cx.run_until_parked();
        assert_eq!(menu(cx), Some(1), "the healthy folder is listed");

        for _ in 0..super::MAX_THREADS - 1 {
            cx.executor().advance_clock(super::STUCK_AFTER);
            stick(cx, &mut gates);
        }
        cx.executor().advance_clock(super::STUCK_AFTER);
        request(&format!("open {}/", healthy.display()), cx);
        assert_eq!(
            spawned(),
            1 + super::MAX_THREADS,
            "4 stuck threads, no longer waited for, start no fifth"
        );
        for gate in &gates {
            super::Probe::open(gate);
        }
        probe.wait_ended(1 + super::MAX_THREADS);
        cx.run_until_parked();
        super::TEST_LISTING_LIMIT.with(|limit| limit.set(std::time::Duration::from_secs(60)));
    }

    /// The 4,096-entry inspection cap stops a listing whose entries mostly fail, well before the
    /// 2,000 entries it may keep.
    #[test]
    fn the_inspection_cap_stops_a_listing_of_failed_entries() {
        let inspected = std::cell::Cell::new(0);
        let entries = (0..10_000).map(|i| {
            inspected.set(inspected.get() + 1);
            (i % 10 == 0).then(|| (format!("f{i:05}"), false))
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let kept = super::inspect(entries, deadline).expect("listed");
        assert_eq!(inspected.get(), super::MAX_READ_ENTRIES);
        assert_eq!(kept.len(), super::MAX_READ_ENTRIES.div_ceil(10));
        assert!(kept.len() < npp_core::path_completion::MAX_ENTRIES);
    }
}
