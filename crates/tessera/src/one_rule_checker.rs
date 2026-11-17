//! The one rule's exhaustive checker (owner decision, 2026-11-17; ADR 0018, Claims): a write lands
//! on a path only if the file there, when the write happens, is the exact file the writing
//! document's bytes are based on.
//!
//! Every ordering of each scenario's operations runs against the real `Documents`, the door of a
//! real `TesseraFs` and safe_save, in a fresh temporary folder, with buffers Zed's own reload
//! drives. A model kept here, apart from the product, judges each step:
//!
//! - a write that lands replaced the file its ticket's bytes were based on when it was frozen (the
//!   file its document last read and took, or last wrote itself, whichever came later), or a file
//!   its own document's later writes put in that file's place; a Save As replaced what its
//!   destination held when it was frozen: nothing, or the file the user chose to replace;
//! - a refused write leaves every file in the folder as it was;
//! - no document is ever bound to a file it never read and took, nor wrote.
//!
//! The stated limit: another program rewriting a file in place keeps its inode, so identity cannot
//! see it (ticket 5's modification-time check owns that). Each write that landed over such a file
//! is counted and printed, neither failed on nor hidden.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Read as _,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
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

use super::{BOM, Documents, Loading, SaveClaim, Ticket, abs_path};
use crate::fs::TesseraFs;

/// A file as the file system names it: device (low 32 bits, as safe_save keeps it) and inode.
type Node = (u64, u64);

fn node_of(metadata: &std::fs::Metadata) -> Node {
    (u64::from(metadata.dev() as u32), metadata.ino())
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
}

impl Name {
    fn file(self) -> &'static str {
        match self {
            Name::P => "p.txt",
            Name::CaseP => "P.txt",
            Name::Q => "q.txt",
            Name::Deep => "new/q.txt",
        }
    }
}

const SEED: &[u8] = b"twin\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Content {
    /// Other text.
    Theirs,
    /// The seed's text in UTF-16 LE with a BOM: other bytes, the same text.
    Twin16,
}

