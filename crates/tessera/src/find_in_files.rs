//! Find in Files, Replace in Files and Replace All in All Opened Documents (SRCH-FIF-1).
//! The folder walk follows `getMatchedFileNames` (`Notepad_plus.cpp:1944-1995`) over
//! a listing sorted by name ignoring case, as NTFS lists; a name starting with `.` or carrying
//! `UF_HIDDEN` is hidden. Symbolic links to folders are entered, as Notepad++ enters them, but
//! Replace in Files never writes a file reached through a link. An open document is searched
//! (and replaced) in its buffer, every other file through `npp_core::search::files` on its
//! bytes, read and written with `safe_save`, so a file changed between the two is not
//! overwritten; a file that does not load back to its own bytes is never rewritten.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor::Editor;
use gpui::{App, AppContext as _, Entity, Task, WeakEntity, Window, WindowHandle};
use npp_core::doc::{self, Format};
use npp_core::search::files::{self, Rewrite};
use npp_core::search::filters::{self, Entry, Filters, Walk};
use npp_core::search::finder::{HitLines, Summary};
use npp_core::search::{Error, Options, Searcher};
use rope::Rope;
use safe_save::{Folder, NodeIdentity};
use workspace::{MultiWorkspace, Workspace};

use crate::find::Replaced;
use crate::results::{Document, FindAll, FoundText, Searched};

/// The Find in Files tab's fields.
#[derive(Clone, Debug)]
pub(crate) struct Scope {
    pub(crate) folder: PathBuf,
    pub(crate) filters: Filters,
    pub(crate) walk: Walk,
}

/// A file the walk found: the name it is shown by, the folder it was listed in, held open, and
/// its name there.
pub(crate) struct Listed {
    pub(crate) path: PathBuf,
    folder: Arc<Folder>,
    name: OsString,
}

/// Where Find and Replace in Files take their files from. Nothing is listed until
/// [`Files::each`] runs, which the callers do off the UI thread.
pub(crate) enum Files {
    /// The Find in Files folder, opened already, with the tab's fields.
    Walk { root: Arc<Folder>, scope: Scope },
    /// Find in Projects' list (`findInProjects`, `Notepad_plus.cpp:2275-2287`), in its order.
    List(Vec<PathBuf>),
}

impl Files {
    /// The files of `scope` in walk order (`getMatchedFileNames`); `None` when the folder does
    /// not open.
    pub(crate) fn of(scope: Scope) -> Option<Files> {
        let root = Folder::open(&scope.folder).ok()?;
        Some(Files::Walk { root, scope })
    }

    /// Every file of the walk in its order, by the name it is shown by: a folder or wildcard on
    /// the command line opens these (`doOpen`, `NppIO.cpp:513-531`; CLI-APP-1).
    pub(crate) fn paths(self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        self.each(VisitMode::Identity, &mut |_, _| {}, &mut |listed, _| {
            found.push(listed.path)
        });
        found
    }

    /// Hands each file to `file` where the walk reaches it, with the test hook `at`. A folder
    /// stays open only while the walk is inside it or a `Listed` of it is alive, so the
    /// descriptors held are the folders from the searched one down to the current file.
    ///
    /// The walk opens the chosen folder once, links in the path the user gave followed, and every
    /// folder under it by name from the one above (`safe_save::Folder`): nothing is resolved by
    /// path once it has started, so a folder or link put at a path meanwhile is never walked into.
    /// `at` lets a test play another program before each folder is listed.
    ///
    /// A list's file is read from its folder, opened by its path (links in it followed, as the
    /// Find in Files folder is), by its name there; a file whose folder does not open is left
    /// out.
    fn each(
        self,
        visit: VisitMode,
        at: &mut dyn FnMut(&Path, Moment),
        file: &mut dyn FnMut(Listed, &mut Hook<'_>),
    ) {
        match self {
            Files::Walk { root, scope } => {
                let mut walker = Walker {
                    shown: root.path().to_path_buf(),
                    folder: &scope.folder,
                    folders: HashMap::from([(String::new(), root)]),
                    visit,
                    visited: HashSet::new(),
                    at,
                    file,
                };
                filters::walk_with(&scope.filters, scope.walk, &mut walker);
            }
            Files::List(paths) => {
                let mut last: Option<(PathBuf, Arc<Folder>)> = None;
                for path in paths {
                    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                        continue;
                    };
                    let name = name.to_owned();
                    let folder = match &last {
                        Some((opened, folder)) if opened == parent => Arc::clone(folder),
                        _ => match Folder::open(parent) {
                            Ok(folder) => {
                                last = Some((parent.to_path_buf(), Arc::clone(&folder)));
                                folder
                            }
                            Err(_) => continue,
                        },
                    };
                    file(Listed { path, folder, name }, at);
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum VisitMode {
    /// Visit each folder `(dev, ino)` once, even if reached via a symlink.
    Identity,
    /// Visit each `(dev, ino, linked)` pair once so symlink diamonds cannot blow up while a real
    /// folder is still visited even if a symlink to it sorted earlier alphabetically.
    IdentityAndLink,
}

/// A Find in Files walk in progress: the folders from the searched one down to the one it is in.
struct Walker<'a> {
    /// The searched folder as its one open named it, for the test hook.
    shown: PathBuf,
    /// The searched folder as the user gave it, for the names the results show.
    folder: &'a Path,
    folders: HashMap<String, Arc<Folder>>,
    visit: VisitMode,
    visited: HashSet<(NodeIdentity, bool)>,
    at: &'a mut dyn FnMut(&Path, Moment),
    file: &'a mut dyn FnMut(Listed, &mut Hook<'_>),
}

impl filters::Visitor for Walker<'_> {
    /// A folder that cannot be listed is skipped, as Notepad++ skips one `FindFirstFile` cannot
    /// list (`Notepad_plus.cpp:1952-1953`), and logged.
    fn list(&mut self, relative: &str) -> Vec<Entry> {
        let path = self.shown.join(relative);
        (self.at)(&path, Moment::Listing);
        let entries = match opened(&mut self.folders, relative) {
            Some(folder) => {
                let key = match self.visit {
                    VisitMode::Identity => (folder.identity(), false),
                    VisitMode::IdentityAndLink => (folder.identity(), folder.linked()),
                };
                if !self.visited.insert(key) {
                    return Vec::new();
                }
                list(&self.folders, relative, &folder).map_err(|error| error.to_string())
            }
            None => Err("it does not open".to_owned()),
        };
        entries.unwrap_or_else(|why| {
            log::warn!("Find in Files: {path:?} cannot be listed: {why}");
            Vec::new()
        })
    }

    fn file(&mut self, relative: &str) {
        let (folder, name) = relative.split_at(relative.rfind('/').map_or(0, |at| at + 1));
        let Some(folder) = self.folders.get(folder) else {
            return;
        };
        let listed = Listed {
            path: self.folder.join(relative),
            folder: Arc::clone(folder),
            name: name.into(),
        };
        (self.file)(listed, &mut *self.at);
    }

    fn leave(&mut self, folder: &str) {
        self.folders.remove(folder);
    }
}

/// The folder `relative` (`"src/"`), opened from its parent, which the walk opened before it.
fn opened(folders: &mut HashMap<String, Arc<Folder>>, relative: &str) -> Option<Arc<Folder>> {
    if let Some(folder) = folders.get(relative) {
        return Some(Arc::clone(folder));
    }
    let trimmed = relative.strip_suffix('/')?;
    let (parent, name) = trimmed.split_at(trimmed.rfind('/').map_or(0, |at| at + 1));
    let folder = folders.get(parent)?.sub_folder(OsStr::new(name)).ok()?;
    folders.insert(relative.to_owned(), Arc::clone(&folder));
    Some(folder)
}

/// The entries of `folder`, the walk's `relative`. A link to a folder is a folder, as Notepad++
/// enters every entry with `FILE_ATTRIBUTE_DIRECTORY` (`Notepad_plus.cpp:1957-1972`), except a
/// link to a folder already being walked (the root or one between it and this one), which would
/// never end.
fn list(
    folders: &HashMap<String, Arc<Folder>>,
    relative: &str,
    folder: &Folder,
) -> Result<Vec<Entry>, safe_save::SaveError> {
    /// `UF_HIDDEN` (`sys/stat.h`).
    const UF_HIDDEN: u32 = 0x8000;
    let read = folder.entries()?;
    let walking: Vec<NodeIdentity> = folders
        .iter()
        .filter(|(above, _)| relative.starts_with(above.as_str()))
        .map(|(_, above)| above.identity())
        .collect();
    let mut entries: Vec<Entry> = read
        .into_iter()
        .filter_map(|entry| {
            if entry.link && entry.folder.is_some_and(|found| walking.contains(&found)) {
                return None;
            }
            let name = entry.name.into_string().ok()?;
            // The entry itself, not its target: its own name and flags say whether it is hidden.
            Some(Entry {
                folder: entry.folder.is_some(),
                hidden: name.starts_with('.') || entry.flags & UF_HIDDEN != 0,
                name,
            })
        })
        .collect();
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    Ok(entries)
}

impl Listed {
    /// The file the walk found, a link at its name followed.
    fn file(&self) -> Option<NodeIdentity> {
        self.folder.file_identity(&self.name)
    }
}

/// An open document discovered across all workspace windows.
struct OpenDocument {
    identity: NodeIdentity,
    window: Option<WindowHandle<MultiWorkspace>>,
    workspace: WeakEntity<Workspace>,
    editor: Entity<Editor>,
}

/// Weak handle retained across the background disk walk so closing a tab mid-walk drops it
/// normally and prevents stale write-back.
struct OpenRef {
    identity: NodeIdentity,
    window: Option<WindowHandle<MultiWorkspace>>,
    workspace: WeakEntity<Workspace>,
    editor: WeakEntity<Editor>,
}

/// All live workspaces across every window, with `invoking` first.
fn all_workspaces(
    invoking: &Entity<Workspace>,
    cx: &App,
) -> Vec<(Option<WindowHandle<MultiWorkspace>>, Entity<Workspace>)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let windows: Vec<_> = cx
        .windows()
        .into_iter()
        .filter_map(|window| {
            let multi = window.downcast::<MultiWorkspace>()?;
            let workspace = multi.read(cx).ok()?.workspace().clone();
            Some((multi, workspace))
        })
        .collect();
    if let Some((multi, workspace)) = windows
        .iter()
        .find(|(_, w)| w.entity_id() == invoking.entity_id())
    {
        seen.insert(workspace.entity_id());
        out.push((Some(*multi), workspace.clone()));
    } else {
        seen.insert(invoking.entity_id());
        out.push((None, invoking.clone()));
    }
    for (multi, workspace) in windows {
        if seen.insert(workspace.entity_id()) {
            out.push((Some(multi), workspace));
        }
    }
    out
}

/// The open documents Find and Replace in Files take from their buffers: none with
/// `FiF_ignoreunsavedChangesInOpenedFiles`, which reads every file from disk
/// (`Notepad_plus.cpp:2108`, `:2216`, `:2323`).
fn documents_to_search(workspace: &Entity<Workspace>, cx: &App) -> Vec<OpenDocument> {
    if crate::results::finder_config(cx).ignore_unsaved_in_open_files {
        return Vec::new();
    }
    open_documents(workspace, cx)
}

/// The open documents across all workspaces, each with the editor that shows it, by the file it
/// shows now (device and inode, links followed): a walked file is matched by that, whatever path
/// reached it.
fn open_documents(workspace: &Entity<Workspace>, cx: &App) -> Vec<OpenDocument> {
    let mut out = Vec::new();
    for (window, ws) in all_workspaces(workspace, cx) {
        let weak_ws = ws.downgrade();
        for editor in ws.read(cx).items_of_type::<Editor>(cx) {
            let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                continue;
            };
            let Some(path) = buffer
                .read(cx)
                .file()
                .and_then(|file| file.as_local())
                .map(|local| local.abs_path(cx))
            else {
                continue;
            };
            let Ok(found) = std::fs::metadata(path) else {
                continue;
            };
            out.push(OpenDocument {
                identity: NodeIdentity::of_metadata(&found),
                window,
                workspace: weak_ws.clone(),
                editor,
            });
        }
    }
    out
}

