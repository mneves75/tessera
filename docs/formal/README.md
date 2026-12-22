# Formal models

Run `docs/formal/check.sh` with the pinned native [Everystate 0.4.13](https://github.com/mattzcarey/everystate/releases/tag/v0.4.13) executable, or
`./init.sh --formal` with the release gate's tool installation. A folder's
`EXPECT` lists its positive configurations, negative controls, and any trace
checks. The runner checks each expected exit status. Positive results apply to
the finite model and its stated assumptions. Counterexamples show an execution
allowed by the configuration and need to be checked against the source.

## Workflow coverage

| Model | States and transitions | Properties checked |
| --- | --- | --- |
| [intent-object](intent-object/README.md) | Publish, compare, refuse or link with two concurrent builds | An accepted Swift object stays byte-identical to its build's input until linking. |
| [vault-duplicate](vault-duplicate/README.md) | Lock, read, cover and publish during a competing rename | The copy inherits the exclusion policy of the bytes read. |
| [safe-save](safe-save/README.md) | Bind, stage, recheck, replace, restore, crash or power loss | Preserve the bound file, racing writes and prior backups under the modeled filesystem semantics. |
| [reload](reload/README.md) | Prompt, read, apply or refuse while a version or its twin view changes | Stale reload cannot overwrite edits. Twin updates stay scoped to the loaded document. |
| [snapshot-payload](snapshot-payload/README.md) | Create payload, publish index, retain backup, clean up | Retained session entries resolve to the correct document and format after failure or crash. |
| [close-rescue](close-rescue/README.md) | Prompt, save or rescue, resume, then close; invalidate stale answers | Close preserves rescue data and cannot reuse a stale answer or leave the closing guard stuck. |
| [external-monitor](external-monitor/ExternalMonitor.tla) | Start or stop watch, queue events, reload, close tab or window | Stale completions and dropped tasks cannot clear a newer guard or strand queue processing. |
| [macro-playback](macro-playback/MacroPlayback.tla) | Start, advance iteration, wait for a command, restore UI state, finish | Playback scope, notifications and restoration survive command failure or cancellation. |
| [find-session](find-session/FindSession.tla) | Idle, generation-specific search, replacing | Superseded Find in Files cannot clear a newer session. Replace in Files is exclusive. |
| [app-position](app-position/README.md) | Move, zoom, close, defer settings flush | Saved geometry and zoom state belong to the expected window and pending flushes complete. |
| [text-filter](text-filter/README.md) | Run, collect output, terminate, apply or refuse | Filter success applies to the original buffer version. Terminal paths clean up processes within the configured policy. |
| [pi-rpc](pi-rpc/README.md) | Start process, dispatch, receive events, stop, reap | Current process owns its events. Request completion, overlap and child cleanup are bounded by the modeled policy. |
| [ai-panel](ai-panel/README.md) | Send, start, run, stop and switch backends, with a pi child that outlives its requests | Work in progress shows Stop, a stopped agent stays stopped, and only pi's request has a deadline. |
| [plugin-rpc](plugin-rpc/README.md) | Launch, handshake, request and reply, stop and reap | Handshake and request progress, session identity and process group cleanup are checked in separate configurations. |
| [install-proxy](install-proxy/InstallProxy.tla) | Accept or tunnel, stop, join and release listener | A stopped proxy admits no new tunnel and completes listener teardown. |
| [agent-permission](agent-permission/README.md) | Accept and queue proxy connections, parse, time out and close | Bounded admission and completion under the modeled connection policy. |
| [vault-move](vault-move/README.md) | Lock, exclude, move, snapshot and recover | Excluded notes remain covered and refused moves preserve the other note's exclusion state. |
| [run-apply](run-apply/README.md) | Prepare, preflight, apply or roll back, retain undo | Concurrent vault changes stay intact and undo survives bookkeeping failures. |
| [library-undo](library-undo/README.md) | Mutate, reserve undo, refuse if busy or complete | A refused undo keeps its place relative to later history. |
| [preview-sync](preview-sync/PreviewSync.tla) | Load preview index, resolve navigation, supersede tasks | A stale completion cannot clear the active index task or navigate. |
| [preview-assets](preview-assets/README.md) | Scan a note, change raster style, retire keys and deliver results | Live assets survive repaint. A response must match the pending batch and can settle only once. |
| [ios-edit](ios-edit/README.md) | Stage range edit, commit or refuse, reload, normalize and undo | Reload wins over a prepared edit, a rejected batch is atomic, and no-op edits preserve the revision. |
| [ios-find](ios-find/README.md) | Acquire native worker slot, cancel, finish, deliver | Workers remain exclusive until native completion and stale results cannot publish or mutate the document. |
| [ios-open-queue](ios-open-queue/README.md) | Receive, queue, reveal, open, dismiss and retry | Every admitted request settles under the stated callback, user and scheduling assumptions. |
| [ios-save-recovery](ios-save-recovery/README.md) | Prepare a versioned save, refuse conflicts, recover format, stage and deliver a copy, close or recover | External originals stay intact, loss requires current consent, and failed close keeps the editor open. |
| [ios-save-approval](ios-save-approval/README.md) | Queue an autosave, edit, approve, deliver writers, reload and complete | Only the approved snapshot consumes permission, at most once. Failed or superseded saves cannot pass consent on. |
| [registry-cache](registry-cache/README.md) | Fetch registry JSON, persist validators via `safe_save`, send `If-None-Match` | Conditional `304` reuses validated cache only; validators never forward cross-host. |
| [agentnotes-ios-editor](agentnotes-ios-editor/README.md) | Edit text, autosave/flush via `inFlightSaveTask`, reload, live-inspect | `flush` drains newer edits cleanly without losing data and stale completions never clobber edits. |
| [agentnotes-ios-library](agentnotes-ios-library/README.md) | Filter/search, switch vault, flush active editor selection before mutations | Stale scans cannot overwrite newer vault/query state; mutations flush dirty editors first. |

## Remaining coverage boundaries

- The TesseraIOS save and recovery model serializes save intents for one
  document. It covers version checks and callback outcomes while abstracting
  native callback scheduling, file-provider coordination, and durability.
- UIKit delegate timing, presentation failures, canonical URL aliases and
  reveal/import deduplication across dismissal remain outside the queue model.
  [The iOS tests](../../ios/TesseraIOS/TesseraIOSTests/TesseraIOSTests.swift)
  exercise both ordinary reveal/import callback orders.
- iOS models abstract strings and UTF-16 offsets to finite symbols. Byte-exact
  mixed-EOL handling, match offsets, IME behavior and SwiftUI task ownership are
  separate implementation-level obligations.
- These models compose neither the full filesystem and app workflow nor the
  different agent and UI services. See the model-linked findings for assumptions
  about filesystem ordering, subprocesses, and event delivery.
