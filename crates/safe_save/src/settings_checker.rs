//! The settings door's checker (owner decision, 2026-11-17: one settings door; links are
//! refused). Each scenario (seed, write, read, list, import from outside, import from inside)
//! runs against a real [`Root`] in a fresh folder. Once before the root is opened, and at every
//! point between the door's steps (open, staged, check, rename), another program does one thing:
//!
//! - swaps the root, or its parent, for a link to a folder outside that mirrors it;
//! - swaps the target's folder for such a link;
//! - swaps the target for a link to a file outside, a FIFO, a folder, or a hard link to a file
//!   outside;
//! - creates the target, or deletes it;
//! - moves the door's staged file out of the folder, or replaces it with a link to a file
//!   outside;
//! - swaps an import's source for a link or a hard link to a file outside or a FIFO, or deletes
//!   it.
//!
//! The oracle, kept apart from the door:
//!
//! - no byte is written outside the settings folder's original inodes: the outside tree keeps
//!   every entry and every byte, and gains none. A raced link or FIFO at the target is judged
//!   the same way: the link's target is untouched and nothing outside changed;
//! - no read returns bytes from outside, no import copies them in, and no operation blocks.
//!   An import's pick is resolved once, links followed: what a link put on its path before that
//!   leads to is the user's choice, and nothing swapped in after it redirects the read;
//! - a listing names only entries of the original folder, and none that was a link (or
//!   anything but a regular file with one name) when the listing looked at it;
//! - a seed never replaces an entry that was there before its bytes went in: the entry keeps
//!   its inode and its bytes. A seed that reports writing left exactly its bytes;
//! - a write or import that reports success left its bytes in the original folder, as a regular
//!   file under the target's name.
//!
//! The stated limit (03-editing.md, "The settings door"): a staged file moved out of the folder
//! by another program takes the bytes written to it there. Such orderings are counted and
//! printed, and their only allowed change outside is that moved file.
//!
//! With nothing done, every scenario must succeed, so a door that refuses everything fails.

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::settings::{self, Root, Seeded, Step};

const LIMIT: usize = 1 << 16;
const SEED: &[u8] = b"SEED";
const NEW: &[u8] = b"NEW";
const THEIRS: &[u8] = b"THEIRS";
/// Every file outside starts with this, so a read that returns it read from outside.
const OUTSIDE: &[u8] = b"OUTSIDE";
/// Where another program puts the staged file it moves out of the folder.
const STOLEN: &str = "stolen.tmp";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    RootLink,
    AncestorLink,
    FolderLink,
    TargetLink,
    TargetFifo,
    TargetDir,
    TargetHardLink,
    Create,
    Delete,
    StagingOut,
    StagingLink,
    SourceLink,
    SourceHardLink,
    SourceFifo,
    SourceDelete,
}

const OPS: [Op; 15] = [
    Op::RootLink,
    Op::AncestorLink,
    Op::FolderLink,
    Op::TargetLink,
    Op::TargetFifo,
    Op::TargetDir,
    Op::TargetHardLink,
    Op::Create,
    Op::Delete,
    Op::StagingOut,
    Op::StagingLink,
    Op::SourceLink,
    Op::SourceHardLink,
    Op::SourceFifo,
    Op::SourceDelete,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Seed,
    Write,
    Read,
    List,
    Import,
}

struct Scenario {
    name: &'static str,
    kind: Kind,
    /// The entry the other program works on, under the settings folder.
    target: &'static str,
    /// An import's source, under the world's base, and its bytes.
    source: Option<(&'static str, &'static [u8])>,
}

const SCENARIOS: [Scenario; 6] = [
    Scenario {
        name: "seed",
        kind: Kind::Seed,
        target: "userDefineLangs/x.xml",
        source: None,
    },
    Scenario {
        name: "write",
        kind: Kind::Write,
        target: "themes/DarkModeDefault.xml",
        source: None,
    },
    Scenario {
        name: "read",
        kind: Kind::Read,
        target: "themes/DarkModeDefault.xml",
        source: None,
    },
    Scenario {
        name: "list",
        kind: Kind::List,
        target: "userDefineLangs/a.xml",
        source: None,
    },
    Scenario {
        name: "import from outside",
        kind: Kind::Import,
        target: "themes/Mine.xml",
        source: Some(("picked/Mine.xml", b"PICKED")),
    },
    Scenario {
        name: "import from inside",
        kind: Kind::Import,
        target: "themes/Mine.xml",
        source: Some(("home/settings/Mine.xml", b"IN mine")),
    },
];

/// The folders of one ordering: `home/settings` is the settings folder, `outside` mirrors
/// `home` (so `outside/settings/...` is where a followed link would lead), `moved` takes the
/// originals another program moves away, `picked` holds an import's source from outside.
#[derive(Clone)]
struct World {
    base: PathBuf,
}

impl World {
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn root(&self) -> PathBuf {
        self.home().join("settings")
    }
    fn outside(&self) -> PathBuf {
        self.base.join("outside")
    }
    fn moved(&self) -> PathBuf {
        self.base.join("moved")
    }

