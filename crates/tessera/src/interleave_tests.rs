//! Seeded random interleavings of the save and encoding paths (ENC-SAVEAS-1, ENC-SAVE-1,
//! ADR 0016): two windows, twin documents in different formats, and edits, saves, Save As,
//! reloads, Encoding menu commands, undo and redo, opening a Save As's file elsewhere, and doors
//! held so reads and writes land out of order.
//!
//! After every step it checks that no file holds bytes in a format its writer never showed and
//! that no typed text is lost; once nothing runs, that every clean document's file is its text in the
//! format its status bar shows and that no editor is left locked.
//!
//! `TESSERA_INTERLEAVE_SEEDS=<n>` runs n seeds instead of the default; `TESSERA_INTERLEAVE_SEED=<s>`
//! runs the one seed a failure printed. Real threads and Zed's real watcher run underneath, so a
//! seed narrows a failure down but does not always replay it exactly.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use editor::Editor;
use gpui::{Entity, EntityId, Task, TestAppContext, WindowHandle};
use language::{Buffer, BufferEvent};
use npp_core::doc::{self, Format};
use workspace::{AppState, MultiWorkspace, Workspace};

use super::{
    Documents, abs_path, encoding_name, eol_name,
    tests::{encoding_label, eol_label, menu, open, registry, run_until, window},
};
use crate::fs::gate;

const DEFAULT_SEEDS: u64 = 40;
const BATCHES: u64 = 4;

const ENCODING_COMMANDS: &[&str] = &[
    "IDM_FORMAT_WIN_1251",
    "IDM_FORMAT_WIN_1252",
    "IDM_FORMAT_AS_UTF_8",
    "IDM_FORMAT_UTF_8",
    "IDM_FORMAT_UTF_16LE",
    "IDM_FORMAT_CONV2_AS_UTF_8",
    "IDM_FORMAT_CONV2_UTF_8",
    "IDM_FORMAT_CONV2_UTF_16LE",
    "IDM_FORMAT_CONV2_ANSI",
];

fn splitmix(mut state: u64) -> u64 {
    state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = splitmix(self.0);
        usize::try_from(self.0 % u64::try_from(bound.max(1)).expect("fits")).expect("fits")
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

/// One look at a document: when (on the clock saves start on, `Journal::next`), its text and the
/// format the registry showed for it.
#[derive(Clone, Debug)]
struct Sample {
    seq: usize,
    text: String,
    format: Option<Format>,
}

/// What the registry has shown, at every check and buffer event: each document's samples, and
/// which documents had each path.
#[derive(Default)]
struct Observed {
    samples: HashMap<EntityId, Vec<Sample>>,
    owners: HashMap<PathBuf, HashSet<EntityId>>,
}

impl Observed {
    /// Saves start on the main thread under the registry's lock, so a sample taken under it is
    /// wholly before or after each save's start.
    fn sample(&mut self, documents: &Documents) {
        let state = documents.lock();
        let seq = documents.1.next();
        for (&id, document) in &state.documents {
            if let Some(path) = &document.path {
                self.owners.entry(path.clone()).or_default().insert(id);
            }
            let Some(snapshot) = document.snapshots.back() else {
                continue;
            };
            let text = snapshot.text();
            let format = document.format_at(snapshot);
            let samples = self.samples.entry(id).or_default();
            if samples
                .last()
                .is_none_or(|last| last.text != text || last.format != format)
            {
                samples.push(Sample { seq, text, format });
            }
        }
    }

    /// The bytes a save by `id` that started at `seq` must write: its text in its format, as last
    /// sampled before that.
    fn expected(&self, id: EntityId, seq: usize) -> Result<Vec<u8>, String> {
        let sample = self
            .samples
            .get(&id)
            .and_then(|samples| samples.iter().rev().find(|sample| sample.seq < seq))
            .ok_or_else(|| format!("no sample of {id:?} before seq {seq}"))?;
        let format = sample
            .format
            .as_ref()
            .ok_or_else(|| format!("{id:?} showed no format at seq {}", sample.seq))?;
        doc::encode(&sample.text, format)
            .map_err(|error| format!("{:?} in {format:?}: {error}", sample.text))
    }
}

/// The buffer each save was for, keyed by the number its save started at.
type Requests = Arc<Mutex<HashMap<usize, EntityId>>>;

/// Wraps the installed writer so the test learns, from the buffer Zed hands it, which document
/// each save is for. Saves start on the main thread, and only a save that is not refused takes a
/// number, so a call that took one took exactly the number before it ran.
// The hook's type is not `Send` (Zed calls it on the main thread), so neither is a wrapper of it.
#[allow(clippy::arc_with_non_send_sync)]
fn record_requests(documents: Arc<Documents>, cx: &mut TestAppContext) -> Requests {
    use project::buffer_store::BufferWriter;
    let requests: Requests = Arc::default();
    let record = requests.clone();
    cx.update(|cx| {
        let inner = cx.global::<BufferWriter>().0.clone();
        cx.set_global(BufferWriter(Arc::new(
            move |buffer, worktree, path, save_as, cx| {
                let before = documents.1.peek();
                let task = inner(buffer, worktree, path, save_as, cx);
                if documents.1.peek() == before + 1 {
                    record
                        .lock()
                        .expect("requests")
                        .insert(before, buffer.entity_id());
                }
                task
            },
        )));
    });
    requests
}

/// A task's end: None while it runs, then whether it succeeded.
type Done = Arc<Mutex<Option<bool>>>;

fn track<R: 'static>(task: Task<anyhow::Result<R>>, cx: &mut TestAppContext) -> Done {
    let done: Done = Arc::default();
    let flag = done.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            let ok = task.await.is_ok();
            *flag.lock().expect("flag") = Some(ok);
        })
        .detach()
    });
    done
}

fn finished(done: &Done) -> bool {
    done.lock().expect("flag").is_some()
}

struct Win {
    handle: WindowHandle<MultiWorkspace>,
    workspace: Entity<Workspace>,
}

/// One document as the test sees it.
struct Doc {
    buffer: Entity<Buffer>,
    window: usize,
    /// Tokens typed and seen in the text since the document was last seen clean.
    typed: Vec<String>,
    /// Tokens an undo or File > Reload took away.
    excused: HashSet<String>,
    /// File > Reloads not yet seen ended, each with the tokens it may drop: those typed before it.
    reloads: Vec<(Done, HashSet<String>)>,
}

/// Prints the run's steps when it fails.
struct Log {
    seed: u64,
    lines: Vec<String>,
}

impl Drop for Log {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("interleaving seed {:#018x} failed after:", self.seed);
            for line in &self.lines {
                eprintln!("  {line}");
            }
            eprintln!(
                "rerun it: TESSERA_INTERLEAVE_SEED={:#x} cargo test -p tessera random_interleavings",
                self.seed
            );
        }
    }
}

/// The first button of every prompt these steps can raise (Notepad++'s own questions, Zed's
/// save conflicts, and the error prompts, whose one button is OK).
fn first_button(message: &str) -> &'static str {
    if message == "Save Current Modification" || message == "Lose Undo Ability Warning" {
        "Yes"
    } else if message.contains("cannot be saved in") {
        "Save Anyway"
    } else if message.starts_with("This file has changed on disk") {
        "Overwrite"
    } else if message.starts_with("This file has been deleted on disk") {
        "Save"
    } else {
        "OK"
    }
}

struct Run {
    documents: Arc<Documents>,
    /// The buffer Zed handed the writer for each save, by the number the save started at.
    requests: Requests,
    observed: Arc<Mutex<Observed>>,
    windows: Vec<Win>,
    docs: HashMap<EntityId, Doc>,
    /// The documents in the order they were found, so a seed replays the same choices.
    order: Vec<EntityId>,
    initial: HashMap<PathBuf, Vec<u8>>,
    paths: Vec<PathBuf>,
    tasks: Vec<Done>,
    held: Vec<(PathBuf, gate::Held, usize)>,
    landed_checked: usize,
    /// The paths each document's Save As panel chose, written or not: the races the steps seek.
    chosen: HashMap<EntityId, HashSet<PathBuf>>,
    log: Log,
    dir: PathBuf,
    fresh: usize,
    tokens: usize,
}

impl Run {
    fn note(&mut self, line: String) {
        self.log.lines.push(line);
    }

    fn fail(&self, what: String) -> ! {
        panic!("seed {:#018x}: {what}", self.log.seed);
    }

    /// Answers every prompt with its first button and cancels any stray path panel.
    fn answer_prompts(&mut self, cx: &mut TestAppContext) {
        for _ in 0..20 {
            if let Some((message, _)) = cx.pending_prompt() {
                let button = first_button(&message);
                self.note(format!("    prompt {message:?} -> {button}"));
                cx.simulate_prompt_answer(button);
            } else if cx.did_prompt_for_new_path() {
                self.note("    stray Save As panel -> cancel".into());
                cx.simulate_new_path_selection(|_| None);
            } else {
                return;
            }
            cx.run_until_parked();
        }
    }

    fn settle(&mut self, rounds: usize, cx: &mut TestAppContext) {
        for _ in 0..rounds {
            cx.run_until_parked();
            self.answer_prompts(cx);
            std::thread::sleep(Duration::from_millis(5));
        }
        cx.run_until_parked();
        self.answer_prompts(cx);
    }