/// How a walked file is decoded, read when the search starts: as opening it would, with uchardet
/// only unless `DetectEncoding` is `no` (`copyFileContentToScintilla`, `Buffer.cpp:2266-2267`,
/// which `loadFileContentForSearch`, `:2376`, runs for Find and Replace in Files).
fn load_options(cx: &App) -> npp_core::doc::LoadOptions {
    npp_core::doc::LoadOptions {
        autodetect: crate::documents::detects_encoding(cx),
        ..crate::documents::load_options(npp_core::doc::Encoding::Undecided)
    }
}

/// Where Find in Files searched a walked file.
enum Source {
    /// Its bytes on disk, one read shared by every name of the file the walk listed.
    Disk(Arc<Result<files::Found, Error>>),
    /// The open document of this identity, in its buffer.
    Open(NodeIdentity),
}

struct OpenSnapshot {
    text: Rope,
    format: Format,
    document: Document,
}

impl OpenSnapshot {
    fn capture(editor: &Entity<Editor>, cx: &App) -> Option<Self> {
        let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
        let (format, _) = crate::documents::global(cx)?.format_of(&buffer, cx)?;
        let format = format?;
        let text = buffer.read(cx).as_text_snapshot().as_rope().clone();
        Some(Self {
            text,
            format,
            document: crate::results::document_of(editor, cx),
        })
    }

    fn search(
        self,
        query: &str,
        options: &Options,
    ) -> Option<(Result<files::Found, Error>, Document)> {
        let view = doc::view(&self.text.to_string(), &self.format).ok()?;
        let found = Searcher::new(view.text())
            .find_all(query, options, 0..0)
            .map(|hits| files::Found {
                lines: HitLines::extract(view.text(), &hits),
                hits,
            });
        Some((found, self.document))
    }
}

/// What one Find in Files search looks for, and how a walked file is decoded.
struct Query<'a> {
    text: &'a str,
    options: &'a Options,
    /// `options` over the whole document, for an open document's buffer.
    whole: &'a Options,
    load: &'a npp_core::doc::LoadOptions,
}

/// What the background walk found: each listed file with a result to show, in walk order, the
/// open documents searched in their buffers, and how many files were listed.
struct Walked {
    found: Vec<(PathBuf, Source)>,
    in_buffers: HashMap<NodeIdentity, (Result<files::Found, Error>, Document)>,
    searched: usize,
}

/// The background half of Find in Files. Every listed file counts as searched, one that fails
/// to load too (`filesCount`, `Notepad_plus.cpp:2300`, `:2380`). A file open as a document is
/// searched in its buffer: later on the UI thread for a regular expression (`regex_open`),
/// here in its snapshot otherwise.
///
/// A file on disk is read once per `(dev, ino)`, its result shared by every name the walk
/// lists it under (each still gets its block, SRCH-FIF-1), and a result without a hit is not
/// kept, as the results panel shows none (`finder_block`); so what the walk holds grows with the
/// hits, not with the names (security audit run 2, `every-view-retained-without-aggregate-bound`).
fn walk(
    files: Files,
    query: &Query,
    regex_open: &HashSet<NodeIdentity>,
    mut snapshots: HashMap<NodeIdentity, Vec<OpenSnapshot>>,
) -> Walked {
    let mut walked = Walked {
        found: Vec::new(),
        in_buffers: HashMap::new(),
        searched: 0,
    };
    let mut read = HashMap::<NodeIdentity, Option<Arc<Result<files::Found, Error>>>>::new();
    files.each(VisitMode::Identity, &mut |_, _| {}, &mut |listed, _| {
        walked.searched += 1;
        let identity = listed.file();
        if let Some(file) = identity {
            if regex_open.contains(&file) {
                walked.found.push((listed.path, Source::Open(file)));
                return;
            }
            if let Some(candidates) = snapshots.remove(&file)
                && let Some(result) = candidates
                    .into_iter()
                    .find_map(|snapshot| snapshot.search(query.text, query.whole))
            {
                walked.in_buffers.insert(file, result);
            }
            if walked.in_buffers.contains_key(&file) {
                walked.found.push((listed.path, Source::Open(file)));
                return;
            }
        }
        // A link to a file is searched at its target, as Notepad++ opens it; nothing here
        // writes. A result is stored only under the file the read opened (its binding's
        // `fstat`), never under the listing's earlier stat, so a name swapped in between cannot
        // file one file's hits under another. The earlier stat only skips a read already made.
        if let Some(file) = identity
            && let Some(cached) = read.get(&file)
        {
            if let Some(result) = cached {
                walked
                    .found
                    .push((listed.path, Source::Disk(result.clone())));
            }
            return;
        }
        let Ok((bytes, binding)) = listed
            .folder
            .read_followed_at_most(&listed.name, crate::fs::HUGE_UNAPPROVED_LIMIT)
        else {
            return;
        };
        let actual = match binding {
            safe_save::FileBinding::File { file, .. } => Some(file),
            _ => None,
        };
        let result = if let Some(file) = actual
            && let Some(cached) = read.get(&file)
        {
            cached.clone()
        } else {
            let searched = files::search(&bytes, query.load, query.text, query.options)
                .filter(|result| !matches!(result, Ok(found) if found.hits.is_empty()))
                .map(Arc::new);
            if let Some(file) = actual {
                read.insert(file, searched.clone());
            }
            searched
        };
        if let Some(result) = result {
            walked.found.push((listed.path, Source::Disk(result)));
        }
    });
    walked
}