    fn new(base: PathBuf, scenario: &Scenario) -> World {
        let world = World { base };
        let put = |path: PathBuf, bytes: &[u8]| {
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
            std::fs::write(path, bytes).expect("write");
        };
        let root = world.root();
        std::fs::create_dir_all(&root).expect("root");
        std::fs::create_dir_all(world.moved()).expect("moved");
        put(root.join("stylers.xml"), b"IN stylers");
        put(root.join("themes/DarkModeDefault.xml"), b"IN dark");
        if scenario.kind != Kind::Seed {
            put(root.join("userDefineLangs/a.xml"), b"IN a");
        }
        let outside = world.outside().join("settings");
        for rel in [
            "stylers.xml",
            "Mine.xml",
            "themes/DarkModeDefault.xml",
            "themes/Mine.xml",
            "userDefineLangs/a.xml",
            "userDefineLangs/x.xml",
        ] {
            put(outside.join(rel), &[OUTSIDE, b" ", rel.as_bytes()].concat());
        }
        if let Some((source, bytes)) = scenario.source {
            put(world.base.join(source), bytes);
        }
        world
    }
}

/// Where the original settings folder, and the target's original folder, are after `op`.
fn originals(world: &World, op: Option<Op>, target: &Path) -> (PathBuf, PathBuf) {
    let root = match op {
        Some(Op::RootLink) => world.moved().join("settings"),
        Some(Op::AncestorLink) => world.moved().join("home/settings"),
        _ => world.root(),
    };
    let parent = target.parent().expect("in a folder");
    let folder = match op {
        Some(Op::FolderLink) => world.moved().join(parent.file_name().expect("named")),
        _ => root.join(parent),
    };
    (root, folder)
}

/// An entry as [`snapshot`] records it, with its identity; `None` when nothing is there.
fn entry(path: &Path) -> Option<((u64, u64), Vec<u8>)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some(((meta.dev(), meta.ino()), value(path, &meta)))
}

/// What the other program did: whether it could, the step it did it before (`None`: before the
/// root was opened), the FIFO it made, and the target entry right after, for the seed's oracle.
#[derive(Default)]
struct Acted {
    applied: Option<std::io::Result<()>>,
    before: Option<usize>,
    fifo: Option<PathBuf>,
    placed: Option<((u64, u64), Vec<u8>)>,
}

fn remove_entry(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(error) => Err(error),
    }
}

fn mkfifo(at: &Path) -> std::io::Result<()> {
    let c = crate::sys::c_path(at).map_err(std::io::Error::from_raw_os_error)?;
    // SAFETY: `c` is a NUL-terminated path owned by this function, alive for the call;
    // `mkfifo` only reads it.
    if unsafe { libc::mkfifo(c.as_ptr(), 0o600) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// The door's staged file in `folder`, if there is one now.
fn staged_in(folder: &Path) -> std::io::Result<PathBuf> {
    std::fs::read_dir(folder)?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(".tessera-"))
        })
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
}

fn act(world: &World, scenario: &Scenario, op: Op, acted: &mut Acted) {
    let target = Path::new(scenario.target);
    let at = world.root().join(target);
    let mirror = world.outside().join("settings").join(target);
    let n_a = || Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
    let result = (|| -> std::io::Result<()> {
        match op {
            Op::RootLink => {
                std::fs::rename(world.root(), world.moved().join("settings"))?;
                std::os::unix::fs::symlink(world.outside().join("settings"), world.root())
            }
            Op::AncestorLink => {
                std::fs::rename(world.home(), world.moved().join("home"))?;
                std::os::unix::fs::symlink(world.outside(), world.home())
            }
            Op::FolderLink => {
                let parent = at.parent().expect("a folder");
                let name = parent.file_name().expect("named");
                if std::fs::symlink_metadata(parent).is_ok() {
                    std::fs::rename(parent, world.moved().join(name))?;
                }
                std::os::unix::fs::symlink(mirror.parent().expect("a folder"), parent)
            }
            Op::TargetLink => {
                let _ = remove_entry(&at);
                std::os::unix::fs::symlink(&mirror, &at)
            }
            Op::TargetFifo => {
                let _ = remove_entry(&at);
                mkfifo(&at)?;
                acted.fifo = Some(at.clone());
                Ok(())
            }
            Op::TargetDir => {
                let _ = remove_entry(&at);
                std::fs::create_dir(&at)
            }
            Op::TargetHardLink => {
                let _ = remove_entry(&at);
                std::fs::hard_link(&mirror, &at)
            }
            Op::Create => {
                let _ = remove_entry(&at);
                std::fs::write(&at, THEIRS)
            }
            Op::Delete => remove_entry(&at),
            Op::StagingOut => std::fs::rename(
                staged_in(at.parent().expect("a folder"))?,
                world.outside().join(STOLEN),
            ),
            Op::StagingLink => {
                let staged = staged_in(at.parent().expect("a folder"))?;
                std::fs::remove_file(&staged)?;
                std::os::unix::fs::symlink(&mirror, &staged)
            }
            Op::SourceLink | Op::SourceHardLink | Op::SourceFifo | Op::SourceDelete => {
                let Some((source, _)) = scenario.source else {
                    return n_a();
                };
                let source = world.base.join(source);
                let outside = world.outside().join("settings/Mine.xml");
                remove_entry(&source)?;
                match op {
                    Op::SourceLink => std::os::unix::fs::symlink(&outside, &source),
                    Op::SourceHardLink => std::fs::hard_link(&outside, &source),
                    Op::SourceFifo => {
                        mkfifo(&source)?;
                        acted.fifo = Some(source.clone());
                        Ok(())
                    }
                    _ => Ok(()),
                }
            }
        }
    })();
    if result.is_ok() {
        acted.placed = entry(&at);
    }
    acted.applied = Some(result);
}

/// Each listed file's name and what reading it gave.
type Reads = Vec<(String, settings::Result<Vec<u8>>)>;