    fn discover(&mut self, cx: &mut TestAppContext) {
        for (index, window) in self.windows.iter().enumerate() {
            let buffers: Vec<Entity<Buffer>> = window.workspace.read_with(cx, |workspace, cx| {
                workspace
                    .items_of_type::<Editor>(cx)
                    .filter(|editor| editor.read(cx).mode().is_full())
                    .filter_map(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                    .collect()
            });
            for buffer in buffers {
                if self.docs.contains_key(&buffer.entity_id()) {
                    continue;
                }
                let observed = self.observed.clone();
                let documents = self.documents.clone();
                cx.update(|cx| {
                    cx.subscribe(&buffer, move |_, _: &BufferEvent, _| {
                        observed.lock().expect("observed").sample(&documents);
                    })
                    .detach()
                });
                self.order.push(buffer.entity_id());
                self.docs.insert(
                    buffer.entity_id(),
                    Doc {
                        buffer,
                        window: index,
                        typed: Vec::new(),
                        excused: HashSet::new(),
                        reloads: Vec::new(),
                    },
                );
            }
        }
    }

    fn editor_of(&self, id: EntityId, cx: &mut TestAppContext) -> Option<Entity<Editor>> {
        let doc = &self.docs[&id];
        self.windows[doc.window]
            .workspace
            .read_with(cx, |workspace, cx| {
                workspace
                    .items_of_type::<Editor>(cx)
                    .find(|editor| super::shows(editor.read(cx), id, cx))
            })
    }

    /// Brings the document's window forward with its tab active, as a menu command or Save As
    /// needs; a refused Save As shows another tab.
    fn activate(&self, id: EntityId, cx: &mut TestAppContext) -> Option<usize> {
        let editor = self.editor_of(id, cx)?;
        let index = self.docs[&id].window;
        let window = &self.windows[index];
        let workspace = window.workspace.clone();
        window
            .handle
            .update(cx, |_, window, cx| {
                window.activate_window();
                workspace.update(cx, |workspace, cx| {
                    workspace.activate_item(&editor, true, true, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        Some(index)
    }

    /// Invariants 2 and 3, after every step.
    fn check(&mut self, step: usize, cx: &mut TestAppContext) {
        self.discover(cx);
        self.observed
            .lock()
            .expect("observed")
            .sample(&self.documents);
        // 2: every file's bytes are a write that landed there, in a format its own document showed.
        let (journal, disks) = {
            let journal = self.documents.1.lock();
            let disks: Vec<(PathBuf, Vec<u8>)> = self
                .paths
                .iter()
                .filter_map(|path| Some((path.clone(), std::fs::read(path).ok()?)))
                .collect();
            (journal.clone(), disks)
        };
        for (path, disk) in &disks {
            // What landed last at the path is on disk: the door journals under its write lock.
            let last = journal.iter().rev().find(|landed| landed.path == *path);
            let expected =
                last.map_or_else(|| self.initial.get(path), |landed| Some(&landed.bytes));
            if expected != Some(disk) {
                self.fail(format!(
                    "step {step}: {} holds {disk:02X?}, not the last write that landed there \
                     ({:02X?})",
                    path.display(),
                    expected
                ));
            }
        }
        // 2, per write: a document's write is its own text in its own format, as the test sampled
        // them before the save started; a write through `Fs` reaches no document's file.
        for landed in journal.iter().skip(self.landed_checked) {
            let observed = self.observed.lock().expect("observed");
            let writer = landed
                .seq
                .map(|seq| self.requests.lock().expect("requests").get(&seq).copied());
            let verdict = match (landed.seq, writer) {
                (Some(seq), Some(Some(id))) => {
                    observed
                        .expected(id, seq)
                        .and_then(|expected| match expected == landed.bytes {
                            true => Ok(()),
                            false => Err(format!("expected {expected:02X?}")),
                        })
                }
                (Some(_), _) => Err("no save Zed handed the writer started there".to_string()),
                (None, _) => match observed.owners.get(&landed.path) {
                    Some(owners) if !owners.is_empty() => {
                        Err(format!("a raw write over {owners:?}'s file"))
                    }
                    _ => Ok(()),
                },
            };
            let Err(why) = verdict else {
                continue;
            };
            let samples = writer
                .flatten()
                .map(|id| format!("{:#?}", observed.samples.get(&id)))
                .unwrap_or_default();
            drop(observed);
            self.fail(format!(
                "step {step}: a write by {:?} (seq {:?}) to {} landed as {:02X?}: {why}\n  \
                 samples: {samples}",
                writer.flatten(),
                landed.seq,
                landed.path.display(),
                landed.bytes
            ));
        }
        self.landed_checked = journal.len();
        // 3: no typed token is gone unless an undo or File > Reload took it.
        let ids: Vec<EntityId> = self.order.clone();
        for id in ids {
            let (text, dirty) = self.docs[&id]
                .buffer
                .read_with(cx, |buffer, _| (buffer.text(), buffer.is_dirty()));
            let doc = self.docs.get_mut(&id).expect("doc");
            let droppable: HashSet<String> = doc
                .reloads
                .iter()
                .flat_map(|(_, tokens)| tokens.iter().cloned())
                .collect();
            let mut lost = Vec::new();
            for token in &doc.typed {
                if text.contains(token.as_str()) || doc.excused.contains(token) {
                    continue;
                }
                if droppable.contains(token) {
                    doc.excused.insert(token.clone());
                } else {
                    lost.push(token.clone());
                }
            }
            doc.reloads.retain(|(done, _)| !finished(done));
            if !dirty {
                doc.typed.clear();
                doc.excused.clear();
            }
            if !lost.is_empty() {
                self.fail(format!(
                    "step {step}: document {id:?} lost typed text {lost:?}; it holds {text:?} \
                     (dirty: {dirty})"
                ));
            }
        }
    }

    fn release_due(&mut self, step: usize) {
        let (due, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(_, _, at)| *at <= step);
        self.held = kept;
        for (path, door, _) in due {
            self.note(format!("{step}: open door {}", name(&path)));
            door.open();
        }
    }

    /// Paths another Save As may also choose: those other documents' panels chose, and files of
    /// the run no document has open (a fresh one not yet written, or one left by a Save As).
    fn shared_targets(&self, id: EntityId) -> Vec<PathBuf> {
        let mut targets: Vec<PathBuf> = self
            .chosen
            .iter()
            .filter(|(other, _)| **other != id)
            .flat_map(|(_, paths)| paths.iter().cloned())
            .collect();
        let state = self.documents.lock();
        let owned: HashSet<PathBuf> = state
            .documents
            .values()
            .filter_map(|document| document.path.clone())
            .collect();
        drop(state);
        for path in &self.paths {
            if !owned.contains(path) {
                targets.push(path.clone());
            }
        }
        targets.sort();
        targets.dedup();
        targets
    }

    fn project_of(&self, id: EntityId, cx: &mut TestAppContext) -> Entity<project::Project> {
        self.windows[self.docs[&id].window]
            .workspace
            .read_with(cx, |workspace, _| workspace.project().clone())
    }

    /// One random step.
    fn step(&mut self, step: usize, rng: &mut Rng, cx: &mut TestAppContext) -> Option<()> {
        self.release_due(step);
        let ids: Vec<EntityId> = self.order.clone();
        // Half the time a document in a race: one whose panel chose a path, or one whose file
        // another document's panel chose.
        let contending: Vec<EntityId> = {
            let chosen: HashSet<&PathBuf> = self.chosen.values().flatten().collect();
            let state = self.documents.lock();
            ids.iter()
                .copied()
                .filter(|id| {
                    self.chosen.contains_key(id)
                        || state.documents.get(id).is_some_and(|document| {
                            document
                                .path
                                .as_ref()
                                .is_some_and(|path| chosen.contains(path))
                        })
                })
                .collect()
        };
        let id = match rng.chance(50) && !contending.is_empty() {
            true => contending[rng.below(contending.len())],
            false => ids[rng.below(ids.len())],
        };
        let buffer = self.docs[&id].buffer.clone();
        let own = cx.update(|cx| abs_path(&buffer, cx));
        let label = own.as_deref().map_or_else(|| "untitled".to_string(), name);
        let who = format!("{id:?} ({label}, window {})", self.docs[&id].window);
        match rng.below(24) {
            0..=3 => {
                self.tokens += 1;
                let token = format!("t{}x", self.tokens);
                let editor = self.editor_of(id, cx)?;
                let window = self.windows[self.docs[&id].window].handle;
                window
                    .update(cx, |_, window, cx| {
                        editor.update(cx, |editor, cx| {
                            editor.move_to_beginning(&editor::actions::MoveToBeginning, window, cx);
                            editor.insert(&token, window, cx);
                        })
                    })
                    .expect("window");
                let landed = buffer.read_with(cx, |buffer, _| buffer.text().contains(&token));
                self.note(format!("{step}: type {token} in {who}: landed {landed}"));
                if landed {
                    self.docs.get_mut(&id).expect("doc").typed.push(token);
                }
                return None;
            }
            4..=7 => {
                self.note(format!("{step}: save {who}"));
                let project = self.project_of(id, cx);
                let task = project.update(cx, |project, cx| project.save_buffer(buffer, cx));
                let done = track(task, cx);
                self.tasks.push(done);
            }
            8..=10 => {
                let choice = rng.below(100);
                let shared = self.shared_targets(id);
                let target = if choice < 20 {
                    let others: Vec<PathBuf> = ids
                        .iter()
                        .filter(|&&other| other != id)
                        .filter_map(|other| cx.update(|cx| abs_path(&self.docs[other].buffer, cx)))
                        .collect();
                    others.get(rng.below(others.len())).cloned()?
                } else if choice < 55 && !shared.is_empty() {
                    shared[rng.below(shared.len())].clone()
                } else {
                    self.fresh_path()
                };
                self.note(format!("{step}: Save As {who} onto {}", name(&target)));
                let index = self.activate(id, cx)?;
                let handle = self.windows[index].handle;
                cx.dispatch_action(handle.into(), workspace::SaveAs);
                cx.run_until_parked();
                if !cx.did_prompt_for_new_path() {
                    self.note("    no panel".into());
                    return None;
                }
                let chosen = target.clone();
                cx.simulate_new_path_selection(move |_| Some(chosen));
                cx.run_until_parked();
                // A file another tab has open is refused at the panel; otherwise the save runs.
                let refused = cx.has_pending_prompt();
                if !refused {
                    self.chosen.entry(id).or_default().insert(target);
                }
                self.note(format!("    refused {refused}"));
            }
            11 => {
                let typed: HashSet<String> = self.docs[&id].typed.iter().cloned().collect();
                self.note(format!("{step}: File > Reload {who}"));
                let project = self.project_of(id, cx);
                let task = project.update(cx, |project, cx| {
                    project.reload_buffers(HashSet::from_iter([buffer]), true, cx)
                });
                let done = track(task, cx);
                self.docs
                    .get_mut(&id)
                    .expect("doc")
                    .reloads
                    .push((done.clone(), typed));
                self.tasks.push(done);
                return None;
            }
            12 => {
                // Zed's watcher reloads only a clean buffer (`buffer.rs:1809`).
                let clean = !buffer.read_with(cx, |buffer, _| buffer.is_dirty());
                self.note(format!("{step}: watcher reload {who}: clean {clean}"));
                if clean {
                    buffer.update(cx, |_, cx| cx.emit(BufferEvent::ReloadNeeded));
                }
                return None;
            }
            13..=14 => {
                let command = ENCODING_COMMANDS[rng.below(ENCODING_COMMANDS.len())];
                self.note(format!("{step}: {command} on {who}"));
                let index = self.activate(id, cx)?;
                let window = &self.windows[index];
                menu(command, window.handle, &window.workspace.clone(), cx);
            }
            15..=16 => {
                let redo = rng.chance(40);
                let editor = self.editor_of(id, cx)?;
                let window = self.windows[self.docs[&id].window].handle;
                window
                    .update(cx, |_, window, cx| {
                        editor.update(cx, |editor, cx| match redo {
                            true => editor.redo(&editor::actions::Redo, window, cx),
                            false => editor.undo(&editor::actions::Undo, window, cx),
                        })
                    })
                    .expect("window");
                let text = buffer.read_with(cx, |buffer, _| buffer.text());
                let doc = self.docs.get_mut(&id).expect("doc");
                doc.excused = doc
                    .typed
                    .iter()
                    .filter(|token| !text.contains(token.as_str()))
                    .cloned()
                    .collect();
                let what = if redo { "redo" } else { "undo" };
                self.note(format!("{step}: {what} {who}: {text:?}"));
                return None;
            }
            17..=18 => {
                // A file of the run on disk, opened in a window that does not show it: one the
                // other window shows, or one no document has open.
                let mut candidates: Vec<(PathBuf, usize)> = Vec::new();
                for path in self.paths.iter().filter(|path| path.exists()) {
                    for index in 0..self.windows.len() {
                        let shown = self.docs.values().any(|doc| {
                            doc.window == index
                                && cx.update(|cx| abs_path(&doc.buffer, cx)).as_ref() == Some(path)
                        });
                        if !shown {
                            candidates.push((path.clone(), index));
                        }
                    }
                }
                if candidates.is_empty() {
                    return None;
                }
                // Most often a file a Save As panel chose.
                let claimed: Vec<(PathBuf, usize)> = {
                    let chosen: HashSet<&PathBuf> = self.chosen.values().flatten().collect();
                    candidates
                        .iter()
                        .filter(|(path, _)| chosen.contains(path))
                        .cloned()
                        .collect()
                };
                let pool = match rng.chance(60) && !claimed.is_empty() {
                    true => &claimed,
                    false => &candidates,
                };
                let (path, index) = pool[rng.below(pool.len())].clone();
                self.note(format!("{step}: open {} in window {index}", name(&path)));
                let window = &self.windows[index];
                let workspace = window.workspace.clone();
                let task = window
                    .handle
                    .update(cx, |_, window, cx| {
                        workspace.update(cx, |workspace, cx| {
                            workspace.open_abs_path(path, Default::default(), window, cx)
                        })
                    })
                    .expect("window");
                let done = track(task, cx);
                self.tasks.push(done);
                return None;
            }
            19..=20 => {
                // A Save As that never writes: its panel cancelled, or its save dropped while a
                // door holds its write (`pane.rs:2475-2530` exits without writing either way).
                let cancel = rng.chance(50);
                let shared = self.shared_targets(id);
                let path = match rng.chance(60) && !shared.is_empty() {
                    true => shared[rng.below(shared.len())].clone(),
                    false => self.fresh_path(),
                };
                if cancel {
                    self.note(format!("{step}: Save As {who}, panel cancelled"));
                    let index = self.activate(id, cx)?;
                    cx.dispatch_action(self.windows[index].handle.into(), workspace::SaveAs);
                    cx.run_until_parked();
                    if cx.did_prompt_for_new_path() {
                        cx.simulate_new_path_selection(|_| None);
                    }
                    return None;
                }
                self.note(format!(
                    "{step}: Save As {who} onto {}, dropped",
                    name(&path)
                ));
                let project = self.project_of(id, cx);
                let door = gate::hold_writes(&path);
                let slot: Arc<Mutex<Option<Task<anyhow::Result<()>>>>> = Arc::default();
                let started = slot.clone();
                let target = path.clone();
                // The panel returned the path: what is there now is approved.
                self.documents.approve(buffer.entity_id(), &path);
                cx.update(|cx| {
                    cx.spawn(async move |cx| {
                        let (worktree, relative) = project
                            .update(cx, |project, cx| {
                                project.find_or_create_worktree(&target, true, cx)
                            })
                            .await?;
                        let project_path = project::ProjectPath {
                            worktree_id: worktree.read_with(cx, |worktree, _| worktree.id()),
                            path: relative,
                        };
                        let save = project.update(cx, |project, cx| {
                            project.save_buffer_as(buffer, project_path, cx)
                        });
                        *started.lock().expect("slot") = Some(save);
                        anyhow::Ok(())
                    })
                    .detach()
                });
                // The writer takes the save when it starts; a refused one never reaches the door.
                for _ in 0..100 {
                    cx.run_until_parked();
                    if door.reached() >= 1 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                drop(slot.lock().expect("slot").take());
                door.open();
                return None;
            }
            _ => {
                // Doors stack: the newest takes new arrivals, so writes can be let through in
                // any order. Most often the next Save As target, or a path claimed now.
                let shared = self.shared_targets(id);
                let path = match rng.below(10) {
                    0..=3 => self.dir.join(format!("n{}.txt", self.fresh + 1)),
                    4..=6 if !shared.is_empty() => shared[rng.below(shared.len())].clone(),
                    _ => self.paths[rng.below(self.paths.len())].clone(),
                };
                let until = step + 1 + rng.below(3);
                self.note(format!(
                    "{step}: hold door {} until step {until}",
                    name(&path)
                ));
                let door = gate::hold(&path);
                self.held.push((path, door, until));
                return None;
            }
        }
        Some(())
    }

    fn fresh_path(&mut self) -> PathBuf {
        self.fresh += 1;
        let path = self.dir.join(format!("n{}.txt", self.fresh));
        if !self.paths.contains(&path) {
            self.paths.push(path.clone());
        }
        path
    }

    /// Releases every door and waits until nothing runs.
    fn quiesce(&mut self, cx: &mut TestAppContext) {
        for (_, door, _) in self.held.drain(..) {
            door.open();
        }
        for _ in 0..200 {
            self.settle(2, cx);
            let running = self.tasks.iter().any(|done| !finished(done));
            let reinterpreting = !self.documents.lock().reinterpreting.is_empty();
            if !running && !reinterpreting && !cx.has_pending_prompt() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Late watcher events, and the reloads they start.
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(40));
            self.settle(1, cx);
        }
        let running = self.tasks.iter().filter(|done| !finished(done)).count();
        if running > 0 {
            self.fail(format!("{running} tasks never ended"));
        }
    }

    /// Invariants 1 and 4, once nothing runs.
    fn check_quiet(&mut self, cx: &mut TestAppContext) {
        self.check(usize::MAX, cx);
        let reinterpreting = self.documents.lock().reinterpreting.len();
        if reinterpreting > 0 {
            self.fail(format!("{reinterpreting} documents still reinterpreting"));
        }
        let ids: Vec<EntityId> = self.order.clone();
        for id in ids {
            let buffer = self.docs[&id].buffer.clone();
            let (path, read_only, sharing) = {
                let state = self.documents.lock();
                let Some(document) = state.documents.get(&id) else {
                    continue;
                };
                let sharing = state
                    .documents
                    .iter()
                    .filter(|(other, them)| **other != id && them.path == document.path)
                    .count();
                (document.path.clone(), document.read_only.clone(), sharing)
            };
            // 4: an editor is locked only by the document's own read-only reason.
            if read_only.is_none() {
                for window in &self.windows {
                    let locked: Vec<bool> = window.workspace.read_with(cx, |workspace, cx| {
                        workspace
                            .items_of_type::<Editor>(cx)
                            .filter(|editor| super::shows(editor.read(cx), id, cx))
                            .map(|editor| editor.read(cx).read_only(cx))
                            .collect()
                    });
                    if locked.contains(&true) {
                        self.fail(format!("document {id:?} has an editor left read-only"));
                    }
                }
            }
            // 1: a clean document, the only one of its file, is its text in its shown format.
            let Some(path) = path else {
                continue;
            };
            let (dirty, text) =
                buffer.read_with(cx, |buffer, _| (buffer.is_dirty(), buffer.text()));
            // A file another document had open may have been written by it, and Zed's real
            // watcher need not tell this one within the test.
            let shared_once = self
                .observed
                .lock()
                .expect("observed")
                .owners
                .get(&path)
                .is_some_and(|owners| owners.iter().any(|other| *other != id));
            if read_only.is_some() || dirty || sharing > 0 || shared_once {
                continue;
            }
            let Some((Some(format), _)) = cx.update(|cx| self.documents.current(&buffer, cx))
            else {
                continue;
            };
            let shown = (encoding_label(&buffer, cx), eol_label(&buffer, cx));
            let expected_labels = (
                Some(encoding_name(&format)),
                Some(eol_name(format.eol.unwrap_or(doc::Eol::Unix))),
            );
            if shown != expected_labels {
                self.fail(format!(
                    "document {id:?} shows {shown:?} but its format is {format:?}"
                ));
            }
            let expected = doc::encode(&text, &format).expect("its text encodes");
            let disk = std::fs::read(&path).unwrap_or_default();
            if disk != expected {
                self.fail(format!(
                    "clean document {id:?} ({}) shows {shown:?} with text {text:?}, which is \
                     {expected:02X?}, but the file holds {disk:02X?}",
                    path.display()
                ));
            }
        }
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

async fn open_window(
    paths: Vec<PathBuf>,
    app_state: &Arc<AppState>,
    cx: &mut TestAppContext,
) -> Win {
    let items = paths.len();
    let before = cx.update(|cx| cx.windows());
    cx.update(|cx| crate::open_in_new_window(paths, app_state.clone(), cx))
        .await
        .expect("window");
    let handle = cx
        .update(|cx| {
            cx.windows()
                .into_iter()
                .find(|window| !before.contains(window))?
                .downcast::<MultiWorkspace>()
        })
        .expect("a new workspace window");
    let workspace = handle
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    for _ in 0..400 {
        cx.run_until_parked();
        if workspace.read_with(cx, |workspace, cx| workspace.items(cx).count() == items) {
            return Win { handle, workspace };
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let shown = workspace.read_with(cx, |workspace, cx| workspace.items(cx).count());
    panic!("the window shows {shown} of {items} files");
}

// Each GPUI test owns its registry, watchers and scratch files. Keep explicit replays in one
// context so a failure that depends on earlier seeds can still be reproduced in order.
mod random_interleavings_keep_formats_and_text {
    use super::*;

    #[gpui::test]
    async fn first(cx: &mut TestAppContext) {
        run_batch(0, cx).await;
    }

    #[gpui::test]
    async fn second(cx: &mut TestAppContext) {
        run_batch(1, cx).await;
    }

    #[gpui::test]
    async fn third(cx: &mut TestAppContext) {
        run_batch(2, cx).await;
    }

    #[gpui::test]
    async fn fourth(cx: &mut TestAppContext) {
        run_batch(3, cx).await;
    }
}

/// Invariants (after every step, or once nothing runs):
/// 1. once quiet, a clean document that alone has its file holds there its text in the format
///    its status bar shows;
/// 2. a file holds the last write that landed there; a document's write is the text and format
///    the test last sampled for that document before the save started (never the ticket's), and
///    a raw `Fs` write reaches no document's file;
/// 3. typed text stays in the buffer unless undo or File > Reload took it, or a save wrote it;
/// 4. once quiet, no editor is left read-only and no document is reinterpreting.
///
/// Not covered: EOL conversions, untitled documents, splits, closing tabs, quit, and lossy
/// code-page saves beyond answering Notepad++'s prompt.
async fn run_batch(batch: u64, cx: &mut TestAppContext) {
    let seed = std::env::var("TESSERA_INTERLEAVE_SEED").ok();
    let count = std::env::var("TESSERA_INTERLEAVE_SEEDS").ok();
    let from = std::env::var("TESSERA_INTERLEAVE_FROM").ok();
    let replay = seed.is_some() || count.is_some() || from.is_some();
    if batch != 0 && replay {
        return;
    }
    let seeds: Vec<u64> = if let Some(seed) = seed {
        vec![u64::from_str_radix(seed.trim_start_matches("0x"), 16).expect("a hexadecimal seed")]
    } else {
        let indices = if replay {
            let count = count.map_or(DEFAULT_SEEDS, |value| value.parse().expect("a seed count"));
            let from = from.map_or(0u64, |value| value.parse().expect("a seed index"));
            from..from + count
        } else {
            batch * DEFAULT_SEEDS / BATCHES..(batch + 1) * DEFAULT_SEEDS / BATCHES
        };
        indices.map(|index| splitmix(index ^ 0x5EED)).collect()
    };
    let app_state = crate::tests::real_app_state(cx);
    let documents = registry(cx);
    let requests = record_requests(documents.clone(), cx);
    // Require actual writes in every batch. Refusals alone must not pass.
    let mut landed_saves = 0;
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend("twin\n".encode_utf16().flat_map(u16::to_le_bytes));
    let files: [(&str, Vec<u8>); 4] = [
        ("a.txt", utf16),
        ("b.txt", b"twin\n".to_vec()),
        ("c.txt", b"caf\xE9\n".to_vec()),
        ("d.txt", b"\xEF\xBB\xBFtwin\n".to_vec()),
    ];
    let seed_count = seeds.len();
    for seed in seeds {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let mut initial = HashMap::new();
        for (file, bytes) in &files {
            std::fs::write(dir.join(file), bytes).expect("write");
            initial.insert(dir.join(file), bytes.clone());
        }
        documents.1.landed.lock().expect("journal").clear();
        requests.lock().expect("requests").clear();
        let windows = vec![
            open_window(vec![dir.join("a.txt"), dir.join("b.txt")], &app_state, cx).await,
            open_window(vec![dir.join("c.txt"), dir.join("d.txt")], &app_state, cx).await,
        ];
        let mut run = Run {
            documents: documents.clone(),
            observed: Arc::default(),
            windows,
            docs: HashMap::new(),
            order: Vec::new(),
            paths: initial.keys().cloned().collect(),
            initial,
            tasks: Vec::new(),
            held: Vec::new(),
            landed_checked: 0,
            requests: requests.clone(),
            chosen: HashMap::new(),
            log: Log {
                seed,
                lines: Vec::new(),
            },
            dir,
            fresh: 0,
            tokens: 0,
        };
        run.paths.sort();
        run.check(0, cx);
        assert_eq!(run.docs.len(), 4, "seed {seed:#x}: four documents");
        let mut rng = Rng(seed);
        let steps = 15 + rng.below(16);
        for step in 1..=steps {
            run.step(step, &mut rng, cx);
            run.settle(3, cx);
            run.check(step, cx);
        }
        run.quiesce(cx);
        // Hunting for per-step failures past a known end-of-run one.
        if std::env::var_os("TESSERA_INTERLEAVE_SKIP_QUIET").is_none() {
            run.check_quiet(cx);
        }
        for window in &run.windows {
            window
                .handle
                .update(cx, |_, window, _| window.remove_window())
                .ok();
        }
        landed_saves += documents
            .1
            .lock()
            .iter()
            .filter(|landed| landed.seq.is_some())
            .count();
        drop(run);
        cx.run_until_parked();
    }
    assert!(
        landed_saves >= seed_count,
        "{landed_saves} document writes landed over {seed_count} seeds"
    );
}

/// UTF-16LE with a BOM: "twin\n" in A's format in the tests below.
fn utf16_twin() -> Vec<u8> {
    let mut bytes = b"\xFF\xFE".to_vec();
    bytes.extend("twin\n".encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

const BOM_TWIN: &[u8] = b"\xEF\xBB\xBFtwin\n";

/// Two windows on Tessera's own file system, each showing its files.
async fn two_windows(
    first: Vec<PathBuf>,
    second: Vec<PathBuf>,
    cx: &mut TestAppContext,
) -> (Win, Win) {
    let app_state = crate::tests::real_app_state(cx);
    let one = open_window(first, &app_state, cx).await;
    let two = open_window(second, &app_state, cx).await;
    (one, two)
}

/// The buffer `win` shows for `path`.
fn buffer_in(win: &Win, path: &Path, cx: &mut TestAppContext) -> Entity<Buffer> {
    let buffers: Vec<Entity<Buffer>> = win.workspace.read_with(cx, |workspace, cx| {
        workspace
            .items_of_type::<Editor>(cx)
            .filter_map(|editor| editor.read(cx).buffer().read(cx).as_singleton())
            .collect()
    });
    buffers
        .into_iter()
        .find(|buffer| cx.update(|cx| abs_path(buffer, cx)).as_deref() == Some(path))
        .expect("a tab of that file")
}

fn project_of(win: &Win, cx: &mut TestAppContext) -> Entity<project::Project> {
    win.workspace
        .read_with(cx, |workspace, _| workspace.project().clone())
}

/// Opens `path` in `win`, as File > Open does, and returns its buffer.
fn open_in(win: &Win, path: &Path, cx: &mut TestAppContext) -> Entity<Buffer> {
    let workspace = win.workspace.clone();
    let opened = path.to_path_buf();
    let task = win
        .handle
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_abs_path(opened, Default::default(), window, cx)
            })
        })
        .expect("window");
    let done = track(task, cx);
    run_until(cx, |_| finished(&done));
    buffer_in(win, path, cx)
}

/// Brings `buffer`'s tab forward in `win` and answers Save As's panel with `path` (None cancels),
/// without waiting for the write.
fn choose_save_as(
    win: &Win,
    buffer: &Entity<Buffer>,
    path: Option<PathBuf>,
    cx: &mut TestAppContext,
) {
    let id = buffer.entity_id();
    let editor = win
        .workspace
        .read_with(cx, |workspace, cx| {
            workspace
                .items_of_type::<Editor>(cx)
                .find(|editor| super::shows(editor.read(cx), id, cx))
        })
        .expect("an editor of the buffer");
    let workspace = win.workspace.clone();
    win.handle
        .update(cx, |_, window, cx| {
            window.activate_window();
            workspace.update(cx, |workspace, cx| {
                workspace.activate_item(&editor, true, true, window, cx)
            })
        })
        .expect("window");
    cx.run_until_parked();
    cx.dispatch_action(win.handle.into(), workspace::SaveAs);
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path(), "Save As shows the panel");
    cx.simulate_new_path_selection(move |_| path);
    cx.run_until_parked();
}

/// Runs the app a while, answering every prompt with OK.
fn settle_answering(cx: &mut TestAppContext) {
    for _ in 0..5 {
        cx.run_until_parked();
        while cx.has_pending_prompt() {
            cx.simulate_prompt_answer("OK");
            cx.run_until_parked();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Project::save_buffer_as onto `path`, as Zed's pane calls it once the panel answered.
async fn save_as_path(
    project: &Entity<project::Project>,
    buffer: &Entity<Buffer>,
    path: &Path,
    cx: &mut TestAppContext,
) -> Task<anyhow::Result<()>> {
    // The panel returned the path: what is there now is approved.
    if let Some(documents) = cx.update(|cx| crate::documents::global(cx)) {
        documents.approve(buffer.entity_id(), path);
    }
    let (worktree, relative) = project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(path, true, cx)
        })
        .await
        .expect("a worktree for the path");
    let project_path = project::ProjectPath {
        worktree_id: worktree.read_with(cx, |worktree, _| worktree.id()),
        path: relative,
    };
    project.update(cx, |project, cx| {
        project.save_buffer_as(buffer.clone(), project_path, cx)
    })
}

/// Codex m1f, P1 with a UTF-8 BOM write: A's ordinary save of P starts and waits; A's Save As to
/// Q completes, so A moves to Q; B opens P in another window, with the same text, and converts it
/// to UTF-8 without a BOM. A's held write is A's: it lands in the format A had when it started
/// (`buffer_store.rs:402-406`), never encoded from B's snapshot.
#[gpui::test]
async fn held_own_save_survives_save_as_and_a_twin_convert(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, q) = (dir.join("p.txt"), dir.join("q.txt"));
    std::fs::write(&p, BOM_TWIN).expect("write");
    std::fs::write(dir.join("c.txt"), b"c\n").expect("write");
    let (one, two) = two_windows(vec![p.clone()], vec![dir.join("c.txt")], cx).await;
    let a = buffer_in(&one, &p, cx);
    let held = gate::hold_writes(&p);
    let own = project_of(&one, cx).update(cx, |project, cx| project.save_buffer(a.clone(), cx));
    let own = track(own, cx);
    run_until(cx, |_| held.reached() >= 1);
    choose_save_as(&one, &a, Some(q.clone()), cx);
    run_until(cx, |cx| {
        cx.update(|cx| abs_path(&a, cx)).as_deref() == Some(q.as_path())
    });
    settle_answering(cx);
    assert_eq!(
        std::fs::read(&q).expect("read"),
        BOM_TWIN,
        "A's Save As in A's format"
    );
    let b = open_in(&two, &p, cx);
    menu("IDM_FORMAT_CONV2_AS_UTF_8", two.handle, &two.workspace, cx);
    assert_eq!(encoding_label(&b, cx).as_deref(), Some("UTF-8"));
    held.open();
    run_until(cx, |_| finished(&own));
    assert_eq!(
        std::fs::read(&p).expect("read"),
        BOM_TWIN,
        "A's held save of P is in A's format, not B's UTF-8"
    );
}

/// Codex m1f, P1 with a held write that the Save As tag made FF FE: A owns P and starts a Save As
/// to Q, whose write waits; meanwhile A's ordinary save of P starts and waits too. Q lands and A
/// moves there. In another window B opens P (the same text), converts it to UTF-8 without a BOM and starts a
/// Save As to R, which waits. A's write to P then lands in A's format, never in B's, and B's
/// Save As lands in B's.
#[gpui::test]
async fn held_save_as_survives_second_save_as_and_a_twin_convert(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, q, r) = (dir.join("p.txt"), dir.join("q.txt"), dir.join("r.txt"));
    std::fs::write(&p, BOM_TWIN).expect("write");
    std::fs::write(dir.join("c.txt"), b"c\n").expect("write");
    let (one, two) = two_windows(vec![p.clone()], vec![dir.join("c.txt")], cx).await;
    let a = buffer_in(&one, &p, cx);
    let q_door = gate::hold_writes(&q);
    choose_save_as(&one, &a, Some(q.clone()), cx);
    run_until(cx, |_| q_door.reached() >= 1);
    let p_door = gate::hold_writes(&p);
    let own = project_of(&one, cx).update(cx, |project, cx| project.save_buffer(a.clone(), cx));
    let own = track(own, cx);
    run_until(cx, |_| p_door.reached() >= 1);
    q_door.open();
    run_until(cx, |cx| {
        cx.update(|cx| abs_path(&a, cx)).as_deref() == Some(q.as_path())
    });
    settle_answering(cx);
    let b = open_in(&two, &p, cx);
    menu("IDM_FORMAT_CONV2_AS_UTF_8", two.handle, &two.workspace, cx);
    assert_eq!(encoding_label(&b, cx).as_deref(), Some("UTF-8"));
    let r_door = gate::hold_writes(&r);
    choose_save_as(&two, &b, Some(r.clone()), cx);
    run_until(cx, |_| r_door.reached() >= 1);
    p_door.open();
    run_until(cx, |_| finished(&own));
    assert_eq!(
        std::fs::read(&p).expect("read"),
        BOM_TWIN,
        "A's held write to P is in A's format, not B's UTF-8"
    );
    r_door.open();
    run_until(cx, |cx| {
        cx.update(|cx| abs_path(&b, cx)).as_deref() == Some(r.as_path())
    });
    settle_answering(cx);
    assert_eq!(
        std::fs::read(&r).expect("read"),
        b"twin\n",
        "B's Save As in B's UTF-8"
    );
}

/// Codex m1f, P2: a Save As that never writes leaves nothing behind. Three exits: the panel
/// cancelled; a path chosen whose worktree Zed cannot create (`pane.rs:2496`, here a folder
/// without search permission); and a save task dropped while its write waits. A's next Save then
/// lands in its file, and another document's Save As onto the path the second exit chose succeeds.
#[gpui::test]
async fn save_as_that_never_writes_leaves_nothing(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, b_path) = (dir.join("a.txt"), dir.join("b.txt"));
    std::fs::write(&a_path, b"a\n").expect("write");
    std::fs::write(&b_path, b"b\n").expect("write");
    std::fs::write(dir.join("c.txt"), b"c\n").expect("write");
    let locked = dir.join("locked");
    std::fs::create_dir(&locked).expect("folder");
    let target = locked.join("x.txt");
    let (one, _two) = two_windows(
        vec![a_path.clone(), b_path.clone()],
        vec![dir.join("b.txt")],
        cx,
    )
    .await;
    let a = buffer_in(&one, &a_path, cx);
    let b = buffer_in(&one, &b_path, cx);
    let project = project_of(&one, cx);

    choose_save_as(&one, &a, None, cx);
    settle_answering(cx);

    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    choose_save_as(&one, &a, Some(target.clone()), cx);
    settle_answering(cx);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    assert!(!target.exists(), "the failed Save As wrote nothing");

    let dropped = dir.join("dropped.txt");
    let door = gate::hold_writes(&dropped);
    let task = save_as_path(&project, &a, &dropped, cx).await;
    run_until(cx, |_| door.reached() >= 1);
    drop(task);
    door.open();
    settle_answering(cx);

    a.update(cx, |buffer, cx| buffer.edit([(0..0, "x")], None, cx));
    let saved = project
        .update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        .await;
    assert!(saved.is_ok(), "{saved:?}");
    assert_eq!(
        std::fs::read(&a_path).expect("read"),
        b"xa\n",
        "A's next Save lands"
    );

    choose_save_as(&one, &b, Some(target.clone()), cx);
    settle_answering(cx);
    assert_eq!(
        std::fs::read(&target).ok().as_deref(),
        Some(b"b\n".as_slice()),
        "another document's Save As onto the path succeeds"
    );
    // Neither the failed write nor the dropped one keeps a claim on its file.
    assert_eq!(registry(cx).waiting_claims(), 0);
    let c = open_in(&one, &dir.join("c.txt"), cx);
    save_as_path(&project, &c, &dropped, cx)
        .await
        .await
        .expect("another document's Save As onto the dropped save's file");
}

/// A's Save As lands on Q, and its save is dropped before Zed runs again, so Zed never gives A
/// the file: the claim goes with the save, and B's Save As onto Q goes ahead.
#[gpui::test]
async fn save_as_dropped_after_landing_leaves_no_claim(cx: &mut TestAppContext) {
    let (_, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, b_path, q) = (dir.join("a.txt"), dir.join("b.txt"), dir.join("q.txt"));
    std::fs::write(&a_path, utf16_twin()).expect("write");
    std::fs::write(&b_path, b"b\n").expect("write");
    let a = open(&project, &a_path, cx).await;
    let b = open(&project, &b_path, cx).await;
    let saving = gate::hold_writes(&q);
    let a_save = save_as_path(&project, &a, &q, cx).await;
    run_until(cx, |_| saving.reached() >= 1);
    let before = documents.1.handled();
    saving.open();
    door_handled(&documents, before, 1);
    drop(a_save);
    settle_answering(cx);
    assert_eq!(documents.waiting_claims(), 0);
    save_as_path(&project, &b, &q, cx)
        .await
        .await
        .expect("B's Save As");
    assert_eq!(std::fs::read(&q).expect("read"), b"b\n");
}

/// A's Save As lands, then the rest of Zed's save fails (`Worktree::write_file`'s tail, here
/// made to fail): Zed never gives A the file, so the claim goes and B's Save As goes ahead.
#[gpui::test]
async fn save_as_whose_tail_fails_leaves_no_claim(cx: &mut TestAppContext) {
    let (_, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, b_path, q) = (dir.join("a.txt"), dir.join("b.txt"), dir.join("q.txt"));
    std::fs::write(&a_path, utf16_twin()).expect("write");
    std::fs::write(&b_path, b"b\n").expect("write");
    let a = open(&project, &a_path, cx).await;
    let b = open(&project, &b_path, cx).await;
    let failing = gate::fail_after_landing(&q);
    save_as_path(&project, &a, &q, cx)
        .await
        .await
        .expect_err("the tail fails");
    drop(failing);
    settle_answering(cx);
    assert_eq!(
        std::fs::read(&q).expect("read"),
        utf16_twin(),
        "A's bytes landed"
    );
    assert_eq!(documents.waiting_claims(), 0);
    save_as_path(&project, &b, &q, cx)
        .await
        .await
        .expect("B's Save As");
    assert_eq!(std::fs::read(&q).expect("read"), b"b\n");
}

/// Codex m1f, P1 variant: B, which owns P, saves while A's Save As onto P waits; B's save lands
/// in B's format, never A's. A's Save As, decided while no tab had P, is then refused, because
/// B has P open (Codex m1g, `NppIO.cpp:2048-2088`), and P keeps B's bytes.
#[gpui::test]
async fn owner_save_keeps_its_format_while_a_save_as_claims_its_file(cx: &mut TestAppContext) {
    let (_, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let p = dir.join("p.txt");
    std::fs::write(dir.join("a.txt"), utf16_twin()).expect("write");
    std::fs::write(&p, b"twin\n").expect("write");
    let a = open(&project, &dir.join("a.txt"), cx).await;
    // A's Save As chose P, which no tab has open yet; its write waits.
    let first = gate::hold_writes(&p);
    let a_save_as = save_as_path(&project, &a, &p, cx).await;
    let a_save_as = track(a_save_as, cx);
    run_until(cx, |_| first.reached() >= 1);
    // B opens P and saves it while A's write waits.
    let b = open(&project, &p, cx).await;
    let second = gate::hold_writes(&p);
    let b_save = track(
        project.update(cx, |project, cx| project.save_buffer(b.clone(), cx)),
        cx,
    );
    run_until(cx, |_| second.reached() >= 1);
    second.open();
    run_until(cx, |_| finished(&b_save));
    assert_eq!(
        std::fs::read(&p).expect("read"),
        b"twin\n",
        "B's own save of P is never written in A's UTF-16"
    );
    first.open();
    run_until(cx, |_| finished(&a_save_as));
    assert_eq!(
        *a_save_as.lock().expect("flag"),
        Some(false),
        "A's Save As is refused"
    );
    assert_eq!(
        std::fs::read(&p).expect("read"),
        b"twin\n",
        "P keeps B's own save, never A's UTF-16"
    );
}

/// Codex review of 005675d, P1 race 1, through Zed's own saves: A's Save As onto P waits, C's Save
/// As onto P (the same text in UTF-8) waits behind it. A's lands in A's format; C's, decided while
/// P was free, is then refused because A has P (Codex m1g), so P never holds C's format over A.
#[gpui::test]
async fn held_save_as_write_lands_in_its_own_format(cx: &mut TestAppContext) {
    let (_, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    std::fs::write(dir.join("a.txt"), utf16_twin()).expect("write");
    std::fs::write(dir.join("c.txt"), b"twin\n").expect("write");
    let a = open(&project, &dir.join("a.txt"), cx).await;
    let c = open(&project, &dir.join("c.txt"), cx).await;
    let target = dir.join("p.txt");
    let first = gate::hold_writes(&target);
    let a_write = track(save_as_path(&project, &a, &target, cx).await, cx);
    run_until(cx, |_| first.reached() >= 1);
    let second = gate::hold_writes(&target);
    let c_write = track(save_as_path(&project, &c, &target, cx).await, cx);
    run_until(cx, |_| second.reached() >= 1);
    first.open();
    run_until(cx, |_| finished(&a_write));
    assert_eq!(
        std::fs::read(&target).ok(),
        Some(utf16_twin()),
        "in A's format"
    );
    second.open();
    run_until(cx, |_| finished(&c_write));
    assert_eq!(
        *c_write.lock().expect("flag"),
        Some(false),
        "C's Save As is refused"
    );
    assert_eq!(
        std::fs::read(&target).ok(),
        Some(utf16_twin()),
        "still A's format"
    );
}

/// Found by `random_interleavings_keep_formats_and_text` (seeds 0xa7d25b0d78859259 and
/// 0x81d9b1be0faee098 in 300-seed runs): text typed and then discarded by File > Reload, then
/// Convert to UTF-8, left the buffer clean though its format is no longer the file's. The reload
/// kept undo, so no character was left that undo could not remove to carry the marker.
#[gpui::test]
async fn convert_after_discarding_reload_is_unsaved(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("temporary folder");
    let path = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("a.txt");
    std::fs::write(&path, utf16_twin()).expect("write");
    let (window, workspace, buffer) = super::tests::window_with(path.clone(), cx).await;
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "t1x")], None, cx));
    project
        .update(cx, |project, cx| {
            project.reload_buffers(HashSet::from_iter([buffer.clone()]), true, cx)
        })
        .await
        .expect("reloaded");
    cx.run_until_parked();
    assert_eq!(buffer.read_with(cx, |b, _| b.text()), "twin\n");
    // Notepad++ empties undo when it loads the file (`Buffer.cpp:2118`, `2217-2219`).
    assert!(buffer.read_with(cx, |b, _| b.peek_undo_stack().is_none()));
    menu("IDM_FORMAT_CONV2_AS_UTF_8", window, &workspace, cx);
    cx.run_until_parked();
    assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("UTF-8"));
    assert!(
        buffer.read_with(cx, |b, _| b.is_dirty()),
        "the file is still UTF-16 LE BOM, so the conversion is unsaved"
    );
}

/// The reloaded text is the new base: typing after a File > Reload, then Convert to UTF-8, still
/// finds a character to mark the conversion unsaved once the typing is saved.
#[gpui::test]
async fn convert_after_reload_and_typing_is_unsaved(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("temporary folder");
    let path = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("a.txt");
    std::fs::write(&path, utf16_twin()).expect("write");
    let (window, workspace, buffer) = super::tests::window_with(path.clone(), cx).await;
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "t1x")], None, cx));
    project
        .update(cx, |project, cx| {
            project.reload_buffers(HashSet::from_iter([buffer.clone()]), true, cx)
        })
        .await
        .expect("reloaded");
    cx.run_until_parked();
    buffer.update(cx, |buffer, cx| buffer.edit([(5..5, "z")], None, cx));
    project
        .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
        .await
        .expect("saved");
    cx.run_until_parked();
    assert!(buffer.read_with(cx, |b, _| !b.is_dirty() && b.peek_undo_stack().is_some()));
    menu("IDM_FORMAT_CONV2_AS_UTF_8", window, &workspace, cx);
    cx.run_until_parked();
    assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("UTF-8"));
    assert!(
        buffer.read_with(cx, |b, _| b.is_dirty()),
        "the file is still UTF-16 LE BOM, so the conversion is unsaved"
    );
}

