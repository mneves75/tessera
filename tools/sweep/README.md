# Live feature sweep

`sweep.py` launches a Tessera.app bundle against a throwaway data folder. It drives every command
in `docs/spec/command-coverage.md` through the real macOS menu bar (cua-driver `invoke_menu`) and
records each one as `pass`, `fail`, `excluded`, `unverifiable`, `disabled` (a command Tessera
does not perform, shown disabled as required) or `harness_gap`, with evidence. `expect.json`
holds one recipe per command: the fixture, the setup steps, and the checks, which follow
Notepad++ v8.9.9 semantics.

## Requirements

- macOS with `cua-driver` on `PATH` (last checked with 0.78.0), granted Accessibility and Screen Recording.
- The bundle's `Contents/MacOS/tessera-cli`. The harness uses it to open fixtures, read buffer
  text, move the caret and run setup commands. It reaches the instance through
  `TESSERA_DATA_DIR`.
- Python 3 (stdlib only) and `sips` for the pixel checks.
- The display awake and nobody using the machine. The harness brings its window to the front
  before every menu call, and a focus change during a check fails that check.

## Usage

```bash
python3 -I tools/sweep/sweep.py plan [--only IDS]                    # print every command's check; runs nothing
python3 -I tools/sweep/sweep.py run --app <Tessera.app> \
    [--root DIR] [--run-id ID] [--only IDS] [--menu PREFIX] [--no-roundtrips | --roundtrips-only]
```

- `--only` takes comma-separated ids or `fnmatch` patterns, such as `IDM_VIEW_TAB*,IDM_EDIT_CUT`.
- `--menu Edit` limits the run to rows whose menu starts with `Edit`.
- `--root` defaults to `~/Library/Developer/Tessera/sweep`.

A full run takes between half an hour (an idle M4 Mac mini) and two hours, because most commands start a
fresh instance.

## Output

Each run writes these under `<root>`:

- `results/<run-id>.json`: every row with its id, check, result, evidence and screenshot, plus
  totals and the ids that were retried.
- `results/<run-id>.md`: the table (Menu, Command, Id, Check, Result, Evidence).
- `<run-id>/shots/`:
  - a screenshot for every fail;
  - a screenshot for every dialog check;
  - before and after images for every pixel check.
- `<run-id>/data-<n>/` and `<run-id>/docs/`: the throwaway data folder and fixture files of each
  app start.

## How a command is checked

The command row determines what happens:

- **Not performed by Tessera** (status `missing: …`): the live menu item must be disabled.
- **Excluded**: recorded with its reason in `expect.json` and never invoked.
- **Everything else**: the recipe runs its setup, invokes the command from the menu, then runs
  its checks.

A fresh instance starts when a recipe asks for one, when the previous command changed state, and
every 24 opened documents. Members of a group (`tabs`, `winsort`) share one instance and one set
of documents.

A failed command is run once more from a fresh instance. Only a failure that happens again is
reported. A pass on the second attempt is recorded with both attempts' evidence and listed under
"Retried" in the report.

A recipe that names an id missing from the table, or any other unexpected harness error, records
that row as `harness_gap` with the error and starts the next row from a fresh instance. It never
stops the run.