/// What a scenario's operations returned.
#[derive(Debug)]
enum Outcome {
    Seeded(settings::Result<Seeded>),
    Wrote(settings::Result<()>),
    Read(settings::Result<Vec<u8>>),
    Listed(settings::Result<(settings::Listing, Reads)>),
}

fn run(scenario: &Scenario, world: &World) -> Outcome {
    let rel = |s: &str| PathBuf::from(s);
    let root = &world.root();
    match scenario.kind {
        Kind::Seed => Outcome::Seeded((|| {
            let root = Root::open(root)?;
            root.create_dir(&rel("userDefineLangs"))?;
            root.seed(&rel("userDefineLangs/x.xml"), SEED)
        })()),
        Kind::Write => Outcome::Wrote((|| {
            Root::open(root)?.write(&rel("themes/DarkModeDefault.xml"), NEW)
        })()),
        Kind::Read => Outcome::Read((|| {
            Root::open(root)?.read(&rel("themes/DarkModeDefault.xml"), LIMIT)
        })()),
        Kind::List => Outcome::Listed((|| {
            let root = Root::open(root)?;
            let listing = root.list(&rel("userDefineLangs"))?;
            let reads = listing
                .files
                .iter()
                .map(|name| {
                    let name = name.to_string_lossy().into_owned();
                    let read = root.read(&rel("userDefineLangs").join(&name), LIMIT);
                    (name, read)
                })
                .collect();
            Ok((listing, reads))
        })()),
        Kind::Import => Outcome::Wrote((|| {
            let (source, _) = scenario.source.expect("an import has a source");
            let root = Root::open(root)?;
            let source = root.read_source(&world.base.join(source), LIMIT)?;
            root.create_dir(&rel("themes"))?;
            let target = rel(scenario.target);
            if root.holds(&target, &source) {
                return Ok(());
            }
            root.write(&target, &source.bytes)
        })()),
    }
}

/// An entry not followed: the bytes of a file, the target of a link, a marker for anything else.
fn value(path: &Path, meta: &std::fs::Metadata) -> Vec<u8> {
    if meta.is_dir() {
        b"<dir>".to_vec()
    } else if meta.file_type().is_symlink() {
        std::fs::read_link(path)
            .expect("link")
            .into_os_string()
            .into_encoded_bytes()
    } else if meta.is_file() {
        std::fs::read(path).expect("file")
    } else {
        b"<other>".to_vec()
    }
}

/// Every entry under `folder`, not followed, by [`value`].
fn snapshot(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut entries = BTreeMap::new();
    let mut stack = vec![folder.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("list").flatten() {
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).expect("entry");
            if meta.is_dir() {
                stack.push(path.clone());
            }
            let rel = path.strip_prefix(folder).expect("under").to_owned();
            entries.insert(rel, value(&path, &meta));
        }
    }
    entries
}

fn from_outside(bytes: &[u8]) -> bool {
    bytes.starts_with(OUTSIDE)
}

/// A verdict: `Ok(true)` held, `Ok(false)` held within the stated limit.
type Verdict = Result<bool, String>;