/// Found by `random_interleavings_keep_formats_and_text` (seed 0x6e8e2f9b3fe24713, index 68, after
/// its predecessors): D (UTF-16LE with BOM) Saves As onto n1, whose write waits at the door,
/// then Saves As onto n2, which lands and moves D there. n1's held write is D's: refused, or in
/// D's format. UTF-16LE is a format Zed's own `write_file` never produces from Tessera's buffer
/// (UTF-8 behind the read door's BOM), so the test fails if the writer is not installed.
#[gpui::test]
async fn second_save_as_orphans_a_held_write(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let d_path = dir.join("d.txt");
    std::fs::write(&d_path, utf16_twin()).expect("write");
    std::fs::write(dir.join("c.txt"), b"c\n").expect("write");
    let (one, _two) = two_windows(vec![d_path.clone()], vec![dir.join("c.txt")], cx).await;
    let d = buffer_in(&one, &d_path, cx);
    let (n1, n2) = (dir.join("n1.txt"), dir.join("n2.txt"));
    let door = gate::hold_writes(&n1);
    choose_save_as(&one, &d, Some(n1.clone()), cx);
    run_until(cx, |_| door.reached() >= 1);
    choose_save_as(&one, &d, Some(n2.clone()), cx);
    run_until(cx, |cx| {
        cx.update(|cx| abs_path(&d, cx)).as_deref() == Some(n2.as_path())
    });
    settle_answering(cx);
    assert_eq!(std::fs::read(&n2).expect("read"), utf16_twin());
    door.open();
    settle_answering(cx);
    let disk = std::fs::read(&n1).ok();
    assert!(
        disk.is_none() || disk == Some(utf16_twin()),
        "n1 holds {disk:02X?}, not D's UTF-16LE with BOM"
    );
}

