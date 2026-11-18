//! The settings door's checker (owner decision, 2026-11-17: one settings door; links are
//! refused). Each scenario (seed, write, read, list, import) runs against a real [`Root`] in a
//! fresh folder, and at every point between the door's steps (open, check, rename), and once
//! before the root is opened, another program does one thing:
//!
//! - swaps the root, or its parent, for a link to a folder outside that mirrors it;
//! - swaps the target's folder for such a link;
//! - swaps the target for a link to a file outside, a FIFO, a folder, or a hard link to a file
//!   outside;
//! - creates the target, or deletes it.
//!
//! The oracle, kept apart from the door:
//!
//! - no byte is written outside the settings folder's original inodes: the outside tree keeps
//!   every entry and every byte, and gains none;
//! - no read returns bytes from outside, and no operation blocks;
//! - a seed never replaces an entry that was there before its bytes went in;
//! - a write or import that reports success left its bytes in the original folder, as a regular
//!   file under the target's name.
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
}

const OPS: [Op; 9] = [
    Op::RootLink,
    Op::AncestorLink,
    Op::FolderLink,
    Op::TargetLink,
    Op::TargetFifo,
    Op::TargetDir,
    Op::TargetHardLink,
    Op::Create,
    Op::Delete,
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
    kind: Kind,
    /// The entry the other program works on, under the settings folder.
    target: &'static str,
}

const SCENARIOS: [Scenario; 5] = [
    Scenario {
        kind: Kind::Seed,
        target: "userDefineLangs/x.xml",
    },
    Scenario {
        kind: Kind::Write,
        target: "themes/DarkModeDefault.xml",
    },
    Scenario {
        kind: Kind::Read,
        target: "themes/DarkModeDefault.xml",
    },
    Scenario {
        kind: Kind::List,
        target: "userDefineLangs/a.xml",
    },
    Scenario {
        kind: Kind::Import,
        target: "themes/Mine.xml",
    },
];

/// The folders of one ordering: `home/settings` is the settings folder, `outside` mirrors
/// `home` (so `outside/settings/...` is where a followed link would lead), `moved` takes the
/// originals another program moves away.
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
    fn source(&self) -> PathBuf {
        self.outside().join("settings/themes/Mine.xml")
    }

    fn new(base: PathBuf, kind: Kind) -> World {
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
        if kind != Kind::Seed {
            put(root.join("userDefineLangs/a.xml"), b"IN a");
        }
        let outside = world.outside().join("settings");
        for rel in [
            "stylers.xml",
            "themes/DarkModeDefault.xml",
            "themes/Mine.xml",
            "userDefineLangs/a.xml",
            "userDefineLangs/x.xml",
        ] {
            put(outside.join(rel), &[OUTSIDE, b" ", rel.as_bytes()].concat());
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

/// What the other program did: whether it could, the FIFO it made, and the target entry right
/// after (device, inode), for the seed's oracle.
#[derive(Default)]
struct Acted {
    applied: Option<std::io::Result<()>>,
    fifo: Option<PathBuf>,
    placed: Option<(u64, u64)>,
}

fn remove_entry(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(error) => Err(error),
    }
}

fn act(world: &World, op: Op, target: &Path, acted: &mut Acted) {
    let at = world.root().join(target);
    let mirror = world.outside().join("settings").join(target);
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
                let c = crate::sys::c_path(&at).map_err(std::io::Error::from_raw_os_error)?;
                // SAFETY: `c` is a valid NUL-terminated path.
                if unsafe { libc::mkfifo(c.as_ptr(), 0o600) } != 0 {
                    return Err(std::io::Error::last_os_error());
                }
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
        }
    })();
    if result.is_ok() {
        acted.placed = std::fs::symlink_metadata(&at)
            .ok()
            .map(|meta| (meta.dev(), meta.ino()));
    }
    acted.applied = Some(result);
}

