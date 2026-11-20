//! Large-file mode (docs/spec/03-editing.md, VIEW-LARGE-1): the flag a document's read sets
//! (`Buffer.cpp:975-1001`), what it turns off here (word wrap; styling in `highlight.rs`,
//! snapshots in `lifecycle.rs`, language detection in [`Documents::adopt`], backup on save in
//! `fs.rs`), the gates other features call, and the 2 GB question (`Buffer.cpp:2042-2084`).

use std::path::{Path, PathBuf};

use editor::Editor;
use futures::{StreamExt as _, channel::mpsc};
use gpui::{App, Context, EntityId, PromptLevel};
use npp_core::large_file::Restriction;

use super::{Documents, global};

/// config.xml's `largeFileRestriction`, as the Preferences dialog last left it.
pub(crate) fn restriction(cx: &App) -> Restriction {
    cx.try_global::<crate::preferences::Preferences>()
        .map_or_else(Restriction::default, |preferences| {
            Restriction::from_config(&preferences.config)
        })
}

/// The 2 GB question's files, asked about one at a time.
#[derive(Default)]
pub(super) struct Huge {
    /// Files the user said Yes to; the next open of each is not asked again.
    approved: std::collections::HashSet<PathBuf>,
    ask: Option<mpsc::UnboundedSender<PathBuf>>,
}

pub(super) fn init(documents: std::sync::Arc<Documents>, cx: &mut App) {
    documents.lock().restriction = restriction(cx);
    let watched = documents.clone();
    cx.observe_global::<crate::preferences::Preferences>(move |cx| {
        watched.lock().restriction = restriction(cx);
    })
    .detach();
    // Buffer.cpp:986-993: `deactivateWordWrap` turns wrapping off for the view showing it.
    cx.observe_new(|editor: &mut Editor, _, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            return;
        };
        let Some(documents) = global(cx) else {
            return;
        };
        if documents.is_large(buffer.entity_id()) && restriction(cx).deactivate_word_wrap {
            editor.set_soft_wrap_mode(language::language_settings::SoftWrap::None, cx);
        }
    })
    .detach();
    let (ask, mut asked) = mpsc::unbounded();
    documents.lock().huge.ask = Some(ask);
    cx.spawn(async move |cx| {
        while let Some(path) = asked.next().await {
            let Some(window) = cx.update(|cx| {
                cx.active_window()
                    .and_then(|window| window.downcast::<workspace::MultiWorkspace>())
                    .or_else(|| {
                        cx.windows()
                            .into_iter()
                            .find_map(|window| window.downcast::<workspace::MultiWorkspace>())
                    })
            }) else {
                continue;
            };
            let answer = window.update(cx, |_, window, cx| {
                // `WantToOpenHugeFile` (`Buffer.cpp:2066-2073`).
                let (_, text) = crate::localization::message(
                    cx,
                    "WantToOpenHugeFile",
                    "Opening huge file warning",
                    "Opening a huge file of 2GB+ could take several minutes.\nDo you want to open it?",
                    0,
                    None,
                );
                window.prompt(PromptLevel::Warning, &text, None, &["Yes", "No"], cx)
            });
            let Ok(answer) = answer else {
                continue;
            };
            if answer.await.ok() != Some(0) {
                continue;
            }
            documents.lock().huge.approved.insert(path.clone());
            let _ = window.update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    workspace
                        .open_abs_path(path, Default::default(), window, cx)
                        .detach();
                })
            });
        }
    })
    .detach();
}

impl Documents {
    /// Whether `buffer`'s document is in large-file mode.
    pub(crate) fn is_large(&self, buffer: EntityId) -> bool {
        self.lock()
            .documents
            .get(&buffer)
            .is_some_and(|document| document.large)
    }

    /// The load door's check before it reads a file to open (`Buffer.cpp:2042-2084`): a file
    /// that needs the 2 GB question is refused, and the question is asked; Yes opens it again.
    pub(crate) fn refuses_huge(&self, path: &Path) -> bool {
        let Ok(size) = std::fs::metadata(path).map(|metadata| metadata.len()) else {
            return false;
        };
        let mut state = self.lock();
        if !state.restriction.asks_before_opening(size) || state.huge.approved.remove(path) {
            return false;
        }
        if let Some(ask) = &state.huge.ask {
            ask.unbounded_send(path.to_path_buf()).ok();
        }
        true
    }

