//! Making a run's snapshot: a filtered clone of the vault (Agents Notes), or the text of open
//! documents (Tessera), plus the baseline copy and hashes.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use pulldown_cmark::{Event, Options, Parser, Tag};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::changeset::{Race, has_race_hook, race};
use crate::dir::{Dir, Kind};
use crate::exclude::{NodeId, is_disallowed, is_trash};
use crate::link::{markdown_options, percent_decode, resolve_link};
use crate::{Error, ExcludeSet, RelPath, RunWorkspace, io_error};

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
    let context =
        crate::trash_context::load(vault).map_err(io_error(&vault.join(".agentnotes")))?;
    let (orphans, carried) = analyze_attachments(
        vault,
        &found.files,
        &found.trashed_notes,
        &found.skipped_notes,
        &context,
        scope,
        exclude,
    )?;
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

    /// Reads the entire note up to `limit` bytes, returning `Error::TooLarge` above `limit` so
    /// Markdown links and reference definitions are never lost across partial chunks or silently
    /// omitted.
    fn read_whole_strict(&self, vault: &Path, limit: usize) -> Result<String, Error> {
        let path = vault.join(self.path.as_str());
        read_whole_strict(self.open(vault, false)?, &path, limit)
    }
}

const MAX_NOTE_SCAN_BYTES: usize = 20 * 1024 * 1024;

