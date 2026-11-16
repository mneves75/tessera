//! Seeded random interleavings of the save and encoding paths (ENC-SAVEAS-1, ENC-SAVE-1,
//! ADR 0016): two windows, twin documents in different formats, and edits, saves, Save As,
//! reloads, Encoding menu commands, undo and redo, opening a Save As's file elsewhere, and doors
//! held so reads and writes land out of order.
//!
//! After every step it checks that no file holds bytes in a format no eligible document showed
//! (a document's own save is its path's documents', a Save As's is its claimants') and that no
//! typed text is lost; once nothing runs, that every clean document's file is its text in the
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
    BOM, Documents, SAVE_AS_TAG, abs_path, encoding_name, eol_name,
    tests::{encoding_label, eol_label, menu, open, registry, run_until, window},
};
use crate::{fs::gate, seams::Recorder};

const DEFAULT_SEEDS: u64 = 40;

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

/// What the registry has shown, at every check and buffer event: each document's formats, and
/// which documents had or claimed each path.
#[derive(Default)]
struct Observed {
    formats: HashMap<EntityId, Vec<Format>>,
    owners: HashMap<PathBuf, HashSet<EntityId>>,
    claimants: HashMap<PathBuf, HashSet<EntityId>>,
}

impl Observed {
    fn sample(&mut self, documents: &Documents) {
        let state = documents.lock();
        for (&id, document) in &state.documents {
            if let Some(path) = &document.path {
                self.owners.entry(path.clone()).or_default().insert(id);
            }
            if let Some(path) = &document.save_as {
                self.claimants.entry(path.clone()).or_default().insert(id);
            }
            if let Some(format) = document
                .snapshots
                .back()
                .and_then(|snapshot| document.format_at(snapshot))
            {
                let formats = self.formats.entry(id).or_default();
                if !formats.contains(&format) {
                    formats.push(format);
                }
            }
        }
    }

    /// Whether the documents a write was for could have written `disk` from its text.
    fn explains(&self, path: &Path, bytes: &[u8], disk: &[u8]) -> bool {
        let none = HashSet::new();
        let owners = self.owners.get(path).unwrap_or(&none);
        let claimants = self.claimants.get(path).unwrap_or(&none);
        let Some((text, save_as)) = tagged_text(bytes) else {
            return owners.is_empty() && claimants.is_empty() && bytes == disk;
        };
        // A tagged write reaches the tagged buffer's own file when its path has no claim
        // (ENC-SAVEAS-1), so a Save As tag may be an owner's too; which document made each write
        // is checked per write instead (`Run::check`).
        let eligible: HashSet<&EntityId> = match save_as {
            true => claimants.iter().chain(owners).collect(),
            false => owners.iter().collect(),
        };
        eligible.iter().any(|id| self.fits(**id, &text, disk))
    }

    /// Whether `disk` is `text` in a format document `id` showed.
    fn fits(&self, id: EntityId, text: &str, disk: &[u8]) -> bool {
        self.formats.get(&id).is_some_and(|formats| {
            formats
                .iter()
                .any(|format| doc::encode(text, format).is_ok_and(|encoded| encoded == disk))
        })
    }
}

/// A tagged write's text, and whether the tag is a Save As's (`Documents::outgoing`).
fn tagged_text(bytes: &[u8]) -> Option<(String, bool)> {
    let (text, save_as) = if let Some(rest) = bytes.strip_prefix(BOM) {
        (String::from_utf8_lossy(rest).into_owned(), false)
    } else if let Some(rest) = bytes.strip_prefix(SAVE_AS_TAG)
        && rest.len() % 2 == 0
    {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&unit| u16::from_le_bytes(unit))
            .collect();
        (String::from_utf16_lossy(&units), true)
    } else {
        return None;
    };
    Some((text.replace("\r\n", "\n"), save_as))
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

