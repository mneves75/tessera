//! Edit › Auto-Completion › Path Completion (`NppCommands.cpp:3882-3884`,
//! `AutoCompletion::showPathCompletion`; docs/spec/06-commands.md, EDIT-PATHC-1). The path before
//! the caret and the folder to list are `npp_core::path_completion`'s; this module reads that
//! folder's listing, nothing else, and shows it in Zed's completion menu.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::Result;
use editor::{CompletionContext, CompletionProvider, Editor, MultiBufferOffset};
use gpui::{Context, Entity, Task, Window};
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
    static TEST_LISTING_DELAY_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static TEST_DIR_ENTRIES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static TEST_LISTINGS_STARTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The limit the tests run under: wide, so a loaded machine does not time out a listing,
    /// except where a test sets [`LISTING_LIMIT`] to exercise it.
    static TEST_LISTING_LIMIT: std::cell::Cell<Duration> =
        const { std::cell::Cell::new(Duration::from_secs(60)) };
}

/// [`LISTING_LIMIT`], or in the tests the limit they set.
fn listing_limit() -> Duration {
    #[cfg(test)]
    let limit = TEST_LISTING_LIMIT.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let limit = LISTING_LIMIT;
    limit
}

/// `folder`'s entries, each with whether it is a folder; `None` when it cannot be read, where
/// `FindFirstFile` fails and Notepad++ shows nothing (`AutoCompletion.cpp:666-667`), or when
/// `deadline` expires. Inspects at most [`MAX_READ_ENTRIES`] entries.
fn listing(folder: &str, deadline: Instant) -> Option<Vec<(String, bool)>> {
    #[cfg(test)]
    {
        let delay = TEST_LISTING_DELAY_MS.with(|d| d.get());
        if delay > 0 {
            let sleep_for = Duration::from_millis(delay);
            let remaining = deadline.saturating_duration_since(Instant::now());
            std::thread::sleep(sleep_for.min(remaining));
            if Instant::now() >= deadline {
                return None;
            }
        }
    }
    let read = std::fs::read_dir(on_disk(&listing_prefix(folder))).ok()?;
    let mut out = Vec::new();
    for entry in read.take(MAX_READ_ENTRIES) {
        if Instant::now() >= deadline {
            return None;
        }
        #[cfg(test)]
        TEST_DIR_ENTRIES_READ.with(|c| c.set(c.get() + 1));
        let Ok(entry) = entry else {
            continue;
        };
        let folder = std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir());
        out.push((entry.file_name().to_string_lossy().into_owned(), folder));
        if out.len() >= npp_core::path_completion::MAX_ENTRIES {
            break;
        }
    }
    Some(out)
}

/// Resolves `raw`'s directory listing off the UI thread within [`LISTING_LIMIT`].
fn resolve_listing(raw: &str) -> Option<(String, Vec<String>, usize)> {
    #[cfg(test)]
    TEST_LISTINGS_STARTED.with(|c| c.set(c.get() + 1));
    let deadline = Instant::now() + listing_limit();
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
/// `showAutoCompletion(rawPath.length(), …)` does (674). The listing runs off the UI thread with
/// at most 4,096 entries read and a 250 ms limit.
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
    let lookup = cx
        .background_executor()
        .spawn(async move { resolve_listing(&raw) });
    let limit = cx.background_executor().timer(listing_limit());
    cx.spawn_in(window, async move |editor, cx| {
        let found = smol::future::or(lookup, async {
            limit.await;
            None
        })
        .await;
        let Some((prefix, lines, chosen)) = found else {
            return Ok(());
        };
        let _ = editor.update_in(cx, |editor, window, cx| {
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
    use gpui::VisualTestContext;

    use crate::commands::edit::tests::{editor_window, send};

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
        cx.run_until_parked();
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

    /// Path Completion of a FIFO path, a stalled directory (> 250 ms), or a >4,096-entry folder
    /// returns to the run loop before any file-system call, and caps the menu at <= 4,096
    /// entries.
    #[gpui::test]
    async fn fifo_and_large_folder_do_not_block_ui_and_cap_entries(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let fifo = root.join("pipe");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo");
        assert!(status.success());

        // Each request returns to the run loop before anything reads the file system: the
        // stat and the listing start only once the main thread is idle, off it. Wall time is
        // not measured, as a shared machine's load would decide it.
        let request = |typed: String, cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.set_text(typed, window, cx);
                editor.move_to_end(&editor::actions::MoveToEnd, window, cx);
            });
            super::TEST_LISTINGS_STARTED.with(|c| c.set(0));
            workspace.update_in(cx, |workspace, window, cx| {
                crate::commands::run("IDM_EDIT_AUTOCOMPLETE_PATH", workspace, window, cx)
                    .expect("performed")
                    .detach();
            });
            assert_eq!(
                super::TEST_LISTINGS_STARTED.with(|c| c.get()),
                0,
                "the request returned before touching the file system"
            );
            cx.run_until_parked();
            assert_eq!(super::TEST_LISTINGS_STARTED.with(|c| c.get()), 1);
        };

        // 1. A FIFO: its stat and listing run off the main thread, and no menu opens.
        request(format!("open {}", fifo.display()), cx);
        assert!(!editor.read_with(cx, |editor, _| editor.has_visible_completions_menu()));

        // 2. A listing that stalls past the 250 ms limit shows nothing.
        std::fs::write(root.join("alpha.txt"), b"x").expect("write");
        super::TEST_LISTING_LIMIT.with(|l| l.set(super::LISTING_LIMIT));
        super::TEST_LISTING_DELAY_MS.with(|d| d.set(400));
        request(format!("open {}/", root.display()), cx);
        super::TEST_LISTING_DELAY_MS.with(|d| d.set(0));
        super::TEST_LISTING_LIMIT.with(|l| l.set(std::time::Duration::from_secs(60)));
        assert!(
            !editor.read_with(cx, |editor, _| editor.has_visible_completions_menu()),
            "a listing past the limit opens no menu"
        );

        // 3. A folder of 100,000 entries reads at most 4,096 of them.
        let big = root.join("many");
        std::fs::create_dir(&big).expect("mkdir");
        for i in 0..100_000 {
            std::fs::write(big.join(format!("f{i:06}")), b"").expect("seed");
        }
        super::TEST_DIR_ENTRIES_READ.with(|c| c.set(0));
        request(format!("open {}/", big.display()), cx);
        let read = super::TEST_DIR_ENTRIES_READ.with(|c| c.get());
        assert!(
            read <= 4_096,
            "read_dir must stop at <= 4,096 entries, read {read}"
        );
        let count = editor.read_with(cx, |editor, _| {
            editor
                .current_completions()
                .map_or(0, |completions| completions.len())
        });
        assert!(
            count > 0 && count <= 4_096,
            "menu count {count} out of range"
        );
    }
}