fn read_whole_strict(file: File, path: &Path, limit: usize) -> Result<String, Error> {
    let mut buf = Vec::new();
    let read = file
        .take((limit + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(io_error(path))?;
    if read > limit {
        return Err(Error::TooLarge { bytes: read as u64 });
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// A Markdown/text note found inside the root `Trash/` folder (under any case-folded spelling),
/// read strictly through its folder descriptor to mark attachments only trashed notes reference
/// (never included in any snapshot).
struct TrashedNote {
    trash_root: Arc<Dir>,
    folder: Arc<Dir>,
    name: OsString,
    node: NodeId,
    rel_in_trash: String,
    path: PathBuf,
}

impl TrashedNote {
    fn read_whole_strict(&self) -> Result<Option<String>, Error> {
        let Some((file, _)) = self.folder.file(&self.name).map_err(io_error(&self.path))? else {
            return Ok(None);
        };
        read_whole_strict(file, &self.path, MAX_NOTE_SCAN_BYTES).map(Some)
    }
}

/// A Markdown/text note skipped because its filename is snapshot-ineligible (e.g. non-UTF-8,
/// non-NFC, or disallowed characters), scanned strictly to keep its exclusive attachments out
/// of snapshots.
struct SkippedNote {
    folder: Arc<Dir>,
    name: OsString,
    parent_folder: Vec<String>,
    path: PathBuf,
}

impl SkippedNote {
    fn read_whole_strict(&self) -> Result<Option<String>, Error> {
        let Some((file, _)) = self.folder.file(&self.name).map_err(io_error(&self.path))? else {
            return Ok(None);
        };
        read_whole_strict(file, &self.path, MAX_NOTE_SCAN_BYTES).map(Some)
    }
}

/// The files under `root` a run may carry, listed and opened through descriptors from `root`'s.
/// Hidden entries, the root's `Trash/`, links and special files are passed over and never
/// followed; names a [`RelPath`] refuses go to `invalid`. Notes under `Trash/` and skipped
/// note files are kept separately only so attachments exclusive to them stay out of snapshots.
#[derive(Default)]
struct Walk {
    files: Vec<Walked>,
    trashed_notes: Vec<TrashedNote>,
    skipped_notes: Vec<SkippedNote>,
    invalid: Vec<PathBuf>,
    /// Every folder and file walked, by relative path.
    nodes: HashMap<String, NodeId>,
}

fn walk(root: &Path) -> Result<Walk, Error> {
    let mut found = Walk::default();
    let folder = Arc::new(Dir::open(root).map_err(io_error(root))?);
    folder.verify_unshared_chain().map_err(io_error(root))?;
    walk_into(root, &folder, "", &mut found)?;
    found.files.sort_by(|a, b| a.path.cmp(&b.path));
    found.invalid.sort();
    Ok(found)
}

fn parent_segments(prefix: &str) -> Vec<String> {
    if prefix.is_empty() {
        Vec::new()
    } else {
        prefix.split('/').map(str::to_owned).collect()
    }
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
            found.invalid.push(path.clone());
            match entry.kind {
                Kind::File if is_note_name(&entry.name.to_string_lossy()) => {
                    found.skipped_notes.push(SkippedNote {
                        folder: Arc::clone(folder),
                        name: entry.name,
                        parent_folder: parent_segments(prefix),
                        path,
                    });
                }
                Kind::Folder => {
                    if let Some(sub) = folder.folder(&entry.name).map_err(io_error(&path))? {
                        let mut child_parent = parent_segments(prefix);
                        child_parent.push(entry.name.to_string_lossy().into_owned());
                        walk_skipped_notes(
                            &Arc::new(sub),
                            &path,
                            &child_parent,
                            &mut found.skipped_notes,
                        )?;
                    }
                }
                _ => {}
            }
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if prefix.is_empty() && is_trash(name) {
            if matches!(entry.kind, Kind::Folder)
                && let Some(sub) = folder.folder(&entry.name).map_err(io_error(&path))?
            {
                let trash_root = Arc::new(sub);
                walk_trash_notes(
                    &trash_root,
                    &trash_root,
                    &path,
                    "",
                    &mut found.trashed_notes,
                )?;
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
                    Err(_) => {
                        if is_note_name(name) {
                            found.skipped_notes.push(SkippedNote {
                                folder: Arc::clone(folder),
                                name: entry.name,
                                parent_folder: parent_segments(prefix),
                                path: path.clone(),
                            });
                        }
                        found.invalid.push(path);
                    }
                }
            }
        }
    }
    Ok(())
}

fn walk_skipped_notes(
    folder: &Arc<Dir>,
    place: &Path,
    parent_folder: &[String],
    notes: &mut Vec<SkippedNote>,
) -> Result<(), Error> {
    for entry in folder.entries().map_err(io_error(place))? {
        let lossy = entry.name.to_string_lossy();
        if lossy.starts_with('.') {
            continue;
        }
        let path = place.join(&entry.name);
        match entry.kind {
            Kind::Other => {}
            Kind::Folder => {
                if let Some(sub) = folder.folder(&entry.name).map_err(io_error(&path))? {
                    let mut child_parent = parent_folder.to_vec();
                    child_parent.push(lossy.into_owned());
                    walk_skipped_notes(&Arc::new(sub), &path, &child_parent, notes)?;
                }
            }
            Kind::File if is_note_name(&lossy) => {
                notes.push(SkippedNote {
                    folder: Arc::clone(folder),
                    name: entry.name,
                    parent_folder: parent_folder.to_vec(),
                    path,
                });
            }
            Kind::File => {}
        }
    }
    Ok(())
}

fn walk_trash_notes(
    trash_root: &Arc<Dir>,
    folder: &Arc<Dir>,
    place: &Path,
    rel_prefix: &str,
    notes: &mut Vec<TrashedNote>,
) -> Result<(), Error> {
    for entry in folder.entries().map_err(io_error(place))? {
        let lossy = entry.name.to_string_lossy();
        if lossy.starts_with('.') {
            continue;
        }
        let path = place.join(&entry.name);
        let rel_in_trash = if rel_prefix.is_empty() {
            lossy.as_ref().to_owned()
        } else {
            format!("{rel_prefix}/{lossy}")
        };
        match entry.kind {
            Kind::Other => {}
            Kind::Folder => {
                if let Some(sub) = folder.folder(&entry.name).map_err(io_error(&path))? {
                    walk_trash_notes(trash_root, &Arc::new(sub), &path, &rel_in_trash, notes)?;
                }
            }
            Kind::File if is_note_name(&lossy) => {
                notes.push(TrashedNote {
                    trash_root: Arc::clone(trash_root),
                    folder: Arc::clone(folder),
                    name: entry.name,
                    node: entry.node,
                    rel_in_trash,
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

fn eq_folded(name: &str, target: &str) -> bool {
    name.nfc()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .eq(target.chars())
}

fn eq_folded_pair(a: &str, b: &str) -> bool {
    let fold_a = a
        .nfc()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase);
    let fold_b = b
        .nfc()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase);
    fold_a.eq(fold_b)
}

/// An attachment is a file under an `i/` or `files/` folder (full Unicode case-folded NFC,
/// matching `is_trash`, case-insensitive volumes, and the importer), at any depth.
fn is_attachment(path: &RelPath) -> bool {
    let mut folders = path.as_str().split('/').rev().skip(1);
    folders.any(|folder| eq_folded(folder, "i") || eq_folded(folder, "files"))
}

/// `text` in NFC, then each character lowercased, uppercased and lowercased again: close to, not
/// exactly, Unicode full case folding, and the result may not be NFC again. Needles and notes go
/// through the same steps, so they compare alike.
/// Lowercasing first brings `ẞ` to `ß`, so both fold to `ss`. NFC sorts each run of combining
/// marks, so the cost is near-linear, bounded by the 20 MiB scan cap.
fn fold(text: &str) -> String {
    text.nfc()
        .flat_map(char::to_lowercase)
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect()
}

/// `text` as the prose fallback compares it: percent escapes decoded (bytes that are not UTF-8
/// become U+FFFD, as `resolve_link` decodes), then folded. Near-linear in the text (see `fold`).
fn fold_decoded(text: &str) -> String {
    fold(&String::from_utf8_lossy(&percent_decode(text)))
}

/// Whether `needle` occurs in `text` as a whole name: not inside a longer word.
fn contains_name(text: &str, needle: &str) -> bool {
    text.match_indices(needle).any(|(at, _)| {
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
        let before = text[..at].chars().next_back();
        let after = text[at + needle.len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// Precomputed search needles for an attachment path so inner loops do zero allocations: the
/// path and the name as written (the name also with spaces as `%20`), and both folded.
struct AttachmentNeedles {
    exact: Vec<String>,
    folded: Vec<String>,
}

impl AttachmentNeedles {
    fn new(attachment: &RelPath) -> Self {
        let (path, name) = (attachment.as_str(), attachment.file_name());
        let mut exact = vec![path.to_owned(), name.to_owned(), name.replace(' ', "%20")];
        exact.dedup();
        let mut folded = vec![fold(path), fold(name)];
        folded.dedup();
        Self { exact, folded }
    }

    /// Whether `text`, or `folded` (the same text through [`fold_decoded`]), names the
    /// attachment.
    fn matches(&self, text: &str, folded: &str) -> bool {
        self.exact.iter().any(|needle| contains_name(text, needle))
            || self
                .folded
                .iter()
                .any(|needle| contains_name(folded, needle))
    }
}

/// Whether `text` names `attachment` by its relative path or its file name as a whole name (not
/// inside a longer word): as written, with spaces as `%20`, or in any percent-escaped, NFC or
/// NFD, upper- or lowercase spelling. Loose on purpose, and only asked of notes that stay out:
/// any mention there leaves more out, never less.
#[cfg(test)]
fn references(text: &str, attachment: &RelPath) -> bool {
    AttachmentNeedles::new(attachment).matches(text, &fold_decoded(text))
}

/// The vault paths `note`'s Markdown links and images point at, as the parser reads them: a path
/// in prose, code or an HTML comment is text, not a link. Each destination resolves once, from
/// the note's folder, as the preview resolves an image (`load_vault_image` in agentnotes): a
/// `/`-led path, a URL, an anchor or a path climbing out of the vault points at nothing here.
fn link_targets(text: &str, note: &RelPath) -> BTreeSet<String> {
    let mut folder: Vec<&str> = note.as_str().split('/').collect();
    folder.pop();
    link_targets_in_folder(text, &folder)
}

/// The vault paths a note that is not left out links to, read as plain CommonMark only.
/// These are the links the keep and carry rules read, so this side stays as narrow as it was
/// before F-01: the preview's wider reading marks only the side that leaves files out.
fn included_link_targets(text: &str, note: &RelPath) -> BTreeSet<String> {
    let mut folder: Vec<&str> = note.as_str().split('/').collect();
    folder.pop();
    targets_read_with(text, &folder, &[Options::empty()])
}

/// The vault paths the Markdown links and images in `text` point at from the folder `folder`,
/// each destination resolved by [`resolve_link`], the rule Agents Notes' preview opens images by.
/// The text is read twice, with the preview's [`markdown_options`] (wikilinks, footnotes) and
/// with plain CommonMark, and the union kept, so neither reading can hide a link from marking.
/// Only notes left out are read this way: it marks what the snapshot leaves out.
pub fn link_targets_in_folder(text: &str, folder: &[&str]) -> BTreeSet<String> {
    targets_read_with(text, folder, &[markdown_options(), Options::empty()])
}

fn targets_read_with(text: &str, folder: &[&str], readings: &[Options]) -> BTreeSet<String> {
    let mut targets = BTreeSet::new();
    for &options in readings {
        for event in Parser::new_ext(text, options) {
            let (Event::Start(Tag::Link { dest_url, .. })
            | Event::Start(Tag::Image { dest_url, .. })) = event
            else {
                continue;
            };
            targets.extend(resolve_link(folder, &dest_url));
        }
    }
    targets
}

const MAX_FILE_CACHE_ENTRIES: usize = 2048;
const MAX_FILE_CACHE_KEY_LEN: usize = 512;

/// The files `note`'s links open, by identity: a target the walk met by that spelling, else the
/// entry the file system opens for it, looked up a name at a time and never through a link,
/// cached in a strictly bounded per-worker cache.
fn resolve_link_targets(
    vault: &Path,
    targets: &BTreeSet<String>,
    nodes: &HashMap<String, NodeId>,
    file_cache: &mut HashMap<String, Option<NodeId>>,
) -> HashSet<NodeId> {
    let mut resolved = HashSet::with_capacity(targets.len());
    for target in targets {
        if let Some(&node) = nodes.get(target) {
            resolved.insert(node);
            continue;
        }
        let node = if let Some(&cached) = file_cache.get(target) {
            cached
        } else {
            let found = file_at(vault, target);
            if target.len() <= MAX_FILE_CACHE_KEY_LEN && file_cache.len() < MAX_FILE_CACHE_ENTRIES {
                file_cache.insert(target.clone(), found);
            }
            found
        };
        if let Some(node) = node {
            resolved.insert(node);
        }
    }
    resolved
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

/// Whether `file` stays out of the snapshot whatever the scope: excluded, or hard-linked, so
/// possibly an excluded note under another name.
fn left_out(file: &Walked, exclude: &Excluded<'_>) -> bool {
    file.links > 1 || exclude.contains(&file.path)
}

struct IncludedChunk {
    processed: usize,
    by_included: Vec<bool>,
    carried: Vec<bool>,
}

struct IncludedInput<'a> {
    vault: &'a Path,
    scope: &'a Scope,
    nodes: &'a HashMap<String, NodeId>,
    by_node: &'a HashMap<NodeId, Vec<usize>>,
    carry_eligible: &'a [bool],
    att_count: usize,
}

fn scan_one_included(
    input: &IncludedInput<'_>,
    note: &Walked,
    chunk: &mut IncludedChunk,
    file_cache: &mut HashMap<String, Option<NodeId>>,
) -> Result<(), Error> {
    // Parse every scanned included note strictly as a whole document up to `MAX_NOTE_SCAN_BYTES`
    // so fenced code blocks, reference definitions, and shared/carried attachments are never lost
    // or silently omitted.
    let text = note.read_whole_strict(input.vault, MAX_NOTE_SCAN_BYTES)?;
    let raw = included_link_targets(&text, &note.path);
    let targets = resolve_link_targets(input.vault, &raw, input.nodes, file_cache);
    drop(raw);
    drop(text);
    mark_attachment_nodes(&targets, input.by_node, &mut chunk.by_included);
    if *input.scope != Scope::Vault && input.scope.contains(&note.path) {
        for node in &targets {
            if let Some(indices) = input.by_node.get(node) {
                for &at in indices {
                    if input.carry_eligible[at] {
                        chunk.carried[at] = true;
                    }
                }
            }
        }
    }
    chunk.processed += 1;
    Ok(())
}

struct IncludedResult {
    by_included: Vec<bool>,
    carried: Vec<bool>,
}

/// Scans included vault notes in bounded `O(workers * attachments)` memory.
fn scan_included_notes(
    input: &IncludedInput<'_>,
    notes: &[&Walked],
) -> Result<IncludedResult, Error> {
    let new_chunk = || IncludedChunk {
        processed: 0,
        by_included: vec![false; input.att_count],
        carried: vec![false; input.att_count],
    };
    if notes.len() < 24 {
        let mut chunk = new_chunk();
        let mut file_cache = HashMap::new();
        for &note in notes {
            scan_one_included(input, note, &mut chunk, &mut file_cache)?;
        }
        return Ok(IncludedResult {
            by_included: chunk.by_included,
            carried: chunk.carried,
        });
    }
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get().clamp(2, 8))
        .min(notes.len());
    let next = AtomicUsize::new(0);
    let per_worker = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(scope.spawn(|| -> Result<IncludedChunk, Error> {
                let mut chunk = new_chunk();
                let mut file_cache = HashMap::new();
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&note) = notes.get(idx) else {
                        break;
                    };
                    scan_one_included(input, note, &mut chunk, &mut file_cache)?;
                }
                Ok(chunk)
            }));
        }
        handles
            .into_iter()
            .map(|h| {
                h.join().map_err(|_| {
                    io_error(input.vault)(io::Error::other("snapshot parser worker panicked"))
                })
            })
            .collect::<Vec<_>>()
    });
    let mut by_included = vec![false; input.att_count];
    let mut carried = vec![false; input.att_count];
    let mut total_processed = 0usize;
    for worker_res in per_worker {
        let chunk = worker_res??;
        total_processed += chunk.processed;
        for at in 0..input.att_count {
            by_included[at] |= chunk.by_included[at];
            carried[at] |= chunk.carried[at];
        }
    }
    if total_processed != notes.len() {
        return Err(io_error(input.vault)(io::Error::other(
            "snapshot parser returned incomplete note count",
        )));
    }
    Ok(IncludedResult {
        by_included,
        carried,
    })
}

struct ExcludedChunk {
    processed: usize,
    by_excluded: Vec<bool>,
}

struct ExcludedInput<'a> {
    vault: &'a Path,
    nodes: &'a HashMap<String, NodeId>,
    by_node: &'a HashMap<NodeId, Vec<usize>>,
    needles: &'a [(usize, AttachmentNeedles)],
    att_count: usize,
}

fn scan_one_excluded(
    input: &ExcludedInput<'_>,
    note: &Walked,
    chunk: &mut ExcludedChunk,
    file_cache: &mut HashMap<String, Option<NodeId>>,
) -> Result<(), Error> {
    let text = note.read_whole_strict(input.vault, MAX_NOTE_SCAN_BYTES)?;
    let raw = link_targets(&text, &note.path);
    let targets = resolve_link_targets(input.vault, &raw, input.nodes, file_cache);
    drop(raw);
    mark_attachment_nodes(&targets, input.by_node, &mut chunk.by_excluded);
    if !input.needles.is_empty() {
        mark_prose_references_in_note(&text, input.needles, &mut chunk.by_excluded);
    }
    drop(text);
    chunk.processed += 1;
    Ok(())
}

fn scan_excluded_notes(input: &ExcludedInput<'_>, notes: &[&Walked]) -> Result<Vec<bool>, Error> {
    let new_chunk = || ExcludedChunk {
        processed: 0,
        by_excluded: vec![false; input.att_count],
    };
    if notes.len() < 24 {
        let mut chunk = new_chunk();
        let mut file_cache = HashMap::new();
        for &note in notes {
            scan_one_excluded(input, note, &mut chunk, &mut file_cache)?;
        }
        return Ok(chunk.by_excluded);
    }
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get().clamp(2, 8))
        .min(notes.len());
    let next = AtomicUsize::new(0);
    let per_worker = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(scope.spawn(|| -> Result<ExcludedChunk, Error> {
                let mut chunk = new_chunk();
                let mut file_cache = HashMap::new();
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&note) = notes.get(idx) else {
                        break;
                    };
                    scan_one_excluded(input, note, &mut chunk, &mut file_cache)?;
                }
                Ok(chunk)
            }));
        }
        handles
            .into_iter()
            .map(|h| {
                h.join().map_err(|_| {
                    io_error(input.vault)(io::Error::other("snapshot parser worker panicked"))
                })
            })
            .collect::<Vec<_>>()
    });
    let mut by_excluded = vec![false; input.att_count];
    let mut total_processed = 0usize;
    for worker_res in per_worker {
        let chunk = worker_res??;
        total_processed += chunk.processed;
        for (dst, &src) in by_excluded.iter_mut().zip(&chunk.by_excluded) {
            *dst |= src;
        }
    }
    if total_processed != notes.len() {
        return Err(io_error(input.vault)(io::Error::other(
            "snapshot parser returned incomplete note count",
        )));
    }
    Ok(by_excluded)
}