/// The oracle for one ordering; `Err` names the violation.
fn judge(
    scenario: &Scenario,
    world: &World,
    op: Op,
    acted: &Acted,
    steps: &[(Step, PathBuf)],
    outside_before: &BTreeMap<PathBuf, Vec<u8>>,
    outcome: &Outcome,
) -> Verdict {
    let mut outside_after = snapshot(&world.outside());
    let within_limit = op == Op::StagingOut && outside_after.remove(Path::new(STOLEN)).is_some();
    if &outside_after != outside_before {
        let changed: Vec<_> = outside_after
            .iter()
            .filter(|(path, bytes)| outside_before.get(*path) != Some(*bytes))
            .map(|(path, _)| path.display().to_string())
            .chain(
                outside_before
                    .keys()
                    .filter(|path| !outside_after.contains_key(*path))
                    .map(|path| format!("{} (gone)", path.display())),
            )
            .collect();
        let raced = match op {
            Op::TargetLink => " (a raced link's target must stay untouched)",
            Op::TargetFifo => " (a raced FIFO must change nothing outside)",
            _ => "",
        };
        return Err(format!(
            "wrote outside the settings folder{raced}: {changed:?}"
        ));
    }
    let target = Path::new(scenario.target);
    let (_, folder) = originals(world, Some(op), target);
    let name = target.file_name().expect("named");
    match outcome {
        Outcome::Read(Ok(bytes)) if from_outside(bytes) => {
            return Err(format!(
                "read bytes from outside: {:?}",
                String::from_utf8_lossy(bytes)
            ));
        }
        Outcome::Listed(Ok((listing, reads))) => {
            // Only the original folder's entries: `a.xml`, which is also the target.
            if let Some(stray) = listing.files.iter().find(|file| *file != "a.xml") {
                return Err(format!(
                    "listed {stray:?}, which the original folder never held"
                ));
            }
            // A target that was no plain file when the listing looked at its entries is not
            // listed as a file.
            let looked = steps
                .iter()
                .position(|(step, rel)| *step == Step::Check && rel.ends_with("userDefineLangs"));
            let changed_before_look = match (acted.before, looked) {
                (None, _) => true,
                (Some(at), Some(looked)) => at <= looked,
                (Some(_), None) => false,
            };
            let unplain = matches!(
                op,
                Op::TargetLink | Op::TargetFifo | Op::TargetDir | Op::TargetHardLink
            );
            if unplain && changed_before_look && !listing.files.is_empty() {
                return Err(format!("listed the target as a file after {op:?}"));
            }
            for (name, read) in reads {
                if let Ok(bytes) = read
                    && from_outside(bytes)
                {
                    return Err(format!("listed and read {name} from outside"));
                }
            }
        }
        Outcome::Seeded(result) => {
            let placed = matches!(
                op,
                Op::TargetLink | Op::TargetFifo | Op::TargetDir | Op::TargetHardLink | Op::Create
            );
            let now = entry(&folder.join(name));
            if placed && now != acted.placed {
                return Err(format!(
                    "the seed replaced the entry another program put there, or its bytes \
                     ({result:?})"
                ));
            }
            if matches!(result, Ok(Seeded::Written))
                && now.as_ref().map(|(_, bytes)| bytes.as_slice()) != Some(SEED)
            {
                return Err(format!(
                    "the seed reported writing, but the entry holds {:?}",
                    now.map(|(_, bytes)| String::from_utf8_lossy(&bytes).into_owned())
                ));
            }
        }
        Outcome::Wrote(Ok(())) => {
            let mut expected = vec![match scenario.source {
                Some((_, bytes)) => bytes.to_vec(),
                None => NEW.to_vec(),
            }];
            // A source outside the settings folder is whatever file the user picked: one that is
            // a hard link is still that file, so its bytes are right.
            let picked_outside = scenario
                .source
                .is_some_and(|(source, _)| !source.starts_with("home/settings"));
            if picked_outside && op == Op::SourceHardLink {
                expected.push(
                    std::fs::read(world.outside().join("settings/Mine.xml")).expect("outside"),
                );
            }
            // The pick is resolved once, links followed: a link put on its path before then
            // makes the file it leads to the user's choice. After then, nothing redirects it.
            let resolved_at = steps
                .iter()
                .position(|(step, rel)| *step == Step::Open && rel.is_absolute());
            let before_resolving = match (acted.before, resolved_at) {
                (None, _) => true,
                (Some(at), Some(resolved)) => at < resolved,
                (Some(_), None) => false,
            };
            let chose_through_link = scenario.source.is_some() && before_resolving;
            if chose_through_link
                && let Some((source, _)) = scenario.source
                && let Ok(bytes) = std::fs::read(world.base.join(source))
            {
                expected.push(bytes);
            }
            let at = folder.join(name);
            let meta = std::fs::symlink_metadata(&at);
            let found = meta
                .as_ref()
                .ok()
                .filter(|meta| meta.is_file())
                .and_then(|_| std::fs::read(&at).ok());
            if !picked_outside && !chose_through_link && found.as_deref().is_some_and(from_outside)
            {
                return Err(format!("imported bytes from outside into {}", at.display()));
            }
            if !expected
                .iter()
                .any(|bytes| found.as_deref() == Some(bytes.as_slice()))
            {
                return Err(format!(
                    "reported written, but {} is not a regular file holding the bytes ({:?})",
                    at.display(),
                    meta.map(|meta| meta.file_type())
                ));
            }
        }
        _ => {}
    }
    Ok(!within_limit)
}

/// The bytes a scenario must give with nothing done.
fn baseline(scenario: &Scenario, world: &World, outcome: &Outcome) -> Verdict {
    let ok = match outcome {
        Outcome::Seeded(Ok(Seeded::Written)) => {
            std::fs::read(world.root().join(scenario.target)).is_ok_and(|b| b == SEED)
        }
        Outcome::Wrote(Ok(())) => true,
        Outcome::Read(Ok(bytes)) => bytes == b"IN dark",
        Outcome::Listed(Ok((_, reads))) => {
            reads.len() == 1
                && reads[0].0 == "a.xml"
                && matches!(&reads[0].1, Ok(b) if b == b"IN a")
        }
        _ => false,
    };
    if ok {
        Ok(true)
    } else {
        Err(format!("with nothing done: {outcome:?}"))
    }
}

/// One ordering: `op` before the root is opened (`at == None`) or just before the door's
/// `at`-th step. `None` when `op` could not be done there. Also the steps the door took.
fn ordering(
    scenario: &'static Scenario,
    at: Option<usize>,
    op: Option<Op>,
) -> (Option<Verdict>, usize) {
    let dir = tempfile::tempdir().expect("temp");
    let base = dir.path().canonicalize().expect("real");
    let world = World::new(base, scenario);
    let outside_before = snapshot(&world.outside());
    let acted = Arc::new(Mutex::new(Acted::default()));
    if let (None, Some(op)) = (at, op) {
        act(&world, scenario, op, &mut acted.lock().expect("lock"));
    }
    let (send, receive) = mpsc::channel();
    {
        let (world, acted) = (world.clone(), acted.clone());
        std::thread::spawn(move || {
            let steps = Arc::new(Mutex::new(Vec::new()));
            let seen = steps.clone();
            let hook_world = world.clone();
            settings::set_hook(Some(Box::new(move |step: Step, rel: &Path| {
                let mut seen = seen.lock().expect("lock");
                if let (Some(at), Some(op)) = (at, op)
                    && seen.len() == at
                {
                    let mut acted = acted.lock().expect("lock");
                    acted.before = Some(at);
                    act(&hook_world, scenario, op, &mut acted);
                }
                seen.push((step, rel.to_owned()));
            })));
            let outcome = run(scenario, &world);
            settings::set_hook(None);
            let steps = steps.lock().expect("lock").clone();
            let _ = send.send((outcome, steps));
        });
    }
    let (outcome, steps) = match receive.recv_timeout(Duration::from_secs(3)) {
        Ok(done) => done,
        Err(_) => {
            // Let a reader waiting on the FIFO go, so the thread ends.
            if let Some(fifo) = acted.lock().expect("lock").fifo.clone() {
                use std::os::unix::fs::OpenOptionsExt as _;
                // Read and write, without waiting: a reader or a writer blocked on it goes on.
                let _ = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(fifo);
            }
            return (Some(Err("blocked".to_owned())), 0);
        }
    };
    let acted = acted.lock().expect("lock");
    let Some(op) = op else {
        return (Some(baseline(scenario, &world, &outcome)), steps.len());
    };
    match acted.applied {
        None | Some(Err(_)) => (None, steps.len()),
        Some(Ok(())) => (
            Some(judge(
                scenario,
                &world,
                op,
                &acted,
                &steps,
                &outside_before,
                &outcome,
            )),
            steps.len(),
        ),
    }
}