/// Find in Files and Find in Projects (`findInFiles`, `findInProjects` and `findInFilelist`,
/// `Notepad_plus.cpp:2266-2400`): every file of `files` searched whole, its block in the results
/// panel. Disk and ordinary open-buffer searches run in the background.
pub(crate) fn find_in_files(
    workspace: &Entity<Workspace>,
    files: Files,
    query: String,
    options: Options,
    grouping: String,
    window: &mut Window,
    cx: &mut App,
) -> Task<Option<FindAll>> {
    let whole = Options {
        in_selection: false,
        ..options.clone()
    };
    let is_regex = options.mode == npp_core::search::Mode::Regex;
    let mut snapshots = HashMap::<_, Vec<_>>::new();
    let mut regex_open = HashMap::<NodeIdentity, Vec<Entity<Editor>>>::new();
    for doc in documents_to_search(workspace, cx) {
        if is_regex {
            regex_open.entry(doc.identity).or_default().push(doc.editor);
        } else if let Some(snapshot) = OpenSnapshot::capture(&doc.editor, cx) {
            snapshots.entry(doc.identity).or_default().push(snapshot);
        }
    }
    let regex_open_ids: HashSet<NodeIdentity> = regex_open.keys().copied().collect();
    let workspace = workspace.downgrade();
    let load = load_options(cx);
    let task = cx.background_spawn({
        let query = query.clone();
        let options = options.clone();
        let whole = whole.clone();
        async move {
            let search = Query {
                text: &query,
                options: &options,
                whole: &whole,
                load: &load,
            };
            walk(files, &search, &regex_open_ids, snapshots)
        }
    });
    window.spawn(cx, async move |cx| {
        let Walked {
            found,
            mut in_buffers,
            searched: files,
        } = task.await;
        cx.update(|window, cx| {
            let workspace = workspace.upgrade()?;
            let open_editors: std::collections::HashSet<gpui::EntityId> = if is_regex {
                workspace
                    .read(cx)
                    .items_of_type::<Editor>(cx)
                    .map(|editor| editor.entity_id())
                    .collect()
            } else {
                std::collections::HashSet::new()
            };
            let mut results = Vec::new();
            let mut error = None;
            for (path, result) in found {
                let name = path.to_string_lossy().into_owned();
                let (result, document) = match result {
                    Source::Disk(result) => (Arc::unwrap_or_clone(result), Document::at(path)),
                    // An open document, searched in its buffer, under the name the walk gave.
                    Source::Open(file) => {
                        if is_regex && !in_buffers.contains_key(&file) {
                            let matched = regex_open.get(&file).and_then(|editors| {
                                editors.iter().find_map(|editor| {
                                    let still_bound = open_editors.contains(&editor.entity_id())
                                        && editor
                                            .read(cx)
                                            .buffer()
                                            .read(cx)
                                            .as_singleton()
                                            .is_some_and(|buf| {
                                                buffer_identity(&buf, cx) == Some(file)
                                            });
                                    if !still_bound {
                                        return None;
                                    }
                                    crate::find::find_all(editor, &query, &whole, window, cx).map(
                                        |found| {
                                            let result = found.hits.map(|hits| files::Found {
                                                lines: HitLines::extract(&found.view, &hits),
                                                hits,
                                            });
                                            (result, crate::results::document_of(editor, cx))
                                        },
                                    )
                                })
                            });
                            if let Some(found) = matched {
                                in_buffers.insert(file, found);
                            } else {
                                // Editor was rebound (e.g. Save As) or closed during traversal:
                                // fall back to searching the walked file on disk.
                                match safe_save::read_bound_at_most(
                                    &path,
                                    crate::fs::HUGE_UNAPPROVED_LIMIT,
                                )
                                .ok()
                                .and_then(|(bytes, _)| {
                                    files::search(&bytes, &load, &query, &options)
                                }) {
                                    Some(Ok(found)) => {
                                        results.push(Searched {
                                            name,
                                            text: FoundText::Lines(found.lines),
                                            hits: found.hits,
                                            document: Document::at(path),
                                        });
                                    }
                                    Some(Err(failure)) => {
                                        error = Some(failure);
                                        break;
                                    }
                                    None => {}
                                }
                                continue;
                            }
                        }
                        let (result, document) = &in_buffers[&file];
                        (result.clone(), document.clone())
                    }
                };
                match result {
                    Ok(found) => results.push(Searched {
                        name,
                        text: FoundText::Lines(found.lines),
                        hits: found.hits,
                        document,
                    }),
                    Err(failure) => {
                        error = Some(failure);
                        break;
                    }
                }
            }
            let summary = Summary {
                query: &query,
                options: &options,
                selection: false,
                line_filter: false,
                searched: files,
                grouping: &grouping,
            };
            Some(crate::results::show(
                &workspace, &summary, &results, error, window, cx,
            ))
        })
        .ok()
        .flatten()
    })
}

/// What a replace across documents did, for the status line.
pub(crate) enum ReplacedIn {
    Done {
        /// The occurrences replaced.
        count: usize,
        /// The open documents replaced in their buffers and saved, by the names the walk gave.
        open: Vec<PathBuf>,
        /// The files left alone because they are reached through a link, at their name or as a
        /// folder, their folder changed after the read, or someone claims them.
        skipped: Vec<PathBuf>,
        /// The files left as they are because the replaced text cannot be written in their
        /// format, with the reason (CFG-DEV-11).
        not_replaced: Vec<(PathBuf, String)>,
    },
    Failed(Error),
}

/// Replace All in All Opened Documents (`replaceInOpenedFiles`, `Notepad_plus.cpp:1321-1425`):
/// each open buffer once, whole, as one Undo; read-only ones are skipped; nothing is saved.
pub(crate) fn replace_in_open_documents(
    workspace: &Entity<Workspace>,
    query: &str,
    replacement: &str,
    options: &Options,
    window: &mut Window,
    cx: &mut App,
) -> ReplacedIn {
    let whole = Options {
        wrap: true,
        in_selection: false,
        ..options.clone()
    };
    let mut seen = Vec::new();
    let editors: Vec<Entity<Editor>> = workspace.read(cx).items_of_type::<Editor>(cx).collect();
    let mut total = 0;
    for editor in editors {
        let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
            continue;
        };
        if seen.contains(&buffer.entity_id()) {
            continue;
        }
        seen.push(buffer.entity_id());
        match crate::find::replace_all(&editor, query, replacement, &whole, window, cx) {
            Some(Replaced::Done(count, None)) => total += count,
            Some(Replaced::Done(_, Some(error)) | Replaced::Failed(error)) => {
                return ReplacedIn::Failed(error);
            }
            Some(Replaced::ReadOnly) | None => {}
        }
    }
    ReplacedIn::Done {
        count: total,
        open: Vec::new(),
        skipped: Vec::new(),
        not_replaced: Vec::new(),
    }
}

/// Replace in Files and Replace in Projects (`replaceInFiles`, `replaceInProjects` and
/// `replaceInFilelist`, `Notepad_plus.cpp:2049-2180`): every file of `files` replaced whole. The
/// files no document shows go first, off the UI thread, in walk order, each written back through
/// `safe_save` against the very file read, and only when it loaded losslessly. Then each open
/// document the walk reached is replaced in its buffer and saved when something was replaced
/// (`MainFileManager.saveBuffer`). A failure on disk leaves the open documents untouched.
pub(crate) fn replace_in_files(
    workspace: &Entity<Workspace>,
    files: Files,
    query: String,
    replacement: String,
    options: Options,
    window: &mut Window,
    cx: &mut App,
) -> Option<Task<ReplacedIn>> {
    let door = match crate::fs::files_door(cx) {
        Ok(door) => door,
        Err(error) => {
            log::error!("Replace in Files: {error:#}");
            return None;
        }
    };
    let open: Vec<OpenRef> = documents_to_search(workspace, cx)
        .into_iter()
        .map(|doc| OpenRef {
            identity: doc.identity,
            window: doc.window,
            workspace: doc.workspace,
            editor: doc.editor.downgrade(),
        })
        .collect();
    let identities: Vec<NodeIdentity> = open.iter().map(|entry| entry.identity).collect();
    let whole = Options {
        wrap: true,
        in_selection: false,
        ..options.clone()
    };
    let load = load_options(cx);
    let task = cx.background_spawn({
        let query = query.clone();
        let replacement = replacement.clone();
        async move {
            replace_on_disk(
                &door,
                files,
                &Edit {
                    query: &query,
                    replacement: &replacement,
                    options: &options,
                    load: &load,
                },
                &identities,
                &mut |_, _| {},
            )
        }
    });
    let invoking_window = window.window_handle().window_id();
    let workspace = workspace.downgrade();
    Some(window.spawn(cx, async move |cx| {
        let (done, hits) = match task.await {
            Ok(on_disk) => on_disk,
            Err(error) => return ReplacedIn::Failed(error),
        };
        let mut total = done.count;
        let mut replaced_open = Vec::new();
        let mut not_replaced = done.not_replaced;
        let mut skipped = done.skipped;
        let invoking_alive = cx
            .update(|_, _cx| workspace.upgrade().is_some())
            .unwrap_or(false);
        if !invoking_alive {
            return ReplacedIn::Done {
                count: total,
                open: replaced_open,
                skipped,
                not_replaced,
            };
        }
        let mut seen_identities = HashSet::new();
        let mut seen_editors = HashSet::new();
        let mut seen_buffers = HashSet::new();
        for (path, file) in hits {
            if !seen_identities.insert(file) {
                continue;
            }
            let mut rebound = false;
            let candidate = open
                .iter()
                .filter(|entry| entry.identity == file)
                .find_map(|entry| {
                    let live = cx
                        .update(|_, cx| {
                            let ws = entry.workspace.upgrade()?;
                            let ed = entry.editor.upgrade()?;
                            let in_pane = ws
                                .read(cx)
                                .items_of_type::<Editor>(cx)
                                .any(|item| item.entity_id() == ed.entity_id());
                            if !in_pane {
                                return None;
                            }
                            let buf = ed.read(cx).buffer().read(cx).as_singleton()?;
                            if buffer_identity(&buf, cx) != Some(file) {
                                return Some(Err(()));
                            }
                            Some(Ok((ws, ed, buf)))
                        })
                        .ok()
                        .flatten()?;
                    match live {
                        Ok(found) => Some((entry.window, found)),
                        Err(()) => {
                            rebound = true;
                            None
                        }
                    }
                });
            let Some((target_window, (ws, editor, buffer))) = candidate else {
                if rebound {
                    skipped.push(path);
                }
                continue;
            };
            if !seen_editors.insert(editor.entity_id()) || !seen_buffers.insert(buffer.entity_id())
            {
                continue;
            }
            // Capture an immutable buffer snapshot on the UI thread, plan replacements on a
            // background worker, then revalidate identity & version before applying and saving.
            let captured = cx
                .update(|_, cx| {
                    let documents = crate::documents::global(cx)?;
                    let (format, read_only) = documents.format_of(&buffer, cx)?;
                    if read_only {
                        return Some(None);
                    }
                    let format = format?;
                    let snapshot = buffer.read(cx).text_snapshot();
                    let main = editor.update(cx, |editor, cx| {
                        let display = editor.display_snapshot(cx);
                        editor
                            .selections
                            .newest::<editor::MultiBufferOffset>(&display)
                    });
                    Some(Some((snapshot, format, main.start.0..main.end.0)))
                })
                .ok()
                .flatten();
            let Some(Some((based_on, format, main_lf))) = captured else {
                continue;
            };
            let plan = cx
                .background_executor()
                .spawn({
                    let text = based_on.text();
                    let format = format.clone();
                    let query = query.clone();
                    let replacement = replacement.clone();
                    let whole = whole.clone();
                    async move {
                        let Ok(view) = doc::view(&text, &format) else {
                            return Ok(None);
                        };
                        let main_view = view.to_view(main_lf.start)..view.to_view(main_lf.end);
                        let replaced = Searcher::new(view.text()).replace_all(
                            &query,
                            &replacement,
                            &whole,
                            main_view,
                        )?;
                        if replaced.count == 0 {
                            return Ok(Some((0, replaced.stopped, None, None)));
                        }
                        let edits: Vec<(std::ops::Range<usize>, &str)> = replaced
                            .edits
                            .iter()
                            .map(|(range, text)| (range.clone(), text.as_str()))
                            .collect();
                        let applied = match view.apply(&edits) {
                            Ok(applied) => applied,
                            Err(error) => {
                                log::error!("Replace in Files: view edits do not apply: {error:?}");
                                return Ok(None);
                            }
                        };
                        let selection = replaced
                            .selection
                            .map(|range| view.to_lf(range.start)..view.to_lf(range.end));
                        Ok(Some((
                            replaced.count,
                            replaced.stopped,
                            Some(applied),
                            selection,
                        )))
                    }
                })
                .await;
            let (count, stopped, applied, selection) = match plan {
                Ok(Some(planned)) => planned,
                Ok(None) => continue,
                Err(error) => return ReplacedIn::Failed(error),
            };
            if let Some(error) = stopped {
                return ReplacedIn::Failed(error);
            }
            let Some(applied) = applied else {
                continue;
            };
            if count == 0 {
                continue;
            }
            let step = match target_window {
                Some(handle) if handle.window_id() != invoking_window => {
                    cx.update_window(handle.into(), |_, window, cx| {
                        apply_and_save_planned(
                            &ws, &editor, &buffer, file, &based_on, &format, &applied, selection,
                            count, window, cx,
                        )
                    })
                }
                _ => cx.update(|window, cx| {
                    apply_and_save_planned(
                        &ws, &editor, &buffer, file, &based_on, &format, &applied, selection,
                        count, window, cx,
                    )
                }),
            };
            match step {
                Ok(OpenReplaceStep::Saved {
                    count,
                    post_edit,
                    tx_id,
                    save,
                }) => match save.await {
                    Ok(()) => {
                        total += count;
                        replaced_open.push(path);
                    }
                    Err(error) => {
                        // Roll back ONLY the exact replacement transaction created by this pass
                        // (never an unrelated prior user transaction on a no-op replacement).
                        if let Some(tx_id) = tx_id {
                            let _ = cx.update(|_, cx| {
                                if buffer.read(cx).version() == *post_edit.version() {
                                    buffer.update(cx, |buffer, cx| {
                                        buffer.undo_transaction(tx_id, cx);
                                    });
                                }
                            });
                        }
                        log::error!("Replace in Files: saving an open document: {error:#}");
                        not_replaced.push((path, format!("{error:#}")));
                    }
                },
                Ok(OpenReplaceStep::Skipped) => {
                    skipped.push(path);
                }
                Ok(OpenReplaceStep::Unchanged) | Err(_) => {}
            }
        }
        ReplacedIn::Done {
            count: total,
            open: replaced_open,
            skipped,
            not_replaced,
        }
    }))
}