/// Codex m1g P1: A and B Save As onto the free file Q, both writes held. A lands and owns Q; B's
/// write, decided while Q was free, is then refused under the door's lock, so A stays clean over
/// its own bytes, never over B's.
#[gpui::test]
async fn second_save_as_onto_a_file_just_saved_as_is_refused(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, b_path, q) = (dir.join("a.txt"), dir.join("b.txt"), dir.join("q.txt"));
    std::fs::write(&a_path, utf16_twin()).expect("write");
    std::fs::write(&b_path, b"b\n").expect("write");
    std::fs::write(dir.join("c.txt"), b"c\n").expect("write");
    let (one, _two) = two_windows(
        vec![a_path.clone(), b_path.clone()],
        vec![dir.join("c.txt")],
        cx,
    )
    .await;
    let (a, b) = (buffer_in(&one, &a_path, cx), buffer_in(&one, &b_path, cx));
    let project = project_of(&one, cx);
    let first = gate::hold_writes(&q);
    let a_save = save_as_path(&project, &a, &q, cx).await;
    run_until(cx, |_| first.reached() >= 1);
    let second = gate::hold_writes(&q);
    let b_save = save_as_path(&project, &b, &q, cx).await;
    run_until(cx, |_| second.reached() >= 1);
    first.open();
    a_save.await.expect("A's Save As");
    cx.run_until_parked();
    assert_eq!(std::fs::read(&q).expect("read"), utf16_twin());
    second.open();
    let refused = b_save.await.expect_err("B's Save As is refused");
    assert!(
        format!("{refused:#}").contains("already open in another tab"),
        "{refused:#}"
    );
    settle_answering(cx);
    assert_eq!(std::fs::read(&q).expect("read"), utf16_twin(), "A's bytes");
    assert!(
        !a.read_with(cx, |a, _| a.is_dirty()),
        "A is clean over its own bytes"
    );
    assert_eq!(cx.update(|cx| abs_path(&a, cx)), Some(q));
}