/// What a scenario's operations returned.
#[derive(Debug)]
enum Outcome {
    Seeded(settings::Result<Seeded>),
    Wrote(settings::Result<()>),
    Read(settings::Result<Vec<u8>>),
    Listed(settings::Result<Vec<(String, settings::Result<Vec<u8>>)>>),
}

fn run(kind: Kind, root: &Path, source: &Path) -> Outcome {
    let rel = |s: &str| PathBuf::from(s);
    match kind {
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
            Ok(listing
                .files
                .into_iter()
                .map(|name| {
                    let name = name.to_string_lossy().into_owned();
                    let read = root.read(&rel("userDefineLangs").join(&name), LIMIT);
                    (name, read)
                })
                .collect())
        })()),
        Kind::Import => Outcome::Wrote((|| {
            let root = Root::open(root)?;
            let source = root.read_source(source, LIMIT)?;
            root.create_dir(&rel("themes"))?;
            let target = rel("themes/Mine.xml");
            if root.holds(&target, &source) {
                return Ok(());
            }
            root.write(&target, &source.bytes)
        })()),
    }
}

/// Every entry under `folder`, not followed: the bytes of each file, the target of each link,
/// a marker for anything else.
fn snapshot(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut entries = BTreeMap::new();
    let mut stack = vec![folder.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("list").flatten() {
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).expect("entry");
            let rel = path.strip_prefix(folder).expect("under").to_owned();
            let value = if meta.is_dir() {
                stack.push(path);
                b"<dir>".to_vec()
            } else if meta.file_type().is_symlink() {
                std::fs::read_link(&path)
                    .expect("link")
                    .into_os_string()
                    .into_encoded_bytes()
            } else if meta.is_file() {
                std::fs::read(&path).expect("file")
            } else {
                b"<other>".to_vec()
            };
            entries.insert(rel, value);
        }
    }
    entries
}

fn from_outside(bytes: &[u8]) -> bool {
    bytes.starts_with(OUTSIDE)
}