fn mark_attachment_nodes(
    targets: &HashSet<NodeId>,
    by_node: &HashMap<NodeId, Vec<usize>>,
    flags: &mut [bool],
) {
    for node in targets {
        if let Some(indices) = by_node.get(node) {
            for &at in indices {
                flags[at] = true;
            }
        }
    }
}

fn mark_prose_references_in_note(
    text: &str,
    need_ref_check: &[(usize, AttachmentNeedles)],
    by_excluded: &mut [bool],
) {
    if need_ref_check.iter().all(|(at, _)| by_excluded[*at]) {
        return;
    }
    let folded = fold_decoded(text);
    for (at, needles) in need_ref_check {
        if !by_excluded[*at] && needles.matches(text, &folded) {
            by_excluded[*at] = true;
        }
    }
}

fn dir_file_node(root: &Dir, rel: &str) -> Option<NodeId> {
    let mut parts = rel.split('/').peekable();
    let mut owned: Option<Dir> = None;
    while let Some(part) = parts.next() {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        let dir = owned.as_ref().unwrap_or(root);
        if parts.peek().is_some() {
            owned = Some(dir.folder(OsStr::new(part)).ok()??);
        } else {
            let (_, meta) = dir.file(OsStr::new(part)).ok()??;
            return Some(NodeId::of(&meta));
        }
    }
    None
}