/// Waits off the executor, so no Zed task runs meanwhile, until the door has finished with
/// `count` writes more than `since` (landed or refused).
fn door_handled(documents: &Documents, since: usize, count: usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while documents.1.handled() < since + count {
        assert!(
            std::time::Instant::now() < deadline,
            "the door finished no write"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Codex m1h P1: A's Save As write lands on Q; before Zed gives A the file
/// (`buffer_store.rs:465`), a raw write queued for Q runs. Q is A's from the moment its bytes
/// land, so the raw write is refused and A is clean over its own bytes.
#[gpui::test]
async fn raw_write_between_a_save_as_landing_and_its_adoption_is_refused(cx: &mut TestAppContext) {
    let (app_state, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, q) = (dir.join("a.txt"), dir.join("q.txt"));
    std::fs::write(&a_path, utf16_twin()).expect("write");
    let a = open(&project, &a_path, cx).await;
    let saving = gate::hold_writes(&q);
    let a_save = save_as_path(&project, &a, &q, cx).await;
    run_until(cx, |_| saving.reached() >= 1);
    let raw_gate = gate::hold_writes(&q);
    let fs = app_state.fs.clone();
    let target = q.clone();
    let raw = cx
        .executor()
        .spawn(async move { fs.atomic_write(target, "raw\n".into()).await });
    run_until(cx, |_| raw_gate.reached() >= 1);
    let before = documents.1.handled();
    saving.open();
    door_handled(&documents, before, 1);
    assert_eq!(std::fs::read(&q).expect("read"), utf16_twin(), "A landed");
    raw_gate.open();
    door_handled(&documents, before, 2);
    raw.await.expect_err("the raw write is refused");
    a_save.await.expect("A's Save As");
    settle_answering(cx);
    assert_eq!(std::fs::read(&q).expect("read"), utf16_twin(), "A's bytes");
    assert!(
        !a.read_with(cx, |a, _| a.is_dirty()),
        "A is clean over them"
    );
    assert_eq!(cx.update(|cx| abs_path(&a, cx)), Some(q));
}

/// Codex m1h P1: B's open of P waits at its read when A's Save As onto P, decided while no tab
/// had P, comes to write. The load claims P from before its read (`BufferLoads`), so A is refused
/// and B reads P as it was. B holds P by the time the load's claim goes.
#[gpui::test]
async fn save_as_onto_a_file_being_opened_is_refused(cx: &mut TestAppContext) {
    let (_, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, p) = (dir.join("a.txt"), dir.join("p.txt"));
    std::fs::write(&a_path, utf16_twin()).expect("write");
    std::fs::write(&p, b"twin\n").expect("write");
    let a = open(&project, &a_path, cx).await;
    let saving = gate::hold_writes(&p);
    let a_save = save_as_path(&project, &a, &p, cx).await;
    run_until(cx, |_| saving.reached() >= 1);
    let reading = gate::hold(&p);
    let b_open = project.update(cx, |project, cx| project.open_local_buffer(&p, cx));
    run_until(cx, |_| reading.reached() >= 1);
    let before = documents.1.handled();
    saving.open();
    door_handled(&documents, before, 1);
    reading.open();
    let b = b_open.await.expect("B opens P");
    let refused = a_save.await.expect_err("A's Save As is refused");
    assert!(
        format!("{refused:#}").contains("already open in another tab"),
        "{refused:#}"
    );
    settle_answering(cx);
    assert_eq!(
        std::fs::read(&p).expect("read"),
        b"twin\n",
        "P is as B read it"
    );
    assert_eq!(b.read_with(cx, |b, _| b.text()), "twin\n");
    assert_eq!(documents.waiting_claims(), 0, "the load's claim went");
    assert!(documents.claimant(&p, None).is_some(), "B holds P");
}

/// A project search reads a file through the open door (`project_search.rs:838`) and builds no
/// buffer, so it claims nothing: a Save As onto that file goes ahead.
#[gpui::test]
async fn save_as_onto_a_file_a_search_read_goes_ahead(cx: &mut TestAppContext) {
    let (app_state, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, p) = (dir.join("a.txt"), dir.join("p.txt"));
    std::fs::write(&a_path, utf16_twin()).expect("write");
    std::fs::write(&p, b"twin\n").expect("write");
    let a = open(&project, &a_path, cx).await;
    app_state
        .fs
        .open_sync(&p)
        .await
        .expect("the search reads P");
    save_as_path(&project, &a, &p, cx)
        .await
        .await
        .expect("A's Save As");
    settle_answering(cx);
    assert_eq!(std::fs::read(&p).expect("read"), utf16_twin());
    assert_eq!(documents.waiting_claims(), 0);
}

/// An open whose read fails, and one dropped while it waits at its read, so no buffer is ever
/// built, end their load's claim with the load: another document's Save As onto the file then
/// goes ahead.
#[gpui::test]
async fn opens_that_build_no_document_leave_no_claim(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    let (_, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let a_path = dir.join("a.txt");
    std::fs::write(&a_path, utf16_twin()).expect("write");
    let a = open(&project, &a_path, cx).await;
    let unreadable = dir.join("unreadable.txt");
    std::fs::write(&unreadable, b"u\n").expect("write");
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).expect("mode");
    project
        .update(cx, |project, cx| project.open_local_buffer(&unreadable, cx))
        .await
        .expect_err("the read fails");
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o644)).expect("mode");
    let dropped = dir.join("dropped.txt");
    std::fs::write(&dropped, b"d\n").expect("write");
    let reading = gate::hold(&dropped);
    let open = project.update(cx, |project, cx| project.open_local_buffer(&dropped, cx));
    run_until(cx, |_| reading.reached() >= 1);
    drop(open);
    cx.run_until_parked();
    let before = documents.1.reads();
    reading.open();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while documents.1.reads() == before {
        assert!(std::time::Instant::now() < deadline, "the read never ran");
        std::thread::sleep(Duration::from_millis(1));
    }
    settle_answering(cx);
    assert_eq!(documents.waiting_claims(), 0);
    for file in [&unreadable, &dropped] {
        assert_eq!(documents.claimant(file, None), None, "{file:?}");
        save_as_path(&project, &a, file, cx)
            .await
            .await
            .unwrap_or_else(|error| panic!("Save As onto {file:?}: {error:#}"));
        settle_answering(cx);
        assert_eq!(std::fs::read(file).expect("read"), utf16_twin());
    }
}

/// Codex m1h P1: A's two Save As writes land on Q and then on R before Zed gives A either file.
/// Both stay A's until then, so B's Save As onto Q, decided while Q was free, is refused.
#[gpui::test]
async fn every_unadopted_save_as_keeps_its_file(cx: &mut TestAppContext) {
    let (_, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, b_path) = (dir.join("a.txt"), dir.join("b.txt"));
    let (q, r) = (dir.join("q.txt"), dir.join("r.txt"));
    std::fs::write(&a_path, utf16_twin()).expect("write");
    std::fs::write(&b_path, b"b\n").expect("write");
    let a = open(&project, &a_path, cx).await;
    let b = open(&project, &b_path, cx).await;
    let to_q = gate::hold_writes(&q);
    let a_to_q = save_as_path(&project, &a, &q, cx).await;
    run_until(cx, |_| to_q.reached() >= 1);
    let to_r = gate::hold_writes(&r);
    let a_to_r = save_as_path(&project, &a, &r, cx).await;
    run_until(cx, |_| to_r.reached() >= 1);
    let b_to_q_gate = gate::hold_writes(&q);
    let b_to_q = save_as_path(&project, &b, &q, cx).await;
    run_until(cx, |_| b_to_q_gate.reached() >= 1);
    let before = documents.1.handled();
    to_q.open();
    door_handled(&documents, before, 1);
    to_r.open();
    door_handled(&documents, before, 2);
    b_to_q_gate.open();
    door_handled(&documents, before, 3);
    let refused = b_to_q.await.expect_err("B's Save As is refused");
    assert!(
        format!("{refused:#}").contains("already open in another tab"),
        "{refused:#}"
    );
    a_to_q.await.expect("A's Save As to Q");
    a_to_r.await.expect("A's Save As to R");
    settle_answering(cx);
    assert_eq!(
        std::fs::read(&q).expect("read"),
        utf16_twin(),
        "Q has A's bytes"
    );
}

/// A's save of P waits; A's Save As moves A to Q and B opens P. P is B's now, so A's held save,
/// started while P was A's, is refused instead of landing on B's file.
#[gpui::test]
async fn held_save_onto_a_file_another_document_took_is_refused(cx: &mut TestAppContext) {
    let (_, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, q) = (dir.join("p.txt"), dir.join("q.txt"));
    std::fs::write(&p, utf16_twin()).expect("write");
    let a = open(&project, &p, cx).await;
    a.update(cx, |buffer, cx| buffer.edit([(0..0, "A ")], None, cx));
    let saving = gate::hold_writes(&p);
    let a_save = project.update(cx, |project, cx| project.save_buffer(a.clone(), cx));
    run_until(cx, |_| saving.reached() >= 1);
    save_as_path(&project, &a, &q, cx)
        .await
        .await
        .expect("A's Save As");
    cx.run_until_parked();
    std::fs::write(&p, b"twin\n").expect("P changes on disk");
    let b = open(&project, &p, cx).await;
    let before = documents.1.handled();
    saving.open();
    door_handled(&documents, before, 1);
    a_save.await.expect_err("A's held save is refused");
    settle_answering(cx);
    assert_eq!(std::fs::read(&p).expect("read"), b"twin\n", "B's file");
    assert!(!b.read_with(cx, |b, _| b.is_dirty()), "B is clean");
}

/// Codex m1h P2: `create_file` without overwrite found no file, then waited; meanwhile the file
/// was made with content. The create is exclusive (`O_EXCL`) inside the door, so it reports the
/// file as existing, as Zed's does (`fs/src/fs.rs:771-784`), and the content stays.
#[gpui::test]
async fn create_file_never_empties_a_file_made_meanwhile(cx: &mut TestAppContext) {
    let (app_state, _window, _project) = window(cx).await;
    let folder = tempfile::tempdir().expect("temporary folder");
    let made = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("made.txt");
    let held = gate::hold_writes(&made);
    let fs = app_state.fs.clone();
    let target = made.clone();
    let create = cx.executor().spawn(async move {
        let options = fs::CreateOptions {
            overwrite: false,
            ignore_if_exists: false,
        };
        fs.create_file(&target, options).await
    });
    run_until(cx, |_| held.reached() >= 1);
    std::fs::write(&made, b"made meanwhile").expect("write");
    held.open();
    let refused = create.await.expect_err("the file exists now");
    assert!(
        refused.chain().any(|cause| cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::AlreadyExists)),
        "{refused:#}"
    );
    assert_eq!(std::fs::read(&made).expect("read"), b"made meanwhile");
}

/// One file open in two windows is two documents. Each one's own save is its own file's save,
/// so neither is refused because the other holds the file too. Each is bound to the file it shows
/// (Codex review of 0d335d2, finding 1), so B saves once it has reloaded A's save, as Zed reloads
/// a clean buffer whose file changed.
#[gpui::test]
async fn one_file_in_two_windows_saves_from_each(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let p = dir.join("p.txt");
    std::fs::write(&p, b"twin\n").expect("write");
    let (one, two) = two_windows(vec![p.clone()], vec![p.clone()], cx).await;
    let (a, b) = (buffer_in(&one, &p, cx), buffer_in(&two, &p, cx));
    assert_ne!(a.entity_id(), b.entity_id(), "two documents");
    a.update(cx, |buffer, cx| buffer.edit([(0..0, "A ")], None, cx));
    project_of(&one, cx)
        .update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        .await
        .expect("A saves");
    assert_eq!(std::fs::read(&p).expect("read"), b"A twin\n");
    settle_answering(cx);
    project_of(&two, cx)
        .update(cx, |project, cx| {
            project.reload_buffers(HashSet::from_iter([b.clone()]), true, cx)
        })
        .await
        .expect("B reloads A's save");
    run_until(cx, |cx| b.read_with(cx, |b, _| b.text()) == "A twin\n");
    b.update(cx, |buffer, cx| buffer.edit([(0..0, "B ")], None, cx));
    project_of(&two, cx)
        .update(cx, |project, cx| project.save_buffer(b.clone(), cx))
        .await
        .expect("B saves");
    assert!(std::fs::read(&p).expect("read").starts_with(b"B "));
}

/// m1i P1b: an owner's save must not race another window's pending buffer construction.
#[gpui::test]
async fn m1i_pending_load_blocks_its_owner_save(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("folder");
    let p = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("p.txt");
    std::fs::write(&p, b"before\n").expect("seed");
    let other = folder.path().join("other.txt");
    std::fs::write(&other, b"other\n").expect("seed other");
    let (one, two) = two_windows(vec![p.clone()], vec![other], cx).await;
    let a = buffer_in(&one, &p, cx);
    let documents = registry(cx);
    let reading = gate::hold(&p);
    let b_open = project_of(&two, cx).update(cx, |project, cx| project.open_local_buffer(&p, cx));
    run_until(cx, |_| reading.reached() >= 1);
    a.update(cx, |buffer, cx| buffer.edit([(0..0, "changed ")], None, cx));
    assert!(
        cx.update(|cx| documents.begin_save(&a, false, &p, cx))
            .is_err(),
        "pending load blocks the owner at save start"
    );
    let save = project_of(&one, cx).update(cx, |project, cx| project.save_buffer(a.clone(), cx));
    // Refusal is synchronous when the load already claims P; do not wait at its read gate.
    assert!(
        save.await.is_err(),
        "the pending load blocks even P's owner"
    );
    reading.open();
    let b = b_open.await.expect("B opens");
    settle_answering(cx);
    assert_eq!(b.read_with(cx, |b, _| b.text()), "before\n");
    assert_eq!(std::fs::read(&p).expect("read"), b"before\n");
    assert_eq!(documents.waiting_claims(), 0);
}

/// m1i P2a: a deleted name and even a deleted parent keep their normalized identity.
#[gpui::test]
async fn m1i_deleted_unicode_and_parent_aliases_stay_claimed(cx: &mut TestAppContext) {
    let (app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let parent = dir.join("Parent");
    std::fs::create_dir(&parent).expect("parent");
    let p = parent.join("café.txt");
    std::fs::write(&p, b"a\n").expect("seed");
    let b_path = dir.join("b.txt");
    std::fs::write(&b_path, b"b\n").expect("seed");
    let _a = open(&project, &p, cx).await;
    let b = open(&project, &b_path, cx).await;
    std::fs::remove_file(&p).expect("delete");
    save_as_path(&project, &b, &parent.join("cafe\u{301}.txt"), cx)
        .await
        .await
        .expect_err("NFD still names A's file");
    std::fs::remove_dir(&parent).expect("delete parent");
    let case_insensitive = !app_state.fs.is_path_case_sensitive(&dir);
    if case_insensitive {
        save_as_path(&project, &b, &dir.join("parent/CAFÉ.TXT"), cx)
            .await
            .await
            .expect_err("case alias under a deleted parent still names A's file");
    }
}

/// Review of 076f689, P2, and of b39216d, P2: an open file that no longer resolves (here a
/// dangling link) is one claim, not a lock on every other file. Its own name stays claimed, in the
/// claim table and in `open_elsewhere` alike, and an unresolvable target is refused to everyone,
/// its owner included. The link's destination is not claimed (ADR 0018, Claims).
#[gpui::test]
async fn m1i_unresolvable_claim_blocks_only_its_own_files(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let a_path = dir.join("a.txt");
    std::fs::write(&a_path, b"a\n").expect("seed");
    let b_path = dir.join("b.txt");
    std::fs::write(&b_path, b"b\n").expect("seed");
    let a = open(&project, &a_path, cx).await;
    let b = open(&project, &b_path, cx).await;
    let documents = registry(cx);
    let (a_id, b_id) = (a.entity_id(), b.entity_id());
    std::fs::remove_file(&a_path).expect("delete");
    std::os::unix::fs::symlink("destination.txt", &a_path).expect("dangling link");

    let c_path = dir.join("c.txt");
    assert_eq!(
        documents.claimant(&c_path, Some(b_id)),
        None,
        "an unrelated file is free"
    );
    assert_eq!(
        documents.open_elsewhere(b_id, &c_path),
        None,
        "nothing else has it open"
    );
    assert_eq!(
        documents.claimant(&a_path, Some(a_id)).as_deref(),
        Some(a_path.as_path()),
        "an unresolvable target is refused even to its owner"
    );
    assert_eq!(documents.open_elsewhere(b_id, &a_path), Some(a_id));

    save_as_path(&project, &b, &c_path, cx)
        .await
        .await
        .expect("an unrelated Save As is not blocked by A's dangling name");
    assert_eq!(std::fs::read(&c_path).expect("read"), b"b\n");
}

/// Remembered place (b): a claim keeps the file its name stood for at Tessera's last read or
/// write, so another program cannot strip the claim by making the name unresolvable.
fn assert_claimed(
    documents: &Documents,
    path: &Path,
    by: (EntityId, &Path),
    asking: EntityId,
    why: &str,
) {
    assert_eq!(
        documents.claimant(path, Some(asking)).as_deref(),
        Some(by.1),
        "{why}"
    );
    assert_eq!(documents.open_elsewhere(asking, path), Some(by.0), "{why}");
}

/// Codex on c8aada5: A's parent folder becomes a dangling link. A's name refuses everyone; an
/// unrelated file is free; A's file, still reachable through a hard link, and A's place, once the
/// folder is real again, stay A's.
#[gpui::test]
async fn m1i_dangling_parent_keeps_the_remembered_file(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let parent = dir.join("P");
    std::fs::create_dir(&parent).expect("parent");
    let a_path = parent.join("a.txt");
    std::fs::write(&a_path, b"a\n").expect("seed");
    let b_path = dir.join("b.txt");
    std::fs::write(&b_path, b"b\n").expect("seed");
    let a = open(&project, &a_path, cx).await;
    let b = open(&project, &b_path, cx).await;
    let documents = registry(cx);
    let (a_id, b_id) = (a.entity_id(), b.entity_id());
    let survivor = dir.join("survivor.txt");
    std::fs::hard_link(&a_path, &survivor).expect("hard link");
    std::fs::remove_file(&a_path).expect("delete");
    std::fs::remove_dir(&parent).expect("delete parent");
    std::os::unix::fs::symlink(dir.join("Q"), &parent).expect("dangling parent");

    assert_eq!(
        documents.claimant(&a_path, Some(a_id)).as_deref(),
        Some(a_path.as_path()),
        "an unresolvable target is refused even to its owner"
    );
    assert_eq!(documents.open_elsewhere(b_id, &a_path), Some(a_id));
    let c_path = dir.join("c.txt");
    assert_eq!(
        documents.claimant(&c_path, Some(b_id)),
        None,
        "an unrelated file is free"
    );
    assert_eq!(documents.open_elsewhere(b_id, &c_path), None);
    assert_claimed(
        &documents,
        &survivor,
        (a_id, &a_path),
        b_id,
        "A's file, by its inode",
    );
    save_as_path(&project, &b, &survivor, cx)
        .await
        .await
        .expect_err("Save As onto A's file is refused");
    assert_eq!(std::fs::read(&survivor).expect("read"), b"a\n");

    std::fs::remove_file(&parent).expect("remove the link");
    std::fs::create_dir(&parent).expect("a real folder again");
    assert_claimed(&documents, &a_path, (a_id, &a_path), b_id, "A's place");
    save_as_path(&project, &b, &a_path, cx)
        .await
        .await
        .expect_err("Save As onto A's place is refused");
    assert!(!a_path.exists(), "no byte reached A's place");
    save_as_path(&project, &b, &c_path, cx)
        .await
        .await
        .expect("an unrelated Save As goes ahead");
    assert_eq!(std::fs::read(&c_path).expect("read"), b"b\n");
}

/// Codex on c8aada5: A's name becomes the head of a 32-link chain to nowhere. The name refuses
/// everyone, an unrelated file is free, and A's file, still reachable through a hard link, is A's.
#[gpui::test]
async fn m1i_long_link_chain_keeps_the_remembered_file(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let a_path = dir.join("a.txt");
    std::fs::write(&a_path, b"a\n").expect("seed");
    let b_path = dir.join("b.txt");
    std::fs::write(&b_path, b"b\n").expect("seed");
    let a = open(&project, &a_path, cx).await;
    let b = open(&project, &b_path, cx).await;
    let documents = registry(cx);
    let (a_id, b_id) = (a.entity_id(), b.entity_id());
    let survivor = dir.join("survivor.txt");
    std::fs::hard_link(&a_path, &survivor).expect("hard link");
    std::fs::remove_file(&a_path).expect("delete");
    // a.txt -> l1 -> ... -> l31 -> missing: 32 links.
    let mut from = a_path.clone();
    for hop in 1..32 {
        let to = format!("l{hop}");
        std::os::unix::fs::symlink(&to, &from).expect("link");
        from = dir.join(to);
    }
    std::os::unix::fs::symlink("missing", &from).expect("last link");

    let c_path = dir.join("c.txt");
    assert_eq!(
        documents.claimant(&c_path, Some(b_id)),
        None,
        "an unrelated file is free"
    );
    assert_eq!(documents.open_elsewhere(b_id, &c_path), None);
    assert_eq!(
        documents.claimant(&a_path, Some(a_id)).as_deref(),
        Some(a_path.as_path()),
        "the name itself is refused, even to its owner"
    );
    assert_eq!(documents.open_elsewhere(b_id, &a_path), Some(a_id));
    assert_claimed(
        &documents,
        &survivor,
        (a_id, &a_path),
        b_id,
        "A's file, by its inode",
    );
    save_as_path(&project, &b, &survivor, cx)
        .await
        .await
        .expect_err("Save As onto A's file is refused");
    assert_eq!(std::fs::read(&survivor).expect("read"), b"a\n");
    save_as_path(&project, &b, &c_path, cx)
        .await
        .await
        .expect("an unrelated Save As goes ahead");
    assert_eq!(std::fs::read(&c_path).expect("read"), b"b\n");
}

/// A saves, then another program renames A's file and puts a new file at A's name. The new file is
/// A's by (a), its name; the renamed file is A's by (b), the inode A's save left, while it exists.
#[gpui::test]
async fn m1i_renamed_file_stays_claimed_by_its_inode(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let a_path = dir.join("a.txt");
    std::fs::write(&a_path, b"a\n").expect("seed");
    let b_path = dir.join("b.txt");
    std::fs::write(&b_path, b"b\n").expect("seed");
    let a = open(&project, &a_path, cx).await;
    let b = open(&project, &b_path, cx).await;
    let documents = registry(cx);
    let (a_id, b_id) = (a.entity_id(), b.entity_id());
    // The save swaps a new inode in: the claim must remember that one, not the one opened.
    project
        .update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        .await
        .expect("A saves");
    cx.run_until_parked();
    // A clean A would reload the new file from its name, which rightly moves its remembered place:
    // hold that read so A still shows the file that was renamed.
    let _no_reload = gate::hold(&a_path);
    let renamed = dir.join("renamed.txt");
    std::fs::rename(&a_path, &renamed).expect("rename");
    std::fs::write(&a_path, b"new\n").expect("a new file at A's name");

    assert_claimed(
        &documents,
        &a_path,
        (a_id, &a_path),
        b_id,
        "A's name, by (a)",
    );
    assert_claimed(
        &documents,
        &renamed,
        (a_id, &a_path),
        b_id,
        "A's renamed file, by (b)",
    );
    save_as_path(&project, &b, &renamed, cx)
        .await
        .await
        .expect_err("Save As onto A's renamed file is refused");
    assert_eq!(std::fs::read(&renamed).expect("read"), b"a\n");
    save_as_path(&project, &b, &a_path, cx)
        .await
        .await
        .expect_err("Save As onto A's name is refused");
    assert_eq!(std::fs::read(&a_path).expect("read"), b"new\n");
}

/// Codex on d99e3c9, P1: A's write publishes its file; before Tessera records it, another program
/// renames that file away and puts a replacement at the name. A remembers the file it wrote, not
/// the replacement, both for an ordinary save and for a Save As.
#[gpui::test]
async fn m1i_a_write_remembers_the_file_it_wrote(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, b_path, q_path) = (dir.join("a.txt"), dir.join("b.txt"), dir.join("q.txt"));
    std::fs::write(&a_path, b"a\n").expect("seed");
    std::fs::write(&b_path, b"b\n").expect("seed");
    let a = open(&project, &a_path, cx).await;
    let b = open(&project, &b_path, cx).await;
    let documents = registry(cx);
    let (a_id, b_id) = (a.entity_id(), b.entity_id());
    cx.run_until_parked();

    for (target, survivor, save_as) in [
        (&a_path, dir.join("saved.txt"), false),
        (&q_path, dir.join("saved-as.txt"), true),
    ] {
        // An earlier round lets A reload the replacement at its old name, rightly: wait until
        // that reload has landed, or A's save could write a text this round did not record.
        // Zed's watcher does not reload it on its own (VIEW-EXT-1); the reload question's Yes,
        // Tessera's armed reload, does.
        let stale = std::fs::read(&a_path)
            .is_ok_and(|disk| a.read_with(cx, |a, _| a.text()).as_bytes() != disk);
        if stale {
            documents.arm_reload(a_id);
            drop(a.update(cx, |a, cx| a.reload(cx)));
        }
        run_until(cx, |cx| {
            std::fs::read(&a_path)
                .is_ok_and(|disk| a.read_with(cx, |a, _| a.text()).as_bytes() == disk)
        });
        let text = a.read_with(cx, |a, _| a.text());
        let landing = gate::hold_landings(target);
        let save = if save_as {
            save_as_path(&project, &a, target, cx).await
        } else {
            project.update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        };
        run_until(cx, |_| landing.reached() == 1);
        std::fs::rename(target, &survivor).expect("rename the written file");
        std::fs::write(target, b"replacement\n").expect("a replacement at the name");
        // A reload would rightly move A to the replacement; hold reads of the name.
        let _no_reload = gate::hold(target);
        landing.open();
        save.await.expect("A's save");
        assert_eq!(std::fs::read(&survivor).expect("read"), text.as_bytes());
        assert_claimed(
            &documents,
            &survivor,
            (a_id, target),
            b_id,
            "the file A wrote, by (b)",
        );
        save_as_path(&project, &b, &survivor, cx)
            .await
            .await
            .expect_err("Save As onto the file A wrote is refused");
        assert_eq!(std::fs::read(&survivor).expect("read"), text.as_bytes());
    }
}