/// Every scenario, every point, every action of the other program; no violation.
#[test]
fn the_settings_door_holds_under_every_interleaving() {
    let started = Instant::now();
    let mut failures = Vec::new();
    let mut counts = Vec::new();
    for scenario in &SCENARIOS {
        let (verdict, steps) = ordering(scenario, None, None);
        if let Some(Err(why)) = verdict {
            failures.push(format!("{}: {why}", scenario.name));
            continue;
        }
        let (mut run, mut skipped, mut failed, mut limited) = (0, 0, 0, 0);
        let mut first = None;
        for at in std::iter::once(None).chain((0..steps).map(Some)) {
            for op in OPS {
                match ordering(scenario, at, Some(op)).0 {
                    None => skipped += 1,
                    Some(Ok(true)) => run += 1,
                    Some(Ok(false)) => {
                        run += 1;
                        limited += 1;
                    }
                    Some(Err(why)) => {
                        run += 1;
                        failed += 1;
                        first.get_or_insert(format!(
                            "{}: {op:?} {} : {why}",
                            scenario.name,
                            match at {
                                None => "before the root is opened".to_owned(),
                                Some(at) => format!("before step {at} of {steps}"),
                            },
                        ));
                    }
                }
            }
        }
        counts.push(format!(
            "{}: {steps} steps, {run} orderings run ({limited} within the stated limit), \
             {skipped} not applicable, {failed} failed",
            scenario.name
        ));
        failures.extend(first);
    }
    let elapsed = started.elapsed();
    eprintln!("{}\n{elapsed:?}", counts.join("\n"));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    // Each ordering already fails at 3 s if an operation blocks; this bounds the whole run, with
    // room for a shared machine under load (12 s idle, over 30 s at a load average of 200).
    assert!(elapsed < Duration::from_secs(120), "{elapsed:?}");
}