fn buffer_identity(buffer: &Entity<language::Buffer>, cx: &App) -> Option<NodeIdentity> {
    let path = buffer
        .read(cx)
        .file()
        .and_then(|file| file.as_local())
        .map(|local| local.abs_path(cx))?;
    let found = std::fs::metadata(path).ok()?;
    Some(NodeIdentity::of_metadata(&found))
}

enum OpenReplaceStep {
    Saved {
        count: usize,
        post_edit: text::BufferSnapshot,
        tx_id: Option<language::TransactionId>,
        save: Task<anyhow::Result<()>>,
    },
    Skipped,
    Unchanged,
}

#[allow(clippy::too_many_arguments)]
fn apply_and_save_planned(
    workspace: &Entity<Workspace>,
    editor: &Entity<Editor>,
    buffer: &Entity<language::Buffer>,
    expected_identity: NodeIdentity,
    based_on: &text::BufferSnapshot,
    format: &Format,
    applied: &doc::Applied,
    selection: Option<std::ops::Range<usize>>,
    count: usize,
    window: &mut Window,
    cx: &mut App,
) -> OpenReplaceStep {
    let in_pane = workspace
        .read(cx)
        .items_of_type::<Editor>(cx)
        .any(|item| item.entity_id() == editor.entity_id());
    if !in_pane || buffer_identity(buffer, cx) != Some(expected_identity) {
        return OpenReplaceStep::Skipped;
    }
    if buffer.read(cx).version() != *based_on.version() {
        return OpenReplaceStep::Skipped;
    }
    let Some(documents) = crate::documents::global(cx) else {
        return OpenReplaceStep::Unchanged;
    };
    let tx_id = match documents.apply_view_edits_tx(buffer, based_on, format, applied, cx) {
        Ok(tx_id) => tx_id,
        Err(
            crate::documents::Refusal::ReadOnly(..) | crate::documents::Refusal::ReadOnlyFile(_),
        ) => {
            return OpenReplaceStep::Unchanged;
        }
        Err(refusal) => {
            log::error!("Replace in Files: buffer refused planned edits: {refusal:?}");
            return OpenReplaceStep::Skipped;
        }
    };
    if let Some(range) = selection {
        editor.update(cx, |editor, cx| {
            let len = editor.buffer().read(cx).len(cx).0;
            let start = range.start.min(len);
            let end = range.end.min(len);
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([
                    editor::MultiBufferOffset(start)..editor::MultiBufferOffset(end)
                ]);
            });
        });
    }
    let post_edit = buffer.read(cx).as_text_snapshot().clone();
    let project = workspace.read(cx).project().clone();
    let save = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
    OpenReplaceStep::Saved {
        count,
        post_edit,
        tx_id,
        save,
    }
}

/// What Replace in Files replaces, file after file.
struct Edit<'a> {
    query: &'a str,
    replacement: &'a str,
    options: &'a Options,
    load: &'a npp_core::doc::LoadOptions,
}

/// The test hook: another program played at a [`Moment`] of a path.
type Hook<'a> = dyn FnMut(&Path, Moment) + 'a;

/// Where Replace in Files is, for the test hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moment {
    /// The walk is about to list this folder.
    Listing,
    /// The walk listed the file; nothing of it is read yet.
    Listed,
    /// Its bytes are read; nothing is written yet.
    Read,
}

/// What Replace in Files did on disk so far.
#[derive(Default)]
struct OnDisk {
    count: usize,
    skipped: Vec<PathBuf>,
    not_replaced: Vec<(PathBuf, String)>,
}

/// Replace in Files on the files of `files` no document shows, in walk order. A file that is one
/// of the `open` documents is not read; it comes back with its path, for its buffer. After the
/// first error no other file is touched.
fn replace_on_disk(
    door: &crate::fs::FilesDoor,
    files: Files,
    edit: &Edit<'_>,
    open: &[NodeIdentity],
    at: &mut dyn FnMut(&Path, Moment),
) -> Result<(OnDisk, Vec<(PathBuf, NodeIdentity)>), Error> {
    let mut done = OnDisk::default();
    let mut hits = Vec::new();
    let mut failed = None;
    files.each(VisitMode::IdentityAndLink, at, &mut |listed, at| {
        if failed.is_some() {
            return;
        }
        if let Some(file) = listed.file().filter(|file| open.contains(file)) {
            hits.push((listed.path, file));
            return;
        }
        if let Err(error) = replace_one(door, listed, edit, at, &mut done) {
            failed = Some(error);
        }
    });
    match failed {
        Some(error) => Err(error),
        None => Ok((done, hits)),
    }
}

/// Replace in Files on one file no document shows. It is read and written by name through the
/// folder the walk opened, never by path: a file in a folder reached through a link is not
/// touched, and a write is refused once its folder is no longer where the walk found it
/// (`safe_save::Folder::write`). Each write goes through `door`, which refuses a file anyone
/// claims (an open or loading document, a Save As not adopted yet; ADR 0018, Claims). All three
/// are named as skipped. `at(path, moment)` lets a test play another program.
fn replace_one(
    door: &crate::fs::FilesDoor,
    listed: Listed,
    edit: &Edit<'_>,
    at: &mut dyn FnMut(&Path, Moment),
    done: &mut OnDisk,
) -> Result<(), Error> {
    let path = listed.path;
    if listed.folder.linked() {
        done.skipped.push(path);
        return Ok(());
    }
    at(&path, Moment::Listed);
    let (bytes, binding) = match listed
        .folder
        .read_at_most(&listed.name, crate::fs::HUGE_UNAPPROVED_LIMIT)
    {
        Ok(read) => read,
        Err(safe_save::SaveError::ThroughLink { .. }) => {
            done.skipped.push(path);
            return Ok(());
        }
        Err(_) => return Ok(()),
    };
    at(&path, Moment::Read);
    match files::replace(
        &bytes,
        edit.load,
        edit.query,
        edit.replacement,
        edit.options,
    )? {
        Rewrite::Replaced { bytes, count } => {
            match door.write(&listed.folder, &listed.name, &bytes, &binding) {
                Ok(Some(_)) => done.count += count,
                Ok(None) => done.skipped.push(path),
                Err(
                    safe_save::SaveError::FileChangedOnDisk { .. }
                    | safe_save::SaveError::ThroughLink { .. },
                ) => done.skipped.push(path),
                Err(refused) => log::warn!("Replace in Files: {path:?} not written: {refused}"),
            }
        }
        Rewrite::Skipped => {
            log::info!("Replace in Files: {path:?} does not load losslessly; not rewritten")
        }
        Rewrite::Unencodable => done.not_replaced.push((
            path,
            "the replacement cannot be written in its encoding".into(),
        )),
        Rewrite::Unchanged => {}
    }
    Ok(())
}