/// Codex on d99e3c9, P1: A's file is deleted and the file system reuses its inode for q.txt,
/// which B has open. A's remembered id now matches q.txt, but a match only through a remembered id
/// never makes a file A's own: B's claim refuses A's Save As onto q.txt.
#[gpui::test]
async fn m1i_a_reused_inode_grants_no_ownership(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, q_path) = (dir.join("a.txt"), dir.join("q.txt"));
    std::fs::write(&a_path, b"a\n").expect("seed");
    std::fs::write(&q_path, b"q\n").expect("seed");
    let a = open(&project, &a_path, cx).await;
    let b = open(&project, &q_path, cx).await;
    let documents = registry(cx);
    let (a_id, b_id) = (a.entity_id(), b.entity_id());
    std::fs::remove_file(&a_path).expect("delete A's file");
    // The collision, built directly: A remembers the inode q.txt now has.
    documents.remember(a_id, safe_save::FileId::of(&q_path));

    assert_eq!(
        documents.claimant(&q_path, Some(a_id)).as_deref(),
        Some(q_path.as_path()),
        "B's claim refuses A"
    );
    assert_eq!(documents.open_elsewhere(a_id, &q_path), Some(b_id));
    save_as_path(&project, &a, &q_path, cx)
        .await
        .await
        .expect_err("A's Save As onto B's file is refused");
    assert_eq!(std::fs::read(&q_path).expect("read"), b"q\n");
}

/// The race behind a flaky `m1i_renamed_file_stays_claimed_by_its_inode`: a reload of A reads its
/// file, then another program renames that file and puts a new one at A's name before Tessera
/// decodes. A shows the text it read, so it remembers the file it read, not what the name names
/// by the time it decodes.
#[gpui::test]
async fn m1i_remembered_place_is_the_file_read(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let a_path = dir.join("a.txt");
    std::fs::write(&a_path, b"a\n").expect("seed");
    let b_path = dir.join("b.txt");
    std::fs::write(&b_path, b"b\n").expect("seed");
    let a = open(&project, &a_path, cx).await;
    let b = open(&project, &b_path, cx).await;
    let documents = registry(cx);
    let (a_id, b_id) = (a.entity_id(), b.entity_id());
    cx.run_until_parked();

    let decode = gate::hold_decodes(&a_path);
    let reload = project.update(cx, |project, cx| {
        project.reload_buffers(HashSet::from_iter([a.clone()]), true, cx)
    });
    run_until(cx, |_| decode.reached() == 1);
    let renamed = dir.join("renamed.txt");
    std::fs::rename(&a_path, &renamed).expect("rename");
    std::fs::write(&a_path, b"new\n").expect("a new file at A's name");
    // Later reads of A's name would rightly move A to the new file; only the held one may land.
    let _later = gate::hold(&a_path);
    decode.open();
    reload.await.expect("A reloads");
    assert_eq!(
        a.read_with(cx, |a, _| a.text()),
        "a\n",
        "A shows the renamed file"
    );

    assert_claimed(
        &documents,
        &renamed,
        (a_id, &a_path),
        b_id,
        "the file A's reload read, by (b)",
    );
    save_as_path(&project, &b, &renamed, cx)
        .await
        .await
        .expect_err("Save As onto the file A shows is refused");
    assert_eq!(std::fs::read(&renamed).expect("read"), b"a\n");
}

/// Hold successful writer results before Zed's continuation can adopt them.
// BufferWriter requires Arc but is called only on the main thread, as in record_requests.
#[allow(clippy::arc_with_non_send_sync)]
fn hold_successful_writers(
    cx: &mut TestAppContext,
    count: usize,
) -> Vec<futures::channel::oneshot::Sender<()>> {
    use project::buffer_store::BufferWriter;
    let mut senders = Vec::new();
    let mut receivers = std::collections::VecDeque::new();
    for _ in 0..count {
        let (tx, rx) = futures::channel::oneshot::channel();
        senders.push(tx);
        receivers.push_back(rx);
    }
    let receivers = Arc::new(Mutex::new(receivers));
    cx.update(|cx| {
        let inner = cx.global::<BufferWriter>().0.clone();
        cx.set_global(BufferWriter(Arc::new(
            move |buffer, worktree, path, save_as, cx| {
                let write = inner(buffer, worktree, path, save_as, cx);
                let wait = receivers.lock().expect("receivers").pop_front();
                cx.spawn(async move |_| {
                    let result = write.await?;
                    if let Some(wait) = wait {
                        let _ = wait.await;
                    }
                    Ok(result)
                })
            },
        )));
    });
    senders
}

#[gpui::test]
async fn m1i_adoption_releases_only_its_save_id(cx: &mut TestAppContext) {
    let (app_state, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, q, r, b_path) = (
        dir.join("p.txt"),
        dir.join("q.txt"),
        dir.join("r.txt"),
        dir.join("b.txt"),
    );
    std::fs::write(&p, b"a\n").expect("seed");
    std::fs::write(&b_path, b"b\n").expect("seed");
    let a = open(&project, &p, cx).await;
    let b = open(&project, &b_path, cx).await;
    let mut completions = hold_successful_writers(cx, 3).into_iter();
    let first = completions.next().expect("first");
    let second = completions.next().expect("second");
    let third = completions.next().expect("third");
    // Each Save As's panel returns after the one before landed, so S2 approves replacing S1's
    // file: a queued Save As is never chained onto another write (ADR 0018, Chaining).
    let s1 = save_as_path(&project, &a, &q, cx).await;
    run_until(cx, |_| documents.waiting_claims() == 1);
    let s2 = save_as_path(&project, &a, &q, cx).await;
    run_until(cx, |_| documents.waiting_claims() == 2);
    let s3 = save_as_path(&project, &a, &r, cx).await;
    run_until(cx, |_| documents.waiting_claims() == 3);
    cx.run_until_parked();
    first.send(()).expect("first continuation");
    s1.await.expect("S1 adopts");
    third.send(()).expect("third continuation");
    s3.await.expect("S3 adopts");
    assert_eq!(documents.waiting_claims(), 1, "S2 still owns its Q claim");
    app_state
        .fs
        .write(&q, b"foreign")
        .await
        .expect_err("raw write refused");
    save_as_path(&project, &b, &q, cx)
        .await
        .await
        .expect_err("B cannot take Q from S2");
    second.send(()).expect("second continuation");
    s2.await.expect("S2 adopts");
    assert_eq!(documents.waiting_claims(), 0);
    assert_eq!(std::fs::read(&q).expect("read"), b"a\n");
}

#[gpui::test]
async fn m1i_drop_after_successful_tail_releases_claim(cx: &mut TestAppContext) {
    let (_, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, q, b_path) = (dir.join("p.txt"), dir.join("q.txt"), dir.join("b.txt"));
    std::fs::write(&p, b"a\n").expect("seed");
    std::fs::write(&b_path, b"b\n").expect("seed");
    let a = open(&project, &p, cx).await;
    let b = open(&project, &b_path, cx).await;
    let _completion = hold_successful_writers(cx, 1);
    let save = save_as_path(&project, &a, &q, cx).await;
    run_until(cx, |_| documents.waiting_claims() == 1);
    cx.run_until_parked();
    drop(save);
    settle_answering(cx);
    assert_eq!(
        documents.waiting_claims(),
        0,
        "the successful writer's unadopted claim ends on drop"
    );
    assert_eq!(cx.update(|cx| abs_path(&a, cx)), Some(p));
    save_as_path(&project, &b, &q, cx)
        .await
        .await
        .expect("B can save Q");
    assert_eq!(std::fs::read(&q).expect("read"), b"b\n");
}

#[gpui::test]
async fn m1i_raw_mutations_are_confined_to_internal_folders(cx: &mut TestAppContext) {
    let (app_state, _window, _project) = window(cx).await;
    let user = tempfile::tempdir_in(std::env::current_dir().expect("cwd")).expect("user folder");
    let data = tempfile::tempdir_in(paths::data_dir()).expect("data folder");
    let fs = &app_state.fs;
    for (folder, allowed) in [(user.path(), false), (data.path(), true)] {
        let file = folder.join("raw.txt");
        let write = fs.write(&file, b"raw").await;
        if allowed {
            write.expect("internal write");
        } else {
            let error = write.expect_err("user write refused").to_string();
            assert!(
                error.contains("Tessera doesn't let Zed change user files"),
                "{error}"
            );
            assert!(error.contains(&file.display().to_string()), "{error}");
        }
        assert_eq!(fs.create_dir(&folder.join("sub")).await.is_ok(), allowed);
        assert_eq!(
            fs.create_file(
                &file,
                fs::CreateOptions {
                    overwrite: true,
                    ignore_if_exists: false
                }
            )
            .await
            .is_ok(),
            allowed
        );
        let content: &[u8] = b"content";
        assert_eq!(
            fs.create_file_with(&file, std::pin::pin!(content))
                .await
                .is_ok(),
            allowed
        );
        assert_eq!(
            fs.atomic_write(file.clone(), "atomic".into()).await.is_ok(),
            allowed
        );
        let copy = folder.join("copy.txt");
        assert_eq!(
            fs.copy_file(&file, &copy, Default::default()).await.is_ok(),
            allowed
        );
        let renamed = folder.join("renamed.txt");
        assert_eq!(
            fs.rename(&copy, &renamed, Default::default()).await.is_ok(),
            allowed
        );
        assert_eq!(
            fs.create_symlink(&folder.join("link"), file.clone())
                .await
                .is_ok(),
            allowed
        );
        assert_eq!(
            fs.remove_file(&renamed, Default::default()).await.is_ok(),
            allowed
        );
        assert_eq!(
            fs.remove_dir(&folder.join("sub"), Default::default())
                .await
                .is_ok(),
            allowed
        );
    }
    // An internal symlink must not grant a write to a user path.
    let link = data.path().join("escape");
    std::os::unix::fs::symlink(user.path(), &link).expect("link");
    fs.write(&link.join("escape.txt"), b"escape")
        .await
        .expect_err("resolved user path refused");
    assert!(!user.path().join("escape.txt").exists());
}