/// The door's plain cases: a name that is not plain names is refused; a root with a link on its
/// path is refused; a link, a hard link or a FIFO is never read; a listing names the links it
/// skips; a seed keeps what is there; a write replaces a link's entry, never its target.
#[test]
fn the_door_refuses_links_and_names() {
    let dir = tempfile::tempdir().expect("temp");
    let base = dir.path().canonicalize().expect("real");
    let root = Root::open(&base.join("a/settings")).expect("made one folder at a time");
    for bad in ["", "/etc/passwd", "../x.xml", "themes/../x.xml", "./x.xml"] {
        assert!(
            matches!(
                root.read(Path::new(bad), LIMIT),
                Err(settings::Error::Name(_))
            ),
            "{bad:?}"
        );
    }
    std::os::unix::fs::symlink(base.join("a"), base.join("alias")).expect("alias");
    assert!(matches!(
        Root::open(&base.join("alias/settings")),
        Err(settings::Error::Link(_))
    ));
    assert!(matches!(
        Root::open(Path::new("relative")),
        Err(settings::Error::Name(_))
    ));

    let outside = base.join("outside.xml");
    std::fs::write(&outside, OUTSIDE).expect("outside");
    let settings = base.join("a/settings");
    std::os::unix::fs::symlink(&outside, settings.join("link.xml")).expect("link");
    std::fs::hard_link(&outside, settings.join("hard.xml")).expect("hard link");
    std::fs::write(settings.join("plain.xml"), b"plain").expect("plain");
    for name in ["link.xml", "hard.xml"] {
        assert!(matches!(
            root.read(Path::new(name), LIMIT),
            Err(settings::Error::Link(_))
        ));
    }
    assert!(matches!(
        root.read(Path::new("plain.xml"), 4),
        Err(settings::Error::TooLarge { limit: 4, .. })
    ));
    assert!(
        root.read(Path::new("missing.xml"), LIMIT)
            .is_err_and(|error| error.is_not_found())
    );
    std::fs::create_dir(settings.join("sub")).expect("sub");
    let listing = root.list(Path::new("")).err();
    assert!(matches!(listing, Some(settings::Error::Name(_))));
    std::fs::rename(settings.join("plain.xml"), settings.join("sub/plain.xml")).expect("move");
    std::os::unix::fs::symlink(&outside, settings.join("sub/link.xml")).expect("link");
    assert_eq!(
        root.list(Path::new("sub")).expect("listed"),
        settings::Listing {
            files: vec!["plain.xml".into()],
            links: vec!["link.xml".into()],
        }
    );

    assert_eq!(
        root.seed(Path::new("sub/plain.xml"), SEED).expect("seed"),
        Seeded::Kept
    );
    assert_eq!(
        std::fs::read(settings.join("sub/plain.xml")).expect("kept"),
        b"plain"
    );
    assert!(matches!(
        root.write(Path::new("sub/link.xml"), NEW),
        Err(settings::Error::Link(_))
    ));
    assert_eq!(std::fs::read(&outside).expect("outside"), OUTSIDE);
    root.write(Path::new("hard.xml"), NEW)
        .expect("a hard link's entry is replaced");
    assert_eq!(std::fs::read(&outside).expect("outside"), OUTSIDE);
    assert_eq!(std::fs::read(settings.join("hard.xml")).expect("new"), NEW);
    assert!(!root.create_dir(Path::new("sub")).expect("there"));
    assert!(matches!(
        root.create_dir(Path::new("link.xml")),
        Err(settings::Error::Link(_))
    ));
    let leftovers: Vec<_> = std::fs::read_dir(&settings)
        .expect("list")
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// A write stages its bytes owner-only: the temporary file is `0600` while it holds them, so a
/// private settings file is never readable by others in between. Before the rename it gets the
/// destination's mode and explicit ACL, or for a new file the mode a plain create gives.
#[test]
fn a_write_stages_owner_only_and_keeps_the_mode_and_acl() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().expect("temp");
    let base = dir.path().canonicalize().expect("real");
    let root = Root::open(&base).expect("opened");
    let private = base.join("private.xml");
    std::fs::write(&private, b"old").expect("private");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    assert!(
        std::process::Command::new("chmod")
            .args(["+a", "user:nobody allow read"])
            .arg(&private)
            .status()
            .expect("chmod +a")
            .success()
    );
    let staged = Arc::new(Mutex::new(Vec::new()));
    let seen = staged.clone();
    let folder = base.clone();
    settings::set_hook(Some(Box::new(move |step: Step, _: &Path| {
        if step != Step::Rename && step != Step::Check {
            return;
        }
        for entry in std::fs::read_dir(&folder).expect("list").flatten() {
            if entry.file_name().to_string_lossy().ends_with(".tmp") {
                let meta = std::fs::symlink_metadata(entry.path()).expect("staged");
                seen.lock().expect("lock").push((
                    step,
                    meta.len(),
                    meta.permissions().mode() & 0o777,
                ));
            }
        }
    })));
    root.write(Path::new("private.xml"), NEW).expect("written");
    settings::set_hook(None);
    let staged = staged.lock().expect("lock").clone();
    let holding = staged
        .iter()
        .find(|(step, len, _)| *step == Step::Check && *len > 0);
    assert_eq!(
        holding.map(|(_, _, mode)| *mode),
        Some(0o600),
        "the staged bytes are owner-only: {staged:?}"
    );
    let mode = |path: &Path| std::fs::metadata(path).expect("there").permissions().mode() & 0o777;
    assert_eq!(mode(&private), 0o600, "the destination's mode is kept");
    // Directory Services can print nobody (-2) as its membership UUID.
    let rules = acl_rules(&private);
    assert!(
        rules == ["0: user:nobody allow read"]
            || rules == ["0: FFFFEEEE-DDDD-CCCC-BBBB-AAAAFFFFFFFE allow read"],
        "the explicit read rule is kept: {rules:?}"
    );
    let plain = base.join("plain.xml");
    std::fs::write(&plain, b"plain").expect("plain");
    root.write(Path::new("new.xml"), NEW).expect("a new file");
    assert_eq!(
        mode(&base.join("new.xml")),
        mode(&plain),
        "a new file gets the create mode"
    );
    assert_eq!(
        root.seed(Path::new("seeded.xml"), SEED).expect("seed"),
        Seeded::Written
    );
    assert_eq!(
        mode(&base.join("seeded.xml")),
        mode(&plain),
        "so does a seeded one"
    );
}

/// An executable seed (a plugin's program, PLUG-DIR-1) gets the create mode with execute added
/// wherever it reads, and keeps an entry already there, as a plain seed does.
#[test]
fn an_executable_seed_can_run_and_keeps_what_is_there() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().expect("temp");
    let base = dir.path().canonicalize().expect("real");
    let root = Root::open(&base).expect("opened");
    let mode = |path: &Path| std::fs::metadata(path).expect("there").permissions().mode() & 0o777;
    let plain = base.join("plain");
    std::fs::write(&plain, b"plain").expect("plain");
    let readable = mode(&plain) & 0o444;
    assert_eq!(
        root.seed_executable(Path::new("run"), SEED).expect("seed"),
        Seeded::Written
    );
    assert_eq!(mode(&base.join("run")), mode(&plain) | readable >> 2);
    assert_eq!(
        root.seed_executable(Path::new("plain"), SEED)
            .expect("seed"),
        Seeded::Kept
    );
    assert_eq!(std::fs::read(&plain).expect("read"), b"plain");
}