/// Candidate origin folders for a trashed note (used strictly to mark `by_excluded`). Always
/// includes the vault root `""` so a case-sensitive collision across `Trash/` vs `TRASH/` can
/// never mask a root-relative link, plus every matching `trash-context.json` origin whose key
/// either matches verbatim or folds to the same spelling and resolves to the same Trash inode.
fn trashed_note_folders<'a>(
    note: &TrashedNote,
    context: &'a BTreeMap<String, String>,
) -> Vec<&'a str> {
    let mut folders = vec![""];
    if let Some(folder) = context.get(&note.rel_in_trash)
        && !folder.is_empty()
    {
        folders.push(folder.as_str());
    }
    for (k, v) in context {
        if v.is_empty() || k == &note.rel_in_trash {
            continue;
        }
        if eq_folded_pair(k, &note.rel_in_trash)
            && dir_file_node(&note.trash_root, k) == Some(note.node)
            && !folders.contains(&v.as_str())
        {
            folders.push(v.as_str());
        }
    }
    folders
}

fn trashed_note_targets(
    vault: &Path,
    note: &TrashedNote,
    text: &str,
    context: &BTreeMap<String, String>,
    nodes: &HashMap<String, NodeId>,
    file_cache: &mut HashMap<String, Option<NodeId>>,
) -> HashSet<NodeId> {
    let mut combined = HashSet::new();
    for folder in trashed_note_folders(note, context) {
        let synthetic = if folder.is_empty() {
            note.rel_in_trash.clone()
        } else {
            format!("{folder}/{}", note.rel_in_trash)
        };
        let mut base: Vec<&str> = synthetic.split('/').collect();
        base.pop();
        let raw = link_targets_in_folder(text, &base);
        combined.extend(resolve_link_targets(vault, &raw, nodes, file_cache));
    }
    combined
}