struct Run<'a> {
    documents: Arc<Documents>,
    recorder: &'a Recorder,
    observed: Arc<Mutex<Observed>>,
    windows: Vec<Win>,
    docs: HashMap<EntityId, Doc>,
    /// The documents in the order they were found, so a seed replays the same choices.
    order: Vec<EntityId>,
    initial: HashMap<PathBuf, Vec<u8>>,
    paths: Vec<PathBuf>,
    tasks: Vec<Done>,
    held: Vec<(PathBuf, gate::Held, usize)>,
    /// Which document's step made each recorded write, where only one could have.
    attributed: HashMap<usize, EntityId>,
    landed_checked: usize,
    /// Claims made without a panel, as a Save As whose write never comes; ended once quiet.
    direct: Vec<(EntityId, PathBuf)>,
    log: Log,
    dir: PathBuf,
    fresh: usize,
    tokens: usize,
}

impl Run<'_> {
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
        // 2: every file's bytes are a write's text in the format of a document it was for.
        let calls = self.recorder.calls();
        for path in &self.paths {
            let Ok(disk) = std::fs::read(path) else {
                continue;
            };
            if self.initial.get(path) == Some(&disk) {
                continue;
            }
            let observed = self.observed.lock().expect("observed");
            let explained = calls
                .iter()
                .filter(|call| (call.door == "save" || call.door == "write") && call.path == *path)
                .any(|call| observed.explains(path, &call.bytes, &disk));
            if !explained {
                let writes: Vec<String> = calls
                    .iter()
                    .filter(|call| call.path == *path)
                    .map(|call| format!("{} {:02X?}", call.door, call.bytes))
                    .collect();
                let owners = observed.owners.get(path).cloned().unwrap_or_default();
                let claimants = observed.claimants.get(path).cloned().unwrap_or_default();
                let formats: Vec<String> = owners
                    .iter()
                    .chain(&claimants)
                    .map(|id| format!("{id:?}: {:?}", observed.formats.get(id)))
                    .collect();
                drop(observed);
                self.fail(format!(
                    "step {step}: {} holds {disk:02X?}, which no write's eligible document \
                     wrote.\n  writes: {writes:#?}\n  owners {owners:?} claimants {claimants:?}\n  \
                     formats: {formats:#?}",
                    path.display()
                ));
            }
        }
        // 2, per write: a write lands in a format of the document whose step made it, never as
        // its text in another document's format.
        let landed = self.recorder.landed.lock().expect("landed").clone();
        for (index, disk) in landed.iter().skip(self.landed_checked) {
            let (Some(&id), Some(disk)) = (self.attributed.get(index), disk) else {
                continue;
            };
            let call = &calls[*index];
            let Some((text, save_as)) = tagged_text(&call.bytes) else {
                continue;
            };
            let observed = self.observed.lock().expect("observed");
            if observed.fits(id, &text, disk) {
                continue;
            }
            let others: Vec<EntityId> = observed
                .formats
                .keys()
                .copied()
                .filter(|&other| other != id && observed.fits(other, &text, disk))
                .collect();
            if others.is_empty() {
                // Another write's text landed after it: not this write's bytes.
                continue;
            }
            let formats = format!("{:?}", observed.formats.get(&id));
            drop(observed);
            self.fail(format!(
                "step {step}: {} write {index} by {id:?} to {} (text {text:?}) landed as \
                 {disk:02X?}, its text in the format of {others:?}, not one of its own: {formats}",
                if save_as { "a Save As" } else { "an own" },
                call.path.display()
            ));
        }
        self.landed_checked = landed.len();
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

    /// Paths another Save As may also choose: those other documents claim, and files of the run
    /// no document has open (a fresh one not yet written, or one left by a Save As).
    fn shared_targets(&self, id: EntityId) -> Vec<PathBuf> {
        let state = self.documents.lock();
        let mut targets: Vec<PathBuf> = state
            .documents
            .iter()
            .filter(|(other, _)| **other != id)
            .filter_map(|(_, document)| document.save_as.clone())
            .collect();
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

    /// One random step; returns the document acting and the paths its writes may go to.
    fn step(
        &mut self,
        step: usize,
        rng: &mut Rng,
        cx: &mut TestAppContext,
    ) -> Option<(EntityId, Vec<PathBuf>)> {
        self.release_due(step);
        let ids: Vec<EntityId> = self.order.clone();
        // Half the time a document in a race: one carrying the Save As tag, or one whose file
        // another document claims.
        let contending: Vec<EntityId> = {
            let state = self.documents.lock();
            let claimed: HashSet<PathBuf> = state
                .documents
                .values()
                .filter_map(|document| document.save_as.clone())
                .collect();
            ids.iter()
                .copied()
                .filter(|id| {
                    state.documents.get(id).is_some_and(|document| {
                        state
                            .tagged
                            .as_ref()
                            .is_some_and(|(holder, _)| holder == id)
                            || document.save_as.is_some()
                            || document
                                .path
                                .as_ref()
                                .is_some_and(|path| claimed.contains(path))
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
        let mut writes: Vec<PathBuf> = own.iter().cloned().collect();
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
                    return Some((id, writes));
                }
                let chosen = target.clone();
                cx.simulate_new_path_selection(move |_| Some(chosen));
                cx.run_until_parked();
                // The panel claims the path for this document; refused, it claims nothing.
                let claimed = {
                    let state = self.documents.lock();
                    state.documents.get(&id).is_some_and(|document| {
                        document.save_as.as_deref() == Some(target.as_path())
                            || document.path.as_deref() == Some(target.as_path())
                    })
                };
                if claimed {
                    self.observed
                        .lock()
                        .expect("observed")
                        .claimants
                        .entry(target.clone())
                        .or_default()
                        .insert(id);
                    writes.push(target);
                }
                self.note(format!("    claimed {claimed}"));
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
                // Most often a file a pending Save As claims.
                let claimed: Vec<(PathBuf, usize)> = {
                    let state = self.documents.lock();
                    candidates
                        .iter()
                        .filter(|(path, _)| {
                            state
                                .documents
                                .values()
                                .any(|document| document.save_as.as_ref() == Some(path))
                        })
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
                // A Save As whose panel claimed `path` and whose write has not come yet.
                let shared = self.shared_targets(id);
                let path = match rng.chance(60) && !shared.is_empty() {
                    true => shared[rng.below(shared.len())].clone(),
                    false => self.fresh_path(),
                };
                let claimed = cx.update(|cx| {
                    let claimed = self.documents.claim_save_as(id, path.clone()).is_ok();
                    self.documents.retag(&buffer, cx);
                    claimed
                });
                self.note(format!(
                    "{step}: {who} claims {} without a write: {claimed}",
                    name(&path)
                ));
                if claimed {
                    self.observed
                        .lock()
                        .expect("observed")
                        .claimants
                        .entry(path.clone())
                        .or_default()
                        .insert(id);
                    self.direct.push((id, path));
                }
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
        Some((id, writes))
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
        // A claim no write ends is ended as a cancelled panel would; `release_save_as` would end
        // other documents' claims on the path too.
        for (id, path) in std::mem::take(&mut self.direct) {
            let ended = {
                let mut state = self.documents.lock();
                state.documents.get_mut(&id).is_some_and(|document| {
                    let mine = document.save_as.as_deref() == Some(path.as_path());
                    if mine {
                        document.save_as = None;
                    }
                    mine
                })
            };
            if ended && let Some(doc) = self.docs.get(&id) {
                let buffer = doc.buffer.clone();
                cx.update(|cx| self.documents.retag(&buffer, cx));
            }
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
            let (path, read_only, claim, sharing) = {
                let state = self.documents.lock();
                let Some(document) = state.documents.get(&id) else {
                    continue;
                };
                let sharing = state
                    .documents
                    .iter()
                    .filter(|(other, them)| **other != id && them.path == document.path)
                    .count();
                (
                    document.path.clone(),
                    document.read_only.clone(),
                    document.save_as.clone(),
                    sharing,
                )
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
            if claim.is_some() {
                self.fail(format!("document {id:?} still claims {claim:?}"));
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

/// Tessera's app state with every door call recorded on the way into `TesseraFs`.
fn recorded(cx: &mut TestAppContext) -> (Arc<AppState>, Arc<Recorder>) {
    let real = crate::tests::real_app_state(cx);
    let recorder = Arc::new(Recorder {
        inner: real.fs.clone(),
        calls: Mutex::default(),
        landed: Mutex::default(),
    });
    let app_state = Arc::new(AppState {
        fs: recorder.clone(),
        languages: real.languages.clone(),
        client: real.client.clone(),
        user_store: real.user_store.clone(),
        workspace_store: real.workspace_store.clone(),
        build_window_options: real.build_window_options,
        node_runtime: real.node_runtime.clone(),
        session: real.session.clone(),
    });
    (app_state, recorder)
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

/// Invariants (after every step, or once nothing runs):
/// 1. once quiet, a clean document that alone has its file holds there its text in the format
///    its status bar shows;
/// 2. a file's bytes are some write's text in a format a document that write was for showed: an
///    own save's (UTF-8 BOM tag) are its path's documents', a Save As's (UTF-16LE tag) its claims';
/// 3. typed text stays in the buffer unless undo or File > Reload took it, or a save wrote it;
/// 4. once quiet, no editor is left read-only, no document reinterpreting or claiming a path.
///
/// Not covered: EOL conversions, untitled documents, splits, closing tabs, quit, and lossy
/// code-page saves beyond answering Notepad++'s prompt.
#[gpui::test]
async fn random_interleavings_keep_formats_and_text(cx: &mut TestAppContext) {
    let (app_state, recorder) = recorded(cx);
    cx.update(crate::add_search_bars);
    let documents = registry(cx);
    let seeds: Vec<u64> = match std::env::var("TESSERA_INTERLEAVE_SEED") {
        Ok(seed) => {
            let seed = seed.trim_start_matches("0x");
            vec![u64::from_str_radix(seed, 16).expect("a hexadecimal seed")]
        }
        Err(_) => {
            let count = std::env::var("TESSERA_INTERLEAVE_SEEDS")
                .ok()
                .map_or(DEFAULT_SEEDS, |count| count.parse().expect("a seed count"));
            // The first seed's index, to run a failing seed after the seeds before it.
            let from: u64 = std::env::var("TESSERA_INTERLEAVE_FROM")
                .ok()
                .map_or(0, |from| from.parse().expect("a seed index"));
            (from..from + count)
                .map(|index| splitmix(index ^ 0x5EED))
                .collect()
        }
    };
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend("twin\n".encode_utf16().flat_map(u16::to_le_bytes));
    let files: [(&str, Vec<u8>); 4] = [
        ("a.txt", utf16),
        ("b.txt", b"twin\n".to_vec()),
        ("c.txt", b"caf\xE9\n".to_vec()),
        ("d.txt", b"\xEF\xBB\xBFtwin\n".to_vec()),
    ];
    for seed in seeds {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let mut initial = HashMap::new();
        for (file, bytes) in &files {
            std::fs::write(dir.join(file), bytes).expect("write");
            initial.insert(dir.join(file), bytes.clone());
        }
        recorder.calls.lock().expect("calls").clear();
        recorder.landed.lock().expect("landed").clear();
        let windows = vec![
            open_window(vec![dir.join("a.txt"), dir.join("b.txt")], &app_state, cx).await,
            open_window(vec![dir.join("c.txt"), dir.join("d.txt")], &app_state, cx).await,
        ];
        let mut run = Run {
            documents: documents.clone(),
            recorder: &recorder,
            observed: Arc::default(),
            windows,
            docs: HashMap::new(),
            order: Vec::new(),
            paths: initial.keys().cloned().collect(),
            initial,
            tasks: Vec::new(),
            held: Vec::new(),
            attributed: HashMap::new(),
            landed_checked: 0,
            direct: Vec::new(),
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
            let before = recorder.calls.lock().expect("calls").len();
            let actor = run.step(step, &mut rng, cx);
            run.settle(3, cx);
            // A write the step started is credited to its document: at its own path, before or
            // after the step, or at the path its Save As claimed. Zed's save after a Save As
            // can start in a later step, so no other path is credited.
            if let Some((id, mut paths)) = actor {
                if let Some(doc) = run.docs.get(&id)
                    && let Some(own) = cx.update(|cx| abs_path(&doc.buffer, cx))
                {
                    paths.push(own);
                }
                let calls = recorder.calls();
                for (index, call) in calls.iter().enumerate().skip(before) {
                    if (call.door == "save" || call.door == "write") && paths.contains(&call.path) {
                        run.attributed.insert(index, id);
                    }
                }
            }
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
        drop(run);
        cx.run_until_parked();
    }
}

/// UTF-16LE with a BOM: "twin\n" in A's format in the tests below.
fn tagged_twin() -> Vec<u8> {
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
    cx.update(crate::add_search_bars);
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
#[ignore = "defect at e72c8f8"]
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
#[ignore = "defect at e72c8f8"]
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
#[ignore = "defect at e72c8f8"]
async fn save_as_that_never_writes_leaves_nothing(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let (a_path, b_path) = (dir.join("a.txt"), dir.join("b.txt"));
    std::fs::write(&a_path, b"a\n").expect("write");
    std::fs::write(&b_path, b"b\n").expect("write");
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
}

/// Codex m1f, P1 variant: B, which owns P, saves while A's Save As onto P waits; B's save lands
/// in B's format, and A's Save As then lands in A's, never in each other's.
#[gpui::test]
#[ignore = "defect at e72c8f8"]
async fn owner_save_keeps_its_format_while_a_save_as_claims_its_file(cx: &mut TestAppContext) {
    let (_, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let p = dir.join("p.txt");
    std::fs::write(dir.join("a.txt"), tagged_twin()).expect("write");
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
        std::fs::read(&p).ok(),
        Some(tagged_twin()),
        "A's Save As in A's format"
    );
}

/// Codex review of 005675d, P1 race 1, through Zed's own saves: A's Save As onto P waits, C's Save
/// As onto P (the same text in UTF-8) waits behind it; each lands in its own document's format.
#[gpui::test]
#[ignore = "defect at e72c8f8"]
async fn held_save_as_write_lands_in_its_own_format(cx: &mut TestAppContext) {
    let (_, _window, project) = window(cx).await;
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    std::fs::write(dir.join("a.txt"), tagged_twin()).expect("write");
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
        Some(tagged_twin()),
        "in A's format"
    );
    second.open();
    run_until(cx, |_| finished(&c_write));
    assert_eq!(
        std::fs::read(&target).ok().as_deref(),
        Some(b"twin\n".as_slice()),
        "in C's format"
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
    std::fs::write(&path, tagged_twin()).expect("write");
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
    std::fs::write(&path, tagged_twin()).expect("write");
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
/// its predecessors): D (UTF-8 with BOM) Saves As onto n1, whose write waits at the door, then
/// Saves As onto n2, which lands and moves D there. n1's held write is D's: refused, or in D's
/// format, never the Save As tag's UTF-16LE written as it is.
#[gpui::test]
#[ignore = "defect at e72c8f8"]
async fn second_save_as_orphans_a_held_write(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("temporary folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let d_path = dir.join("d.txt");
    std::fs::write(&d_path, BOM_TWIN).expect("write");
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
    assert_eq!(std::fs::read(&n2).expect("read"), BOM_TWIN);
    door.open();
    settle_answering(cx);
    let disk = std::fs::read(&n1).ok();
    assert!(
        disk.is_none() || disk.as_deref() == Some(BOM_TWIN),
        "n1 holds {disk:02X?}, not D's UTF-8 with BOM"
    );
}
