//! `-qn=`, `-qt=`, `-qf=` and `-qSpeed` at launch (docs/spec/11-cli-and-launch.md, Quotes): a new
//! document in the first window, typed in by `npp_core::quotes::script` as Notepad++'s
//! `threadTextPlayer` types it (`Notepad_plus_Window.cpp:361-416`; `Notepad_plus.cpp:8360-8667`).
//! Only an untitled document is written; `-qf=`'s file is read bound (safe_save).

use std::path::Path;
use std::time::Duration;

use editor::{Editor, MultiBufferOffset};
use gpui::{AsyncApp, WindowHandle};
use npp_core::command_line::CommandLine;
use npp_core::formats::langs::LangType;
use npp_core::quotes::{self, Source, Speed, Step};
use workspace::MultiWorkspace;

/// The most bytes of `-qf=`'s file typed. Notepad++ reads the whole file; a typing of more than
/// this would go on for days, so a larger file types nothing.
const MAX_FILE: u64 = 1 << 20;

/// What a launch types: its text, who said it, how fast, whether it trolls, in which language.
struct Typing {
    text: String,
    quoter: String,
    speed: Speed,
    trolling: bool,
    lang: Option<LangType>,
}

/// The typing `line` asks for, if any (`Notepad_plus_Window.cpp:361-416`): a table quote with its
/// own speed and language, or a `-qt=`/`-qf=` text by "Anonymous #999" at `-qSpeed` (rapid by
/// default, `QuoteParams::reset`) in `-l`'s language. An empty name or text types nothing.
fn typing(line: &CommandLine, cwd: &Path, random: &mut impl FnMut() -> u32) -> Option<Typing> {
    let user = |text: String| {
        (!text.is_empty()).then(|| Typing {
            text,
            quoter: quotes::USER_QUOTER.to_owned(),
            speed: line.ghost_speed.unwrap_or(Speed::Rapid),
            trolling: false,
            lang: line.lang.as_deref().and_then(|name| {
                LangType::ALL
                    .iter()
                    .copied()
                    .find(|lang| lang.lang_name() == name)
            }),
        })
    };
    match line.quote.as_ref()? {
        Source::Name(name) => {
            let quote = quotes::named(name, random)?;
            Some(Typing {
                text: quote.text.to_owned(),
                quoter: quote.quoter.to_owned(),
                speed: quote.speed,
                trolling: quote.trolling,
                lang: Some(quote.lang),
            })
        }
        Source::Text(text) => user(text.clone()),
        Source::File(file) => {
            // `relativeFilePathToFullFilePath` (`winmain.cpp:322-323`), then `getFileContent` and
            // `char2wchar(content.c_str(), SC_CP_UTF8)` (`Notepad_plus_Window.cpp:390-396`): the
            // text up to its first NUL, as UTF-8.
            let path = cwd.join(file);
            let (bytes, _) = safe_save::read_bound_at_most(&path, MAX_FILE)
                .inspect_err(|error| log::warn!("-qf={file}: {error}"))
                .ok()?;
            let end = bytes
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(bytes.len());
            user(String::from_utf8_lossy(&bytes[..end]).into_owned())
        }
    }
}

/// C's `rand()` for the typing's pauses and trolls, seeded by the clock as `srand(time(NULL))`
/// seeds it (`Notepad_plus.cpp:8363`): 15 bits a call.
fn random_source() -> impl FnMut() -> u32 {
    let mut state = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |since| since.as_nanos() as u64)
        | 1;
    move || {
        // xorshift64*.
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        (state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 49) as u32
    }
}

