# 05 — Live feature sweep

Status: open
Type: verification
Owner: main session (cua-driver)
Blocked by: 02, 04

Command coverage is 478 of 480. The two missing, `IDM_UPDATE_NPP` and `IDM_CONFUPDATERPROXY`, are
Notepad++'s Windows updater and stay disabled by design. The sweep proves the live app:

- **Target.** A release build copy, never `~/Applications/Tessera.app`, with a throwaway
  `TESSERA_DATA_DIR`. It is addressed by its PID through `cua-driver`, which has Accessibility and
  Screen Recording.
- **Coverage.**
  - Every enabled menu item is invoked through `invoke_menu`, with a fixture document open, and
    its effect is checked with `get_window_state` and a screenshot.
  - The Tools › Tessera power tools run, as do the Find/Replace/Find in Files dialogs, a
    save/close/quit round trip with Notepad++'s questions, and encodings round trips.
- **Excluded and reported as excluded, not passed.** Print Now and Print, the Help URLs, Run's
  external launches, viewer/browser/terminal opens, Recycle Bin and Exit. The Exit path is
  proven separately on a throwaway document.
- **Artifacts.** Recordings and screenshots go under `…/v060-evidence/sweep/`. A pass/fail table
  goes in this ticket's Answer.