| Check | Passes when |
|---|---|
| `text` | the buffer read through `tessera-cli text` equals, contains or matches the expected text (or is a permutation of it, or the same text in a different case or wrapping) |
| `disk` | the file's bytes on disk equal the expected bytes, or are unchanged |
| `clipboard` | the pasteboard holds the expected text; the harness writes the sentinel `SWEEP-SENTINEL` first |
| `caret` | the line and column match, read from the status bar's accessibility label |
| `toggle`, `enabled` | the toolbar check box's value, or its enabled state, matches |
| `dialog` | a new window appears (or, for an in-window modal, the window's pixels change), a screenshot is taken, and the dialog is dismissed with Escape or Cancel/Close |
| `pixels` | a significant pixel change in the named region (`status`, `tabs`, `editor`, `all`): at least 40 px over a box wider than 4 px, so the caret blink is not counted |
| `title`, `active`, `docs`, `window` | the window title, active document or document list matches, or the window's layer or bounds change |
| `mode` | the file's write permission bit on disk matches (Read-Only commands) |
| `hash` | the clipboard holds the expected MD5 or SHA digest |
| `alive` | the command runs and the app stays up. **Reported as `unverifiable`, never as `pass`** |

## Round trips

These run after the per-command sweep, unless `--no-roundtrips` is set.

1. **Close.** Edit a file, then File › Close.
   - Answer No: the document closes and the file on disk is unchanged.
   - Edit again, close, answer Yes: the file on disk holds the edit.
2. **Encoding.** Convert UTF-8 → UTF-16 LE BOM and save, then convert back to UTF-8 and save. The
   bytes on disk are checked in Python at each step.
3. **Exit.** File › Exit with one clean document: the process exits with code 0.

## Safety

- The harness stops only the processes it started, by PID, with SIGKILL. Any other Tessera
  instance is never touched, and the harness never uses `pkill` or `killall`.
- Every instance runs with a fresh `TESSERA_DATA_DIR` under `<root>`. The harness never reads or
  writes `~/Library/Application Support` or `~/Applications`.
- **The system clipboard is overwritten.** Copy, Cut, Paste and the hash commands need it. The
  harness writes its own sentinel first and never reads or records what the clipboard held before.
- Commands that reach the network or start another program are excluded (see below).

## Excluded commands

| Kind | Commands |
|---|---|
| Printing | Print, Print Now |
| Finder | Open Containing Folder, Open Selected File's Folder, Open UDL / Plugins folder |
| Other programs | Open in Terminal / PowerShell, Open in Default Viewer, View in browser (Firefox, Chrome, Edge, IE) |
| Network | Search on Internet, the ? menu's web pages, UDL Collection site |
| Trash | Move to Recycle Bin |
| Exit | Exit, which the Exit round trip covers |
| New instance | Move to / Open in New Instance: `open -n` would not inherit the throwaway data folder |

The table contains no Plugins Admin command. `Update Tessera` and `Set Updater Proxy` are not
performed, and the sweep checks that both are disabled.

## Known limits

- **No check marks or status text in accessibility.** Neither menu check marks nor the status
  bar's EOL, encoding and language text are exposed. Pixel checks therefore show only that the
  expected region changed visibly, not that it shows the right content. Their before and after
  images are kept for review.
- **`alive` rows prove only that nothing crashed.** These are commands with no observable state
  in this rig, such as call-tip cycling and zoom sync.
- **Dialog checks prove appearance and dismissal only.** They do not exercise what a dialog
  does.
- **Alert sheets.** An alert's own untitled window has an empty accessibility tree. Its text and
  buttons are read and pressed through the main window's `AXSheet`, and its screenshot is the
  main window's, which shows the sheet.
- **System Open and Save panels.** These panels are drawn out of process. A Save panel first
  shows an untitled placeholder window and then its titled `Save` window, so the dialog check
  waits 1.5 s and photographs the tallest new window.
  - Escape sent to the panel's window does not close it. The harness presses Cancel instead,
    found by its identifier because its label follows the system language.
  - Walking the panel's accessibility tree takes about 3 s, longer than cua-driver's 1 s default.
    Button lookups therefore pass `query`, `max_elements` 5000 and `timeout_ms` 15000.
  - The Open panel stays untitled, and its screenshot is the main window's.
  - Screenshots of Save panels show the Finder sidebar of the user running the sweep.
  - The harness never captures the whole display, because that would record other apps.
- **cua-driver tokens.** Element tokens are valid only inside a named cua-driver `session`, so
  `get_window_state` and `click` share the `tessera-sweep` session.
- **Closed menus are not listed.** `get_window_state` returns only the menu bar's titles, so each menu
  level is read from the refusal `invoke_menu` gives for an item that is not there.
- **First-start timing.** Right after the first launch, a menu command sometimes has no effect.
  The retry covers this, and the run lists every retried id.
- **Not driven.** Tessera-only power tools under `Tools › Tessera` are not in the Notepad++
  table. Some AI items there can reach the network.