    /// Large-file mode on an open document, for tests whose rig reads files before a
    /// preference can be set.
    #[cfg(test)]
    pub(crate) fn make_large(&self, buffer: EntityId) {
        if let Some(document) = self.lock().documents.get_mut(&buffer) {
            document.large = true;
        }
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "T1 and T3 call it once T4 merges")
    )]
    fn gate(&self, buffer: EntityId, open: impl Fn(&Restriction, bool) -> bool) -> bool {
        let state = self.lock();
        let large = state
            .documents
            .get(&buffer)
            .is_some_and(|document| document.large);
        open(&state.restriction, large)
    }

    /// `Buffer::allowBraceMach`, for T1's brace matching (`tessera/src/matching.rs`).
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "T1 and T3 call it once T4 merges")
    )]
    pub(crate) fn allow_brace_match(&self, buffer: EntityId) -> bool {
        self.gate(buffer, Restriction::allow_brace_match)
    }

    /// `Buffer::allowAutoCompletion`, for T3's `tessera/src/autocomplete.rs`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "T1 and T3 call it once T4 merges")
    )]
    pub(crate) fn allow_auto_completion(&self, buffer: EntityId) -> bool {
        self.gate(buffer, Restriction::allow_auto_completion)
    }

    /// `Buffer::allowSmartHilite`, for T1's `tessera/src/smart_highlight.rs`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "T1 and T3 call it once T4 merges")
    )]
    pub(crate) fn allow_smart_hilite(&self, buffer: EntityId) -> bool {
        self.gate(buffer, Restriction::allow_smart_hilite)
    }

    /// `Buffer::allowClickableLink`, for T1's `tessera/src/links.rs`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "T1 and T3 call it once T4 merges")
    )]
    pub(crate) fn allow_clickable_link(&self, buffer: EntityId) -> bool {
        self.gate(buffer, Restriction::allow_clickable_link)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::{Entity, TestAppContext};
    use language::Buffer;
    use npp_core::formats::langs::LangType;
    use workspace::{MultiWorkspace, Workspace};

    use super::*;

    fn prefer(entry: &str, attr: Option<&str>, raw: &str, cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>()
                .change(entry, attr, raw);
            crate::preferences::apply(cx);
        });
        cx.run_until_parked();
    }

    fn until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("condition never held");
    }

    fn editor_of(
        workspace: &Entity<Workspace>,
        name: &str,
        cx: &mut TestAppContext,
    ) -> Option<Entity<Editor>> {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .items(cx)
                .filter_map(|item| item.act_as::<Editor>(cx))
                .find(|editor| {
                    editor
                        .read(cx)
                        .buffer()
                        .read(cx)
                        .as_singleton()
                        .and_then(|buffer| super::super::abs_path(&buffer, cx))
                        .is_some_and(|path| path.ends_with(name))
                })
        })
    }

    fn buffer(editor: &Entity<Editor>, cx: &mut TestAppContext) -> Entity<Buffer> {
        editor
            .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
            .expect("one buffer")
    }

    /// Buffer.cpp:975-1001, 796-819 and 2274-2275: a file at the threshold is large, so it is
    /// neither styled, wrapped nor detected from its content, and its gates are shut until
    /// config.xml allows one; a smaller file is untouched.
    #[gpui::test]
    async fn a_large_file_turns_its_features_off(cx: &mut TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        prefer("largeFileRestriction", Some("fileSizeMB"), "1", cx);
        prefer("ScintillaPrimaryView", Some("Wrap"), "yes", cx);
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let script = "#!/bin/sh\necho one\n";
        let big = root.join("big.txt");
        let small = root.join("small.txt");
        std::fs::write(&big, script.repeat((1 << 20) / script.len() + 1)).expect("big");
        std::fs::write(&small, script).expect("small");
        cx.update(|cx| crate::open_in_new_window(vec![big, small], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        until(cx, |cx| {
            editor_of(&workspace, "big.txt", cx).is_some()
                && editor_of(&workspace, "small.txt", cx).is_some()
        });
        let big = editor_of(&workspace, "big.txt", cx).expect("big");
        let small = editor_of(&workspace, "small.txt", cx).expect("small");
        let (big_id, small_id) = (buffer(&big, cx).entity_id(), buffer(&small, cx).entity_id());
        let documents = cx.update(|cx| global(cx)).expect("documents");
        assert!(documents.is_large(big_id));
        assert!(!documents.is_large(small_id));
        assert_eq!(
            documents.language(big_id),
            Some(LangType::Text),
            "not detected"
        );
        assert_eq!(documents.language(small_id), Some(LangType::Bash));
        let wraps = |editor: &Entity<Editor>, cx: &mut TestAppContext| {
            editor.read_with(cx, |editor, cx| {
                !matches!(editor.soft_wrap_mode(cx), editor::SoftWrap::None)
            })
        };
        assert!(!wraps(&big, cx), "word wrap off");
        assert!(wraps(&small, cx));
        let (big_buffer, small_buffer) = (buffer(&big, cx), buffer(&small, cx));
        cx.update(|cx| {
            crate::highlight::set_language(&big_buffer, LangType::Bash, "", cx);
            crate::highlight::set_language(&small_buffer, LangType::Bash, "", cx);
        });
        until(cx, |cx| {
            !crate::highlight::tests::painted(&small, cx).is_empty()
        });
        assert!(
            crate::highlight::tests::painted(&big, cx).is_empty(),
            "no styling"
        );
        for gate in [
            Documents::allow_brace_match,
            Documents::allow_auto_completion,
            Documents::allow_smart_hilite,
            Documents::allow_clickable_link,
        ] {
            assert!(!gate(&documents, big_id));
            assert!(gate(&documents, small_id));
        }
        prefer("largeFileRestriction", Some("allowBraceMatch"), "yes", cx);
        assert!(documents.allow_brace_match(big_id));
        assert!(!documents.allow_smart_hilite(big_id));
        prefer("largeFileRestriction", Some("isEnabled"), "no", cx);
        assert!(
            documents.allow_smart_hilite(big_id),
            "the restriction off opens the gates"
        );
    }

    /// Buffer.cpp:2042-2084: a file past 2 GB asks before any byte is read; No opens nothing,
    /// and `suppress2GBWarning` skips the question. The file is sparse.
    #[gpui::test]
    async fn a_2gb_file_asks_first(cx: &mut TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let small = root.join("small.txt");
        std::fs::write(&small, "a\n").expect("small");
        let huge = root.join("huge.txt");
        std::fs::File::create(&huge)
            .and_then(|file| file.set_len(i32::MAX as u64))
            .expect("sparse");
        cx.update(|cx| crate::open_in_new_window(vec![small], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        until(cx, |cx| editor_of(&workspace, "small.txt", cx).is_some());
        let open = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(huge.clone(), Default::default(), window, cx)
                })
            })
            .expect("window");
        until(cx, |cx| cx.has_pending_prompt());
        let (message, _) = cx.pending_prompt().expect("asked");
        assert!(message.contains("2GB+"), "{message}");
        cx.simulate_prompt_answer("No");
        // The refused read opens nothing: no editor and no "could not open" tab.
        open.await.ok();
        until(cx, |cx| !cx.has_pending_prompt());
        assert!(editor_of(&workspace, "huge.txt", cx).is_none());
        let broken = workspace.read_with(cx, |workspace, cx| {
            workspace
                .items(cx)
                .filter(|item| {
                    item.downcast::<workspace::invalid_item_view::InvalidItemView>()
                        .is_some()
                })
                .count()
        });
        assert_eq!(broken, 0, "Notepad++ shows only its question");
        let documents = cx.update(|cx| global(cx)).expect("documents");
        prefer(
            "largeFileRestriction",
            Some("suppress2GBWarning"),
            "yes",
            cx,
        );
        assert!(!documents.refuses_huge(&huge), "suppressed");
    }
}