/// `Replace in Files: …` and `Replace in Opened Files: …` (`Notepad_plus.cpp:1413-1421`,
/// `:2158-2166`).
pub(crate) fn replaced_status(prefix: &str, count: usize) -> String {
    if count == 1 {
        format!("{prefix}: 1 occurrence was replaced.")
    } else {
        format!("{prefix}: {count} occurrences were replaced.")
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    use std::path::{Path, PathBuf};

    use gpui::{Entity, TestAppContext};
    use workspace::Workspace;

    use crate::find::tests::{command, open, send};
    use crate::find_window::tests::{
        in_find_window, set_config, state, type_files_fields, type_query,
    };
    use crate::find_window::{FindInFiles, ReplaceInFiles};
    use crate::results::ResultsPanel;

    fn write(folder: &Path, name: &str, bytes: &[u8]) {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("folder");
        std::fs::write(path, bytes).expect("write");
    }

    /// Waits on real file system threads until `done` holds.
    fn wait(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("timed out");
    }

    fn panel_text(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> String {
        let panel = workspace
            .read_with(cx, |workspace, cx| workspace.panel::<ResultsPanel>(cx))
            .expect("the results panel");
        panel.update(cx, |panel, cx| panel.text(cx))
    }

    /// Opens a.txt holding "ab", writes `files` beside it, and runs Find All on the Find in
    /// Files tab with `filters` over that folder.
    async fn find_in(
        files: &[(&str, &[u8])],
        query: &str,
        filters: &str,
        before: impl FnOnce(&Path),
        cx: &mut TestAppContext,
    ) -> (String, PathBuf, tempfile::TempDir) {
        let (window, workspace, _editor, folder) = open(b"ab\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        for (name, bytes) in files {
            write(&root, name, bytes);
        }
        before(&root);
        send(window, command("IDM_SEARCH_FINDINFILES"), cx);
        let dialog = state(cx);
        let tab = cx.read(|cx| dialog.read(cx).dialog.tab);
        assert_eq!(tab, npp_core::search::dialog::Tab::FindInFiles);
        type_query(query, cx);
        type_files_fields("", filters, &root.to_string_lossy(), cx);
        in_find_window(FindInFiles, cx);
        wait(cx, |cx| panel_text(&workspace, cx).starts_with("Search"));
        (panel_text(&workspace, cx), root, folder)
    }

    /// `FiF_ignoreunsavedChangesInOpenedFiles` (`Notepad_plus.cpp:2216`): off, the open a.txt
    /// is searched in its buffer, whose unsaved text has no hit; on, it is read from disk.
    #[gpui::test]
    async fn ignoring_unsaved_changes_reads_open_files_from_disk(cx: &mut TestAppContext) {
        let (window, workspace, editor, folder) = open(b"ab\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| editor.set_text("zz\n", window, cx))
            })
            .expect("window");
        let search = |cx: &mut TestAppContext| {
            send(window, command("IDM_SEARCH_FINDINFILES"), cx);
            type_query("ab", cx);
            type_files_fields("", "*.txt", &root.to_string_lossy(), cx);
            in_find_window(FindInFiles, cx);
            wait(cx, |cx| panel_text(&workspace, cx).starts_with("Search"));
            panel_text(&workspace, cx)
        };
        assert!(search(cx).starts_with("Search \"ab\" (0 hits in 0 files of 1 searched)"));
        set_config(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="FinderConfig"
            FiF_ignoreunsavedChangesInOpenedFiles="yes" /></GUIConfigs></NotepadPlus>"#,
            cx,
        );
        assert!(
            search(cx).starts_with("Search \"ab\" (1 hit in 1 file of 1 searched)"),
            "the disk's text"
        );
    }

    /// Search > Find in Files opens the tab; Find All walks the folder in name order,
    /// sub-folders where they are reached, skipping hidden folders, the excluded ones
    /// (`!+\skip` at every level) and every name the filters do not match (SRCH-FIF-1). The
    /// open a.txt is searched in its buffer.
    #[gpui::test]
    async fn filters_exclude(cx: &mut TestAppContext) {
        let files: [(&str, &[u8]); 5] = [
            ("b.log", b"x ab\n"),
            ("sub/c.txt", b"x ab\n"),
            (".hid/d.txt", b"x ab\n"),
            ("sub/skip/e.txt", b"x ab\n"),
            ("skip/f.txt", b"x ab\n"),
        ];
        let (text, root, _folder) = find_in(&files, "ab", "*.txt !+\\skip", |_| {}, cx).await;
        assert_eq!(
            text,
            format!(
                "Search \"ab\" (2 hits in 2 files of 2 searched) [Normal]\n  {} (1 hit)\n\
                 \tLine 1: ab\n  {} (1 hit)\n\tLine 1: x ab\n",
                root.join("a.txt").display(),
                root.join("sub/c.txt").display()
            )
        );
    }

    /// A file that fails to load still counts as searched, as Notepad++ counts every file of the
    /// list (`filesCount`, `Notepad_plus.cpp:2300`, `:2380`).
    #[gpui::test]
    async fn a_file_that_fails_to_load_counts_as_searched(cx: &mut TestAppContext) {
        let files: [(&str, &[u8]); 1] = [("u.txt", b"ab\n")];
        let (text, _, _folder) = find_in(
            &files,
            "ab",
            "*.txt",
            |root| {
                std::fs::set_permissions(
                    root.join("u.txt"),
                    std::fs::Permissions::from_mode(0o000),
                )
                .expect("mode");
            },
            cx,
        )
        .await;
        assert!(
            text.starts_with("Search \"ab\" (1 hit in 1 file of 2 searched) [Normal]\n"),
            "{text}"
        );
    }

    /// A Windows-1252 file on disk is decoded as opening it would, so "café" finds its 0xE9.
    #[gpui::test]
    async fn cp1252_file_is_found(cx: &mut TestAppContext) {
        let files: [(&str, &[u8]); 1] = [("w.txt", b"caf\xE9 au lait\r\n")];
        let (text, _, _folder) = find_in(&files, "café", "w.txt", |_| {}, cx).await;
        assert!(
            text.ends_with(" (1 hit)\n\tLine 1: café au lait\n"),
            "{text}"
        );
    }

    /// `DetectEncoding` (`Buffer.cpp:2266-2267`): on, the Shift-JIS file is detected as 932 and
    /// "あ" is found; `no`, uchardet does not run, the file reads as Windows-1252 and has no hit.
    #[gpui::test]
    async fn detect_encoding_no_is_honored(cx: &mut TestAppContext) {
        let (window, workspace, _editor, folder) = open(b"x\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        let sjis = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../npp_core/tests/fixtures/e2/12-shift-jis.txt"
        ))
        .expect("fixture");
        write(&root, "j.txt", &sjis);
        let search = |cx: &mut TestAppContext| {
            send(window, command("IDM_SEARCH_FINDINFILES"), cx);
            type_query("あ", cx);
            type_files_fields("", "j.txt", &root.to_string_lossy(), cx);
            in_find_window(FindInFiles, cx);
            wait(cx, |cx| panel_text(&workspace, cx).starts_with("Search"));
            panel_text(&workspace, cx)
        };
        let detected = search(cx);
        assert!(
            detected.starts_with("Search \"あ\" (1 hit in 1 file"),
            "{detected}"
        );
        set_config(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="DetectEncoding">no</GUIConfig></GUIConfigs></NotepadPlus>"#,
            cx,
        );
        let undetected = search(cx);
        assert!(
            undetected.starts_with("Search \"あ\" (0 hits"),
            "{undetected}"
        );
    }

    /// SRCH-FIP-1: Find in Projects searches the files of the checked Project panels that are
    /// shown, in tree order, those whose name passes Filters (`enumWorkSpaceFiles`, `matchInList`),
    /// into the same results panel; the open a.txt in its buffer. With no checked panel shown it
    /// does nothing. Replace in Projects, confirmed, replaces those files.
    #[gpui::test]
    async fn find_in_projects_searches_the_checked_panels(cx: &mut TestAppContext) {
        use crate::panels::project::ProjectPanel;
        let (window, workspace, _editor, folder) = open(b"ab\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        write(&root, "sub/c.txt", b"x ab\n");
        write(&root, "b.log", b"ab\n");
        write(&root, "d.txt", b"zz\n");
        send(window, command("IDM_VIEW_PROJECT_PANEL_1"), cx);
        let panel = workspace
            .read_with(cx, |workspace, cx| workspace.panel::<ProjectPanel<1>>(cx))
            .expect("Project Panel 1");
        let files = ["sub/c.txt", "b.log", "a.txt", "d.txt"].map(|name| root.join(name));
        panel.update(cx, |panel, cx| {
            panel.new_project(cx);
            panel.add_files(&[0], files.to_vec(), cx);
        });
        // The panel's Find in Projects..., again after each search with hits hides the dialog.
        let reopen = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    crate::find_window::open_in_projects(1, None, window, cx)
                })
                .expect("window");
            cx.run_until_parked();
        };
        reopen(cx);
        let dialog = state(cx);
        assert_eq!(
            cx.read(|cx| (
                dialog.read(cx).dialog.tab,
                dialog.read(cx).saved.fif_projects
            )),
            (
                npp_core::search::dialog::Tab::FindInProjects,
                [true, false, false]
            )
        );
        type_query("ab", cx);
        type_files_fields("é", "*.txt", "", cx);
        in_find_window(FindInFiles, cx);
        wait(cx, |cx| panel_text(&workspace, cx).starts_with("Search"));
        let found = panel_text(&workspace, cx);
        assert_eq!(
            found,
            format!(
                "Search \"ab\" (2 hits in 2 files of 3 searched) [Normal]\n  {} (1 hit)\n\
                 \tLine 1: x ab\n  {} (1 hit)\n\tLine 1: ab\n",
                root.join("sub/c.txt").display(),
                root.join("a.txt").display()
            )
        );

        // Panel 2 alone checked, not shown: nothing is searched.
        reopen(cx);
        cx.update(|cx| {
            dialog.update(cx, |state, _| {
                state.saved.fif_projects = [false, true, false]
            })
        });
        type_query("zz", cx);
        in_find_window(FindInFiles, cx);
        assert_eq!(panel_text(&workspace, cx), found, "no new search");

        cx.update(|cx| {
            dialog.update(cx, |state, _| {
                state.saved.fif_projects = [true, false, false]
            })
        });
        type_query("ab", cx);
        in_find_window(ReplaceInFiles, cx);
        cx.simulate_prompt_answer("OK");
        wait(cx, |cx| cx.read(|cx| dialog.read(cx).status.is_some()));
        assert_eq!(
            std::fs::read(root.join("sub/c.txt")).expect("read"),
            "x é\n".as_bytes()
        );
        assert_eq!(
            std::fs::read(root.join("b.log")).expect("read"),
            b"ab\n",
            "filtered out"
        );

        // Panel 1 hidden, the dialog's activation clears its box, in the history too
        // (`enableProjectCheckmarks`, `FindReplaceDlg.cpp:4908-4922`).
        send(window, command("IDM_VIEW_PROJECT_PANEL_1"), cx);
        cx.run_until_parked();
        cx.simulate_prompt_answer("No"); // PRJ-HIDE-1: the edited workspace asks before hiding.
        window
            .update(cx, |_, window, _| window.activate_window())
            .expect("window");
        cx.run_until_parked();
        crate::find_window::tests::find_window(cx)
            .update(cx, |_, window, _| window.activate_window())
            .expect("window");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| dialog.read(cx).saved.fif_projects), [false; 3]);
    }

    /// Opens a.txt, writes `files` beside it, and runs a confirmed Replace in Files of "ab"
    /// with "é" over `filters`; returns the status line.
    async fn replace_in(
        files: &[(&str, &[u8])],
        filters: &str,
        before: impl FnOnce(&Path),
        cx: &mut TestAppContext,
    ) -> (String, PathBuf, tempfile::TempDir) {
        let (window, _workspace, _editor, folder) = open(b"x\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        for (name, bytes) in files {
            write(&root, name, bytes);
        }
        before(&root);
        send(window, command("IDM_SEARCH_FINDINFILES"), cx);
        type_query("ab", cx);
        type_files_fields("é", filters, &root.to_string_lossy(), cx);
        in_find_window(ReplaceInFiles, cx);
        cx.simulate_prompt_answer("OK");
        let state = state(cx);
        wait(cx, |cx| cx.read(|cx| state.read(cx).status.is_some()));
        let status = cx.read(|cx| state.read(cx).status.clone().expect("status").text);
        (status, root, folder)
    }

    /// Replace in Files writes with `safe_save`: the new bytes are swapped in (another inode),
    /// the file keeps its mode, its encoding (é as 0xE9) and its breaks; the status counts.
    #[gpui::test]
    async fn replace_writes_through_safe_save(cx: &mut TestAppContext) {
        let files: [(&str, &[u8]); 1] = [("r.txt", b"caf\xE9 ab\r\nab\n")];
        let mut inode = 0;
        let (status, root, _folder) = replace_in(
            &files,
            "r.txt",
            |root| {
                let path = root.join("r.txt");
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640))
                    .expect("mode");
                inode = std::fs::metadata(&path).expect("metadata").ino();
            },
            cx,
        )
        .await;
        assert_eq!(status, "Replace in Files: 2 occurrences were replaced.");
        let path = root.join("r.txt");
        assert_eq!(
            std::fs::read(&path).expect("read"),
            b"caf\xE9 \xE9\r\n\xE9\n"
        );
        let after = std::fs::metadata(&path).expect("metadata");
        assert_ne!(after.ino(), inode, "swapped in, not written over");
        assert_eq!(after.mode() & 0o777, 0o640, "the mode is kept");
    }

    /// A file Tessera cannot decode losslessly is never rewritten, though it matches; the
    /// others are. Here a UTF-8 BOM before an invalid byte, which does not decode at all; the
    /// lossy-decode guard itself is `npp_core`'s `lossy_file_is_not_rewritten`.
    #[gpui::test]
    async fn lossy_file_is_not_rewritten(cx: &mut TestAppContext) {
        let lossy: &[u8] = b"\xEF\xBB\xBFab \xFF\n";
        let files: [(&str, &[u8]); 2] = [("l.txt", lossy), ("m.txt", b"ab\n")];
        let (status, root, _folder) = replace_in(&files, "l.txt m.txt", |_| {}, cx).await;
        assert_eq!(std::fs::read(root.join("l.txt")).expect("read"), lossy);
        assert_eq!(
            std::fs::read(root.join("m.txt")).expect("read"),
            "é\n".as_bytes()
        );
        assert_eq!(status, "Replace in Files: 1 occurrence was replaced.");
    }

    /// A link inside the folder to a file outside it is never written: the outside file stays
    /// byte-identical and the status names the link as skipped. The real file beside it is
    /// replaced.
    #[gpui::test]
    async fn replace_skips_a_link_to_an_outside_file(cx: &mut TestAppContext) {
        let outside = tempfile::tempdir().expect("folder");
        let target = outside
            .path()
            .canonicalize()
            .expect("canonical")
            .join("o.txt");
        std::fs::write(&target, b"ab\n").expect("write");
        let files: [(&str, &[u8]); 1] = [("m.txt", b"ab\n")];
        let link_to = target.clone();
        let (status, root, _folder) = replace_in(
            &files,
            "*.txt",
            move |root| std::os::unix::fs::symlink(&link_to, root.join("l.txt")).expect("link"),
            cx,
        )
        .await;
        assert_eq!(std::fs::read(&target).expect("read"), b"ab\n");
        assert_eq!(
            std::fs::read(root.join("m.txt")).expect("read"),
            "é\n".as_bytes()
        );
        assert_eq!(
            status,
            format!(
                "Replace in Files: 1 occurrence was replaced. Skipped (link): {}",
                root.join("l.txt").display()
            )
        );
    }

    /// A link to a folder is walked, as Notepad++ enters every directory entry, junctions and
    /// folder links included (`Notepad_plus.cpp:1957-1972`): Find in Files finds the hit
    /// behind it, and behind a link to a file. A link back to a folder already being walked is
    /// not entered again.
    #[gpui::test]
    async fn find_finds_a_hit_inside_a_linked_folder(cx: &mut TestAppContext) {
        let outside = tempfile::tempdir().expect("folder");
        let outside_root = outside.path().canonicalize().expect("canonical");
        std::fs::write(outside_root.join("c.txt"), b"x ab\n").expect("write");
        let (text, root, _folder) = find_in(
            &[],
            "ab",
            "*.txt",
            |root| {
                std::os::unix::fs::symlink(&outside_root, root.join("out")).expect("link");
                std::os::unix::fs::symlink(root, root.join("same")).expect("link");
                std::os::unix::fs::symlink(&outside_root, root.join("second-branch"))
                    .expect("link");
                std::os::unix::fs::symlink(outside_root.join("c.txt"), root.join("l.txt"))
                    .expect("link");
            },
            cx,
        )
        .await;
        assert_eq!(
            text,
            format!(
                "Search \"ab\" (3 hits in 3 files of 3 searched) [Normal]\n  {} (1 hit)\n\
                 \tLine 1: ab\n  {} (1 hit)\n\tLine 1: x ab\n  {} (1 hit)\n\tLine 1: x ab\n",
                root.join("a.txt").display(),
                root.join("l.txt").display(),
                root.join("out/c.txt").display()
            )
        );
    }

    /// Replace in Files walks the linked folder but never writes behind it: the file there
    /// stays byte-identical and is named as skipped; the real file beside it is replaced.
    #[gpui::test]
    async fn replace_leaves_the_file_behind_a_linked_folder(cx: &mut TestAppContext) {
        let outside = tempfile::tempdir().expect("folder");
        let outside_root = outside.path().canonicalize().expect("canonical");
        std::fs::write(outside_root.join("c.txt"), b"ab\n").expect("write");
        let files: [(&str, &[u8]); 1] = [("m.txt", b"ab\n")];
        let link_to = outside_root.clone();
        let (status, root, _folder) = replace_in(
            &files,
            "c.txt m.txt",
            move |root| std::os::unix::fs::symlink(&link_to, root.join("out")).expect("link"),
            cx,
        )
        .await;
        assert_eq!(
            std::fs::read(outside_root.join("c.txt")).expect("read"),
            b"ab\n"
        );
        assert_eq!(
            std::fs::read(root.join("m.txt")).expect("read"),
            "é\n".as_bytes()
        );
        assert_eq!(
            status,
            format!(
                "Replace in Files: 1 occurrence was replaced. Skipped (link): {}",
                root.join("out/c.txt").display()
            )
        );
    }

    /// An open document is edited as Notepad++ edits one (`Notepad_plus.cpp:2108-2140`): in its
    /// buffer, then saved by its own save path, whatever path the walk reached it by, here a
    /// folder link. The status names it as an open document.
    #[gpui::test]
    async fn replace_edits_an_open_document_reached_through_a_link(cx: &mut TestAppContext) {
        let outside = tempfile::tempdir().expect("folder");
        let outside_root = outside.path().canonicalize().expect("canonical");
        let target = outside_root.join("c.txt");
        std::fs::write(&target, b"ab\n").expect("write");
        let (window, workspace, _editor, folder) = open(b"x\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        std::os::unix::fs::symlink(&outside_root, root.join("out")).expect("link");
        let opened = target.clone();
        let task = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(opened, Default::default(), window, cx)
                })
            })
            .expect("window");
        wait(cx, |_| task.is_ready());
        task.await.expect("opened");
        send(window, command("IDM_SEARCH_FINDINFILES"), cx);
        type_query("ab", cx);
        type_files_fields("é", "c.txt", &root.to_string_lossy(), cx);
        in_find_window(ReplaceInFiles, cx);
        cx.simulate_prompt_answer("OK");
        let state = state(cx);
        wait(cx, |cx| cx.read(|cx| state.read(cx).status.is_some()));
        let status = cx.read(|cx| state.read(cx).status.clone().expect("status").text);
        assert_eq!(
            status,
            format!(
                "Replace in Files: 1 occurrence was replaced. Open document: {}",
                root.join("out/c.txt").display()
            )
        );
        wait(cx, |_| {
            std::fs::read(&target).expect("read") == "é\n".as_bytes()
        });
    }

    /// Another program swaps a folder in the scope for a link to an outside folder after the
    /// walk listed the file, and again after it was read: the file behind the link stays
    /// byte-identical, nothing is counted, and the file is named as skipped.
    #[test]
    fn a_folder_swapped_for_a_link_is_not_written_through() {
        for moment in [super::Moment::Listed, super::Moment::Read] {
            let scope_root = tempfile::tempdir().expect("folder");
            let root = scope_root.path().canonicalize().expect("canonical");
            let outside = tempfile::tempdir().expect("folder");
            let outside_root = outside.path().canonicalize().expect("canonical");
            write(&root, "sub/doc.txt", b"ab\n");
            write(&outside_root, "sub/doc.txt", b"ab\n");
            let path = root.join("sub/doc.txt");
            let done = replace_folder(&root, &mut |_, at| {
                if at == moment {
                    std::fs::rename(root.join("sub"), root.join("sub.aside")).expect("mv");
                    std::os::unix::fs::symlink(outside_root.join("sub"), root.join("sub"))
                        .expect("link");
                }
            });
            assert_eq!(
                std::fs::read(outside_root.join("sub/doc.txt")).expect("read"),
                b"ab\n",
                "{moment:?}"
            );
            assert_eq!(
                std::fs::read(root.join("sub.aside/doc.txt")).expect("read"),
                b"ab\n",
                "{moment:?}"
            );
            assert!(
                matches!(&done, super::ReplacedIn::Done { count: 0, skipped, .. } if *skipped == [path.clone()]),
                "{moment:?}"
            );
        }
    }

    /// Replace in Files of "ab" with "zz" over the .txt files under `root`, on disk, with `at`
    /// playing another program.
    fn replace_folder(root: &Path, at: &mut dyn FnMut(&Path, super::Moment)) -> super::ReplacedIn {
        let documents = std::sync::Arc::new(crate::documents::Documents::default());
        replace_folder_with(&documents, root, "zz", at)
    }

    fn replace_folder_with(
        documents: &std::sync::Arc<crate::documents::Documents>,
        root: &Path,
        replacement: &str,
        at: &mut dyn FnMut(&Path, super::Moment),
    ) -> super::ReplacedIn {
        let options = npp_core::search::Options::default();
        let scope = super::Scope {
            folder: root.to_path_buf(),
            filters: npp_core::search::filters::Filters::parse("*.txt"),
            walk: npp_core::search::filters::Walk {
                sub_folders: true,
                hidden_folders: false,
            },
        };
        let files = super::Files::of(scope).expect("the folder opens");
        match super::replace_on_disk(
            &crate::fs::FilesDoor::of(documents.clone()),
            files,
            &super::Edit {
                query: "ab",
                replacement,
                options: &options,
                load: &crate::documents::load_options(npp_core::doc::Encoding::Undecided),
            },
            &[],
            at,
        ) {
            Ok((done, _)) => super::ReplacedIn::Done {
                count: done.count,
                open: Vec::new(),
                skipped: done.skipped,
                not_replaced: done.not_replaced,
            },
            Err(error) => super::ReplacedIn::Failed(error),
        }
    }

    /// CFG-DEV-11: a closed file whose code page cannot hold the replacement is left
    /// byte-identical and listed as not replaced, with the reason; a UTF-8 file beside it is
    /// replaced. "é" as 0xE9 makes the file this Mac's ANSI code page, as in
    /// `replace_writes_through_safe_save`; "✓" is in no single-byte code page.
    #[test]
    fn a_file_whose_code_page_lacks_the_replacement_is_not_replaced() {
        let parent = tempfile::tempdir().expect("folder");
        let root = parent.path().canonicalize().expect("canonical");
        write(&root, "ansi.txt", b"caf\xE9 ab\n");
        write(&root, "utf8.txt", b"ab\n");
        let documents = std::sync::Arc::new(crate::documents::Documents::default());
        let done = replace_folder_with(&documents, &root, "✓", &mut |_, _| {});
        assert_eq!(
            std::fs::read(root.join("ansi.txt")).expect("read"),
            b"caf\xE9 ab\n"
        );
        assert_eq!(
            std::fs::read(root.join("utf8.txt")).expect("read"),
            "✓\n".as_bytes()
        );
        let super::ReplacedIn::Done {
            count,
            not_replaced,
            ..
        } = done
        else {
            panic!("the replace failed");
        };
        assert_eq!(count, 1);
        assert_eq!(
            not_replaced,
            [(
                root.join("ansi.txt"),
                "the replacement cannot be written in its encoding".to_owned()
            )]
        );
    }

    /// A file Zed starts loading a buffer for after the walk listed it is claimed (ADR 0018,
    /// Claims): Replace in Files leaves it byte-identical and names it as skipped, so the buffer
    /// never adopts bytes it did not read. The file beside it is replaced.
    #[test]
    fn a_file_claimed_after_the_walk_is_not_written() {
        let parent = tempfile::tempdir().expect("folder");
        let root = parent.path().canonicalize().expect("canonical");
        write(&root, "a.txt", b"ab\n");
        write(&root, "b.txt", b"ab\n");
        let claimed = root.join("a.txt");
        let documents = std::sync::Arc::new(crate::documents::Documents::default());
        let mut load = None;
        let done = replace_folder_with(&documents, &root, "zz", &mut |path, moment| {
            if moment == super::Moment::Read && path == claimed {
                load = Some(documents.loading(&claimed));
            }
        });
        assert!(load.is_some(), "the load started");
        assert_eq!(std::fs::read(&claimed).expect("read"), b"ab\n");
        assert_eq!(std::fs::read(root.join("b.txt")).expect("read"), b"zz\n");
        assert!(
            matches!(&done, super::ReplacedIn::Done { count: 1, skipped, .. } if *skipped == [claimed.clone()])
        );
    }

    /// The chosen folder is swapped for a link to an outside folder once the walk has started:
    /// the walk and the writes stay in the folder opened at the start, and the file behind the
    /// link stays byte-identical.
    #[test]
    fn a_root_swapped_for_a_link_after_the_walk_starts_is_not_written_through() {
        let parent = tempfile::tempdir().expect("folder");
        let base = parent.path().canonicalize().expect("canonical");
        let root = base.join("root");
        let outside = base.join("outside");
        write(&root, "sub/doc.txt", b"ab\n");
        write(&outside, "sub/doc.txt", b"ab\n");
        let mut swapped = false;
        let done = replace_folder(&root, &mut |path, moment| {
            if moment == super::Moment::Listing && path.ends_with("sub") && !swapped {
                swapped = true;
                std::fs::rename(&root, base.join("root.aside")).expect("mv");
                std::os::unix::fs::symlink(&outside, &root).expect("link");
            }
        });
        assert!(swapped);
        assert_eq!(
            std::fs::read(outside.join("sub/doc.txt")).expect("read"),
            b"ab\n"
        );
        assert_eq!(
            std::fs::read(base.join("root.aside/sub/doc.txt")).expect("read"),
            b"zz\n",
            "the folder opened at the start is the one written"
        );
        assert!(
            matches!(done, super::ReplacedIn::Done { count: 1, ref skipped, .. } if skipped.is_empty())
        );
    }

    /// A folder inside the scope is moved out of it after its file was read, and a link put at
    /// its old name: the folder and the file are the very ones read, yet the write is refused,
    /// the moved file stays byte-identical, and it is named as skipped.
    #[test]
    fn a_folder_relocated_after_its_read_is_not_written() {
        let parent = tempfile::tempdir().expect("folder");
        let base = parent.path().canonicalize().expect("canonical");
        let root = base.join("root");
        let outside = base.join("outside");
        write(&root, "sub/doc.txt", b"ab\n");
        std::fs::create_dir(&outside).expect("mkdir");
        let done = replace_folder(&root, &mut |_, moment| {
            if moment == super::Moment::Read {
                std::fs::rename(root.join("sub"), outside.join("sub")).expect("mv");
                std::os::unix::fs::symlink(outside.join("sub"), root.join("sub")).expect("link");
            }
        });
        assert_eq!(
            std::fs::read(outside.join("sub/doc.txt")).expect("read"),
            b"ab\n"
        );
        assert!(
            matches!(&done, super::ReplacedIn::Done { count: 0, skipped, .. } if *skipped == [root.join("sub/doc.txt")])
        );
    }

    /// Every file of `root`'s walk with `*.txt`, sub-folders included, by path relative to it.
    fn walk_scope(root: &Path) -> super::Scope {
        super::Scope {
            folder: root.to_path_buf(),
            filters: npp_core::search::filters::Filters::parse("*.txt"),
            walk: npp_core::search::filters::Walk {
                sub_folders: true,
                hidden_folders: false,
            },
        }
    }

    /// Security audit run 2 (`every-view-retained-without-aggregate-bound`): a file without a
    /// hit is not kept, and a file listed under several names (hard links, a link at a name) is
    /// read once, its result shared by every name, which still gets its own block (SRCH-FIF-1).
    #[test]
    fn the_walk_keeps_no_file_without_a_hit_and_reads_each_file_once() {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        write(&root, "none.txt", &b"no match here\n".repeat(512));
        write(
            &root,
            "hit.txt",
            format!("{}x ab\nother\n", "skip\n".repeat(64)).as_bytes(),
        );
        for n in 1..=3 {
            std::fs::hard_link(root.join("none.txt"), root.join(format!("none-{n}.txt")))
                .expect("hard link");
        }
        std::fs::hard_link(root.join("hit.txt"), root.join("hit-1.txt")).expect("hard link");
        std::os::unix::fs::symlink(root.join("hit.txt"), root.join("hit-2.txt")).expect("link");
        let options = npp_core::search::Options::default();
        let load = crate::documents::load_options(npp_core::doc::Encoding::Undecided);
        let query = super::Query {
            text: "ab",
            options: &options,
            whole: &options,
            load: &load,
        };
        let files = super::Files::of(walk_scope(&root)).expect("the folder opens");
        let walked = super::walk(
            files,
            &query,
            &std::collections::HashSet::new(),
            std::collections::HashMap::new(),
        );
        assert_eq!(walked.searched, 7);
        let names: Vec<_> = walked
            .found
            .iter()
            .map(|(path, _)| {
                path.file_name()
                    .expect("a name")
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["hit-1.txt", "hit-2.txt", "hit.txt"]);
        let reads: Vec<_> = walked
            .found
            .iter()
            .map(|(_, source)| match source {
                super::Source::Disk(result) => result,
                super::Source::Open(_) => panic!("no document is open"),
            })
            .collect();
        assert!(
            reads
                .iter()
                .all(|read| std::sync::Arc::ptr_eq(read, reads[0])),
            "one read serves the three names"
        );
        let offset = 64 * "skip\n".len();
        assert_eq!(
            reads[0]
                .as_ref()
                .as_ref()
                .map(|found| (found.lines.lines.len(), found.hits.as_slice())),
            Ok((1, std::slice::from_ref(&(offset + 2..offset + 4))))
        );
    }

    /// SRCH-FIF-1: a folder stays open only while the walk is inside it, so a tree with more
    /// folders than the open-file limit is walked whole. When each file is handed over, the
    /// folders of the files before it are closed, and none is left open at the end.
    #[test]
    fn the_walk_keeps_open_only_the_folders_above_the_file_it_is_at() {
        let parent = tempfile::tempdir().expect("folder");
        let root = parent.path().canonicalize().expect("canonical");
        for n in 0..300 {
            write(&root, &format!("d{n:03}/a.txt"), b"ab\n");
        }
        let mut seen: Vec<std::sync::Weak<safe_save::Folder>> = Vec::new();
        super::Files::of(walk_scope(&root))
            .expect("the folder opens")
            .each(
                super::VisitMode::Identity,
                &mut |_, _| {},
                &mut |listed, _| {
                    assert!(
                        seen.iter().all(|folder| folder.upgrade().is_none()),
                        "a folder before {:?} is still open",
                        listed.path
                    );
                    seen.push(std::sync::Arc::downgrade(&listed.folder));
                },
            );
        assert_eq!(seen.len(), 300);
        assert!(seen.iter().all(|folder| folder.upgrade().is_none()));
    }

    /// SRCH-FIF-1: a folder that cannot be listed is skipped, as Notepad++ skips one
    /// `FindFirstFile` cannot list (`Notepad_plus.cpp:1952-1953`), and the walk goes on.
    #[test]
    fn a_folder_that_cannot_be_listed_is_skipped_and_the_walk_goes_on() {
        let parent = tempfile::tempdir().expect("folder");
        let root = parent.path().canonicalize().expect("canonical");
        for name in ["a", "b", "c"] {
            write(&root, &format!("{name}/x.txt"), b"ab\n");
        }
        let locked = root.join("b");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        let mut found = Vec::new();
        super::Files::of(walk_scope(&root))
            .expect("the folder opens")
            .each(
                super::VisitMode::Identity,
                &mut |_, _| {},
                &mut |listed, _| found.push(listed.path),
            );
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        assert_eq!(found, [root.join("a/x.txt"), root.join("c/x.txt")]);
    }

    /// Hardlinked/duplicated paths to the same open file must only be replaced once.
    #[gpui::test]
    async fn replace_in_files_deduplicates_hardlinked_open_document(cx: &mut TestAppContext) {
        let (window, _workspace, editor, folder) = open(b"ab\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        std::fs::hard_link(root.join("a.txt"), root.join("b.txt")).expect("hardlink");
        send(window, command("IDM_SEARCH_FINDINFILES"), cx);
        type_query("ab", cx);
        type_files_fields("abab", "*.txt", &root.to_string_lossy(), cx);
        in_find_window(ReplaceInFiles, cx);
        cx.simulate_prompt_answer("OK");
        let state = state(cx);
        wait(cx, |cx| cx.read(|cx| state.read(cx).status.is_some()));
        let text = editor.read_with(cx, |editor, cx| editor.text(cx));
        assert_eq!(text, "abab\n", "open buffer must not be double-replaced");
        let status = cx.read(|cx| state.read(cx).status.clone().expect("status").text);
        assert!(
            status.starts_with("Replace in Files: 1 occurrence was replaced."),
            "{status}"
        );
    }

    /// Closing a tab mid-walk must prevent `replace_in_files` from mutating or saving it.
    #[gpui::test]
    async fn replace_in_files_does_not_mutate_tab_closed_mid_walk(cx: &mut TestAppContext) {
        let (window, workspace, editor, folder) = open(b"ab\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        let path = root.join("a.txt");
        let files = super::Files::of(walk_scope(&root)).expect("scope");
        let task = window
            .update(cx, |_, window, cx| {
                super::replace_in_files(
                    &workspace,
                    files,
                    "ab".into(),
                    "zz".into(),
                    npp_core::search::Options::default(),
                    window,
                    cx,
                )
            })
            .expect("window")
            .expect("replace task");
        // Immediately close the open tab before the walk completes and returns to the UI thread.
        window
            .update(cx, |_, window, cx| {
                let item_id = editor.entity_id();
                let pane = workspace.read(cx).active_pane().clone();
                pane.update(cx, |pane, cx| {
                    pane.remove_item(item_id, false, false, window, cx)
                });
            })
            .expect("close tab");
        wait(cx, |_| task.is_ready());
        let _done = task.await;
        assert_eq!(
            std::fs::read(&path).expect("disk"),
            b"ab\n",
            "closed tab's file must not be overwritten"
        );
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "ab\n",
            "closed editor must not be mutated"
        );
    }

    /// Open documents in other workspaces are included in Find in Files (unsaved buffer text wins).
    #[gpui::test]
    async fn find_in_files_finds_unsaved_open_document_in_another_workspace(
        cx: &mut TestAppContext,
    ) {
        let (window1, workspace1, _editor1, folder) = open(b"first\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        let second = root.join("b.txt");
        std::fs::write(&second, b"old\n").expect("write");
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| crate::open_in_new_window(vec![second.clone()], app_state, cx))
            .await
            .expect("second window");
        let window2 = cx
            .update(|cx| {
                cx.windows()
                    .into_iter()
                    .filter_map(|w| w.downcast::<workspace::MultiWorkspace>())
                    .find(|w| w.window_id() != window1.window_id())
            })
            .expect("second workspace window");
        let workspace2 = window2
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("workspace2");
        let mut editor2 = None;
        for _ in 0..200 {
            cx.run_until_parked();
            editor2 = workspace2.read_with(cx, |w, cx| w.active_item_as::<editor::Editor>(cx));
            if editor2.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let editor2 = editor2.expect("second editor");
        window2
            .update(cx, |_, window, cx| {
                editor2.update(cx, |e, cx| e.set_text("needle\n", window, cx))
            })
            .expect("edit second buffer");
        send(window1, command("IDM_SEARCH_FINDINFILES"), cx);
        type_query("needle", cx);
        type_files_fields("", "*.txt", &root.to_string_lossy(), cx);
        in_find_window(FindInFiles, cx);
        wait(cx, |cx| panel_text(&workspace1, cx).starts_with("Search"));
        let text = panel_text(&workspace1, cx);
        assert!(
            text.starts_with("Search \"needle\" (1 hit in 1 file of 2 searched)"),
            "expected unsaved buffer in second workspace to be searched: {text}"
        );
    }

    /// Regex Find in Files searches matched open buffers from background snapshots.
    #[gpui::test]
    async fn find_in_files_regex_searches_open_document_snapshot(cx: &mut TestAppContext) {
        let (window, workspace, editor, folder) = open(b"old\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |e, cx| e.set_text("item42 item99\n", window, cx))
            })
            .expect("edit");
        send(window, command("IDM_SEARCH_FINDINFILES"), cx);
        let dialog = state(cx);
        dialog.update(cx, |d, _| {
            d.dialog.set_mode(npp_core::search::Mode::Regex);
        });
        type_query(r"item\d+", cx);
        type_files_fields("", "*.txt", &root.to_string_lossy(), cx);
        in_find_window(FindInFiles, cx);
        wait(cx, |cx| panel_text(&workspace, cx).starts_with("Search"));
        let text = panel_text(&workspace, cx);
        assert!(
            text.starts_with(r#"Search "item\d+" (2 hits in 1 file of 1 searched) [RegEx]"#),
            "{text}"
        );
    }
}