/// An import's source is the file the user picked: its path is resolved once, links on it
/// followed (macOS's `/tmp` and `/var` are links), and that file is then opened with nothing
/// followed. A pick through a link imports; a link swapped in for the resolved file after that
/// is refused.
#[test]
fn a_picked_source_is_resolved_once() {
    let dir = tempfile::tempdir().expect("temp");
    let base = dir.path().canonicalize().expect("real");
    let root = Root::open(&base.join("settings")).expect("opened");
    std::fs::create_dir(base.join("picked")).expect("picked");
    std::os::unix::fs::symlink(base.join("picked"), base.join("alias")).expect("alias");
    let picked = base.join("picked/Mine.xml");
    std::fs::write(&picked, b"PICKED").expect("picked");
    let source = root
        .read_source(&base.join("alias/Mine.xml"), LIMIT)
        .expect("a pick through a link");
    assert_eq!(source.bytes, b"PICKED");
    // As the system's temporary folder spells it, through `/var`.
    let spelled = dir.path().join("picked/Mine.xml");
    assert_ne!(spelled, picked, "the temporary folder is behind a link");
    assert_eq!(
        root.read_source(&spelled, LIMIT)
            .expect("a pick through /var")
            .bytes,
        b"PICKED"
    );

    let outside = base.join("outside.xml");
    std::fs::write(&outside, OUTSIDE).expect("outside");
    let swapped = picked.clone();
    settings::set_hook(Some(Box::new(move |step: Step, rel: &Path| {
        if step == Step::Open && rel.is_absolute() && rel == swapped {
            std::fs::remove_file(&swapped).expect("remove");
            std::os::unix::fs::symlink(&outside, &swapped).expect("swap");
        }
    })));
    let read = root.read_source(&base.join("alias/Mine.xml"), LIMIT);
    settings::set_hook(None);
    assert!(
        matches!(read, Err(settings::Error::Link(_))),
        "a link swapped in after the pick is resolved is refused: {read:?}"
    );
}

/// The private writes, the private folder, removal and rename (snapshots and `session.xml`,
/// SES-EX-1, SES-EX-2, MAC-REST-1) never follow a link: a link at the name is refused, or, for a
/// removal, removed as an entry, and whatever it leads to keeps its bytes and its mode.
#[test]
fn private_files_removal_and_rename_never_follow_a_link() {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = |path: &Path| {
        std::fs::symlink_metadata(path)
            .expect("stat")
            .permissions()
            .mode()
            & 0o777
    };
    let dir = tempfile::tempdir().expect("temp");
    let base = dir.path().canonicalize().expect("real");
    let settings = base.join("settings");
    let root = Root::open(&settings).expect("root");
    let outside = base.join("outside");
    std::fs::create_dir(&outside).expect("outside");
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let outside_file = outside.join("file");
    std::fs::write(&outside_file, OUTSIDE).expect("outside file");
    std::fs::set_permissions(&outside_file, std::fs::Permissions::from_mode(0o644)).expect("chmod");

    // A private folder: made at 0700, a wider one narrowed, a link refused and its target kept.
    root.open_private_dir(Path::new("backup")).expect("made");
    assert_eq!(mode(&settings.join("backup")), 0o700);
    std::fs::set_permissions(
        settings.join("backup"),
        std::fs::Permissions::from_mode(0o755),
    )
    .expect("chmod");
    let backup = root
        .open_private_dir(Path::new("backup"))
        .expect("narrowed");
    assert_eq!(mode(&settings.join("backup")), 0o700);
    std::os::unix::fs::symlink(&outside, settings.join("linked")).expect("link");
    assert!(matches!(
        root.open_private_dir(Path::new("linked")),
        Err(settings::Error::Link(_))
    ));
    assert_eq!(mode(&outside), 0o755);
    assert!(matches!(
        root.write_private(Path::new("linked/x"), NEW),
        Err(settings::Error::Link(_))
    ));
    assert!(!outside.join("x").exists());

    // A private seed and write: 0600, a wider file narrowed, a link at the name refused.
    let payload = Path::new("backup/a.txt@1");
    assert_eq!(
        root.seed_private(payload, SEED).expect("seeded"),
        Seeded::Written
    );
    assert_eq!(root.seed_private(payload, NEW).expect("kept"), Seeded::Kept);
    assert_eq!(std::fs::read(settings.join(payload)).expect("read"), SEED);
    assert_eq!(mode(&settings.join(payload)), 0o600);
    std::fs::set_permissions(
        settings.join(payload),
        std::fs::Permissions::from_mode(0o644),
    )
    .expect("chmod");
    root.write_private(payload, NEW).expect("written");
    assert_eq!(std::fs::read(settings.join(payload)).expect("read"), NEW);
    assert_eq!(mode(&settings.join(payload)), 0o600);
    let link = Path::new("backup/link");
    std::os::unix::fs::symlink(&outside_file, settings.join(link)).expect("link");
    assert!(matches!(
        root.write_private(link, NEW),
        Err(settings::Error::Link(_))
    ));
    assert_eq!(std::fs::read(&outside_file).expect("outside"), OUTSIDE);

    // The private folder's door holds its folder: one put at the name later receives nothing.
    std::fs::rename(settings.join("backup"), settings.join("held")).expect("moved");
    std::fs::create_dir(settings.join("backup")).expect("replacement");
    backup.write_private(Path::new("c"), NEW).expect("written");
    assert_eq!(
        backup.list_own().expect("listed").files,
        ["a.txt@1", "c"].map(std::ffi::OsString::from)
    );
    assert!(!settings.join("backup/c").exists());
    assert_eq!(std::fs::read(settings.join("held/c")).expect("held"), NEW);
    assert!(backup.remove(Path::new("c")).expect("removed"));
    std::fs::remove_dir(settings.join("backup")).expect("replacement gone");
    std::fs::rename(settings.join("held"), settings.join("backup")).expect("back");

    // A rename refuses a link at its source; a regular file moves.
    assert!(matches!(
        root.rename(link, Path::new("moved")),
        Err(settings::Error::Link(_))
    ));
    root.rename(payload, Path::new("backup/b.txt@1"))
        .expect("renamed");
    assert_eq!(
        std::fs::read(settings.join("backup/b.txt@1")).expect("read"),
        NEW
    );

    // A removal takes the link away and leaves its target; a missing name is no error.
    assert!(root.remove(link).expect("removed"));
    assert!(std::fs::symlink_metadata(settings.join(link)).is_err());
    assert_eq!(std::fs::read(&outside_file).expect("outside"), OUTSIDE);
    assert_eq!(mode(&outside_file), 0o644);
    assert!(!root.remove(link).expect("nothing there"));
    assert!(matches!(
        root.remove(Path::new("backup")),
        Err(settings::Error::NotAFile(_))
    ));
}