/// Computes both `(orphaned_attachments, carried_attachments)` in bounded `O(workers * attachments)`
/// memory over real vault notes, trashed notes, skipped notes, and withheld text attachments.
fn analyze_attachments(
    vault: &Path,
    files: &[Walked],
    trashed_notes: &[TrashedNote],
    skipped_notes: &[SkippedNote],
    context: &BTreeMap<String, String>,
    scope: &Scope,
    exclude: &Excluded<'_>,
) -> Result<(BTreeSet<RelPath>, BTreeSet<RelPath>), Error> {
    let attachments: Vec<&Walked> = files
        .iter()
        .filter(|file| is_attachment(&file.path))
        .collect();
    if attachments.is_empty() {
        return Ok((BTreeSet::new(), BTreeSet::new()));
    }

    let mut by_node: HashMap<NodeId, Vec<usize>> = HashMap::with_capacity(attachments.len());
    let mut is_excluded_att = Vec::with_capacity(attachments.len());
    let mut carry_eligible = Vec::with_capacity(attachments.len());
    let mut any_in_scope_attachment = false;
    for (idx, att) in attachments.iter().enumerate() {
        by_node.entry(att.node).or_default().push(idx);
        let directly_excluded = exclude.contains(&att.path);
        is_excluded_att.push(directly_excluded);
        let in_scope = scope.contains(&att.path);
        if in_scope && !directly_excluded {
            any_in_scope_attachment = true;
        }
        carry_eligible.push(*scope != Scope::Vault && !is_note(&att.path) && !in_scope);
    }

    // Files under `i/` or `files/` are attachments (never Library notes) so a text attachment
    // cannot authorize another attachment before its own exclusion is decided.
    let mut included_notes = Vec::new();
    let mut excluded_notes = Vec::new();
    for file in files {
        if !is_note(&file.path) || is_attachment(&file.path) {
            continue;
        }
        if left_out(file, exclude) {
            excluded_notes.push(file);
        } else if any_in_scope_attachment || scope.contains(&file.path) {
            included_notes.push(file);
        }
    }

    let included_input = IncludedInput {
        vault,
        scope,
        nodes: exclude.nodes,
        by_node: &by_node,
        carry_eligible: &carry_eligible,
        att_count: attachments.len(),
    };
    let IncludedResult {
        by_included,
        carried: carried_flags,
    } = scan_included_notes(&included_input, &included_notes)?;

    let mut carried = BTreeSet::new();
    for (at, &keep) in carried_flags.iter().enumerate() {
        if keep {
            carried.insert(attachments[at].path.clone());
        }
    }

    // If every in-scope attachment is already directly excluded or authorized by an included note
    // (e.g., `Scope::Note` has no in-scope attachments at all), no orphan scan is needed and
    // unrelated oversized files in Trash or other folders are never touched.
    let need_orphan_scan = attachments
        .iter()
        .enumerate()
        .any(|(at, att)| !is_excluded_att[at] && !by_included[at] && scope.contains(&att.path));
    if !need_orphan_scan {
        return Ok((BTreeSet::new(), carried));
    }

    let remaining_needles: Vec<(usize, AttachmentNeedles)> = attachments
        .iter()
        .enumerate()
        .filter(|&(at, _)| !is_excluded_att[at] && !by_included[at])
        .map(|(at, att)| (at, AttachmentNeedles::new(&att.path)))
        .collect();

    let excluded_input = ExcludedInput {
        vault,
        nodes: exclude.nodes,
        by_node: &by_node,
        needles: &remaining_needles,
        att_count: attachments.len(),
    };
    let mut by_excluded = scan_excluded_notes(&excluded_input, &excluded_notes)?;

    let mut file_cache = HashMap::new();
    let remaining_needles: Vec<(usize, AttachmentNeedles)> = remaining_needles
        .into_iter()
        .filter(|&(at, _)| !by_excluded[at])
        .collect();

    for note in trashed_notes {
        let Some(text) = note.read_whole_strict()? else {
            continue;
        };
        let targets =
            trashed_note_targets(vault, note, &text, context, exclude.nodes, &mut file_cache);
        mark_attachment_nodes(&targets, &by_node, &mut by_excluded);
        if !remaining_needles.is_empty() {
            mark_prose_references_in_note(&text, &remaining_needles, &mut by_excluded);
        }
    }

    for note in skipped_notes {
        let Some(text) = note.read_whole_strict()? else {
            continue;
        };
        let base: Vec<&str> = note.parent_folder.iter().map(String::as_str).collect();
        let raw = link_targets_in_folder(&text, &base);
        let targets = resolve_link_targets(vault, &raw, exclude.nodes, &mut file_cache);
        mark_attachment_nodes(&targets, &by_node, &mut by_excluded);
        if !remaining_needles.is_empty() {
            mark_prose_references_in_note(&text, &remaining_needles, &mut by_excluded);
        }
    }

    // Any withheld text/Markdown attachment (excluded, hard-linked, or orphaned) propagates
    // excluded references to attachments it links or mentions, until fixpoint.
    let mut scanned_att = vec![false; attachments.len()];
    loop {
        let mut progressed = false;
        for (at, att) in attachments.iter().enumerate() {
            if scanned_att[at] || !is_note(&att.path) {
                continue;
            }
            let withheld =
                is_excluded_att[at] || att.links > 1 || (by_excluded[at] && !by_included[at]);
            if !withheld {
                continue;
            }
            scanned_att[at] = true;
            progressed = true;
            let text = att.read_whole_strict(vault, MAX_NOTE_SCAN_BYTES)?;
            let raw = link_targets(&text, &att.path);
            let targets = resolve_link_targets(vault, &raw, exclude.nodes, &mut file_cache);
            mark_attachment_nodes(&targets, &by_node, &mut by_excluded);
            if !remaining_needles.is_empty() {
                mark_prose_references_in_note(&text, &remaining_needles, &mut by_excluded);
            }
        }
        if !progressed {
            break;
        }
    }

    let orphans = attachments
        .into_iter()
        .enumerate()
        .filter(|&(at, _)| !is_excluded_att[at] && by_excluded[at] && !by_included[at])
        .map(|(_, att)| att.path.clone())
        .collect();
    Ok((orphans, carried))
}

