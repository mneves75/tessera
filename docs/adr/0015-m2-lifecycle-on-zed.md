# ADR 0015 — Close, quit and external change on Zed (M2)

Status: accepted, 2026-11-16 (M2 ticket 0, [plan](../specs/m2-lifecycle/plan.md)); decision 2
revised 2026-11-19 (snapshots off by default, launch restore) and 2026-12-27 (untitled documents
saved at quit). The mechanisms
marked (R) were read in Zed v1.28.1 (`e8bc16a`), not run; ticket 2's probes test them before any
ticket builds on them, and a failing probe selects the fallback below.

## Context

Notepad++'s close, quit, snapshot and external-change rules ([03-editing.md](../spec/03-editing.md)
VIEW-CLOSE-1, VIEW-QUIT-1, VIEW-EXT-1, VIEW-SNAP-1) must hold on Zed's workspace, which has its own
questions, wording and reloads:

- Zed's close question lists dirty files, names a buffer without a path "untitled"
  (`workspace/src/pane.rs:1937–1951`), and its *Don't Save* reloads the buffer (`SaveIntent::Skip`,
  `pane.rs:2268–2276`).
- Tessera does not own every close: the tab's close button, middle click and tab menu call
  `Pane::close_item_by_id` directly (`pane.rs:2982`, `:3066`, `:3176`).
- Zed reloads without asking on `BufferEvent::ReloadNeeded` (`language/src/buffer.rs:1809`,
  `:3130`, handled at `project/src/project.rs:4130`).
- A read-only buffer is never dirty to Zed (`buffer.rs:2534–2537`), and `save_item` skips it
  (`pane.rs:2283–2288`).

## Decision

1. **Tessera's close sequence.** The File menu's closes, Quit and window close ask Notepad++'s
   `Save file "<name>" ?` (`Notepad_plus.cpp:2585`, the string at `:2613`). Yes goes through
   `Pane::save_item` (`pane.rs:2256`). No goes through `Pane::remove_item` (`pane.rs:2106`), with no
   reload. Cancel stops. Dirty means `Buffer::has_unsaved_edits()` (`buffer.rs:2518`). State rules
   (payload deletion, recent files) hang on `pane::Event::RemovedItem` (`pane.rs:336`).
2. **Quit** (`NppBigSwitch.cpp:2927–3041`, `crate::lifecycle::quit`). Snapshot mode is off by
   default (owner decision 2026-11-19, config.md CFG-DEV-6), so quit first saves
   each untitled document with text as a new file in the default folder (owner decision 2026-12-27,
   MAC-QUIT-1, `crate::quit_saves`). It then collects the session, Tessera's Close All sequence
   asks Notepad++'s questions about every document still unsaved, over every window, and closes
   every tab (decision 3), Zed's close sequence follows,
   and `session.xml` is written once both agreed, when *Remember current session* is on. With
   snapshots on (`config.xml`'s `isSnapshotMode="yes"`), quit snapshots every dirty document
   changed since its payload (SES-EX-3), reads each payload back, writes `session.xml` and asks
   nothing; launch restores the payloads' text (VIEW-LAUNCH-1). A payload that is missing or does
   not read back sends quit through the Close All sequence with Notepad++'s missing-backup
   question, `NoBackupDoSaveFile` (`NppIO.cpp:1229-1254`), about every unsaved document, since
   the session then written names no payload; Zed's close sequence stays after it. Closing the last window is Quit.
3. **Every close of documents is Tessera's (revised 2026-11-20, fix N).** File › Close, ⌘W, the
   tab menu's Close and macro playback run `commands::close` (`IDM_FILE_CLOSE`); the tab's close
   button, middle click and double click reach it through `TabBarLook`'s close hook in the
   vendored pane (`TCN_TABDELETE`). Quit and window close (revised 2026-11-20, fix P) run the same
   sequence as Close All (`commands::close::close_all_windows`, `fileCloseAll(false, false)` from
   `WM_CLOSE`, `NppBigSwitch.cpp:2964`) over every window, or over the one window closing, before
   Zed's `prepare_windows_to_quit` or `close_window`. Those stay as a backstop: on a workspace
   whose tabs all closed they ask nothing, and they still ask, in Zed's words, about anything left
   unsaved. No prompt builder rewords Zed's question: `App::set_prompt_builder` is called only by
   the probe `zed_close_question_shows_notepad_wording`, never by the app. While the tabs close,
   `ClosingOnQuit` stands for `_isAttemptingCloseOnQuit`: closing the last tab does not quit
   (`NppIO.cpp:960`), and quit's and a window close's closes keep off the recent list while
   *Remember current session* is on, `-nosession` or not (`NppBigSwitch.cpp:2958-2962`).
4. **External change.** Tessera runs its own `stat` on window activation
   (`Context::observe_window_activation`, `gpui/src/app/context.rs:410`) and on
   `pane::Event::ActivateItem` (`pane.rs:329`). The rules are pure functions in `npp_core`, after
   `Buffer.cpp:430–602`. Questions pass one prompt gate. The silent reload Zed starts on
   `ReloadNeeded` is refused at Tessera's load door unless Tessera armed it (R). A *No* acknowledges
   the new time through `Buffer::did_reload` (`buffer.rs:1777`) with the saved version kept (R).
   Reloads keep typed text (ADR 0016).
5. **Two views are two panes (R).** Move is `workspace::move_item` (`workspace.rs:12521`). Clone is
   `clone_on_split` (`editor/src/items.rs:880`). `Pane::set_can_split` (`pane.rs:842`) keeps out a
   third pane, and `tabs.activate_on_close` gives the MRU order (`pane.rs:2164`, `:2175`).

## Consequences

- Every prompt is GPUI's `NSAlert` sheet (`gpui_macos/src/window.rs:1804`); Tessera installs no
  prompt builder.
- Zed's `session.restore_unsaved_buffers` stays off. Tessera's own session and snapshots are the
  only restore, at launch when *Remember current session* is on and `-nosession` was not given.
- The default keeps the quit question for every changed file, and for an untitled document that
  could not be saved. A user who turns snapshots on trades them for restore at launch, as in
  Notepad++.
- The tab close button stays and asks Notepad++'s question (plan open question 7).

## Rejected

- **A hook in `Pane::save_item`.** It would own every close path's save. `workspace` is vendored
  since M5 (its tab hooks), and the tab's closes now go through a hook in `Pane::render_tab`
  instead, which keeps Zed's save path as it is.
- **Zed's quit question as it is.** Its wording is wrong, and it has no snapshot mode.
- **Zed's `DiskState` for detection.** It follows the watcher and lags it.
- **`SaveIntent::Overwrite` everywhere to silence Zed's conflict state.** The saves Zed owns would
  stay uncovered.