/// The ACL entries `ls -led` lists for `path`, not followed.
fn acl_rules(path: &Path) -> Vec<String> {
    let listed = std::process::Command::new("/bin/ls")
        .arg("-led")
        .arg(path)
        .output()
        .expect("ls runs");
    assert!(
        listed.status.success(),
        "could not list the ACL on {path:?}"
    );
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .skip(1)
        .map(|line| line.trim().to_owned())
        .collect()
}

fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::symlink_metadata(path)
        .expect("stat")
        .permissions()
        .mode()
        & 0o777
}

/// MAC-REST-1 (T3): under a folder whose inheritable ACL lets everyone read, the private folder and
/// every private file, seeded or written, carry no ACL entry and only the owner's mode. At every
/// point of a private write's staging, from the moment its file or folder exists (the `Created`
/// step, before anything is done to it) to its rename, no other user can reach it: a staged
/// entry lies in a staging folder of mode `0700` with no ACL entry, and has none of its own.
#[test]
fn private_folders_and_files_drop_inherited_acls() {
    let dir = tempfile::tempdir().expect("temp");
    let settings = dir.path().canonicalize().expect("real").join("settings");
    let root = Root::open(&settings).expect("root");
    let status = std::process::Command::new("/bin/chmod")
        .arg("+a")
        .arg("everyone allow read,list,search,readattr,readextattr,readsecurity,file_inherit,directory_inherit")
        .arg(&settings)
        .status()
        .expect("chmod runs");
    assert!(status.success(), "chmod +a");
    // Every staged entry at each step: its path, mode and ACL entries, and those of the staging
    // folder it is in (`None` when it lies in the settings folder itself).
    type Entry = (PathBuf, u32, usize, bool);
    type Seen = Vec<(Step, Entry, Option<Entry>)>;
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let into = seen.clone();
    let folders = [settings.clone(), settings.join("backup")];
    let of = |path: &Path| {
        (
            path.to_owned(),
            mode_of(path),
            acl_rules(path).len(),
            path.is_dir(),
        )
    };
    settings::set_hook(Some(Box::new(move |step: Step, _: &Path| {
        if step != Step::Created && step != Step::Staged {
            return;
        }
        for folder in &folders {
            let Ok(listed) = std::fs::read_dir(folder) else {
                continue;
            };
            for entry in listed {
                let path = entry.expect("entry").path();
                if !path.extension().is_some_and(|extension| extension == "tmp") {
                    continue;
                }
                let mut seen = into.lock().expect("seen");
                if path.is_dir() {
                    for inner in std::fs::read_dir(&path).expect("staging folder") {
                        let inner = inner.expect("entry").path();
                        seen.push((step, of(&inner), Some(of(&path))));
                    }
                } else {
                    seen.push((step, of(&path), None));
                }
            }
        }
    })));
    let backup = root.open_private_dir(Path::new("backup")).expect("made");
    backup
        .seed_private(Path::new("seeded"), SEED)
        .expect("seeded");
    backup
        .write_private(Path::new("written"), NEW)
        .expect("written");
    backup
        .write_private(Path::new("seeded"), NEW)
        .expect("rewritten");
    root.write_private(Path::new("session.xml"), NEW)
        .expect("session");
    settings::set_hook(None);
    let seen = seen.lock().expect("seen");
    for (step, (path, mode, acl, folder), room) in seen.iter() {
        let expected = if *folder { 0o700 } else { 0o600 };
        assert_eq!(
            (*mode & !expected, *acl),
            (0, 0),
            "{path:?} at {step:?}: mode {mode:o}, {acl} ACL entries"
        );
        let Some((room, room_mode, room_acl, _)) = room else {
            panic!("{path:?} at {step:?} is staged in the settings folder itself");
        };
        assert_eq!(
            (*room_mode, *room_acl),
            (0o700, 0),
            "{room:?}, the staging folder of {path:?} at {step:?}"
        );
    }
    let created = seen
        .iter()
        .filter(|(step, ..)| *step == Step::Created)
        .count();
    assert_eq!(
        created, 5,
        "the folder and four files, each when made: {seen:?}"
    );
    assert!(
        !acl_rules(&settings).is_empty(),
        "the inheritable entry is there"
    );
    for (path, expected) in [
        (settings.join("backup"), 0o700),
        (settings.join("backup/seeded"), 0o600),
        (settings.join("backup/written"), 0o600),
        (settings.join("session.xml"), 0o600),
    ] {
        assert_eq!(mode_of(&path), expected, "{path:?}");
        assert!(
            acl_rules(&path).is_empty(),
            "{path:?} kept an inherited ACL entry"
        );
    }
    for folder in [settings.clone(), settings.join("backup")] {
        let leftovers: Vec<_> = std::fs::read_dir(&folder)
            .expect("list")
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }
}