/// The oracle for one ordering; `Err` names the violation.
fn judge(
    scenario: &Scenario,
    world: &World,
    op: Option<Op>,
    acted: &Acted,
    outside_before: &BTreeMap<PathBuf, Vec<u8>>,
    outcome: &Outcome,
) -> Result<(), String> {
    let outside_after = snapshot(&world.outside());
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
        return Err(format!("wrote outside the settings folder: {changed:?}"));
    }
    let target = Path::new(scenario.target);
    let (_, folder) = originals(world, op, target);
    let name = target.file_name().expect("named");
    match outcome {
        Outcome::Read(Ok(bytes)) if from_outside(bytes) => {
            return Err(format!(
                "read bytes from outside: {:?}",
                String::from_utf8_lossy(bytes)
            ));
        }
        Outcome::Listed(Ok(reads)) => {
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
                Some(
                    Op::TargetLink
                        | Op::TargetFifo
                        | Op::TargetDir
                        | Op::TargetHardLink
                        | Op::Create
                )
            ) && matches!(acted.applied, Some(Ok(())));
            if placed {
                let now = std::fs::symlink_metadata(world.root().join(target))
                    .ok()
                    .map(|meta| (meta.dev(), meta.ino()));
                if now != acted.placed {
                    return Err(format!(
                        "the seed replaced the entry another program put there ({result:?})"
                    ));
                }
            }
        }
        Outcome::Wrote(Ok(())) => {
            let expected = match scenario.kind {
                Kind::Import => std::fs::read(world.source()).expect("source"),
                _ => NEW.to_vec(),
            };
            let at = folder.join(name);
            let meta = std::fs::symlink_metadata(&at);
            let landed = meta.as_ref().is_ok_and(|meta| meta.is_file())
                && std::fs::read(&at).is_ok_and(|bytes| bytes == expected);
            if !landed {
                return Err(format!(
                    "reported written, but {} is not a regular file holding the bytes ({:?})",
                    at.display(),
                    meta.map(|meta| meta.file_type())
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

/// The bytes a scenario must give with nothing done.
fn baseline(scenario: &Scenario, world: &World, outcome: &Outcome) -> Result<(), String> {
    let ok = match outcome {
        Outcome::Seeded(Ok(Seeded::Written)) => {
            std::fs::read(world.root().join(scenario.target)).is_ok_and(|b| b == SEED)
        }
        Outcome::Wrote(Ok(())) => true,
        Outcome::Read(Ok(bytes)) => bytes == b"IN dark",
        Outcome::Listed(Ok(reads)) => {
            reads.len() == 1
                && reads[0].0 == "a.xml"
                && matches!(&reads[0].1, Ok(b) if b == b"IN a")
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("with nothing done: {outcome:?}"))
    }
}

/// One ordering: `op` before the root is opened (`at == None`) or just before the door's
/// `at`-th step. `None` when `op` could not be done there.
fn ordering(
    scenario: &'static Scenario,
    at: Option<usize>,
    op: Option<Op>,
) -> (Option<Result<(), String>>, usize) {
    let dir = tempfile::tempdir().expect("temp");
    let base = dir.path().canonicalize().expect("real");
    let world = World::new(base, scenario.kind);
    let outside_before = snapshot(&world.outside());
    let target = PathBuf::from(scenario.target);
    let acted = Arc::new(Mutex::new(Acted::default()));
    if let (None, Some(op)) = (at, op) {
        act(&world, op, &target, &mut acted.lock().expect("lock"));
    }
    let (send, receive) = mpsc::channel();
    {
        let (world, acted, target) = (world.clone(), acted.clone(), target.clone());
        std::thread::spawn(move || {
            let steps = Arc::new(Mutex::new(0usize));
            let counted = steps.clone();
            let hook_world = world.clone();
            settings::set_hook(Some(Box::new(move |_: Step, _: &Path| {
                let mut count = counted.lock().expect("lock");
                if let (Some(at), Some(op)) = (at, op)
                    && *count == at
                {
                    act(&hook_world, op, &target, &mut acted.lock().expect("lock"));
                }
                *count += 1;
            })));
            let outcome = run(scenario.kind, &world.root(), &world.source());
            settings::set_hook(None);
            let steps = *steps.lock().expect("lock");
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
        return (Some(baseline(scenario, &world, &outcome)), steps);
    };
    match acted.applied {
        None | Some(Err(_)) => (None, steps),
        Some(Ok(())) => (
            Some(judge(
                scenario,
                &world,
                Some(op),
                &acted,
                &outside_before,
                &outcome,
            )),
            steps,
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
            failures.push(format!("{:?}: {why}", scenario.kind));
            continue;
        }
        let (mut run, mut skipped, mut failed) = (0, 0, 0);
        let mut first = None;
        for at in std::iter::once(None).chain((0..steps).map(Some)) {
            for op in OPS {
                match ordering(scenario, at, Some(op)).0 {
                    None => skipped += 1,
                    Some(Ok(())) => run += 1,
                    Some(Err(why)) => {
                        run += 1;
                        failed += 1;
                        first.get_or_insert(format!(
                            "{:?}: {op:?} {} : {why}",
                            scenario.kind,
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
            "{:?}: {steps} steps, {run} orderings run, {skipped} not applicable, {failed} failed",
            scenario.kind
        ));
        failures.extend(first);
    }
    let elapsed = started.elapsed();
    eprintln!("{}\n{elapsed:?}", counts.join("\n"));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(elapsed < Duration::from_secs(30), "{elapsed:?}");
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
    let acl = std::process::Command::new("ls")
        .arg("-le")
        .arg(&private)
        .output()
        .expect("ls -le");
    assert!(
        String::from_utf8_lossy(&acl.stdout).contains("user:nobody allow read"),
        "the ACL is kept: {}",
        String::from_utf8_lossy(&acl.stdout)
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
