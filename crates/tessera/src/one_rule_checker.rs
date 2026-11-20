//! The one rule's exhaustive checker (owner decision, 2026-11-17; ADR 0018, Claims): a write lands
//! on a path only if the file there, when the write happens, is the exact file the writing
//! document's bytes are based on.
//!
//! Every ordering of each scenario's operations runs against the real `Documents`, the door of a
//! real `TesseraFs` and safe_save, in a fresh temporary folder, with buffers Zed's own reload
//! drives. A model kept here, apart from the product, judges each step:
//!
//! - a write that lands replaced the entry its ticket's bytes were based on when it was frozen
//!   (folder, final name and file: the one its document last read and took, or last wrote itself,
//!   whichever came later), or an entry its own document's later write put in that entry's place;
//!   a Save As replaced what its destination held when the panel returned: nothing in that
//!   folder, or the file the user chose to replace;
//! - a refused write leaves every file in the folder as it was;
//! - each document's binding is exactly the entry its own latest adopted read or landed write
//!   produced, or none;
//! - a Save a Copy As that lands replaced what its destination held when its panel returned, and
//!   one onto its document's own file moves that document's binding and queued Saves onto the file
//!   it wrote, and no other document's;
//! - a Move to Recycle Bin that succeeds took away exactly the entry its document is bound to, and
//!   nothing else.
//!
//! Each write is two steps, its decision and its landing, and another program may act between
//! them: replace, rewrite, rename, link or delete a file, or swap a link in for a folder.
//!
//! The stated limit: another program rewriting a file in place keeps its inode, so identity cannot
//! see it (ticket 5's modification-time check owns that). Each write that landed over such a file
//! is counted and printed, neither failed on nor hidden.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
    io::Read as _,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use fs::{Fs as _, MTime, RealFs};
use futures::channel::oneshot;
use gpui::{App, AppContext as _, Entity, Subscription, Task, TestAppContext};
use language::{Buffer, BufferEvent, DiskState, LocalFile};
use safe_save::FileBinding;
use settings::WorktreeId;
use util::{paths::PathStyle, rel_path::RelPath};

use super::{BOM, Copy, Documents, Loading, PENDING_READS, SaveClaim, Ticket, abs_path};
use crate::fs::{TesseraFs, gate};

/// A file as the file system names it: device (low 32 bits, as safe_save keeps it) and inode.
type Node = (u64, u64);

fn node_of(metadata: &std::fs::Metadata) -> Node {
    (u64::from(metadata.dev() as u32), metadata.ino())
}

/// Where a write to a path lands, as the model resolves it with std alone: the real folder, the
/// final name there (a link at the path followed), and the file at that name, if any.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Place {
    Entry {
        folder: Node,
        name: OsString,
        file: Option<Node>,
    },
    /// A name whose folder does not exist yet: a write may only land in a folder it made.
    Unmade,
}

impl Place {
    /// `None` for a name no write may land at: a link that leads nowhere.
    fn of(path: &Path) -> Option<Place> {
        if let Ok(real) = std::fs::canonicalize(path) {
            return Some(Place::Entry {
                folder: node_of(&std::fs::metadata(real.parent()?).ok()?),
                name: real.file_name()?.to_owned(),
                file: Some(node_of(&std::fs::metadata(&real).ok()?)),
            });
        }
        if std::fs::symlink_metadata(path).is_ok() {
            return None;
        }
        match std::fs::canonicalize(path.parent()?) {
            Ok(folder) => Some(Place::Entry {
                folder: node_of(&std::fs::metadata(folder).ok()?),
                name: path.file_name()?.to_owned(),
                file: None,
            }),
            Err(_) => Some(Place::Unmade),
        }
    }

    fn file(&self) -> Option<Node> {
        match self {
            Place::Entry { file, .. } => *file,
            Place::Unmade => None,
        }
    }