/// Starts the typing `line` asks for in `window`, if any, on its own task, as Notepad++ types on
/// its own thread (`showQuote`, `Notepad_plus.cpp:8669-8678`), so the launch goes on meanwhile.
pub(crate) fn start(line: &CommandLine, window: WindowHandle<MultiWorkspace>, cx: &mut AsyncApp) {
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    let mut random = random_source();
    let line = line.clone();
    cx.spawn(async move |cx| {
        let typing = cx
            .background_executor()
            .spawn(async move { typing(&line, &cwd, &mut random).map(|typing| (typing, random)) })
            .await;
        if let Some((typing, mut random)) = typing {
            let steps = quotes::script(
                &typing.text,
                &typing.quoter,
                typing.speed,
                typing.trolling,
                &mut random,
            );
            play(typing.lang, steps, window, cx).await;
        }
    })
    .detach();
}

/// `threadTextPlayer` (`Notepad_plus.cpp:8360-8483`): File > New, Encoding > UTF-8, the quote's
/// language, then each step; the typing stops once another document is active
/// (`currentBufID != targetBufID`, `:8452-8454`).
async fn play(
    lang: Option<LangType>,
    steps: Vec<Step>,
    window: WindowHandle<MultiWorkspace>,
    cx: &mut AsyncApp,
) {
    // File > New (`IDM_FILE_NEW`), whose document opens once its buffer is made.
    let creating = window.update(cx, |multi, window, cx| {
        multi.workspace().clone().update(cx, |workspace, cx| {
            Editor::new_in_workspace(workspace, window, cx)
        })
    });
    let editor = match creating {
        Ok(creating) => creating.await,
        Err(error) => Err(error),
    };
    let editor = match editor {
        Ok(editor) => editor,
        Err(error) => {
            log::error!("the quote's document: {error:#}");
            return;
        }
    };
    // Encoding > UTF-8 and the quote's language, before the first character, as each
    // `NPPM_MENUCOMMAND` is sent (`:8371-8378`).
    let utf8 = window.update(cx, |multi, window, cx| {
        multi.workspace().clone().update(cx, |workspace, cx| {
            if let Some(lang) = lang
                && let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton()
            {
                crate::highlight::set_language(&buffer, lang, "", cx);
            }
            super::run("IDM_FORMAT_AS_UTF_8", workspace, window, cx)
        })
    });
    if let Ok(Some(utf8)) = utf8
        && let Err(error) = utf8.await
    {
        log::warn!("the quote's document as UTF-8: {error:#}");
    }
    for step in steps {
        if let Step::Wait(ms) = step {
            if ms > 0 {
                cx.background_executor()
                    .timer(Duration::from_millis(u64::from(ms)))
                    .await;
            }
            continue;
        }
        let still = window.update(cx, |multi, window, cx| {
            let active = multi.workspace().read(cx).active_item_as::<Editor>(cx);
            if active.as_ref() != Some(&editor) {
                return false;
            }
            editor.update(cx, |editor, cx| apply(&step, editor, window, cx));
            true
        });
        if !matches!(still, Ok(true)) {
            return;
        }
    }
}