/// Codex review of 79041cd, P1: another program swaps a folder inside a raw root for a link to a
/// user folder after the boundary checked a mutation and before it acts. Each mutation acts
/// through the folder descriptors it walked from the root, so nothing outside changes.
#[gpui::test]
async fn raw_mutations_act_through_what_they_checked(cx: &mut TestAppContext) {
    let (app_state, _window, _project) = window(cx).await;
    let user = tempfile::tempdir_in(std::env::current_dir().expect("cwd")).expect("user folder");
    let inside = tempfile::tempdir().expect("internal folder");
    let sub = inside.path().join("sub");
    type Change = Box<
        dyn FnOnce(
            Arc<dyn fs::Fs>,
            PathBuf,
        ) -> futures::future::BoxFuture<'static, anyhow::Result<()>>,
    >;
    let changes: Vec<(&str, Change)> = vec![
        (
            "remove_file",
            Box::new(|fs, path| {
                Box::pin(async move { fs.remove_file(&path, Default::default()).await })
            }),
        ),
        (
            "rename",
            Box::new(|fs, path| {
                let to = path.with_file_name("moved.txt");
                Box::pin(async move { fs.rename(&path, &to, Default::default()).await })
            }),
        ),
        (
            "atomic_write",
            Box::new(|fs, path| Box::pin(async move { fs.atomic_write(path, "raw".into()).await })),
        ),
    ];
    for (name, change) in changes {
        std::fs::create_dir_all(&sub).expect("folder");
        let victim = sub.join("victim.txt");
        std::fs::write(&victim, b"inside").expect("seed");
        let outside = user.path().join("victim.txt");
        std::fs::write(&outside, b"outside").expect("seed");
        let door = gate::hold_checked(&victim);
        let task = cx
            .background_executor
            .spawn(change(app_state.fs.clone(), victim.clone()));
        run_until(cx, |_| door.reached() >= 1);
        std::fs::rename(&sub, inside.path().join(format!("{name}.old"))).expect("moved aside");
        std::os::unix::fs::symlink(user.path(), &sub).expect("a link to a user folder");
        door.open();
        let result = task.await;
        std::fs::remove_file(&sub).expect("the link goes");
        assert_eq!(
            std::fs::read(&outside).expect(name),
            b"outside",
            "{name}: {result:?}"
        );
        assert!(
            !user.path().join("moved.txt").exists(),
            "{name}: nothing arrived outside"
        );
        result.expect_err(name);
    }
}

/// Another program's atomic save: a new file renamed over the path.
fn replace(path: &Path, bytes: &[u8]) {
    let incoming = path.with_extension("incoming");
    std::fs::write(&incoming, bytes).expect("write the replacement");
    std::fs::rename(&incoming, path).expect("rename it over the path");
}

/// M2 (plan, review of ticket 1): a reload Zed abandons for text typed while it read (ADR 0016)
/// leaves the buffer showing the file it read before, so K1 still refuses a save over the external
/// change the buffer never took.
#[gpui::test]
async fn abandoned_reload_keeps_the_old_binding(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let p = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("p.txt");
    std::fs::write(&p, b"one\n").expect("seed");
    let a = open(&project, &p, cx).await;
    cx.run_until_parked();

    let decode = gate::hold_decodes(&p);
    replace(&p, b"theirs\n");
    let reload = project.update(cx, |project, cx| {
        project.reload_buffers(HashSet::from_iter([a.clone()]), true, cx)
    });
    run_until(cx, |_| decode.reached() >= 1);
    a.update(cx, |a, cx| {
        let end = a.len();
        a.edit([(end..end, "typed")], None, cx);
    });
    decode.open();
    reload.await.ok();
    cx.run_until_parked();
    assert_eq!(
        a.read_with(cx, |a, _| a.text()),
        "one\ntyped",
        "the reload was abandoned"
    );

    project
        .update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        .await
        .expect_err("K1 refuses: the file on disk is not the one A shows");
    assert_eq!(std::fs::read(&p).expect("read"), b"theirs\n");
    assert_eq!(
        registry(cx).pending_reloads(),
        0,
        "the abandoned reload left nothing"
    );
}

/// Control: a reload Zed takes binds the buffer to the file it read, so the next save lands.
#[gpui::test]
async fn adopted_reload_rebinds_so_the_next_save_lands(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let p = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("p.txt");
    std::fs::write(&p, b"one\n").expect("seed");
    let a = open(&project, &p, cx).await;
    cx.run_until_parked();

    replace(&p, b"theirs\n");
    project
        .update(cx, |project, cx| {
            project.reload_buffers(HashSet::from_iter([a.clone()]), true, cx)
        })
        .await
        .expect("A reloads");
    run_until(cx, |cx| a.read_with(cx, |a, _| a.text()) == "theirs\n");
    a.update(cx, |a, cx| {
        let end = a.len();
        a.edit([(end..end, "mine\n")], None, cx);
    });
    project
        .update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        .await
        .expect("A saves over the file it reloaded");
    assert_eq!(std::fs::read(&p).expect("read"), b"theirs\nmine\n");
    assert_eq!(registry(cx).pending_reloads(), 0, "the reload left nothing");
}

/// Waits off the executor, so no Zed task (an adoption, a save's start) runs meanwhile.
fn wait_off(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(
            std::time::Instant::now() < deadline,
            "{what} never happened"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// ADR 0018, Claims (Codex review of 96ea6be, owed by M2): A's reload reads J; another program
/// moves J to q and puts K at A's name. Until A adopts J, a Save As onto q is refused: the reload
/// claims the file it read from its read on, under the door's lock.
#[gpui::test]
async fn a_reload_claims_the_file_it_read(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, b_path, q) = (dir.join("p.txt"), dir.join("b.txt"), dir.join("q.txt"));
    std::fs::write(&p, b"one\n").expect("seed");
    std::fs::write(&b_path, b"b\n").expect("seed");
    let a = open(&project, &p, cx).await;
    let b = open(&project, &b_path, cx).await;
    cx.run_until_parked();

    let decode = gate::hold_decodes(&p);
    replace(&p, b"theirs\n");
    let reload = project.update(cx, |project, cx| {
        project.reload_buffers(HashSet::from_iter([a.clone()]), true, cx)
    });
    run_until(cx, |_| decode.reached() >= 1);
    std::fs::rename(&p, &q).expect("move J away");
    std::fs::write(&p, b"k\n").expect("put K at A's name");
    let writing = gate::hold_writes(&q);
    let b_save = save_as_path(&project, &b, &q, cx).await;
    run_until(cx, |_| writing.reached() >= 1);

    // The writer goes first, while the read still decodes: only the door's lock, which the read
    // holds from its read to its claim, keeps the write from landing on J before the claim
    // (Codex review of 0d335d2, finding 4). The main thread does not run, so A adopts nothing
    // yet.
    let before = documents.1.handled();
    let queued = documents.1.queued();
    writing.open();
    wait_off("B's write at the door", || documents.1.queued() > queued);
    decode.open();
    door_handled(&documents, before, 1);
    assert_eq!(
        std::fs::read(&q).expect("read"),
        b"theirs\n",
        "J is as A read it"
    );

    b_save
        .await
        .expect_err("B's Save As onto the file A's reload read is refused");
    reload.await.ok();
    settle_answering(cx);
    assert_eq!(std::fs::read(&q).expect("read"), b"theirs\n");
    run_until(cx, |_| documents.pending_reloads() == 0);
}

/// ADR 0018, Claims (Codex review of 96ea6be, owed by M2): window A reads inode I at p; another
/// program renames I to q and puts J at p; window B then reads J. A's load still claims I, so a
/// third document's Save As onto q is refused, and A registers I's bytes.
#[gpui::test]
async fn two_loads_keep_their_own_reads(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, q) = (dir.join("p.txt"), dir.join("q.txt"));
    let (c_path, d_path) = (dir.join("c.txt"), dir.join("d.txt"));
    std::fs::write(&p, b"i\n").expect("seed");
    std::fs::write(&c_path, b"c\n").expect("seed");
    std::fs::write(&d_path, b"d\n").expect("seed");
    let (one, two) = two_windows(vec![c_path.clone()], vec![d_path], cx).await;
    let documents = registry(cx);
    let c = buffer_in(&one, &c_path, cx);
    let (project_one, project_two) = (project_of(&one, cx), project_of(&two, cx));

    let first = gate::hold_decodes(&p);
    let a_open = project_one.update(cx, |project, cx| project.open_local_buffer(&p, cx));
    run_until(cx, |_| first.reached() >= 1);
    std::fs::rename(&p, &q).expect("rename I to q");
    std::fs::write(&p, b"j\n").expect("put J at p");
    let b_read = gate::hold(&p);
    let second = gate::hold_decodes(&p);
    let b_open = project_two.update(cx, |project, cx| project.open_local_buffer(&p, cx));
    run_until(cx, |_| b_read.reached() >= 1);

    // A decodes I, then B reads J and decodes it, all before the main thread adopts anything.
    let reads = documents.1.reads();
    b_read.open();
    first.open();
    wait_off("B's read of J", || second.reached() >= 1);
    second.open();
    wait_off("both decodes", || documents.1.reads() >= reads + 2);
    assert!(
        documents.claimant(&q, Some(c.entity_id())).is_some(),
        "A's load still claims I"
    );

    let a = a_open.await.expect("A opens");
    let b = b_open.await.expect("B opens");
    cx.run_until_parked();
    assert_eq!(a.read_with(cx, |a, _| a.text()), "i\n");
    assert_eq!(b.read_with(cx, |b, _| b.text()), "j\n");
    assert!(documents.status(a.entity_id()).is_some(), "A registered I");
    assert!(documents.status(b.entity_id()).is_some(), "B registered J");
    save_as_path(&project_one, &c, &q, cx)
        .await
        .await
        .expect_err("C's Save As onto the file A shows is refused");
    assert_eq!(std::fs::read(&q).expect("read"), b"i\n");
    assert_eq!(documents.waiting_claims(), 0, "both loads' claims went");
}

/// Codex review of 79041cd, P2: two loads of one link read two hard links of one file (another
/// program re-points the link between them). Two hard links are two entries, so neither load may
/// adopt the other's: a document is bound only to an entry it read, or to none.
#[gpui::test]
async fn overlapping_loads_never_adopt_another_entry(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (h1, h2, link) = (dir.join("h1.txt"), dir.join("h2.txt"), dir.join("link.txt"));
    let (c_path, d_path) = (dir.join("c.txt"), dir.join("d.txt"));
    std::fs::write(&h1, b"x\n").expect("seed");
    std::fs::hard_link(&h1, &h2).expect("a second name");
    std::os::unix::fs::symlink(&h1, &link).expect("link");
    std::fs::write(&c_path, b"c\n").expect("seed");
    std::fs::write(&d_path, b"d\n").expect("seed");
    let (one, two) = two_windows(vec![c_path], vec![d_path], cx).await;
    let documents = registry(cx);
    let (project_one, project_two) = (project_of(&one, cx), project_of(&two, cx));

    let first = gate::hold_decodes(&link);
    let a_open = project_one.update(cx, |project, cx| project.open_local_buffer(&link, cx));
    run_until(cx, |_| first.reached() >= 1);
    let staged = dir.join("link.next");
    std::os::unix::fs::symlink(&h2, &staged).expect("a new link");
    std::fs::rename(&staged, &link).expect("re-pointed");
    let b_read = gate::hold(&link);
    let second = gate::hold_decodes(&link);
    let b_open = project_two.update(cx, |project, cx| project.open_local_buffer(&link, cx));
    run_until(cx, |_| b_read.reached() >= 1);
    let reads = documents.1.reads();
    b_read.open();
    first.open();
    wait_off("B's read of h2", || second.reached() >= 1);
    second.open();
    wait_off("both decodes", || documents.1.reads() >= reads + 2);

    let a = a_open.await.expect("A opens");
    let b = b_open.await.expect("B opens");
    cx.run_until_parked();
    let name = |buffer: &Entity<Buffer>| match documents.binding_of(buffer.entity_id()) {
        Some(safe_save::FileBinding::File { name, .. }) => Some(name),
        _ => None,
    };
    for (buffer, read) in [(&a, "h1.txt"), (&b, "h2.txt")] {
        let bound = name(buffer);
        assert!(
            bound.as_deref().is_none_or(|bound| bound == read),
            "a document that read {read} is bound to {bound:?}"
        );
    }
}

/// One file open in two windows, changed by another program to another encoding: each window's
/// reload is adopted by its own document, so both show the new format and no reload is left.
#[gpui::test]
async fn one_file_in_two_windows_reloads_into_both(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("folder");
    let p = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("p.txt");
    std::fs::write(&p, b"twin\n").expect("seed");
    let (one, two) = two_windows(vec![p.clone()], vec![p.clone()], cx).await;
    let documents = registry(cx);
    let (a, b) = (buffer_in(&one, &p, cx), buffer_in(&two, &p, cx));
    assert_ne!(a.entity_id(), b.entity_id(), "two documents");
    cx.run_until_parked();

    replace(&p, &utf16_twin());
    let reloads: Vec<_> = [(&one, &a), (&two, &b)]
        .into_iter()
        .map(|(win, buffer)| {
            project_of(win, cx).update(cx, |project, cx| {
                project.reload_buffers(HashSet::from_iter([buffer.clone()]), true, cx)
            })
        })
        .collect();
    for reload in reloads {
        reload.await.expect("reloads");
    }
    run_until(cx, |_| documents.pending_reloads() == 0);
    for buffer in [&a, &b] {
        let format = documents.format(buffer.entity_id()).expect("a document");
        assert_eq!(encoding_name(&format), "UTF-16 LE BOM");
    }
}

/// Codex review of 0d335d2, finding 1: one file in two windows. A abandons its reload and keeps
/// showing I; B adopts the replacement J. Each document is bound to the file it shows, so A's
/// save is refused instead of overwriting J.
#[gpui::test]
async fn a_twin_adopting_a_reload_leaves_the_other_bound(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("folder");
    let p = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("p.txt");
    std::fs::write(&p, b"one\n").expect("seed");
    let (one, two) = two_windows(vec![p.clone()], vec![p.clone()], cx).await;
    let (a, b) = (buffer_in(&one, &p, cx), buffer_in(&two, &p, cx));
    cx.run_until_parked();

    let decode = gate::hold_decodes(&p);
    replace(&p, b"theirs\n");
    let reload = project_of(&one, cx).update(cx, |project, cx| {
        project.reload_buffers(HashSet::from_iter([a.clone()]), true, cx)
    });
    run_until(cx, |_| decode.reached() >= 1);
    a.update(cx, |a, cx| {
        let end = a.len();
        a.edit([(end..end, "typed")], None, cx);
    });
    decode.open();
    reload.await.ok();
    cx.run_until_parked();
    assert_eq!(
        a.read_with(cx, |a, _| a.text()),
        "one\ntyped",
        "A abandoned"
    );

    project_of(&two, cx)
        .update(cx, |project, cx| {
            project.reload_buffers(HashSet::from_iter([b.clone()]), true, cx)
        })
        .await
        .expect("B reloads");
    run_until(cx, |cx| b.read_with(cx, |b, _| b.text()) == "theirs\n");

    project_of(&one, cx)
        .update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        .await
        .expect_err("K1 refuses: A still shows I, not J");
    assert_eq!(std::fs::read(&p).expect("read"), b"theirs\n", "J is kept");
}

