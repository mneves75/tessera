//! Making a run's snapshot: a filtered clone of the vault (Agents Notes), or the text of open
//! documents (Tessera), plus the baseline copy and hashes.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pulldown_cmark::{Event, Options, Parser, Tag};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::changeset::{Race, race};
use crate::dir::{Dir, Kind};
use crate::exclude::{NodeId, is_disallowed, is_trash};
use crate::{Error, ExcludeSet, RelPath, RunWorkspace, hash, io_error};

/// How a scope splits the vault's files.
struct Plan {
    kept: Vec<Walked>,
    excluded: Vec<RelPath>,
    out_of_scope: Vec<RelPath>,
    hard_linked: Vec<RelPath>,
    skipped: Vec<PathBuf>,
}

/// An exclusion as one walk sees it: a file is excluded when it, or a folder it lies in, is
/// spelled as an excluded path or is the entry an excluded path names on disk.
struct Excluded<'a> {
    set: &'a ExcludeSet,
    entries: HashSet<NodeId>,
    nodes: &'a HashMap<String, NodeId>,
}

impl Excluded<'_> {
    fn contains(&self, path: &RelPath) -> bool {
        if self.set.contains(path) {
            return true;
        }
        if self.entries.is_empty() {
            return false;
        }
        let path = path.as_str();
        path.match_indices('/')
            .map(|(at, _)| &path[..at])
            .chain([path])
            .any(|prefix| {
                self.nodes
                    .get(prefix)
                    .is_some_and(|node| self.entries.contains(node))
            })
    }
}

fn plan(vault: &Path, scope: &Scope, exclude: &ExcludeSet) -> Result<Plan, Error> {
    let found = walk(vault)?;
    let exclude = Excluded {
        set: exclude,
        entries: exclude.entries_in(vault)?,
        nodes: &found.nodes,
    };
    let exclude = &exclude;
    let orphans = orphaned_attachments(vault, &found.files, &found.trashed_notes, exclude)?;
    let carried = scoped_attachments(vault, &found.files, scope, exclude)?;
    let mut plan = Plan {
        kept: Vec::new(),
        excluded: Vec::new(),
        out_of_scope: Vec::new(),
        hard_linked: Vec::new(),
        skipped: found.invalid,
    };
    for file in found.files {
        if !scope.contains(&file.path) && !carried.contains(&file.path) {
            plan.out_of_scope.push(file.path);
        } else if exclude.contains(&file.path) || orphans.contains(&file.path) {
            plan.excluded.push(file.path);
        } else if file.links > 1 {
            plan.hard_linked.push(file.path);
        } else {
            plan.kept.push(file);
        }
    }
    Ok(plan)
}

/// The notes a run on `scope` would send and the excluded notes it would leave out, hard-linked
/// ones (see [`SnapshotReport::hard_linked`]) among them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScopeCount {
    pub notes: usize,
    pub excluded: usize,
}

/// Counts what a snapshot of `vault`'s `scope` would hold, copying nothing.
pub fn count(vault: &Path, scope: &Scope, exclude: &ExcludeSet) -> Result<ScopeCount, Error> {
    let plan = plan(vault, scope, exclude)?;
    Ok(ScopeCount {
        notes: plan.kept.iter().filter(|file| is_note(&file.path)).count(),
        excluded: plan
            .excluded
            .iter()
            .chain(&plan.hard_linked)
            .filter(|file| is_note(file))
            .count(),
    })
}

/// What a vault snapshot took and left out.
#[derive(Clone, Debug, Default)]
pub struct SnapshotReport {
    /// Files in the snapshot.
    pub files: usize,
    /// Excluded notes, and attachments only excluded notes reference.
    pub excluded: Vec<RelPath>,
    /// Files the scope left out: outside the folder or not the note, less the attachments
    /// an in-scope note references.
    pub out_of_scope: Vec<RelPath>,
    /// Files another name also links to (`st_nlink` above one), left out: the other name may be
    /// an excluded note, anywhere on the volume.
    pub hard_linked: Vec<RelPath>,
    /// Files whose names a run cannot carry (not UTF-8, not NFC, lookalike characters).
    pub skipped: Vec<PathBuf>,
    /// Files cloned (`clonefile`, `FICLONE`) and files copied byte by byte.
    pub cloned: usize,
    pub copied: usize,
}