/// One step on the typed document; offsets are its UTF-8 bytes, a step back one character.
fn apply(
    step: &Step,
    editor: &mut Editor,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<Editor>,
) {
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    let text = buffer.read(cx).text();
    let back = |from: usize, n: usize| {
        text[..from]
            .char_indices()
            .rev()
            .nth(n.saturating_sub(1))
            .map_or(0, |(at, _)| at)
    };
    let display = editor.display_snapshot(cx);
    let selection = editor.selections.newest::<MultiBufferOffset>(&display);
    let (start, caret) = (selection.start.0, selection.end.0);
    let select = |editor: &mut Editor,
                  window: &mut gpui::Window,
                  cx: &mut gpui::Context<Editor>,
                  range: std::ops::Range<usize>| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(range.start)..MultiBufferOffset(range.end)])
        });
    };
    match step {
        Step::Wait(_) => {}
        Step::Type(more) => {
            let end = text.len();
            buffer.update(cx, |buffer, cx| {
                buffer.edit([(end..end, more.as_str())], None, cx)
            });
            let end = end + more.len();
            select(editor, window, cx, end..end);
        }
        Step::DeleteBack => editor.backspace(&editor::actions::Backspace, window, cx),
        Step::DeleteForward => editor.delete(&editor::actions::Delete, window, cx),
        Step::CaretBack(n) => {
            let at = back(text.len(), *n);
            select(editor, window, cx, at..at);
        }
        Step::SelectBack(n) => select(editor, window, cx, back(caret, *n)..caret),
        Step::ExtendBack => select(editor, window, cx, back(start, 1)..caret),
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    fn line(args: &[&str]) -> npp_core::command_line::CommandLine {
        npp_core::command_line::parse(args.iter().map(|arg| arg.to_string()))
    }

    /// Launches with `args` beside a window, lets the typing run to its end, and returns the text
    /// of the window's active document and how many documents it holds.
    async fn launch(args: &[&str], cx: &mut TestAppContext) -> (String, usize) {
        let (_folder, _path, window, _buffer) =
            crate::tests::one_document("a.txt", b"x\n", cx).await;
        let now = std::time::Instant::now();
        cx.update(|cx| super::super::launch_flags::init(&line(args), now, None, cx));
        let launched = cx.spawn(async move |mut cx| {
            let (_, files) = futures::channel::oneshot::channel();
            super::super::launch_flags::after_launch(
                now,
                now,
                Vec::new(),
                files,
                Vec::new(),
                &mut cx,
            )
            .await
        });
        for _ in 0..400 {
            cx.run_until_parked();
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(1));
        }
        assert!(launched.is_ready());
        window
            .read_with(cx, |multi, cx| {
                let workspace = multi.workspace().read(cx);
                let editor = workspace
                    .active_item_as::<editor::Editor>(cx)
                    .expect("editor");
                let count = workspace.items_of_type::<editor::Editor>(cx).count();
                (
                    editor
                        .read(cx)
                        .buffer()
                        .read(cx)
                        .as_singleton()
                        .expect("buffer")
                        .read(cx)
                        .text(),
                    count,
                )
            })
            .expect("window")
    }

    /// `-qt=` (`Notepad_plus_Window.cpp:370-387`): the text typed into a new document, by
    /// "Anonymous #999", so no quoter after it; `-qSpeed3` types it with no wait.
    #[gpui::test]
    async fn a_quote_text_is_typed_into_a_new_document(cx: &mut TestAppContext) {
        let (text, count) = launch(&["-qt=\"Hello, world.\"", "-qSpeed3"], cx).await;
        assert_eq!((text.as_str(), count), ("Hello, world.", 2));
    }

    /// `-qn=` (`Notepad_plus_Window.cpp:361-369`): a table quote, at its own speed, then "\n- "
    /// and its quoter; a name no row has types nothing.
    #[gpui::test]
    async fn a_named_quote_is_typed_with_its_quoter(cx: &mut TestAppContext) {
        let (text, _) = launch(&["-qn=l. peter deutsch"], cx).await;
        assert_eq!(
            text,
            "To iterate is human, to recurse divine.\n- L. Peter Deutsch"
        );
    }

    /// `-qf=` (`Notepad_plus_Window.cpp:388-416`): the file's UTF-8 text up to a NUL; an empty or
    /// missing one types nothing and opens no document.
    #[gpui::test]
    async fn a_quote_file_is_read_and_typed(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let quote = folder.path().join("quote.txt");
        std::fs::write(&quote, "café\0hidden").expect("file");
        let flag = format!("-qf={}", quote.display());
        let (text, _) = launch(&[&flag, "-qSpeed3"], cx).await;
        assert_eq!(text, "café");
    }

    #[gpui::test]
    async fn a_missing_quote_file_types_nothing(cx: &mut TestAppContext) {
        let (text, count) = launch(&["-qf=/nowhere/quote.txt", "-qSpeed3"], cx).await;
        assert_eq!((text.as_str(), count), ("x\n", 1));
    }
}