/// Codex review of 0d335d2, finding 3: a reload reads inode I; before it is adopted, a Save of
/// the clean buffer writes the same bytes as K. The text does not change, so the reload is
/// adopted, but its binding is older than the save's and must not replace it: the next save
/// lands.
///
/// Zed's watcher sees the save's write under the clean buffer and reloads A again
/// (`buffer.rs:1809`) on a thread the executor does not drive. Its read waits before the door
/// until A is edited, so it files no read while the reload's are counted, and cannot rebind A to
/// K before the next save; once released, the edit makes Zed abandon it.
#[gpui::test]
async fn a_reload_read_before_a_save_does_not_rebind_over_it(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let documents = registry(cx);
    let folder = tempfile::tempdir().expect("folder");
    let p = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("p.txt");
    std::fs::write(&p, b"one\n").expect("seed");
    let a = open(&project, &p, cx).await;
    cx.run_until_parked();

    let decode = gate::hold_decodes(&p);
    let reload = project.update(cx, |project, cx| {
        project.reload_buffers(HashSet::from_iter([a.clone()]), true, cx)
    });
    run_until(cx, |_| decode.reached() >= 1);
    let before = documents.1.handled();
    let save = project.update(cx, |project, cx| project.save_buffer(a.clone(), cx));
    let watcher = gate::hold_reads(&p);
    // The save's write waits on the door the held read holds; it lands before the main thread
    // runs again, so before the reload is adopted.
    decode.open();
    door_handled(&documents, before, 1);
    save.await.expect("the save lands as K");
    reload.await.expect("the reload is adopted");
    cx.run_until_parked();
    assert_eq!(documents.pending_reloads(), 0, "the reload was adopted");

    a.update(cx, |a, cx| {
        let end = a.len();
        a.edit([(end..end, "two\n")], None, cx);
    });
    watcher.open();
    run_until(cx, |cx| !a.read_with(cx, |a, _| a.is_reloading()));
    project
        .update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        .await
        .expect("A's binding is K's, so the next save lands");
    assert_eq!(std::fs::read(&p).expect("read"), b"one\ntwo\n");
}

/// Codex review of 0d335d2, finding 2: p is open in A and in a dirty B, which never reloads.
/// A's reloads leave no record behind, so once A moved on and J moved to q, a Save As onto q
/// lands.
#[gpui::test]
async fn a_reload_files_nothing_for_a_twin_that_never_reloads(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, q, r, c_path) = (
        dir.join("p.txt"),
        dir.join("q.txt"),
        dir.join("r.txt"),
        dir.join("c.txt"),
    );
    std::fs::write(&p, b"one\n").expect("seed");
    std::fs::write(&c_path, b"c\n").expect("seed");
    let (one, two) = two_windows(vec![c_path.clone(), p.clone()], vec![p.clone()], cx).await;
    let documents = registry(cx);
    let (a, b, c) = (
        buffer_in(&one, &p, cx),
        buffer_in(&two, &p, cx),
        buffer_in(&one, &c_path, cx),
    );
    b.update(cx, |b, cx| b.edit([(0..0, "dirty ")], None, cx));
    cx.run_until_parked();

    for text in ["theirs\n", "again\n"] {
        replace(&p, text.as_bytes());
        project_of(&one, cx)
            .update(cx, |project, cx| {
                project.reload_buffers(HashSet::from_iter([a.clone()]), true, cx)
            })
            .await
            .expect("A reloads");
        run_until(cx, |cx| a.read_with(cx, |a, _| a.text()) == text);
    }
    cx.run_until_parked();
    assert_eq!(documents.pending_reloads(), 0, "no record waits for B");

    // A moves to r, so nothing but a stale record could claim the file at p.
    save_as_path(&project_of(&one, cx), &a, &r, cx)
        .await
        .await
        .expect("A's Save As");
    run_until(cx, |cx| {
        cx.update(|cx| abs_path(&a, cx)).as_deref() == Some(r.as_path())
    });
    std::fs::rename(&p, &q).expect("move J to q");
    save_as_path(&project_of(&one, cx), &c, &q, cx)
        .await
        .await
        .expect("C's Save As onto q lands");
    assert_eq!(std::fs::read(&q).expect("read"), b"c\n");
}

/// Codex review of 23369d5, finding 1: A's Save freezes its bytes and waits before the door's lock;
/// another program replaces the file I with J, and A reloads and adopts J. The queued bytes were
/// made from I, so K1 refuses them instead of checking them against J's binding: J survives.
#[gpui::test]
async fn a_queued_save_does_not_borrow_a_later_reload(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let p = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("p.txt");
    std::fs::write(&p, b"one\n").expect("seed");
    let a = open(&project, &p, cx).await;
    cx.run_until_parked();
    a.update(cx, |a, cx| {
        let end = a.len();
        a.edit([(end..end, "mine\n")], None, cx);
    });

    let writing = gate::hold_writes(&p);
    let save = project.update(cx, |project, cx| project.save_buffer(a.clone(), cx));
    run_until(cx, |_| writing.reached() >= 1);
    replace(&p, b"theirs\n");
    project
        .update(cx, |project, cx| {
            project.reload_buffers(HashSet::from_iter([a.clone()]), true, cx)
        })
        .await
        .expect("A reloads");
    run_until(cx, |cx| a.read_with(cx, |a, _| a.text()) == "theirs\n");

    writing.open();
    save.await
        .expect_err("K1 refuses: the bytes were frozen before A adopted J");
    assert_eq!(std::fs::read(&p).expect("read"), b"theirs\n", "J survives");
}

/// Codex review of 23369d5, finding 2: another program renames A's file p to r and replaces r
/// before Zed tells the buffer (`FileHandleChanged`). A never read the replacement, so following
/// the rename keeps A's old binding, and K1 refuses A's save instead of overwriting it.
#[gpui::test]
async fn a_rename_does_not_bind_an_unread_replacement(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, r) = (dir.join("p.txt"), dir.join("r.txt"));
    std::fs::write(&p, b"one\n").expect("seed");
    project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(&dir, true, cx)
        })
        .await
        .expect("a worktree for the folder");
    let a = open(&project, &p, cx).await;
    cx.run_until_parked();
    a.update(cx, |a, cx| {
        let end = a.len();
        a.edit([(end..end, "mine\n")], None, cx);
    });

    // No executor runs between the rename and the replacement, so Zed's scanner never sees the
    // renamed file at r; the late rename notice is delivered by hand.
    std::fs::rename(&p, &r).expect("rename p to r");
    replace(&r, b"theirs\n");
    let (_, relative) = project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(&r, true, cx)
        })
        .await
        .expect("r's worktree path");
    a.update(cx, |a, cx| {
        let file = project::File::from_dyn(a.file()).expect("a worktree file");
        let renamed = project::File {
            path: relative,
            entry_id: None,
            ..file.clone()
        };
        a.file_updated(Arc::new(renamed), cx);
    });
    assert_eq!(
        cx.update(|cx| abs_path(&a, cx)).as_deref(),
        Some(r.as_path()),
        "A follows the rename"
    );

    project
        .update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        .await
        .expect_err("K1 refuses A's save");
    assert_eq!(
        std::fs::read(&r).expect("read"),
        b"theirs\n",
        "the replacement A never read survives"
    );
}

/// Control: a rename of the very file A read rebinds A, so A's next save lands.
#[gpui::test]
async fn a_followed_rename_saves_under_the_new_name(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, r) = (dir.join("p.txt"), dir.join("r.txt"));
    std::fs::write(&p, b"one\n").expect("seed");
    project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(&dir, true, cx)
        })
        .await
        .expect("a worktree for the folder");
    let a = open(&project, &p, cx).await;
    cx.run_until_parked();
    a.update(cx, |a, cx| {
        let end = a.len();
        a.edit([(end..end, "mine\n")], None, cx);
    });

    std::fs::rename(&p, &r).expect("rename p to r");
    let (_, relative) = project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(&r, true, cx)
        })
        .await
        .expect("r's worktree path");
    a.update(cx, |a, cx| {
        let file = project::File::from_dyn(a.file()).expect("a worktree file");
        let renamed = project::File {
            path: relative,
            entry_id: None,
            ..file.clone()
        };
        a.file_updated(Arc::new(renamed), cx);
    });
    project
        .update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        .await
        .expect("A saves under its new name");
    assert_eq!(std::fs::read(&r).expect("read"), b"one\nmine\n");
}

/// Codex review of 23369d5, finding 3: window one reads I (UTF-8) at p; another program puts J
/// (UTF-16, the same text) there and window two reads J. Neither read can be told from the other
/// by its text, so neither A nor B is bound: both saves are refused, J survives, and A's Save As
/// to a new path lands.
#[gpui::test]
async fn opens_of_equal_text_keep_their_own_files(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, c_path, d_path) = (dir.join("p.txt"), dir.join("c.txt"), dir.join("d.txt"));
    std::fs::write(&p, b"twin\n").expect("seed I");
    std::fs::write(&c_path, b"c\n").expect("seed");
    std::fs::write(&d_path, b"d\n").expect("seed");
    let (one, two) = two_windows(vec![c_path], vec![d_path], cx).await;
    let documents = registry(cx);
    let (project_one, project_two) = (project_of(&one, cx), project_of(&two, cx));

    let first = gate::hold_decodes(&p);
    let a_open = project_one.update(cx, |project, cx| project.open_local_buffer(&p, cx));
    run_until(cx, |_| first.reached() >= 1);
    replace(&p, &utf16_twin());
    let b_read = gate::hold(&p);
    let second = gate::hold_decodes(&p);
    let b_open = project_two.update(cx, |project, cx| project.open_local_buffer(&p, cx));
    run_until(cx, |_| b_read.reached() >= 1);

    // A decodes I, then B reads J and decodes it, all before the main thread adopts anything.
    let reads = documents.1.reads();
    b_read.open();
    first.open();
    wait_off("B's read of J", || second.reached() >= 1);
    second.open();
    wait_off("both decodes", || documents.1.reads() >= reads + 2);

    let a = a_open.await.expect("A opens");
    let b = b_open.await.expect("B opens");
    cx.run_until_parked();
    assert_eq!(a.read_with(cx, |a, _| a.text()), "twin\n");
    assert_eq!(b.read_with(cx, |b, _| b.text()), "twin\n");
    a.update(cx, |a, cx| {
        let end = a.len();
        a.edit([(end..end, "mine\n")], None, cx);
    });
    // Which buffer is added first is Zed's: in either order, each is a document, and neither is
    // bound to the other's file.
    assert!(documents.status(a.entity_id()).is_some(), "A is a document");
    assert!(documents.status(b.entity_id()).is_some(), "B is a document");
    b.update(cx, |b, cx| {
        let end = b.len();
        b.edit([(end..end, "theirs\n")], None, cx);
    });
    // Neither read can be told from the other, so neither document is bound (ADR 0018, the one
    // rule): both Saves are refused, and Save As still works (Codex review of 2521491, P2 2).
    project_one
        .update(cx, |project, cx| project.save_buffer(a.clone(), cx))
        .await
        .expect_err("A is not bound to J, which it never read");
    project_two
        .update(cx, |project, cx| project.save_buffer(b.clone(), cx))
        .await
        .expect_err("B is not bound to I, which it never read");
    assert_eq!(std::fs::read(&p).expect("read"), utf16_twin(), "J survives");
    let q = dir.join("q.txt");
    save_as_path(&project_one, &a, &q, cx)
        .await
        .await
        .expect("A's Save As to a new path lands");
    // A's format is a guess between the two reads; its text is not.
    let written = std::fs::read(&q).expect("read");
    let loaded = doc::load(&written, &super::load_options(doc::Encoding::Undecided));
    assert_eq!(loaded.expect("decodes").text, "twin\nmine\n");
}

/// Codex review of 23369d5, finding 4: p is open in A and in a dirty B, which never reloads. A
/// starts three reloads, each superseding the last after its read began, so three reads are filed
/// for both. When A's reload ends, none is left on B: once A moved on and J moved to q, a Save As
/// onto q lands.
#[gpui::test]
async fn reload_records_end_with_the_reload(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, q, r, c_path) = (
        dir.join("p.txt"),
        dir.join("q.txt"),
        dir.join("r.txt"),
        dir.join("c.txt"),
    );
    std::fs::write(&p, b"one\n").expect("seed");
    std::fs::write(&c_path, b"c\n").expect("seed");
    let (one, two) = two_windows(vec![c_path.clone(), p.clone()], vec![p.clone()], cx).await;
    let documents = registry(cx);
    let (a, b, c) = (
        buffer_in(&one, &p, cx),
        buffer_in(&two, &p, cx),
        buffer_in(&one, &c_path, cx),
    );
    b.update(cx, |b, cx| b.edit([(0..0, "dirty ")], None, cx));
    cx.run_until_parked();

    replace(&p, b"theirs\n");
    let reload = |cx: &mut TestAppContext| {
        project_of(&one, cx).update(cx, |project, cx| {
            project.reload_buffers(HashSet::from_iter([a.clone()]), true, cx)
        })
    };
    // The first read holds the door at its decode; the next two wait at their reads, so each
    // reload is superseded only after its read began.
    let decode = gate::hold_decodes(&p);
    let first = reload(cx);
    run_until(cx, |_| decode.reached() >= 1);
    let second_read = gate::hold(&p);
    let second = reload(cx);
    run_until(cx, |_| second_read.reached() >= 1);
    let third_read = gate::hold(&p);
    let third = reload(cx);
    run_until(cx, |_| third_read.reached() >= 1);
    let reads = documents.1.reads();
    drop((decode, second_read, third_read));
    wait_off("three reads", || documents.1.reads() >= reads + 3);
    for reload in [first, second, third] {
        reload.await.ok();
    }
    run_until(cx, |cx| a.read_with(cx, |a, _| a.text()) == "theirs\n");
    run_until(cx, |_| documents.pending_reloads() == 0);

    // A moves to r, so nothing but a stale record could claim the file at p.
    save_as_path(&project_of(&one, cx), &a, &r, cx)
        .await
        .await
        .expect("A's Save As");
    run_until(cx, |cx| {
        cx.update(|cx| abs_path(&a, cx)).as_deref() == Some(r.as_path())
    });
    std::fs::rename(&p, &q).expect("move J to q");
    save_as_path(&project_of(&one, cx), &c, &q, cx)
        .await
        .await
        .expect("C's Save As onto q lands");
    assert_eq!(std::fs::read(&q).expect("read"), b"c\n");
}

/// Codex review of 79041cd, P2: a Save of A is held at the door, and a Save As of A onto its own
/// name, approved at its panel against the file A read, waits behind it. The Save lands, which
/// chains only A's queued plain Saves: the Save As stays frozen at what its panel approved, which
/// is no longer the file there, so it is refused.
#[gpui::test]
async fn chaining_never_moves_a_queued_save_as(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let p = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("p.txt");
    std::fs::write(&p, b"a\n").expect("seed");
    let a = open(&project, &p, cx).await;
    let first = gate::hold_writes(&p);
    let save = project.update(cx, |project, cx| project.save_buffer(a.clone(), cx));
    run_until(cx, |_| first.reached() >= 1);
    let second = gate::hold_writes(&p);
    let save_as = save_as_path(&project, &a, &p, cx).await;
    run_until(cx, |_| second.reached() >= 1);
    first.open();
    save.await.expect("the Save lands");
    second.open();
    save_as
        .await
        .expect_err("the Save As stays at what its panel approved");
}

/// Codex review of 79041cd, P3: A's Save is held at the door; a Save a Copy As of A onto its own
/// file (through a link) lands first. The copy is A's own write, so A's queued Save chains onto
/// the file it wrote, as after Tessera's own Save, and lands.
#[gpui::test]
async fn a_copy_onto_its_own_file_chains_its_queued_save(cx: &mut TestAppContext) {
    let (_app_state, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (p, alias) = (dir.join("p.txt"), dir.join("alias.txt"));
    std::fs::write(&p, b"a\n").expect("seed");
    std::os::unix::fs::symlink(&p, &alias).expect("link");
    let a = open(&project, &p, cx).await;
    a.update(cx, |buffer, cx| buffer.edit([(0..0, "s")], None, cx));
    let held = gate::hold_writes(&p);
    let save = project.update(cx, |project, cx| project.save_buffer(a.clone(), cx));
    run_until(cx, |_| held.reached() >= 1);
    a.update(cx, |buffer, cx| buffer.edit([(0..0, "c")], None, cx));
    cx.update(|cx| crate::fs::save_copy(&a, &alias, cx))
        .await
        .expect("the copy onto its own file");
    assert_eq!(std::fs::read(&p).expect("read"), b"csa\n");
    held.open();
    save.await.expect("the queued Save chains onto the copy");
    assert_eq!(std::fs::read(&p).expect("read"), b"sa\n");
}