/// Attachments that only notes left out (excluded, hard-linked, or in `Trash/`) reference: a link
/// or a mention there marks one, and only a real link from a note that is not left out saves it.
#[cfg(test)]
fn orphaned_attachments(
    vault: &Path,
    files: &[Walked],
    trashed_notes: &[TrashedNote],
    context: &BTreeMap<String, String>,
    exclude: &Excluded<'_>,
) -> Result<BTreeSet<RelPath>, Error> {
    let (orphans, _) = analyze_attachments(
        vault,
        files,
        trashed_notes,
        &[],
        context,
        &Scope::Vault,
        exclude,
    )?;
    Ok(orphans)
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
        let baseline = self.baseline_dir();
        ensure_parent_dirs(&snapshot, &plan.kept)?;
        ensure_parent_dirs(&baseline, &plan.kept)?;

        if has_race_hook() || plan.kept.len() < 16 {
            let mut buf = vec![0u8; 64 * 1024];
            for file in &plan.kept {
                let source = vault.join(file.path.as_str());
                let snap_target = snapshot.join(file.path.as_str());
                let base_target = baseline.join(file.path.as_str());
                race(Race::Copy, &source);
                let from = file.open(vault, true)?;
                match copy_from(&from, &source, &snap_target, allow_clone)? {
                    CopyMethod::Cloned => report.cloned += 1,
                    CopyMethod::Copied => report.copied += 1,
                }
                copy_file(&snap_target, &base_target, allow_clone)?;
                let digest = hash_file(&base_target, &mut buf)?;
                self.manifest.baseline.insert(file.path.clone(), digest);
            }
            report.files = plan.kept.len();
            self.save_manifest()?;
            return Ok(report);
        }

        let workers = std::thread::available_parallelism()
            .map_or(4, |n| n.get().clamp(2, 8))
            .min(plan.kept.len());
        let next = AtomicUsize::new(0);
        let kept_files = &plan.kept;
        let worker_results = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for _ in 0..workers {
                handles.push(scope.spawn(|| -> Result<WorkerCopyOut, Error> {
                    let mut buf = vec![0u8; 64 * 1024];
                    let mut out = WorkerCopyOut::default();
                    loop {
                        let idx = next.fetch_add(1, Ordering::Relaxed);
                        let Some(file) = kept_files.get(idx) else {
                            break;
                        };
                        let source = vault.join(file.path.as_str());
                        let snap_target = snapshot.join(file.path.as_str());
                        let base_target = baseline.join(file.path.as_str());
                        let from = file.open(vault, true)?;
                        match copy_from(&from, &source, &snap_target, allow_clone)? {
                            CopyMethod::Cloned => out.cloned += 1,
                            CopyMethod::Copied => out.copied += 1,
                        }
                        copy_file(&snap_target, &base_target, allow_clone)?;
                        let digest = hash_file(&base_target, &mut buf)?;
                        out.hashes.push((file.path.clone(), digest));
                    }
                    Ok(out)
                }));
            }
            handles
                .into_iter()
                .map(|h| {
                    h.join().map_err(|_| {
                        io_error(vault)(io::Error::other("snapshot copy worker panicked"))
                    })
                })
                .collect::<Vec<_>>()
        });

        let mut copied_total = 0usize;
        for res in worker_results {
            let out = res??;
            report.cloned += out.cloned;
            report.copied += out.copied;
            copied_total += out.hashes.len();
            for (path, digest) in out.hashes {
                self.manifest.baseline.insert(path, digest);
            }
        }
        if copied_total != plan.kept.len() {
            return Err(io_error(vault)(io::Error::other(
                "snapshot copy produced incomplete baseline hashes",
            )));
        }
        report.files = plan.kept.len();
        self.save_manifest()?;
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
        let mut buf = vec![0u8; 64 * 1024];
        let mut created_dirs = HashSet::new();
        for file in files {
            let target = baseline.join(file.as_str());
            if let Some(parent) = target.parent()
                && created_dirs.insert(parent.to_path_buf())
            {
                fs::create_dir_all(parent).map_err(io_error(parent))?;
            }
            copy_file(&snapshot.join(file.as_str()), &target, allow_clone)?;
            self.manifest
                .baseline
                .insert(file.clone(), hash_file(&target, &mut buf)?);
        }
        self.save_manifest()
    }
}