    /// The same folder and name with no file in it.
    fn emptied(&self) -> Place {
        match self {
            Place::Entry { folder, name, .. } => Place::Entry {
                folder: *folder,
                name: name.clone(),
                file: None,
            },
            Place::Unmade => Place::Unmade,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Doc {
    A,
    B,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Name {
    /// `p.txt`
    P,
    /// `P.txt`: p in another case.
    CaseP,
    /// `q.txt`
    Q,
    /// `new/q.txt`, in a folder that does not exist until something is written there.
    Deep,
    /// `a.txt` and `b.txt`: two hard links of one file, once linked.
    LinkA,
    LinkB,
    /// `s.txt`: a symbolic link.
    S,
}

impl Name {
    fn file(self) -> &'static str {
        match self {
            Name::P => "p.txt",
            Name::CaseP => "P.txt",
            Name::Q => "q.txt",
            Name::Deep => "new/q.txt",
            Name::LinkA => "a.txt",
            Name::LinkB => "b.txt",
            Name::S => "s.txt",
        }
    }
}

const SEED: &[u8] = b"twin\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Content {
    /// Other text.
    Theirs,
    /// The seed's very bytes, in another file.
    Same,
    /// The seed's text in UTF-16 LE with a BOM: other bytes, the same text.
    Twin16,
}

impl Content {
    fn bytes(self) -> Vec<u8> {
        match self {
            Content::Theirs => b"theirs\n".to_vec(),
            Content::Same => SEED.to_vec(),
            Content::Twin16 => {
                let mut bytes = vec![0xFF, 0xFE];
                for unit in "twin\n".encode_utf16() {
                    bytes.extend_from_slice(&unit.to_le_bytes());
                }
                bytes
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    /// An open's read of p through `open_sync`, under the load's claim.
    OpenRead(Doc),
    /// The buffer that read built is added and adopted; the load ends.
    OpenAdopt(Doc),
    /// Typing at the end of the buffer.
    Edit(Doc),
    /// A Save's start: its bytes and ticket are frozen.
    Freeze(Doc, usize),
    /// A frozen ticket's write through the door, decided and landed in one step, then Zed's tail.
    Run(usize),
    /// A frozen ticket's write is decided under the door's lock; only another program acts until
    /// it lands.
    Check(usize),
    /// The checked write lands, or is refused, then Zed's tail.
    Commit(usize),
    /// A Save, start to finish.
    Save(Doc),
    /// Save As to the name, start to finish.
    SaveAs(Doc, Name),
    /// The Save As panel returns the name for the save numbered: what the user approved.
    Panel(Doc, Name, usize),
    /// A Save As's start to the name: its bytes are frozen, after Zed's worktree lookup.
    FreezeAs(Doc, Name, usize),
    /// The panel returns the name and the Save As starts, with nothing between.
    StartAs(Doc, Name, usize),
    /// Another program replaces the file atomically: a new inode.
    Replace(Name, Content),
    /// Another program rewrites the file in place: the same inode, new bytes.
    Overwrite(Name, Content),
    /// Another program renames a file.
    Rename(Name, Name),
    /// Another program makes the second name a hard link of the first's file, atomically.
    Link(Name, Name),
    /// Another program points the first name, a symbolic link, at the second, atomically.
    Symlink(Name, Name),
    /// Another program deletes the file.
    Delete(Name),
    /// Another program puts a link to the folder `other` where the folder `new` is or would be.
    SwapParent,
    /// Project search reads another file until the oldest read waiting for a buffer would be
    /// dropped from the queue.
    Evict,
    /// Zed tells the buffer its file is now at the name (`FileHandleChanged`).
    Deliver(Doc, Name),
    /// A reload starts and its read is made through `load_bytes`.
    ReloadRead(Doc),
    /// The reload's read reaches the buffer, which takes it.
    Adopt(Doc),
    /// Text is typed while the reload read, so Zed abandons it (ADR 0016).
    Abandon(Doc),
    /// The document's tab closes: its buffer is released.
    Close(Doc),
    /// Save a Copy As's panel returns the name for the write numbered: the copy's bytes and its
    /// destination are frozen; the write is decided at its `Check` and lands at its `Commit`.
    CopyPanel(Doc, Name, usize),
    /// Move to Recycle Bin of the document's file, numbered: decided at its `Check` (the claims),
    /// moved at its `Commit`.
    TrashStart(Doc, usize),
}

impl Op {
    /// Another program's act on the folder: the only kind that can run while a write is checked
    /// and not landed, since Tessera's own reads and writes wait for the door's lock.
    fn outside(self) -> bool {
        matches!(
            self,
            Op::Replace(..)
                | Op::Overwrite(..)
                | Op::Rename(..)
                | Op::Link(..)
                | Op::Symlink(..)
                | Op::Delete(..)
                | Op::SwapParent
        )
    }
}

struct Scenario {
    name: &'static str,
    /// Run first, in order, in every ordering.
    setup: Vec<Op>,
    /// Each actor's operations in program order; every interleaving of them is checked.
    threads: Vec<Vec<Op>>,
    /// Run last, in order, in every ordering.
    after: Vec<Op>,
    /// Every save starts and lands.
    live: bool,
    /// Needs a volume that ignores case.
    case_only: bool,
}

fn open(doc: Doc) -> [Op; 2] {
    [Op::OpenRead(doc), Op::OpenAdopt(doc)]
}

fn scenarios() -> Vec<Scenario> {
    use Content::*;
    use Doc::*;
    use Name::*;
    use Op::*;
    let a_dirty = || [open(A).to_vec(), vec![Edit(A)]].concat();
    let twins = || [open(A), open(B)].concat();
    vec![
        // Codex review of 2521491, P1 1: a queued Save resumes after a Save As moved A to q.
        Scenario {
            name: "queued save after save as",
            setup: a_dirty(),
            threads: vec![
                vec![Freeze(A, 0), SaveAs(A, Q), Run(0)],
                vec![Replace(P, Theirs), Replace(Q, Theirs)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        // Codex review of 2521491, P1 2: a case-only rename, delivered before or after the
        // replacement of the renamed file.
        Scenario {
            name: "case-only rename, then a replacement",
            setup: a_dirty(),
            threads: vec![
                vec![Rename(P, CaseP), Replace(CaseP, Theirs)],
                vec![Deliver(A, CaseP)],
                vec![Freeze(A, 0), Run(0)],
            ],
            after: vec![],
            live: false,
            case_only: true,
        },
        Scenario {
            name: "replacement, then a case-only rename",
            setup: a_dirty(),
            threads: vec![
                vec![Replace(P, Theirs), Rename(P, CaseP)],
                vec![Deliver(A, CaseP)],
                vec![Freeze(A, 0), Run(0)],
            ],
            after: vec![],
            live: false,
            case_only: true,
        },
        // Codex review of 2521491, P2 1: equal-text reloads in two windows.
        Scenario {
            name: "equal-text reloads",
            setup: twins(),
            threads: vec![
                vec![ReloadRead(A), Adopt(A), Save(A)],
                vec![ReloadRead(B), Adopt(B), Save(B)],
                vec![Replace(P, Twin16)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        // Codex review of 2521491, P2 2 and of 23369d5, finding 3: equal-text opens.
        Scenario {
            name: "equal-text opens",
            setup: vec![],
            threads: vec![
                vec![OpenRead(A), OpenAdopt(A), Save(A)],
                vec![OpenRead(B), OpenAdopt(B), Save(B)],
                vec![Replace(P, Twin16)],
            ],
            after: vec![SaveAs(A, Q)],
            live: false,
            case_only: false,
        },
        // Codex review of 23369d5, finding 1: a queued save against an adopted reload.
        Scenario {
            name: "queued save against an adopted reload",
            setup: a_dirty(),
            threads: vec![
                vec![Freeze(A, 0), ReloadRead(A), Adopt(A), Freeze(A, 1)],
                vec![Run(0), Run(1)],
                vec![Replace(P, Theirs)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        // Codex review of 0d335d2, finding 1: an abandoned reload against a twin's adoption.
        Scenario {
            name: "abandoned reload against a twin's adoption",
            setup: twins(),
            threads: vec![
                vec![ReloadRead(A), Abandon(A), Freeze(A, 0), Run(0)],
                vec![ReloadRead(B), Adopt(B)],
                vec![Replace(P, Theirs)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        // Codex review of 0d335d2, finding 3: a late adoption against a newer save.
        Scenario {
            name: "late adoption against a newer save",
            setup: a_dirty(),
            threads: vec![
                vec![ReloadRead(A), Adopt(A)],
                vec![Freeze(A, 0), Run(0)],
                vec![Replace(P, Theirs)],
            ],
            after: vec![Edit(A), Freeze(A, 1), Run(1)],
            live: false,
            case_only: false,
        },
        // Chaining: two queued saves of one document land in turn, in either order.
        Scenario {
            name: "two queued saves",
            setup: a_dirty(),
            threads: vec![
                vec![Freeze(A, 0), Run(0)],
                vec![Edit(A), Freeze(A, 1), Run(1)],
            ],
            after: vec![],
            live: true,
            case_only: false,
        },
        Scenario {
            name: "queued saves around a reload of their own write",
            setup: a_dirty(),
            threads: vec![
                vec![Freeze(A, 0), Run(0)],
                vec![Freeze(A, 1), Run(1)],
                vec![ReloadRead(A), Adopt(A)],
            ],
            after: vec![],
            live: true,
            case_only: false,
        },
        Scenario {
            name: "closing a twin",
            setup: twins(),
            threads: vec![
                vec![Freeze(B, 0), Close(B), Run(0)],
                vec![ReloadRead(A), Adopt(A), Freeze(A, 1), Run(1)],
                vec![Replace(P, Theirs)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        // A Save As's destination is the one frozen with its bytes: no file, which must still
        // be absent at the write, or the file the user chose to replace.
        Scenario {
            name: "save as against a replaced destination",
            setup: a_dirty(),
            threads: vec![
                vec![StartAs(A, Q, 0), Run(0)],
                vec![Replace(Q, Theirs), Replace(Q, Twin16)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        Scenario {
            name: "save as into a folder not made yet",
            setup: a_dirty(),
            threads: vec![
                vec![StartAs(A, Deep, 0), Run(0)],
                vec![Replace(Deep, Theirs), Replace(Deep, Twin16)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        // The stated limit: an in-place rewrite keeps the inode.
        Scenario {
            name: "in-place rewrite",
            setup: a_dirty(),
            threads: vec![
                vec![Freeze(A, 0), Run(0)],
                vec![Overwrite(P, Theirs), Replace(P, Twin16)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
    ]
}

/// The scenarios of Codex's review of 2521491..e49ba0b: each Save As is approved by its panel
/// before Zed's worktree lookup freezes it, and each write is decided before it lands.
fn r2_scenarios() -> Vec<Scenario> {
    use Content::*;
    use Doc::*;
    use Name::*;
    use Op::*;
    let a_dirty = || [open(A).to_vec(), vec![Edit(A)]].concat();
    let save_as = |name, k| vec![Panel(A, name, k), FreezeAs(A, name, k), Check(k), Commit(k)];
    vec![
        // Finding 1: the destination is replaced after the panel returned, before the lookup.
        Scenario {
            name: "save as onto a destination replaced after the panel",
            setup: [a_dirty(), vec![Replace(Q, Theirs)]].concat(),
            threads: vec![save_as(Q, 0), vec![Replace(Q, Same)]],
            after: vec![],
            live: false,
            case_only: false,
        },
        Scenario {
            name: "save as onto a destination made after the panel",
            setup: a_dirty(),
            threads: vec![save_as(Q, 0), vec![Replace(Q, Theirs)]],
            after: vec![],
            live: false,
            case_only: false,
        },
        // Finding 2: two Save As through s, which points at a, then at b, hard links of one file.
        Scenario {
            name: "chained save as through a retargeted link",
            setup: [
                a_dirty(),
                vec![
                    Replace(LinkA, Theirs),
                    Link(LinkA, LinkB),
                    Symlink(S, LinkA),
                ],
            ]
            .concat(),
            threads: vec![
                vec![StartAs(A, S, 0), StartAs(A, S, 1), Run(0), Run(1)],
                vec![Symlink(S, LinkB), Symlink(S, LinkA)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        // Finding 3: the destination is deleted, or a link to another folder is put where its
        // folder was to be made, after the panel returned.
        Scenario {
            name: "save as onto a deleted destination",
            setup: [a_dirty(), vec![Replace(Q, Theirs)]].concat(),
            threads: vec![save_as(Q, 0), vec![Delete(Q)]],
            after: vec![],
            live: false,
            case_only: false,
        },
        Scenario {
            name: "save as into a folder a link took",
            setup: a_dirty(),
            threads: vec![save_as(Deep, 0), vec![SwapParent]],
            after: vec![],
            live: false,
            case_only: false,
        },
        // A Save of its own file still recreates it when it was deleted (VIEW-EXT-1, K9), and
        // only then.
        Scenario {
            name: "save of a deleted file",
            setup: a_dirty(),
            threads: vec![
                vec![Freeze(A, 0), Check(0), Commit(0)],
                vec![Delete(P), Replace(P, Same)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        // Finding 4: A's open read I; J, the same text, replaces it and B's open reads J; search
        // reads push I out of the queue before A's buffer adopts.
        Scenario {
            name: "eviction of a read waiting for its buffer",
            setup: vec![],
            threads: vec![
                vec![OpenRead(A), Evict, OpenAdopt(A)],
                vec![Replace(P, Same)],
                vec![OpenRead(B), OpenAdopt(B)],
            ],
            after: vec![Edit(A), Save(A), Edit(B), Save(B)],
            live: false,
            case_only: false,
        },
        // A Save decided, then the file replaced, renamed over, or relinked before it lands.
        Scenario {
            name: "replacement between a save's decision and its landing",
            setup: [a_dirty(), vec![Replace(Q, Same)]].concat(),
            threads: vec![
                vec![Freeze(A, 0), Check(0), Commit(0)],
                vec![Link(Q, P), Rename(Q, P)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
    ]
}

/// Save a Copy As and Move to Recycle Bin (Codex review of 79041cd, P3).
fn r3_scenarios() -> Vec<Scenario> {
    use Content::*;
    use Doc::*;
    use Name::*;
    use Op::*;
    let a_dirty = || [open(A).to_vec(), vec![Edit(A)]].concat();
    let twins = || [open(A), open(B)].concat();
    let copy = |name, k| vec![CopyPanel(A, name, k), Check(k), Commit(k)];
    vec![
        // The destination as the copy's panel left it is all the copy may replace (P1).
        Scenario {
            name: "copy onto a destination replaced after its panel",
            setup: [a_dirty(), vec![Replace(Q, Theirs)]].concat(),
            threads: vec![copy(Q, 0), vec![Replace(Q, Same)]],
            after: vec![],
            live: false,
            case_only: false,
        },
        Scenario {
            name: "copy onto a destination made after its panel",
            setup: a_dirty(),
            threads: vec![copy(Q, 0), vec![Replace(Q, Theirs)]],
            after: vec![],
            live: false,
            case_only: false,
        },
        // s points at a, then at b: two hard links of one file are two entries.
        Scenario {
            name: "copy through a retargeted link",
            setup: [
                a_dirty(),
                vec![
                    Replace(LinkA, Theirs),
                    Link(LinkA, LinkB),
                    Symlink(S, LinkA),
                ],
            ]
            .concat(),
            threads: vec![copy(S, 0), vec![Symlink(S, LinkB)]],
            after: vec![],
            live: false,
            case_only: false,
        },
        // A copy onto the document's own file is its own write: its queued Save chains (P3).
        Scenario {
            name: "copy onto its own file chains its queued save",
            setup: a_dirty(),
            threads: vec![vec![
                Freeze(A, 0),
                Edit(A),
                CopyPanel(A, P, 1),
                Run(1),
                Run(0),
            ]],
            after: vec![],
            live: true,
            case_only: false,
        },
        Scenario {
            name: "copy onto its own file through a link, with a replacement",
            setup: [a_dirty(), vec![Symlink(S, P)]].concat(),
            threads: vec![
                vec![Freeze(A, 0), CopyPanel(A, S, 1), Run(1), Run(0)],
                vec![Replace(P, Theirs)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        // Only the copying document is rebound: the twin's Save stays on its own read.
        Scenario {
            name: "copy onto a file a twin has open",
            setup: [twins(), vec![Edit(A), Edit(B)]].concat(),
            threads: vec![copy(P, 0), vec![Freeze(B, 1), Run(1)]],
            after: vec![],
            live: false,
            case_only: false,
        },
        // Move to Recycle Bin takes away only the entry the document is bound to.
        Scenario {
            name: "trash of a file replaced or renamed since its read",
            setup: a_dirty(),
            threads: vec![
                vec![TrashStart(A, 0), Check(0), Commit(0)],
                vec![Replace(P, Same), Rename(P, Q)],
            ],
            after: vec![],
            live: false,
            case_only: false,
        },
        Scenario {
            name: "trash of a file a twin has open",
            setup: twins(),
            threads: vec![vec![TrashStart(A, 0), Run(0)], vec![Close(B)]],
            after: vec![],
            live: false,
            case_only: false,
        },
    ]
}

/// Every write in the threads in two steps, its decision and its landing.
fn split(scenarios: Vec<Scenario>) -> Vec<Scenario> {
    scenarios
        .into_iter()
        .map(|mut scenario| {
            for thread in &mut scenario.threads {
                *thread = thread
                    .iter()
                    .flat_map(|&op| match op {
                        Op::Run(k) => vec![Op::Check(k), Op::Commit(k)],
                        op => vec![op],
                    })
                    .collect();
            }
            scenario
        })
        .collect()
}

/// Whether `op` may run after `done`: a ticket is decided after its freeze and lands after its
/// decision, only another program acts while a decided write waits to land, and Zed delivers a
/// rename after the file system made it.
fn enabled(op: Op, done: &[Op]) -> bool {
    let frozen = |k| {
        done.iter().any(
            |op| matches!(op, Op::Freeze(_, frozen) | Op::FreezeAs(_, _, frozen) | Op::StartAs(_, _, frozen) | Op::CopyPanel(_, _, frozen) | Op::TrashStart(_, frozen) if *frozen == k),
        )
    };
    let checked = |k| done.contains(&Op::Check(k));
    let waiting = done.iter().find_map(|op| match op {
        Op::Check(k) if !done.contains(&Op::Commit(*k)) => Some(*k),
        _ => None,
    });
    if let Some(k) = waiting {
        return op.outside() || op == Op::Commit(k);
    }
    match op {
        Op::Run(k) | Op::Check(k) => frozen(k),
        Op::Commit(k) => checked(k),
        Op::Deliver(_, to) => done
            .iter()
            .any(|op| matches!(op, Op::Rename(_, renamed) if *renamed == to)),
        _ => true,
    }
}

/// Every interleaving of the threads, in a fixed order (lower threads first).
fn interleavings(threads: &[Vec<Op>]) -> Vec<Vec<Op>> {
    fn walk(threads: &[Vec<Op>], at: &mut Vec<usize>, done: &mut Vec<Op>, out: &mut Vec<Vec<Op>>) {
        let total: usize = threads.iter().map(Vec::len).sum();
        if done.len() == total {
            out.push(done.clone());
            return;
        }
        for thread in 0..threads.len() {
            let Some(&op) = threads[thread].get(at[thread]) else {
                continue;
            };
            if !enabled(op, done) {
                continue;
            }
            at[thread] += 1;
            done.push(op);
            walk(threads, at, done, out);
            done.pop();
            at[thread] -= 1;
        }
    }
    let mut out = Vec::new();
    walk(
        threads,
        &mut vec![0; threads.len()],
        &mut Vec::new(),
        &mut out,
    );
    out
}

type Slot = Arc<Mutex<Option<oneshot::Sender<anyhow::Result<Vec<u8>>>>>>;

/// A buffer's file. Zed's reload reads through `load_bytes`, which here waits for the checker to
/// hand it the read the door made, so a read and its adoption are two operations.
struct DiskFile {
    root: PathBuf,
    rel: Arc<RelPath>,
    slot: Slot,
}

impl language::File for DiskFile {
    fn as_local(&self) -> Option<&dyn LocalFile> {
        Some(self)
    }

    fn disk_state(&self) -> DiskState {
        DiskState::Present {
            mtime: MTime::from_seconds_and_nanos(1, 0),
            size: 0,
        }
    }

    fn path(&self) -> &Arc<RelPath> {
        &self.rel
    }

    fn full_path(&self, _: &App) -> PathBuf {
        self.root.join(self.rel.as_std_path())
    }

    fn path_style(&self, _: &App) -> PathStyle {
        PathStyle::local()
    }

    fn file_name<'a>(&'a self, _: &'a App) -> &'a str {
        self.rel.file_name().unwrap_or_default()
    }

    fn worktree_id(&self, _: &App) -> WorktreeId {
        WorktreeId::from_usize(0)
    }

    fn to_proto(&self, _: &App) -> language::proto::File {
        unimplemented!("the checker's files never leave the process")
    }

    fn is_private(&self) -> bool {
        false
    }
}

impl LocalFile for DiskFile {
    fn abs_path(&self, _: &App) -> PathBuf {
        self.root.join(self.rel.as_std_path())
    }

    fn load(&self, _: &App) -> Task<anyhow::Result<String>> {
        unimplemented!("Tessera reads through load_bytes")
    }

    fn load_bytes(&self, cx: &App) -> Task<anyhow::Result<Vec<u8>>> {
        let (sender, receiver) = oneshot::channel();
        *self.slot.lock().expect("slot") = Some(sender);
        cx.background_spawn(async move {
            receiver
                .await
                .map_err(|_| anyhow::anyhow!("the read never reached the buffer"))?
        })
    }
}

/// A read made and not yet taken: the decoded bytes, and what the file system held then.
struct Pending {
    decoded: anyhow::Result<Vec<u8>>,
    place: Option<Place>,
    raw: Vec<u8>,
    at: u64,
}

/// The model's view of a document.
#[derive(Default)]
struct Model {
    /// The entry its bytes are based on, and when that was decided (a read's time, or a write's).
    base: Option<(Place, u64)>,
    /// Its path, as Zed last gave it.
    path: Option<PathBuf>,
}

#[derive(Default)]
struct Actor {
    buffer: Option<Entity<Buffer>>,
    slot: Slot,
    subscriptions: Vec<Subscription>,
    open: Option<(Pending, Loading)>,
    reload: Option<Pending>,
    model: Model,
}

struct Frozen {
    doc: Doc,
    ticket: Ticket,
    claim: SaveClaim,
    /// What the write may replace.
    allowed: HashSet<Place>,
    save_as: bool,
}

/// The folder and the place a write lands at, as they were when the write was decided.
type Decided = (BTreeMap<String, Entry>, Option<Place>);

/// One entry in the folder: a file, or a link and where it points.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    File { node: Node, bytes: Vec<u8> },
    Link(PathBuf),
}

struct World {
    root: PathBuf,
    fs: TesseraFs,
    documents: Arc<Documents>,
    actors: HashMap<Doc, Actor>,
    tickets: BTreeMap<usize, Option<Frozen>>,
    /// Each Save a Copy As frozen at its panel, by number: its document, destination, copy, and
    /// what the panel approved there.
    copies: BTreeMap<usize, (Doc, PathBuf, Copy, Option<Place>)>,
    /// Each Move to Recycle Bin started, by number.
    trashes: BTreeMap<usize, Doc>,
    /// What each Save As panel approved, by save number.
    approved: HashMap<usize, Option<Place>>,
    /// The bytes Tessera read from or wrote to each file.
    content: HashMap<Node, Vec<u8>>,
    clock: u64,
    /// Writes that landed over a file rewritten in place (the stated limit).
    limit: usize,
    live: bool,
}

impl World {
    fn path(&self, name: Name) -> PathBuf {
        self.root.join(name.file())
    }

    fn file(&self, doc: Doc, path: &Path) -> Arc<DiskFile> {
        let name = path.strip_prefix(&self.root).expect("in the folder");
        let name = name.to_str().expect("UTF-8");
        Arc::new(DiskFile {
            root: self.root.clone(),
            rel: RelPath::from_unix_str(name).expect("relative").into_arc(),
            slot: self.actors[&doc].slot.clone(),
        })
    }

    /// The file a path leads to (links followed): its identity and bytes.
    fn look(path: &Path) -> Option<(Node, Vec<u8>)> {
        let metadata = std::fs::metadata(path).ok()?;
        Some((node_of(&metadata), std::fs::read(path).ok()?))
    }

    /// Every entry in the folder and its subfolders, by path inside it, links not followed, and
    /// every folder's identity.
    fn snapshot(root: &Path) -> (BTreeMap<String, Entry>, HashSet<Node>) {
        fn walk(
            folder: &Path,
            prefix: &str,
            out: &mut BTreeMap<String, Entry>,
            folders: &mut HashSet<Node>,
        ) {
            if let Ok(metadata) = std::fs::metadata(folder) {
                folders.insert(node_of(&metadata));
            }
            for entry in std::fs::read_dir(folder).expect("the folder").flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                let path = entry.path();
                let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if metadata.is_symlink() {
                    let target = std::fs::read_link(&path).expect("a link");
                    out.insert(format!("{prefix}{name}"), Entry::Link(target));
                } else if metadata.is_dir() {
                    walk(&path, &format!("{prefix}{name}/"), out, folders);
                } else if !name.ends_with(".incoming")
                    && let Ok(bytes) = std::fs::read(&path)
                {
                    let node = node_of(&metadata);
                    out.insert(format!("{prefix}{name}"), Entry::File { node, bytes });
                }
            }
        }
        let mut out = BTreeMap::new();
        let mut folders = HashSet::new();
        walk(root, "", &mut out, &mut folders);
        (out, folders)
    }

    /// Another program's act on the folder.
    fn outside(root: &Path, op: Op) {
        let path = |name: Name| root.join(name.file());
        let incoming = |name: Name| {
            let incoming = root.join(format!("{}.incoming", name.file()));
            std::fs::create_dir_all(incoming.parent().expect("a folder")).expect("folder");
            std::fs::remove_file(&incoming).ok();
            incoming
        };
        match op {
            Op::Replace(name, content) => {
                let incoming = incoming(name);
                std::fs::write(&incoming, content.bytes()).expect("write the replacement");
                std::fs::rename(&incoming, path(name)).ok();
            }
            Op::Overwrite(name, content) => {
                use std::io::Write as _;
                if let Ok(mut file) = std::fs::OpenOptions::new()
                    .write(true)
                    .truncate(true)
                    .open(path(name))
                {
                    file.write_all(&content.bytes()).expect("rewrite in place");
                }
            }
            Op::Rename(from, to) => {
                std::fs::rename(path(from), path(to)).ok();
            }
            Op::Link(from, to) => {
                let incoming = incoming(to);
                if std::fs::hard_link(path(from), &incoming).is_ok() {
                    std::fs::rename(&incoming, path(to)).expect("rename the link over");
                }
            }
            Op::Symlink(link, target) => {
                let incoming = incoming(link);
                std::os::unix::fs::symlink(target.file(), &incoming).expect("a link");
                std::fs::rename(&incoming, path(link)).expect("rename the link over");
            }
            Op::Delete(name) => {
                std::fs::remove_file(path(name)).ok();
            }
            Op::SwapParent => {
                let new = root.join("new");
                std::fs::create_dir_all(root.join("other")).expect("the other folder");
                if std::fs::symlink_metadata(&new).is_ok_and(|found| found.is_dir()) {
                    std::fs::rename(&new, root.join("new.old")).expect("move the folder aside");
                }
                std::os::unix::fs::symlink("other", &new).expect("a link to a folder");
            }
            _ => unreachable!("{op:?} is Tessera's"),
        }
    }

    fn buffer(&self, doc: Doc) -> Option<Entity<Buffer>> {
        self.actors[&doc].buffer.clone()
    }

    fn actor(&mut self, doc: Doc) -> &mut Actor {
        self.actors.get_mut(&doc).expect("an actor")
    }

    fn apply(&mut self, op: Op, cx: &mut TestAppContext) -> Result<(), String> {
        self.clock += 1;
        match op {
            Op::OpenRead(doc) => {
                let path = self.path(Name::P);
                let place = Place::of(&path);
                let found = Self::look(&path);
                let loading = self.documents.loading(&path);
                let decoded = smol::block_on(async {
                    let mut reader = self.fs.open_sync(&path).await?;
                    let mut bytes = Vec::new();
                    reader.read_to_end(&mut bytes)?;
                    anyhow::Ok(bytes)
                });
                let pending = Pending {
                    decoded,
                    place,
                    raw: found.map(|(_, bytes)| bytes).unwrap_or_default(),
                    at: self.clock,
                };
                self.actor(doc).open = Some((pending, loading));
            }
            Op::OpenAdopt(doc) => {
                let (pending, loading) = self.actor(doc).open.take().expect("a read first");
                let Ok(decoded) = pending.decoded else {
                    return Ok(());
                };
                let text =
                    String::from_utf8(decoded.strip_prefix(BOM).expect("decoded text").to_vec())
                        .expect("UTF-8");
                let path = self.path(Name::P);
                let file = self.file(doc, &path);
                let buffer = cx.new(|cx| Buffer::local(text, cx));
                buffer.update(cx, |buffer, cx| buffer.file_updated(file, cx));
                let documents = self.documents.clone();
                cx.update(|cx| documents.adopt(&buffer, cx));
                self.subscribe(doc, &buffer, cx);
                drop(loading);
                let actor = self.actor(doc);
                actor.buffer = Some(buffer);
                actor.model.path = Some(path);
                if let Some(place) = pending.place.filter(|place| place.file().is_some()) {
                    let node = place.file().expect("a file");
                    actor.model.base = Some((place, pending.at));
                    self.content.insert(node, pending.raw);
                }
            }
            Op::Edit(doc) => {
                if let Some(buffer) = self.buffer(doc) {
                    buffer.update(cx, |buffer, cx| {
                        let end = buffer.len();
                        buffer.edit([(end..end, "mine\n")], None, cx);
                    });
                }
            }
            Op::Freeze(doc, k) => {
                let frozen = self.freeze(doc, None, cx);
                if frozen.is_none() && self.live {
                    return Err(format!("{doc:?}'s save {k} was refused at its start"));
                }
                self.tickets.insert(k, frozen);
            }
            Op::Run(k) => self.decide(k, &[], cx)?,
            Op::Check(_) | Op::Commit(_) => unreachable!("a write's two steps run in `run`"),
            Op::Save(doc) => match self.freeze(doc, None, cx) {
                Some(frozen) => self.write(frozen, &[], cx)?,
                None if self.live => {
                    return Err(format!("{doc:?}'s save was refused at its start"));
                }
                None => {}
            },
            Op::Panel(doc, name, k) => {
                let path = self.path(name);
                self.approve(doc, &path, cx);
                self.approved.insert(k, Place::of(&path));
            }
            Op::FreezeAs(doc, name, k) => {
                let path = self.path(name);
                let approved = self.approved.remove(&k);
                let frozen = self.freeze(doc, Some((path, approved)), cx);
                self.tickets.insert(k, frozen);
            }
            Op::StartAs(doc, name, k) => {
                self.apply(Op::Panel(doc, name, k), cx)?;
                self.clock -= 1;
                self.apply(Op::FreezeAs(doc, name, k), cx)?;
                self.clock -= 1;
            }
            Op::SaveAs(doc, name) => {
                let path = self.path(name);
                self.approve(doc, &path, cx);
                let approved = Some(Place::of(&path));
                if let Some(frozen) = self.freeze(doc, Some((path, approved)), cx) {
                    self.write(frozen, &[], cx)?;
                }
            }
            Op::Replace(..)
            | Op::Overwrite(..)
            | Op::Rename(..)
            | Op::Link(..)
            | Op::Symlink(..)
            | Op::Delete(..)
            | Op::SwapParent => Self::outside(&self.root, op),
            Op::Evict => {
                let search = self.root.join("search.txt");
                std::fs::write(&search, b"searched\n").expect("a searched file");
                let reads = self.documents.lock().reads.len();
                for _ in reads..=PENDING_READS {
                    smol::block_on(async {
                        let mut reader = self.fs.open_sync(&search).await?;
                        reader.read_to_end(&mut Vec::new())?;
                        anyhow::Ok(())
                    })
                    .expect("a search read");
                }
            }
            Op::Deliver(doc, name) => {
                if let Some(buffer) = self.buffer(doc) {
                    let path = self.path(name);
                    let file = self.file(doc, &path);
                    buffer.update(cx, |buffer, cx| buffer.file_updated(file, cx));
                    cx.run_until_parked();
                    // The document follows its file only onto that very file.
                    let now = Place::of(&path);
                    let model = &mut self.actor(doc).model;
                    model.path = Some(path);
                    if let (Some((base, at)), Some(now)) = (&model.base, now)
                        && base.file().is_some()
                        && base.file() == now.file()
                    {
                        model.base = Some((now, *at));
                    }
                }
            }
            Op::ReloadRead(doc) => {
                let Some(buffer) = self.buffer(doc) else {
                    return Ok(());
                };
                let path = self.actors[&doc].model.path.clone().expect("a path");
                let place = Place::of(&path);
                let found = Self::look(&path);
                buffer.update(cx, |buffer, cx| drop(buffer.reload(cx)));
                cx.run_until_parked();
                assert!(
                    self.actors[&doc].slot.lock().expect("slot").is_some(),
                    "the reload is waiting for its read"
                );
                let decoded = smol::block_on(self.fs.load_bytes(&path));
                self.actor(doc).reload = Some(Pending {
                    decoded,
                    place,
                    raw: found.map(|(_, bytes)| bytes).unwrap_or_default(),
                    at: self.clock,
                });
            }
            Op::Adopt(doc) | Op::Abandon(doc) => {
                let Some(buffer) = self.buffer(doc) else {
                    return Ok(());
                };
                let pending = self.actor(doc).reload.take().expect("a read first");
                if let Op::Abandon(_) = op {
                    buffer.update(cx, |buffer, cx| {
                        let end = buffer.len();
                        buffer.edit([(end..end, "typed")], None, cx);
                    });
                }
                let text = pending.decoded.as_ref().ok().map(|decoded| {
                    String::from_utf8_lossy(decoded.strip_prefix(BOM).unwrap_or(decoded))
                        .into_owned()
                });
                let sender = self.actor(doc).slot.lock().expect("slot").take();
                sender.expect("the reload waits").send(pending.decoded).ok();
                cx.run_until_parked();
                let taken = matches!(op, Op::Adopt(_))
                    && text.is_some_and(|text| buffer.read_with(cx, |b, _| b.text()) == text);
                if taken && let Some(place) = pending.place.filter(|place| place.file().is_some()) {
                    let node = place.file().expect("a file");
                    let model = &mut self.actor(doc).model;
                    if model.base.as_ref().is_none_or(|(_, at)| *at < pending.at) {
                        model.base = Some((place, pending.at));
                    }
                    self.content.insert(node, pending.raw);
                }
            }
            Op::Close(doc) => {
                self.actor(doc).buffer = None;
                cx.run_until_parked();
                self.actor(doc).subscriptions.clear();
            }
            Op::CopyPanel(doc, name, k) => {
                if let Some(buffer) = self.buffer(doc) {
                    let path = self.path(name);
                    let documents = self.documents.clone();
                    // Frozen in the panel's turn, as `save_copy` freezes it.
                    let copy = cx.update(|cx| documents.copy_of(&buffer, &path, cx));
                    let approved = Place::of(&path);
                    if let Ok(copy) = copy {
                        self.copies.insert(k, (doc, path, copy, approved));
                    }
                }
            }
            Op::TrashStart(doc, k) => {
                self.trashes.insert(k, doc);
            }
        }
        self.check_bindings(cx)
    }

    /// The write numbered `k` is decided, `between` acts, and it lands: a save's, a copy's or a
    /// move to the Trash.
    fn decide(&mut self, k: usize, between: &[Op], cx: &mut TestAppContext) -> Result<(), String> {
        if let Some(frozen) = self.tickets.remove(&k).flatten() {
            return self.write(frozen, between, cx);
        }
        if let Some((doc, path, copy, approved)) = self.copies.remove(&k) {
            return self.copy(doc, &path, copy, approved, between);
        }
        if let Some(doc) = self.trashes.remove(&k) {
            return self.trash(doc, between, cx);
        }
        for &op in between {
            Self::outside(&self.root, op);
        }
        Ok(())
    }

    /// Zed's events on the buffer, wired as `documents::init` wires a project's buffers.
    fn subscribe(&mut self, doc: Doc, buffer: &Entity<Buffer>, cx: &mut TestAppContext) {
        let documents = self.documents.clone();
        let released = self.documents.clone();
        let id = buffer.entity_id();
        let subscriptions = cx.update(|cx| {
            vec![
                cx.subscribe(buffer, move |buffer, event: &BufferEvent, cx| match event {
                    BufferEvent::Edited { .. } => documents.edited(&buffer, cx),
                    BufferEvent::Reloaded => documents.reloaded(&buffer, cx),
                    BufferEvent::Saved => documents.saved(&buffer, cx),
                    BufferEvent::FileHandleChanged => documents.file_changed(&buffer, cx),
                    BufferEvent::ReloadNeeded => documents.watched(&buffer),
                    _ => {}
                }),
                cx.observe_release(buffer, move |_, cx| released.released(id, cx)),
            ]
        });
        self.actor(doc).subscriptions = subscriptions;
    }

    /// The Save As panel returned `path` for the document: what the user approved replacing.
    fn approve(&mut self, doc: Doc, path: &Path, _cx: &mut TestAppContext) {
        if let Some(buffer) = self.buffer(doc) {
            self.documents.approve(buffer.entity_id(), path);
        }
    }

    /// A save's start: a Save of the document's file, or a Save As to a target with what its
    /// panel approved there.
    fn freeze(
        &mut self,
        doc: Doc,
        target: Option<(PathBuf, Option<Option<Place>>)>,
        cx: &mut TestAppContext,
    ) -> Option<Frozen> {
        let buffer = self.buffer(doc)?;
        let save_as = target.is_some();
        let (path, approved) = match target {
            Some((path, approved)) => (path, approved),
            None => (cx.update(|cx| abs_path(&buffer, cx))?, None),
        };
        let documents = self.documents.clone();
        let ticket = cx
            .update(|cx| documents.begin_save(&buffer, save_as, &path, cx))
            .ok()?;
        let claim = self.documents.claim_of(&ticket);
        let allowed = if save_as {
            // A Save As with no panel of its own is approved as it starts.
            approved
                .unwrap_or_else(|| Place::of(&path))
                .into_iter()
                .collect()
        } else {
            // A Save replaces its base, or recreates it where it was deleted (VIEW-EXT-1, K9).
            let base = self.actors[&doc].model.base.as_ref();
            base.into_iter()
                .flat_map(|(place, _)| [place.clone(), place.emptied()])
                .collect()
        };
        Some(Frozen {
            doc,
            ticket,
            claim,
            allowed,
            save_as,
        })
    }

    /// A frozen ticket's write through the door, judged by the model, then Zed's tail. `between`
    /// is what another program does after the write is decided and before it lands.
    fn write(
        &mut self,
        frozen: Frozen,
        between: &[Op],
        cx: &mut TestAppContext,
    ) -> Result<(), String> {
        let doc = frozen.doc;
        let path = frozen.ticket.path().to_path_buf();
        let landed = self.judge(
            doc,
            &path,
            &frozen.ticket.bytes,
            &frozen.allowed,
            between,
            |fs| fs.write_ticket(&frozen.ticket),
        )?;
        let Some((replaced, written_place)) = landed else {
            return Ok(());
        };
        // Chaining moves only queued plain Saves; a Save As stays at its panel's approval.
        self.chain(doc, &path, &replaced, &written_place);
        let clock = self.clock;
        let model = &mut self.actor(doc).model;
        if frozen.save_as || model.path.as_deref() == Some(path.as_path()) {
            model.base = Some((written_place, clock));
        }
        if let Some(buffer) = self.buffer(doc) {
            if frozen.save_as {
                self.actor(doc).model.path = Some(path.clone());
                let file = self.file(doc, &path);
                buffer.update(cx, |buffer, cx| buffer.file_updated(file, cx));
            }
            let version = frozen.ticket.snapshot.version().clone();
            buffer.update(cx, |buffer, cx| buffer.did_save(version, None, cx));
            cx.run_until_parked();
        }
        drop(frozen.claim);
        Ok(())
    }

    /// Every queued plain Save of `doc` at `path` that may replace `replaced` may replace
    /// `written` too: the document's own write put it there (ADR 0018, Chaining).
    fn chain(&mut self, doc: Doc, path: &Path, replaced: &Place, written: &Place) {
        for other in self.tickets.values_mut().flatten() {
            if other.doc == doc
                && !other.save_as
                && other.ticket.path() == path
                && other.allowed.contains(replaced)
            {
                other.allowed.insert(written.clone());
            }
        }
    }

    /// Runs one write through `act` with `between` played at its decision and judges it: a
    /// refused write changed nothing; a landed one replaced an allowed entry, holds its bytes at
    /// `path`, and changed nothing else. The entry it replaced and the one it wrote, or `None`
    /// when it was refused.
    fn judge(
        &mut self,
        doc: Doc,
        path: &Path,
        bytes: &[u8],
        allowed: &HashSet<Place>,
        between: &[Op],
        act: impl FnOnce(&TesseraFs) -> Result<(), String>,
    ) -> Result<Option<(Place, Place)>, String> {
        let (start, folders) = Self::snapshot(&self.root);
        // Taken at the decision, after the other program acted: what the landing replaces.
        let decided: Rc<RefCell<Option<Decided>>> = Rc::default();
        let result = {
            let (root, ops, decided, path) = (
                self.root.clone(),
                between.to_vec(),
                decided.clone(),
                path.to_path_buf(),
            );
            let _between = gate::between_writes(move || {
                for &op in &ops {
                    Self::outside(&root, op);
                }
                *decided.borrow_mut() = Some((Self::snapshot(&root).0, Place::of(&path)));
            });
            act(&self.fs)
        };
        let after = Self::snapshot(&self.root).0;
        let decided = decided.borrow_mut().take();
        let (before, replaced) = match decided {
            Some((before, replaced)) => (before, replaced),
            None => {
                // Refused before its decision: the other program acts afterwards.
                for &op in between {
                    Self::outside(&self.root, op);
                }
                if result.is_ok() {
                    return Err(format!("{doc:?}'s write landed without being decided"));
                }
                (start, None)
            }
        };
        if let Err(why) = result {
            if before != after {
                return Err(format!(
                    "{doc:?}'s refused write ({why}) changed the folder: {before:?} -> {after:?}"
                ));
            }
            if self.live {
                return Err(format!("{doc:?}'s save was refused: {why}"));
            }
            return Ok(None);
        }
        let Some(replaced) = replaced else {
            return Err(format!(
                "{doc:?}'s write landed at {}, which leads nowhere",
                path.display()
            ));
        };
        // A folder made for a Save As is one no file system entry was before the write.
        let made = |place: &Place| match place {
            Place::Entry {
                folder,
                file: None,
                name,
            } => !folders.contains(folder) && Some(name.as_os_str()) == path.file_name(),
            _ => false,
        };
        let fits =
            allowed.contains(&replaced) || allowed.contains(&Place::Unmade) && made(&replaced);
        if !fits {
            return Err(format!(
                "{doc:?}'s write replaced {replaced:?} at {}, but its bytes are based on {allowed:?}",
                path.display(),
            ));
        }
        if let Some(node) = replaced.file()
            && let Some(known) = self.content.get(&node)
            && before.values().any(
                |entry| matches!(entry, Entry::File { node: at, bytes } if *at == node && bytes != known),
            )
        {
            self.limit += 1;
        }
        let Some((written, on_disk)) = Self::look(path).filter(|(_, found)| *found == bytes) else {
            return Err(format!(
                "{doc:?}'s write landed, but {} does not hold its bytes",
                path.display()
            ));
        };
        let landed_at = std::fs::canonicalize(path)
            .ok()
            .and_then(|real| {
                real.strip_prefix(&self.root)
                    .ok()
                    .map(|inside| inside.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        for (name, entry) in &before {
            if *name != landed_at && after.get(name) != Some(entry) {
                return Err(format!(
                    "{doc:?}'s write to {} changed {name}",
                    path.display()
                ));
            }
        }
        let Some(written_place) = Place::of(path) else {
            return Err(format!("{} leads nowhere after the write", path.display()));
        };
        self.content.insert(written, on_disk);
        Ok(Some((replaced, written_place)))
    }

    /// A Save a Copy As's write through the door, judged as a write allowed only what its panel
    /// approved. Landed on its document's own entry, that document's base and queued Saves move
    /// onto the file written; no other document's do.
    fn copy(
        &mut self,
        doc: Doc,
        path: &Path,
        copy: Copy,
        approved: Option<Place>,
        between: &[Op],
    ) -> Result<(), String> {
        let allowed: HashSet<Place> = approved.into_iter().collect();
        let bytes = copy.bytes.clone();
        let landed = self.judge(doc, path, &bytes, &allowed, between, |fs| {
            fs.write_copy(path, &copy)
        })?;
        let Some((replaced, written_place)) = landed else {
            return Ok(());
        };
        let model = &self.actors[&doc].model;
        let own = model
            .base
            .as_ref()
            .is_some_and(|(base, _)| *base == replaced || base.emptied() == replaced);
        if own {
            let own_path = model.path.clone().expect("an open document has a path");
            self.chain(doc, &own_path, &replaced, &written_place);
            let clock = self.clock;
            self.actor(doc).model.base = Some((written_place, clock));
        }
        Ok(())
    }

    /// A Move to Recycle Bin of the document's file through the door, `between` played at its
    /// decision: refused, it changed nothing; done, it took away exactly the entry at the
    /// document's name that is the file it is bound to, and the document is gone.
    fn trash(&mut self, doc: Doc, between: &[Op], cx: &mut TestAppContext) -> Result<(), String> {
        let Some(buffer) = self.buffer(doc) else {
            for &op in between {
                Self::outside(&self.root, op);
            }
            return Ok(());
        };
        let path = self.actors[&doc].model.path.clone().expect("a path");
        let start = Self::snapshot(&self.root).0;
        let decided: Rc<RefCell<Option<BTreeMap<String, Entry>>>> = Rc::default();
        let result = {
            let (root, ops, decided) = (self.root.clone(), between.to_vec(), decided.clone());
            let _between = gate::between_writes(move || {
                for &op in &ops {
                    Self::outside(&root, op);
                }
                *decided.borrow_mut() = Some(Self::snapshot(&root).0);
            });
            self.fs.trash_document(buffer.entity_id(), &path)
        };
        let after = Self::snapshot(&self.root).0;
        let before = match decided.borrow_mut().take() {
            Some(before) => before,
            None => {
                for &op in between {
                    Self::outside(&self.root, op);
                }
                if result.is_ok() {
                    return Err(format!("{doc:?}'s trash happened without being decided"));
                }
                start
            }
        };
        if let Err(why) = result {
            if before != after {
                return Err(format!(
                    "{doc:?}'s refused trash ({why}) changed the folder: {before:?} -> {after:?}"
                ));
            }
            return Ok(());
        }
        let name = path
            .strip_prefix(&self.root)
            .expect("in the folder")
            .to_string_lossy()
            .into_owned();
        let base = self.actors[&doc].model.base.clone().map(|(place, _)| place);
        let bound = base.as_ref().and_then(|base| match base {
            Place::Entry {
                name: bound_name,
                file: Some(file),
                ..
            } if path.file_name() == Some(bound_name.as_os_str()) => Some(*file),
            _ => None,
        });
        let took = match before.get(&name) {
            Some(Entry::File { node, .. }) => Some(*node),
            _ => None,
        };
        if took.is_none() || took != bound {
            return Err(format!(
                "{doc:?}'s trash took {:?} at {name}, but it is bound to {base:?}",
                before.get(&name)
            ));
        }
        let mut expected = before.clone();
        expected.remove(&name);
        if after != expected {
            return Err(format!(
                "{doc:?}'s trash changed more than {name}: {before:?} -> {after:?}"
            ));
        }
        let actor = self.actor(doc);
        actor.buffer = None;
        actor.model.base = None;
        cx.run_until_parked();
        self.actor(doc).subscriptions.clear();
        Ok(())
    }

    /// Each document's binding is exactly the entry its own latest adopted read or landed write
    /// produced, or none: never another file, nor one it saw earlier.
    fn check_bindings(&self, cx: &mut TestAppContext) -> Result<(), String> {
        cx.run_until_parked();
        let state = self.documents.lock();
        for (doc, actor) in &self.actors {
            let Some(buffer) = &actor.buffer else {
                continue;
            };
            let Some(document) = state.documents.get(&buffer.entity_id()) else {
                continue;
            };
            if let Some(bound) = &document.binding
                && let FileBinding::File {
                    folder, file, name, ..
                } = &bound.binding
            {
                let bound = Place::Entry {
                    folder: (folder.dev, folder.ino),
                    name: name.clone(),
                    file: Some((file.dev, file.ino)),
                };
                let base = actor.model.base.as_ref().map(|(place, _)| place);
                if base != Some(&bound) {
                    return Err(format!(
                        "{doc:?} is bound to {bound:?}, but its own latest read or write was {base:?}"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Runs one ordering in a fresh folder: the in-place-rewrite count, or the first failure.
fn run(
    real: &Arc<RealFs>,
    live: bool,
    ops: &[Op],
    cx: &mut TestAppContext,
) -> Result<usize, String> {
    let folder = tempfile::tempdir().expect("folder");
    let root = folder.path().canonicalize().expect("canonical");
    std::fs::write(root.join(Name::P.file()), SEED).expect("seed");
    let fs = TesseraFs::new(real.clone());
    let documents = fs.documents();
    let mut world = World {
        root,
        fs,
        documents,
        actors: HashMap::from([(Doc::A, Actor::default()), (Doc::B, Actor::default())]),
        tickets: BTreeMap::new(),
        copies: BTreeMap::new(),
        trashes: BTreeMap::new(),
        approved: HashMap::new(),
        content: HashMap::new(),
        clock: 0,
        limit: 0,
        live,
    };
    let mut outcome = Ok(());
    let mut step = 0;
    while step < ops.len() {
        let op = ops[step];
        let (applied, next) = match op {
            // The write is decided now and lands at its Commit; the ops between are another
            // program's, which act at its decision.
            Op::Check(k) => {
                let commit = step
                    + ops[step..]
                        .iter()
                        .position(|op| *op == Op::Commit(k))
                        .expect("a commit after its check");
                let between = &ops[step + 1..commit];
                world.clock += 1;
                let applied = world
                    .decide(k, between, cx)
                    .and_then(|()| world.check_bindings(cx));
                (applied, commit + 1)
            }
            op => (world.apply(op, cx), step + 1),
        };
        if let Err(failure) = applied {
            outcome = Err(format!("step {step} ({op:?}): {failure}"));
            break;
        }
        step = next;
    }
    let limit = world.limit;
    // What a Move to Recycle Bin put in the test Trash goes now, so a run leaves nothing there;
    // an entry in the user's own Trash fails the run.
    for trashed in world.fs.trashed_at() {
        std::fs::remove_file(&trashed)
            .or_else(|_| std::fs::remove_dir_all(&trashed))
            .ok();
        if crate::fs::in_the_users_trash(&trashed) && outcome.is_ok() {
            outcome = Err(format!(
                "moved into the user's own Trash: {}",
                trashed.display()
            ));
        }
    }
    world.tickets.clear();
    world.copies.clear();
    for actor in world.actors.values_mut() {
        actor.buffer = None;
        actor.open = None;
    }
    cx.run_until_parked();
    drop(world);
    cx.run_until_parked();
    outcome.map(|()| limit)
}

/// Whether the temporary folder's volume ignores case, as macOS's default volume does.
fn ignores_case() -> bool {
    let folder = tempfile::tempdir().expect("folder");
    std::fs::write(folder.path().join("probe"), b"").expect("probe");
    folder.path().join("PROBE").exists()
}

/// Runs every ordering of every scenario: the orderings checked, or the first failing ordering
/// of each scenario that failed.
fn check(scenarios: Vec<Scenario>, cx: &mut TestAppContext) {
    let _app_state = crate::tests::real_app_state(cx);
    let real = cx.update(|cx| RealFs::new(None, cx.background_executor().clone()));
    let ignoring_case = ignores_case();
    let started = Instant::now();
    let (mut checked, mut limit) = (0, 0);
    let mut failures = Vec::new();
    for scenario in split(scenarios) {
        if scenario.case_only && !ignoring_case {
            println!(
                "skipped {:?}: this volume tells p.txt from P.txt, so a case-only rename is a \
                 rename to another name",
                scenario.name
            );
            continue;
        }
        let orderings = interleavings(&scenario.threads);
        let mut failed = 0;
        let mut first = None;
        for ordering in &orderings {
            let ops: Vec<Op> = [&scenario.setup[..], ordering, &scenario.after[..]].concat();
            match run(&real, scenario.live, &ops, cx) {
                Ok(count) => limit += count,
                Err(failure) => {
                    failed += 1;
                    first.get_or_insert_with(|| format!("{ops:?}\n    {failure}"));
                }
            }
        }
        checked += orderings.len();
        println!(
            "{:?}: {} orderings, {failed} failed",
            scenario.name,
            orderings.len()
        );
        if let Some(first) = first {
            failures.push(format!(
                "{:?}, first failing ordering:\n    {first}",
                scenario.name
            ));
        }
    }
    let elapsed = started.elapsed();
    println!(
        "checked {checked} orderings in {elapsed:.1?}; {limit} writes landed over a file another \
         program rewrote in place (the stated limit: identity cannot see it)"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(
        elapsed < Duration::from_secs(90),
        "the checker took {elapsed:?}"
    );
}

#[gpui::test]
async fn every_ordering_keeps_the_one_rule(cx: &mut TestAppContext) {
    check(scenarios(), cx);
}

/// The r2 scenarios with these names: each fix's regression test.
fn named(names: &[&str]) -> Vec<Scenario> {
    let scenarios: Vec<Scenario> = r2_scenarios()
        .into_iter()
        .filter(|scenario| names.contains(&scenario.name))
        .collect();
    assert_eq!(scenarios.len(), names.len(), "every name is a scenario");
    scenarios
}

/// Finding 1 (Codex review of e49ba0b, P1): a Save As replaces only what its panel approved.
#[gpui::test]
async fn save_as_replaces_only_what_the_panel_approved(cx: &mut TestAppContext) {
    check(
        named(&[
            "save as onto a destination replaced after the panel",
            "save as onto a destination made after the panel",
        ]),
        cx,
    );
}

/// Finding 2 (Codex review of e49ba0b, P2): a chain moves a save only off the entry the earlier
/// write replaced, never onto another hard link of its file.
#[gpui::test]
async fn chained_saves_stay_on_their_entry(cx: &mut TestAppContext) {
    check(named(&["chained save as through a retargeted link"]), cx);
}

/// Finding 3 (Codex review of e49ba0b, P2): a Save As never rebinds after its panel: it does not
/// recreate a destination deleted since, nor write into a folder a link took, and a Save still
/// recreates its own deleted file.
#[gpui::test]
async fn save_as_never_rebinds_after_its_panel(cx: &mut TestAppContext) {
    check(
        named(&[
            "save as onto a deleted destination",
            "save as into a folder a link took",
            "save of a deleted file",
        ]),
        cx,
    );
}

/// Finding 4 (Codex review of e49ba0b, P2): search reads never evict a read a buffer may adopt.
#[gpui::test]
async fn eviction_never_binds_an_unread_replacement(cx: &mut TestAppContext) {
    check(named(&["eviction of a read waiting for its buffer"]), cx);
}

#[gpui::test]
async fn every_ordering_after_the_panel_keeps_the_one_rule(cx: &mut TestAppContext) {
    check(r2_scenarios(), cx);
}

/// Codex review of 79041cd, P3: Save a Copy As and Move to Recycle Bin keep the one rule. A copy
/// replaces only what its panel approved and chains only its own document's queued Saves; a move
/// to the Trash takes away only the entry its document is bound to.
#[gpui::test]
async fn copy_and_trash_keep_the_one_rule(cx: &mut TestAppContext) {
    check(r3_scenarios(), cx);
}