/// What of the vault a run sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every file.
    Vault,
    /// The files under a folder.
    Folder(RelPath),
    /// One note.
    Note(RelPath),
}

impl Scope {
    fn contains(&self, path: &RelPath) -> bool {
        match self {
            Scope::Vault => true,
            Scope::Folder(folder) => path.is_within(folder),
            Scope::Note(note) => path == note,
        }
    }
}

/// One open document for a Tessera snapshot: its current text, unsaved edits included.
#[derive(Clone, Debug)]
pub struct Document {
    /// `None` for a document never saved, such as "new 1".
    pub path: Option<PathBuf>,
    pub title: String,
    pub text: String,
}

/// Where a Tessera snapshot file came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DocumentSource {
    File(PathBuf),
    Untitled(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyMethod {
    Cloned,
    Copied,
}

/// A vault file the walk found: the folder it was listed in, its name there, and the node and
/// link count the listing gave.
struct Walked {
    path: RelPath,
    folder: Arc<Dir>,
    name: OsString,
    node: NodeId,
    links: u64,
}

impl Walked {
    /// The file, opened from its folder's descriptor, when it is still the node the walk found;
    /// with `alone`, also when no other name links to it.
    fn open(&self, vault: &Path, alone: bool) -> Result<File, Error> {
        let path = vault.join(self.path.as_str());
        let changed = || Error::ChangedDuringSnapshot(self.path.clone());
        let (file, found) = self
            .folder
            .file(&self.name)
            .map_err(io_error(&path))?
            .ok_or_else(changed)?;
        if NodeId::of(&found) != self.node || (alone && found.nlink() > 1) {
            return Err(changed());
        }
        Ok(file)
    }

    fn text(&self, vault: &Path) -> Result<String, Error> {
        let mut bytes = Vec::new();
        self.open(vault, false)?
            .read_to_end(&mut bytes)
            .map_err(io_error(&vault.join(self.path.as_str())))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// A Markdown/text note found inside the root `Trash/` folder, read strictly through its folder
/// descriptor to mark attachments only trashed notes reference (never included in any snapshot).
struct TrashedNote {
    folder: Arc<Dir>,
    name: OsString,
    path: PathBuf,
}

impl TrashedNote {
    fn text(&self) -> Result<String, Error> {
        let Some((mut file, _)) = self.folder.file(&self.name).map_err(io_error(&self.path))?
        else {
            return Ok(String::new());
        };
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(io_error(&self.path))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// The files under `root` a run may carry, listed and opened through descriptors from `root`'s.
/// Hidden entries, the root's `Trash/`, links and special files are passed over and never
/// followed; names a [`RelPath`] refuses go to `invalid`. Notes under `Trash/` are kept separately
/// only so attachments exclusive to them stay out of snapshots.
#[derive(Default)]
struct Walk {
    files: Vec<Walked>,
    trashed_notes: Vec<TrashedNote>,
    invalid: Vec<PathBuf>,
    /// Every folder and file walked, by relative path.
    nodes: HashMap<String, NodeId>,
}

fn walk(root: &Path) -> Result<Walk, Error> {
    let mut found = Walk::default();
    let folder = Arc::new(Dir::open(root).map_err(io_error(root))?);
    walk_into(root, &folder, "", &mut found)?;
    found.files.sort_by(|a, b| a.path.cmp(&b.path));
    found.invalid.sort();
    Ok(found)
}

fn walk_into(root: &Path, folder: &Arc<Dir>, prefix: &str, found: &mut Walk) -> Result<(), Error> {
    // For messages only: nothing is opened by this path.
    let place = if prefix.is_empty() {
        root.to_path_buf()
    } else {
        root.join(prefix)
    };
    for entry in folder.entries().map_err(io_error(&place))? {
        let path = place.join(&entry.name);
        let Some(name) = entry.name.to_str() else {
            found.invalid.push(path);
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if prefix.is_empty() && is_trash(name) {
            if matches!(entry.kind, Kind::Folder)
                && let Some(sub) = folder.folder(&entry.name).map_err(io_error(&path))?
            {
                walk_trash_notes(&Arc::new(sub), &path, &mut found.trashed_notes)?;
            }
            continue;
        }
        let relative = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        match entry.kind {
            Kind::Other => {}
            Kind::Folder => {
                found.nodes.insert(relative.clone(), entry.node);
                // `None`: swapped for a link since the listing, left out unfollowed.
                if let Some(sub) = folder.folder(&entry.name).map_err(io_error(&path))? {
                    walk_into(root, &Arc::new(sub), &relative, found)?;
                }
            }
            Kind::File => {
                found.nodes.insert(relative.clone(), entry.node);
                match RelPath::new(&relative) {
                    Ok(file) => found.files.push(Walked {
                        path: file,
                        folder: Arc::clone(folder),
                        name: entry.name,
                        node: entry.node,
                        links: entry.links,
                    }),
                    Err(_) => found.invalid.push(path),
                }
            }
        }
    }
    Ok(())
}

fn walk_trash_notes(
    folder: &Arc<Dir>,
    place: &Path,
    notes: &mut Vec<TrashedNote>,
) -> Result<(), Error> {
    for entry in folder.entries().map_err(io_error(place))? {
        let Some(name) = entry.name.to_str() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = place.join(&entry.name);
        match entry.kind {
            Kind::Other => {}
            Kind::Folder => {
                if let Some(sub) = folder.folder(&entry.name).map_err(io_error(&path))? {
                    walk_trash_notes(&Arc::new(sub), &path, notes)?;
                }
            }
            Kind::File if is_note_name(name) => {
                notes.push(TrashedNote {
                    folder: Arc::clone(folder),
                    name: entry.name,
                    path,
                });
            }
            Kind::File => {}
        }
    }
    Ok(())
}

fn is_note_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".md", ".markdown", ".txt"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

fn is_note(path: &RelPath) -> bool {
    is_note_name(path.file_name())
}

/// An attachment is a file under an `i/` or `files/` folder, at any depth.
fn is_attachment(path: &RelPath) -> bool {
    let mut folders = path.as_str().split('/').rev().skip(1);
    folders.any(|folder| folder == "i" || folder == "files")
}

/// Whether `text` names `attachment` by its relative path or its file name (also with spaces as
/// `%20`), as a whole name: not inside a longer word. Loose on purpose, and only asked of notes
/// that stay out: any mention there leaves more out, never less.
fn references(text: &str, attachment: &RelPath) -> bool {
    let name = attachment.file_name();
    [
        attachment.as_str().to_owned(),
        name.to_owned(),
        name.replace(' ', "%20"),
    ]
    .iter()
    .any(|needle| {
        text.match_indices(needle.as_str()).any(|(at, _)| {
            let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
            let before = text[..at].chars().next_back();
            let after = text[at + needle.len()..].chars().next();
            !before.is_some_and(word) && !after.is_some_and(char::is_alphanumeric)
        })
    })
}

/// The vault paths `note`'s Markdown links and images point at, as the parser reads them: a path
/// in prose, code or an HTML comment is text, not a link. Each destination resolves once, from
/// the note's folder, as the preview resolves an image (`load_vault_image` in agentnotes): a
/// `/`-led path, a URL, an anchor or a path climbing out of the vault points at nothing here.
fn link_targets(text: &str, note: &RelPath) -> BTreeSet<String> {
    let mut folder: Vec<&str> = note.as_str().split('/').collect();
    folder.pop();
    let mut targets = BTreeSet::new();
    for event in Parser::new_ext(text, Options::empty()) {
        let (Event::Start(Tag::Link { dest_url, .. }) | Event::Start(Tag::Image { dest_url, .. })) =
            event
        else {
            continue;
        };
        let Some(destination) = local_path(&dest_url) else {
            continue;
        };
        if !destination.starts_with(['/', '\\']) {
            targets.extend(resolve(&folder, &destination));
        }
    }
    targets
}

/// The files `note`'s links open, by identity: a target the walk met by that spelling, else the
/// entry the file system opens for it, looked up a name at a time and never through a link. On a
/// volume that ignores case, "i/foto.png" is then the "i/Foto.png" the walk listed.
fn linked_files(
    vault: &Path,
    text: &str,
    note: &RelPath,
    nodes: &HashMap<String, NodeId>,
) -> HashSet<NodeId> {
    link_targets(text, note)
        .into_iter()
        .filter_map(|target| {
            nodes
                .get(&target)
                .copied()
                .or_else(|| file_at(vault, &target))
        })
        .collect()
}

/// The regular file at `rel` under `vault`, with no link on the way.
fn file_at(vault: &Path, rel: &str) -> Option<NodeId> {
    let mut current = vault.to_path_buf();
    let mut found = None;
    for part in rel.split('/') {
        current.push(part);
        let entry = fs::symlink_metadata(&current).ok()?;
        if entry.file_type().is_symlink() {
            return None;
        }
        found = Some(entry);
    }
    found
        .filter(fs::Metadata::is_file)
        .map(|entry| NodeId::of(&entry))
}

/// A link destination as a path in the vault, percent-decoded as the preview decodes it (only
/// `%` and two hex digits; bytes that are not UTF-8 become U+FFFD) and in NFC, less its
/// `#fragment` and `?query`; `None` for a URL (a scheme or `//host`) or a bare anchor.
fn local_path(destination: &str) -> Option<String> {
    let path = destination.split(['#', '?']).next().unwrap_or_default();
    let before_slash = path.split('/').next().unwrap_or_default();
    if path.is_empty() || path.starts_with("//") || before_slash.contains(':') {
        return None;
    }
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .filter(|pair| pair.iter().all(u8::is_ascii_hexdigit))
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[at], hex) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                at += 3;
            }
            (byte, _) => {
                decoded.push(byte);
                at += 1;
            }
        }
    }
    Some(String::from_utf8_lossy(&decoded).nfc().collect())
}

/// `destination` from the folder `base`, `.` and `..` applied; `None` when it climbs out of the
/// vault or names its root.
fn resolve(base: &[&str], destination: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.to_vec();
    for part in destination.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Attachments outside `scope` that an in-scope note `exclude` keeps links to. Only files that
/// are not notes come along.
fn scoped_attachments(
    vault: &Path,
    files: &[Walked],
    scope: &Scope,
    exclude: &Excluded<'_>,
) -> Result<BTreeSet<RelPath>, Error> {
    if *scope == Scope::Vault {
        return Ok(BTreeSet::new());
    }
    let candidates: Vec<&Walked> = files
        .iter()
        .filter(|file| {
            is_attachment(&file.path) && !is_note(&file.path) && !scope.contains(&file.path)
        })
        .collect();
    let mut found = BTreeSet::new();
    for note in files.iter().filter(|file| {
        is_note(&file.path) && scope.contains(&file.path) && !left_out(file, exclude)
    }) {
        let targets = linked_files(vault, &note.text(vault)?, &note.path, exclude.nodes);
        found.extend(
            candidates
                .iter()
                .filter(|attachment| targets.contains(&attachment.node))
                .map(|attachment| attachment.path.clone()),
        );
    }
    Ok(found)
}

/// Whether `file` stays out of the snapshot whatever the scope: excluded, or hard-linked, so
/// possibly an excluded note under another name.
fn left_out(file: &Walked, exclude: &Excluded<'_>) -> bool {
    file.links > 1 || exclude.contains(&file.path)
}

/// Attachments that only notes left out (excluded, hard-linked, or in `Trash/`) reference: a link
/// or a mention there marks one, and only a real link from a note the snapshot takes keeps it.
fn orphaned_attachments(
    vault: &Path,
    files: &[Walked],
    trashed_notes: &[TrashedNote],
    exclude: &Excluded<'_>,
) -> Result<BTreeSet<RelPath>, Error> {
    let candidates: Vec<&Walked> = files
        .iter()
        .filter(|file| is_attachment(&file.path) && !exclude.contains(&file.path))
        .collect();
    let mut by_excluded = vec![false; candidates.len()];
    let mut by_included = vec![false; candidates.len()];
    for note in files.iter().filter(|file| is_note(&file.path)) {
        let text = note.text(vault)?;
        let targets = linked_files(vault, &text, &note.path, exclude.nodes);
        let left_out = left_out(note, exclude);
        for (at, attachment) in candidates.iter().enumerate() {
            let linked = targets.contains(&attachment.node);
            if left_out {
                by_excluded[at] = by_excluded[at] || linked || references(&text, &attachment.path);
            } else {
                by_included[at] = by_included[at] || linked;
            }
        }
    }
    for note in trashed_notes {
        let text = note.text()?;
        let targets: HashSet<NodeId> = Parser::new_ext(&text, Options::empty())
            .filter_map(|event| match event {
                Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                    local_path(&dest_url)
                }
                _ => None,
            })
            .filter(|dest| !dest.starts_with(['/', '\\']))
            .filter_map(|dest| resolve(&[], &dest))
            .filter_map(|target| {
                exclude
                    .nodes
                    .get(&target)
                    .copied()
                    .or_else(|| file_at(vault, &target))
            })
            .collect();
        for (at, attachment) in candidates.iter().enumerate() {
            if targets.contains(&attachment.node) || references(&text, &attachment.path) {
                by_excluded[at] = true;
            }
        }
    }
    Ok(candidates
        .into_iter()
        .zip(by_excluded.iter().zip(&by_included))
        .filter(|(_, (excluded, included))| **excluded && !**included)
        .map(|(attachment, _)| attachment.path.clone())
        .collect())
}

impl RunWorkspace {
    /// Agents Notes: a new run `id` under `data` whose snapshot is `vault`'s `scope`, cloned
    /// where the file system can, less hidden entries, `Trash/`, links, `exclude` and the
    /// attachments only excluded notes use. Outside the scope, only the attachments an
    /// in-scope note references come along.
    pub fn from_vault(
        data: &Path,
        id: &str,
        vault: &Path,
        scope: &Scope,
        exclude: &ExcludeSet,
    ) -> Result<(RunWorkspace, SnapshotReport), Error> {
        Self::from_vault_with(data, id, vault, scope, exclude, true)
    }

    /// [`RunWorkspace::from_vault`]; `allow_clone` false forces the plain copy (the test seam).
    pub(crate) fn from_vault_with(
        data: &Path,
        id: &str,
        vault: &Path,
        scope: &Scope,
        exclude: &ExcludeSet,
        allow_clone: bool,
    ) -> Result<(RunWorkspace, SnapshotReport), Error> {
        let vault = fs::canonicalize(vault).map_err(io_error(vault))?;
        let data_real = fs::canonicalize(data).map_err(io_error(data))?;
        if data_real.starts_with(&vault) {
            return Err(Error::SnapshotInsideVault);
        }
        let mut run = RunWorkspace::create(data, id)?;
        match run.fill_from_vault(&vault, scope, exclude, allow_clone) {
            Ok(report) => Ok((run, report)),
            Err(error) => {
                // The half-made run holds vault bytes: it goes now rather than at the sweep.
                let _ = fs::remove_dir_all(&run.dir);
                Err(error)
            }
        }
    }

    fn fill_from_vault(
        &mut self,
        vault: &Path,
        scope: &Scope,
        exclude: &ExcludeSet,
        allow_clone: bool,
    ) -> Result<SnapshotReport, Error> {
        let plan = plan(vault, scope, exclude)?;
        let mut report = SnapshotReport {
            skipped: plan.skipped,
            excluded: plan.excluded,
            out_of_scope: plan.out_of_scope,
            hard_linked: plan.hard_linked,
            ..SnapshotReport::default()
        };
        let snapshot = self.snapshot_dir();
        let mut kept = Vec::new();
        for file in plan.kept {
            let source = vault.join(file.path.as_str());
            let target = snapshot.join(file.path.as_str());
            make_parent(&target)?;
            race(Race::Copy, &source);
            let from = file.open(vault, true)?;
            match copy_from(&from, &source, &target, allow_clone)? {
                CopyMethod::Cloned => report.cloned += 1,
                CopyMethod::Copied => report.copied += 1,
            }
            kept.push(file.path);
        }
        report.files = kept.len();
        self.record_baseline(&kept, allow_clone)?;
        Ok(report)
    }

    /// Tessera: a new run `id` under `data` whose snapshot holds each document's text. Saved
    /// documents go at the top by file name, unsaved ones under `untitled/`; [`documents`] maps
    /// each back. No snapshot path is a document's real path.
    ///
    /// [`documents`]: RunWorkspace::documents
    pub fn from_documents(
        data: &Path,
        id: &str,
        documents: &[Document],
    ) -> Result<RunWorkspace, Error> {
        let mut run = RunWorkspace::create(data, id)?;
        let result = run.fill_from_documents(documents);
        match result {
            Ok(()) => Ok(run),
            Err(error) => {
                let _ = fs::remove_dir_all(&run.dir);
                Err(error)
            }
        }
    }

    fn fill_from_documents(&mut self, documents: &[Document]) -> Result<(), Error> {
        let snapshot = self.snapshot_dir();
        let run_real = fs::canonicalize(&self.dir).map_err(io_error(&self.dir))?;
        let mut names = Vec::new();
        for document in documents {
            let (wanted, source) = match &document.path {
                Some(path) => {
                    let real = fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                    if path.starts_with(&self.dir) || real.starts_with(&run_real) {
                        return Err(Error::RealPathInRun(path.clone()));
                    }
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    (clean_name(&name), DocumentSource::File(path.clone()))
                }
                None => (
                    format!("untitled/{}", clean_name(&document.title)),
                    DocumentSource::Untitled(document.title.clone()),
                ),
            };
            let name = unique_name(&wanted, &names)?;
            let target = snapshot.join(name.as_str());
            if document.path.as_deref() == Some(target.as_path()) {
                return Err(Error::RealPathInRun(target));
            }
            make_parent(&target)?;
            fs::write(&target, &document.text).map_err(io_error(&target))?;
            self.manifest.documents.insert(name.clone(), source);
            names.push(name);
        }
        names.sort();
        self.record_baseline(&names, true)
    }

    /// Copies each snapshot file into the baseline folder and records its hash.
    fn record_baseline(&mut self, files: &[RelPath], allow_clone: bool) -> Result<(), Error> {
        let (snapshot, baseline) = (self.snapshot_dir(), self.baseline_dir());
        for file in files {
            let target = baseline.join(file.as_str());
            make_parent(&target)?;
            copy_file(&snapshot.join(file.as_str()), &target, allow_clone)?;
            let bytes = fs::read(&target).map_err(io_error(&target))?;
            self.manifest.baseline.insert(file.clone(), hash(&bytes));
        }
        self.save_manifest()
    }
}

/// A file name a run can carry: NFC, without separators, controls or lookalikes, not hidden,
/// and never `untitled` or `Trash`, whose names the snapshot keeps for itself.
fn clean_name(name: &str) -> String {
    let cleaned: String = name
        .nfc()
        .map(|c| if c == '/' || is_disallowed(c) { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim();
    let reserved = cleaned.eq_ignore_ascii_case("untitled") || is_trash(cleaned);
    if cleaned.is_empty() || cleaned.chars().all(|c| c == '.') {
        "document".to_owned()
    } else if cleaned.starts_with('.') || reserved {
        format!("_{cleaned}")
    } else {
        cleaned.to_owned()
    }
}

/// `wanted`, or `stem 2.ext`, `stem 3.ext`… when an earlier document took it.
fn unique_name(wanted: &str, taken: &[RelPath]) -> Result<RelPath, Error> {
    let (stem, extension) = match wanted.rfind('.') {
        Some(dot) if dot > wanted.rfind('/').map_or(0, |slash| slash + 1) => wanted.split_at(dot),
        _ => (wanted, ""),
    };
    for attempt in 1..=10_000 {
        let candidate = if attempt == 1 {
            wanted.to_owned()
        } else {
            format!("{stem} {attempt}{extension}")
        };
        let name = RelPath::new(&candidate).map_err(|reason| Error::InvalidPath {
            path: candidate.clone(),
            reason,
        })?;
        if !taken.contains(&name) {
            return Ok(name);
        }
    }
    Err(Error::InvalidPath {
        path: wanted.to_owned(),
        reason: crate::PathError::Empty,
    })
}

pub(crate) fn make_parent(path: &Path) -> Result<(), Error> {
    match path.parent() {
        Some(parent) => fs::create_dir_all(parent).map_err(io_error(parent)),
        None => Ok(()),
    }
}

/// Copies `source` (never through a link) to the new file `target`, as [`copy_from`] does.
pub(crate) fn copy_file(
    source: &Path,
    target: &Path,
    allow_clone: bool,
) -> Result<CopyMethod, Error> {
    let from = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(source)
        .map_err(io_error(source))?;
    copy_from(&from, source, target, allow_clone)
}

/// Copies the open file `from` (`source` names it in messages) to the new file `target`: a
/// clone when `allow_clone` and the file system can, else a plain copy. Clone failures that mean
/// "not here" (another volume, a file system without clones) fall back; others are errors.
fn copy_from(
    from: &File,
    source: &Path,
    target: &Path,
    allow_clone: bool,
) -> Result<CopyMethod, Error> {
    if allow_clone {
        match clone_file(from, target) {
            Ok(()) => return Ok(CopyMethod::Cloned),
            Err(error) if clone_unsupported(&error) => {}
            Err(error) => return Err(io_error(source)(error)),
        }
    }
    let mut to = File::options()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(io_error(target))?;
    io::copy(&mut &*from, &mut to).map_err(io_error(target))?;
    to.sync_all().map_err(io_error(target))?;
    Ok(CopyMethod::Copied)
}

fn clone_unsupported(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EXDEV | libc::ENOTSUP | libc::EINVAL | libc::ENOSYS | libc::ENOTTY)
    ) || error.raw_os_error() == Some(libc::EOPNOTSUPP)
}

/// APFS: `fclonefileat(2)` from the open source, so no path to it is resolved again.
#[cfg(target_os = "macos")]
fn clone_file(from: &File, target: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let target = std::ffi::CString::new(target.as_os_str().as_bytes())
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: `from` owns an open descriptor for the whole call, and `target` is a NUL-terminated
    // `CString` alive across it; `fclonefileat` only reads them.
    let status =
        unsafe { libc::fclonefileat(from.as_raw_fd(), libc::AT_FDCWD, target.as_ptr(), 0) };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// btrfs (and XFS with reflinks): `ioctl(FICLONE)` from the open source.
#[cfg(target_os = "linux")]
fn clone_file(from: &File, target: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let to = File::options().write(true).create_new(true).open(target)?;
    // SAFETY: both descriptors are open and owned by `from` and `to` for the whole call;
    // FICLONE takes the source descriptor by value and touches no memory of ours.
    let status = unsafe { libc::ioctl(to.as_raw_fd(), libc::FICLONE, from.as_raw_fd()) };
    if status == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    drop(to);
    // The empty file this call made goes, so the fallback can create it.
    let _ = fs::remove_file(target);
    Err(error)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn clone_file(_from: &File, _target: &Path) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::ENOTSUP))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(path: &str) -> RelPath {
        RelPath::new(path).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    #[test]
    fn references_match_whole_names() {
        let attachment = rel("i/a.png");
        assert!(references("![](i/a.png)", &attachment));
        assert!(references("veja a.png.", &attachment));
        assert!(!references("veja data.png", &attachment));
        assert!(!references("veja a.pngx", &attachment));
        assert!(references("![](i/foto%201.png)", &rel("i/foto 1.png")));
    }

    #[test]
    fn link_targets_are_real_links_resolved_in_the_vault() {
        let note = rel("proj/a.md");
        let targets = |text: &str| link_targets(text, &note).into_iter().collect::<Vec<_>>();
        assert_eq!(targets("![](i/foto%201.png)"), vec!["proj/i/foto 1.png"]);
        assert_eq!(targets("![](<../i/foto 1.png>)."), vec!["i/foto 1.png"]);
        assert_eq!(targets("[x](a.pdf?v=2#p)"), vec!["proj/a.pdf"]);
        assert_eq!(targets("[x](o%CC%82nibus.md)"), vec!["proj/\u{f4}nibus.md"]);
        for text in [
            "[x](/files/a.pdf)",
            "[x](\\files\\a.pdf)",
            "veja i/foto 1.png",
            "`![](i/a.png)`",
            "[x](https://example.com/i/a.png)",
            "[x](mailto:a@b.c)",
            "[x](//host/i/a.png)",
            "[x](#titulo)",
            "![](../../i/a.png)",
        ] {
            assert!(targets(text).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn an_excluded_note_marks_the_file_its_link_names_under_any_spelling() {
        let vault = tempfile::tempdir().expect("vault");
        let root = vault.path();
        fs::write(root.join("Segredo.md"), "![](i/foto.png)").expect("note");
        fs::write(root.join("aberta.md"), "nada").expect("note");
        fs::create_dir(root.join("i")).expect("i/");
        fs::write(root.join("i/Foto.png"), "bytes").expect("attachment");
        // A volume that ignores case opens "i/foto.png" as "i/Foto.png". Where the volume heeds
        // case, a second name of the same file stands in for that alias.
        if fs::symlink_metadata(root.join("i/foto.png")).is_err() {
            fs::hard_link(root.join("i/Foto.png"), root.join("i/foto.png")).expect("alias");
        }
        let found = walk(root).expect("walk");
        let set = ExcludeSet::new([rel("Segredo.md")]);
        let exclude = Excluded {
            set: &set,
            entries: set.entries_in(root).expect("entries"),
            nodes: &found.nodes,
        };
        let orphans = orphaned_attachments(root, &found.files, &found.trashed_notes, &exclude)
            .expect("orphans");
        assert!(orphans.contains(&rel("i/Foto.png")), "{orphans:?}");
    }

    /// The preview decodes a link as `percent_decode` in `agentnotes/src/preview/parse.rs` does:
    /// an escape of a byte that is not UTF-8 opens the file named with U+FFFD, and an escape that
    /// is not two hex digits stays as written. The file an excluded note's link opens there is
    /// the one left out here.
    #[test]
    fn an_excluded_note_marks_the_file_the_preview_opens_for_an_odd_escape() {
        let vault = tempfile::tempdir().expect("vault");
        let root = vault.path();
        fs::write(root.join("Segredo.md"), "![](i/a%FF.png) ![](i/b%+1.png)").expect("note");
        fs::write(root.join("aberta.md"), "nada").expect("note");
        fs::create_dir(root.join("i")).expect("i/");
        fs::write(root.join("i/a\u{FFFD}.png"), "bytes").expect("attachment");
        fs::write(root.join("i/b%+1.png"), "bytes").expect("attachment");
        let found = walk(root).expect("walk");
        let set = ExcludeSet::new([rel("Segredo.md")]);
        let exclude = Excluded {
            set: &set,
            entries: set.entries_in(root).expect("entries"),
            nodes: &found.nodes,
        };
        let orphans = orphaned_attachments(root, &found.files, &found.trashed_notes, &exclude)
            .expect("orphans");
        assert!(orphans.contains(&rel("i/a\u{FFFD}.png")), "{orphans:?}");
        assert!(orphans.contains(&rel("i/b%+1.png")), "{orphans:?}");
    }

    #[test]
    fn attachments_live_under_i_or_files() {
        assert!(is_attachment(&rel("i/a.png")));
        assert!(is_attachment(&rel("pasta/files/b.pdf")));
        assert!(!is_attachment(&rel("i.md")));
        assert!(!is_attachment(&rel("files")));
    }

    #[test]
    fn document_names_are_cleaned_and_unique() {
        assert_eq!(clean_name(".bashrc"), "_.bashrc");
        assert_eq!(clean_name("a/b"), "a_b");
        assert_eq!(clean_name(".."), "document");
        assert_eq!(clean_name("untitled"), "_untitled");
        assert_eq!(clean_name("Tra\u{17F}h"), "_Tra\u{17F}h");
        let taken = vec![rel("a.txt"), rel("a 2.txt")];
        assert_eq!(unique_name("a.txt", &taken).ok(), Some(rel("a 3.txt")));
        assert_eq!(
            unique_name("untitled/new 1", &[rel("untitled/new 1")]).ok(),
            Some(rel("untitled/new 1 2"))
        );
    }
}