#[derive(Default)]
struct WorkerCopyOut {
    cloned: usize,
    copied: usize,
    hashes: Vec<(RelPath, String)>,
}

fn ensure_parent_dirs(root: &Path, files: &[Walked]) -> Result<(), Error> {
    let mut dirs: BTreeSet<&str> = BTreeSet::new();
    for file in files {
        if let Some((parent, _)) = file.path.as_str().rsplit_once('/') {
            dirs.insert(parent);
        }
    }
    for rel in dirs {
        let dir = root.join(rel);
        fs::create_dir_all(&dir).map_err(io_error(&dir))?;
    }
    Ok(())
}

fn hash_file(path: &Path, buf: &mut [u8]) -> Result<String, Error> {
    let mut file = File::open(path).map_err(io_error(path))?;
    let mut hasher = Sha256::new();
    loop {
        let read = match file.read(buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(io_error(path)(error)),
        };
        hasher.update(&buf[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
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
        assert_eq!(targets("[x](\u{e9}:b.png)"), vec!["proj/\u{e9}:b.png"]);
        assert_eq!(targets("[x](1:b.png)"), vec!["proj/1:b.png"]);
        for text in [
            "[x](/files/a.pdf)",
            "[x](\\files\\a.pdf)",
            "veja i/foto 1.png",
            "`![](i/a.png)`",
            "[x](https://example.com/i/a.png)",
            "[x](mailto:a@b.c)",
            "[x](a:b.png)",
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
        let orphans = orphaned_attachments(
            root,
            &found.files,
            &found.trashed_notes,
            &BTreeMap::new(),
            &exclude,
        )
        .expect("orphans");
        assert!(orphans.contains(&rel("i/Foto.png")), "{orphans:?}");
    }

    /// The preview opens a link through the same `resolve_link`: an escape of a byte that is not
    /// UTF-8 opens the file named with U+FFFD, and an escape that is not two hex digits stays as
    /// written. The file an excluded note's link opens there is the one left out here.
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
        let orphans = orphaned_attachments(
            root,
            &found.files,
            &found.trashed_notes,
            &BTreeMap::new(),
            &exclude,
        )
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