impl Content {
    fn bytes(self) -> Vec<u8> {
        match self {
            Content::Theirs => b"theirs\n".to_vec(),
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
    /// A frozen ticket's write through the door, then Zed's tail.
    Run(usize),
    /// A Save, start to finish.
    Save(Doc),
    /// Save As to the name, start to finish.
    SaveAs(Doc, Name),
    /// A Save As's start to the name: its bytes and its destination are frozen.
    FreezeAs(Doc, Name, usize),
    /// Another program replaces the file atomically: a new inode.
    Replace(Name, Content),
    /// Another program rewrites the file in place: the same inode, new bytes.
    Overwrite(Name, Content),
    /// Another program renames a file.
    Rename(Name, Name),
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
                vec![FreezeAs(A, Q, 0), Run(0)],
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
                vec![FreezeAs(A, Deep, 0), Run(0)],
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

/// Whether `op` may run after `done`: a ticket runs after its freeze, and Zed delivers a rename
/// after the file system made it.
fn enabled(op: Op, done: &[Op]) -> bool {
    match op {
        Op::Run(k) => done.iter().any(
            |op| matches!(op, Op::Freeze(_, frozen) | Op::FreezeAs(_, _, frozen) if *frozen == k),
        ),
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
    node: Option<Node>,
    raw: Vec<u8>,
    at: u64,
}

/// The model's view of a document.
#[derive(Default)]
struct Model {
    /// The file its bytes are based on, and when that was decided (a read's time, or a write's).
    base: Option<(Node, u64)>,
    /// Every file it read and took, or wrote.
    seen: HashSet<Node>,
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
    /// What the write may replace: the files, or `None` for no file.
    allowed: HashSet<Option<Node>>,
    save_as: bool,
}

/// One file in the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    node: Node,
    bytes: Vec<u8>,
}

struct World {
    root: PathBuf,
    fs: TesseraFs,
    documents: Arc<Documents>,
    actors: HashMap<Doc, Actor>,
    tickets: BTreeMap<usize, Option<Frozen>>,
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

    fn look(path: &Path) -> Option<Entry> {
        let metadata = std::fs::metadata(path).ok()?;
        Some(Entry {
            node: node_of(&metadata),
            bytes: std::fs::read(path).ok()?,
        })
    }

    /// Every file in the folder and its subfolders, by path inside it.
    fn snapshot(&self) -> BTreeMap<String, Entry> {
        fn walk(folder: &Path, prefix: &str, out: &mut BTreeMap<String, Entry>) {
            for entry in std::fs::read_dir(folder).expect("the folder").flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, &format!("{prefix}{name}/"), out);
                } else if !name.ends_with(".incoming")
                    && let Some(found) = World::look(&path)
                {
                    out.insert(format!("{prefix}{name}"), found);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.root, "", &mut out);
        out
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
                    node: found.as_ref().map(|found| found.node),
                    raw: found.map(|found| found.bytes).unwrap_or_default(),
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
                if let Some(node) = pending.node {
                    actor.model.base = Some((node, pending.at));
                    actor.model.seen.insert(node);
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
            Op::Run(k) => {
                if let Some(frozen) = self.tickets.remove(&k).flatten() {
                    self.write(frozen, cx)?;
                }
            }
            Op::Save(doc) => match self.freeze(doc, None, cx) {
                Some(frozen) => self.write(frozen, cx)?,
                None if self.live => {
                    return Err(format!("{doc:?}'s save was refused at its start"));
                }
                None => {}
            },
            Op::FreezeAs(doc, name, k) => {
                let path = self.path(name);
                let frozen = self.freeze(doc, Some(path), cx);
                self.tickets.insert(k, frozen);
            }
            Op::SaveAs(doc, name) => {
                let path = self.path(name);
                if let Some(frozen) = self.freeze(doc, Some(path), cx) {
                    self.write(frozen, cx)?;
                }
            }
            Op::Replace(name, content) => {
                let path = self.path(name);
                let incoming = self.root.join(format!("{}.incoming", name.file()));
                std::fs::create_dir_all(incoming.parent().expect("a folder")).expect("folder");
                std::fs::write(&incoming, content.bytes()).expect("write the replacement");
                std::fs::rename(&incoming, &path).expect("rename it over the path");
            }
            Op::Overwrite(name, content) => {
                use std::io::Write as _;
                if let Ok(mut file) = std::fs::OpenOptions::new()
                    .write(true)
                    .truncate(true)
                    .open(self.path(name))
                {
                    file.write_all(&content.bytes()).expect("rewrite in place");
                }
            }
            Op::Rename(from, to) => {
                std::fs::rename(self.path(from), self.path(to)).ok();
            }
            Op::Deliver(doc, name) => {
                if let Some(buffer) = self.buffer(doc) {
                    let path = self.path(name);
                    let file = self.file(doc, &path);
                    buffer.update(cx, |buffer, cx| buffer.file_updated(file, cx));
                    cx.run_until_parked();
                    self.actor(doc).model.path = Some(path);
                }
            }
            Op::ReloadRead(doc) => {
                let Some(buffer) = self.buffer(doc) else {
                    return Ok(());
                };
                let path = self.actors[&doc].model.path.clone().expect("a path");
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
                    node: found.as_ref().map(|found| found.node),
                    raw: found.map(|found| found.bytes).unwrap_or_default(),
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
                if taken && let Some(node) = pending.node {
                    let model = &mut self.actor(doc).model;
                    model.seen.insert(node);
                    if model.base.is_none_or(|(_, at)| at < pending.at) {
                        model.base = Some((node, pending.at));
                    }
                    self.content.insert(node, pending.raw);
                }
            }
            Op::Close(doc) => {
                self.actor(doc).buffer = None;
                cx.run_until_parked();
                self.actor(doc).subscriptions.clear();
            }
        }
        self.check_bindings(cx)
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

    /// A save's start: a Save of the document's file, or a Save As to `target`.
    fn freeze(
        &mut self,
        doc: Doc,
        target: Option<PathBuf>,
        cx: &mut TestAppContext,
    ) -> Option<Frozen> {
        let buffer = self.buffer(doc)?;
        let save_as = target.is_some();
        let path = target.or_else(|| cx.update(|cx| abs_path(&buffer, cx)))?;
        let documents = self.documents.clone();
        let ticket = cx
            .update(|cx| documents.begin_save(&buffer, save_as, &path, cx))
            .ok()?;
        let claim = self.documents.claim_of(&ticket);
        let allowed = if save_as {
            HashSet::from([Self::look(&path).map(|found| found.node)])
        } else {
            self.actors[&doc]
                .model
                .base
                .map(|(node, _)| Some(node))
                .into_iter()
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

    /// A frozen ticket's write through the door, judged by the model, then Zed's tail.
    fn write(&mut self, frozen: Frozen, cx: &mut TestAppContext) -> Result<(), String> {
        let doc = frozen.doc;
        let path = frozen.ticket.path().to_path_buf();
        let before = self.snapshot();
        let replaced = Self::look(&path);
        let result = self.fs.write_ticket(&frozen.ticket);
        let after = self.snapshot();
        if let Err(why) = result {
            if before != after {
                return Err(format!(
                    "{doc:?}'s refused write ({why}) changed the folder: {before:?} -> {after:?}"
                ));
            }
            if self.live {
                return Err(format!("{doc:?}'s save was refused: {why}"));
            }
            return Ok(());
        }
        let from = replaced.as_ref().map(|found| found.node);
        if !frozen.allowed.contains(&from) {
            return Err(format!(
                "{doc:?}'s write replaced {from:?} at {}, but its bytes are based on {:?}",
                path.display(),
                frozen.allowed
            ));
        }
        if let Some(replaced) = &replaced
            && let Some(known) = self.content.get(&replaced.node)
            && *known != replaced.bytes
        {
            self.limit += 1;
        }
        let Some(written) = Self::look(&path).filter(|found| found.bytes == frozen.ticket.bytes)
        else {
            return Err(format!(
                "{doc:?}'s write landed, but {} does not hold its bytes",
                path.display()
            ));
        };
        for (name, entry) in &before {
            if Some(entry.node) != from && after.get(name) != Some(entry) {
                return Err(format!(
                    "{doc:?}'s write to {} changed {name}",
                    path.display()
                ));
            }
        }
        for other in self.tickets.values_mut().flatten() {
            if other.doc == doc && other.ticket.path() == path && other.allowed.contains(&from) {
                other.allowed.insert(Some(written.node));
            }
        }
        self.content.insert(written.node, written.bytes);
        let clock = self.clock;
        let model = &mut self.actor(doc).model;
        model.seen.insert(written.node);
        if frozen.save_as || model.path.as_deref() == Some(path.as_path()) {
            model.base = Some((written.node, clock));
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

    /// No document is bound to a file it never read and took, nor wrote.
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
                && let FileBinding::File { file, .. } = &bound.binding
                && !actor.model.seen.contains(&(file.dev, file.ino))
            {
                return Err(format!(
                    "{doc:?} is bound to {:?}, which it never read and took, nor wrote (it did {:?})",
                    (file.dev, file.ino),
                    actor.model.seen
                ));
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
        content: HashMap::new(),
        clock: 0,
        limit: 0,
        live,
    };
    let mut outcome = Ok(());
    for (step, &op) in ops.iter().enumerate() {
        if let Err(failure) = world.apply(op, cx) {
            outcome = Err(format!("step {step} ({op:?}): {failure}"));
            break;
        }
    }
    let limit = world.limit;
    world.tickets.clear();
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

#[gpui::test]
async fn every_ordering_keeps_the_one_rule(cx: &mut TestAppContext) {
    let _app_state = crate::tests::real_app_state(cx);
    let real = cx.update(|cx| RealFs::new(None, cx.background_executor().clone()));
    let ignoring_case = ignores_case();
    let started = Instant::now();
    let (mut checked, mut limit) = (0, 0);
    let mut failures = Vec::new();
    for scenario in scenarios() {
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
        elapsed < Duration::from_secs(60),
        "the checker took {elapsed:?}"
    );
}
