//! Find in Files, Replace in Files and Replace All in All Opened Documents (SRCH-FIF-1, M3
//! ticket 9). The folder walk follows `getMatchedFileNames` (`Notepad_plus.cpp:1944-1995`) over
//! a listing sorted by name ignoring case, as NTFS lists; a name starting with `.` or carrying
//! `UF_HIDDEN` is hidden. Symbolic links to folders are entered, as Notepad++ enters them, but
//! Replace in Files never writes a file reached through a link. An open document is searched
//! (and replaced) in its buffer, every other file through `npp_core::search::files` on its
//! bytes, read and written with `safe_save`, so a file changed between the two is not
//! overwritten; a file that does not load back to its own bytes is never rewritten.

use std::path::{Path, PathBuf};

use editor::Editor;
use gpui::{App, AppContext as _, Entity, Task, Window};
use npp_core::search::files::{self, Rewrite};
use npp_core::search::filters::{self, Entry, Filters, Walk};
use npp_core::search::finder::Summary;
use npp_core::search::{Error, Options};
use workspace::Workspace;

use crate::find::Replaced;
use crate::results::{FindAll, Searched};

/// The Find in Files tab's fields.
#[derive(Clone, Debug)]
pub(crate) struct Scope {
    pub(crate) folder: PathBuf,
    pub(crate) filters: Filters,
    pub(crate) walk: Walk,
}

/// The files of `scope` in walk order (`getMatchedFileNames`).
pub(crate) fn files_of(scope: &Scope) -> Vec<PathBuf> {
    let root = scope.folder.clone();
    filters::walk(&scope.filters, scope.walk, |relative| list(&root, relative))
        .into_iter()
        .map(|relative| scope.folder.join(relative))
        .collect()
}

/// A folder's device and inode, links followed.
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path)
        .ok()
        .map(|found| (found.dev(), found.ino()))
}

/// The entries of `root`/`relative`. A link to a folder is a folder, as Notepad++ enters every
/// entry with `FILE_ATTRIBUTE_DIRECTORY` (`Notepad_plus.cpp:1957-1972`), except a link to a
/// folder already being walked (`root` or one between it and this one), which would never end.
fn list(root: &Path, relative: &str) -> Vec<Entry> {
    use std::os::macos::fs::MetadataExt as _;
    /// `UF_HIDDEN` (`sys/stat.h`).
    const UF_HIDDEN: u32 = 0x8000;
    let Ok(read) = std::fs::read_dir(root.join(relative)) else {
        return Vec::new();
    };
    let mut walking: Vec<(u64, u64)> = identity(root).into_iter().collect();
    let mut at = root.to_path_buf();
    for part in Path::new(relative).components() {
        at.push(part);
        walking.extend(identity(&at));
    }
    let mut entries: Vec<Entry> = read
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let kind = entry.file_type().ok()?;
            // The entry itself, not its target: its own name and flags say whether it is hidden.
            let metadata = entry.metadata().ok()?;
            let folder = if kind.is_symlink() {
                let target = entry.path();
                let folder = target.is_dir();
                if folder && identity(&target).is_some_and(|found| walking.contains(&found)) {
                    return None;
                }
                folder
            } else {
                kind.is_dir()
            };
            Some(Entry {
                folder,
                hidden: name.starts_with('.') || metadata.st_flags() & UF_HIDDEN != 0,
                name,
            })
        })
        .collect();
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    entries
}

/// The open documents by path, each with the editor that shows it.
fn open_by_path(workspace: &Entity<Workspace>, cx: &App) -> Vec<(PathBuf, Entity<Editor>)> {
    workspace
        .read(cx)
        .items_of_type::<Editor>(cx)
        .filter_map(|editor| {
            let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
            let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
            Some((path, editor))
        })
        .collect()
}

fn load_options() -> npp_core::doc::LoadOptions {
    crate::documents::load_options(npp_core::doc::Encoding::Undecided)
}

/// Find in Files (`findInFiles`, `Notepad_plus.cpp:2266-2400`): every file of `scope` searched
/// whole, its block in the results panel. None when the folder does not exist.
pub(crate) fn find_in_files(
    workspace: &Entity<Workspace>,
    scope: Scope,
    query: String,
    options: Options,
    grouping: String,
    window: &mut Window,
    cx: &mut App,
) -> Option<Task<Option<FindAll>>> {
    if !scope.folder.is_dir() {
        return None;
    }
    let open = open_by_path(workspace, cx);
    let whole = Options {
        in_selection: false,
        ..options.clone()
    };
    let mut in_buffers = Vec::new();
    for (path, editor) in &open {
        if let Some(found) = crate::find::find_all(editor, &query, &whole, window, cx) {
            in_buffers.push((path.clone(), found, crate::results::document_of(editor, cx)));
        }
    }
    let workspace = workspace.downgrade();
    let task = cx.background_spawn({
        let query = query.clone();
        let options = options.clone();
        async move {
            let paths = files_of(&scope);
            let mut found: Vec<(PathBuf, Option<Result<files::Found, Error>>)> = Vec::new();
            for path in paths {
                if in_buffers.iter().any(|(open, _, _)| *open == path) {
                    found.push((path, None));
                    continue;
                }
                let result = safe_save::read_bound(&path).ok().and_then(|(bytes, _)| {
                    files::search(&bytes, &load_options(), &query, &options)
                });
                if let Some(result) = result {
                    found.push((path, Some(result)));
                }
            }
            (found, in_buffers)
        }
    });
    Some(window.spawn(cx, async move |cx| {
        let (found, mut in_buffers) = task.await;
        let files = found.len();
        cx.update(|window, cx| {
            let mut searched = Vec::new();
            let mut error = None;
            for (path, result) in found {
                let name = path.to_string_lossy().into_owned();
                let (view, hits, document) = match result {
                    Some(Ok(found)) => (
                        found.view,
                        Ok(found.hits),
                        crate::results::Document::at(path),
                    ),
                    Some(Err(failure)) => (
                        String::new(),
                        Err(failure),
                        crate::results::Document::at(path),
                    ),
                    None => {
                        let at = in_buffers.iter().position(|(open, _, _)| *open == path)?;
                        let (_, found, document) = in_buffers.swap_remove(at);
                        (found.view, found.hits, document)
                    }
                };
                match hits {
                    Ok(hits) => searched.push(Searched {
                        name,
                        view,
                        hits,
                        document,
                    }),
                    Err(failure) => {
                        error = Some(failure);
                        break;
                    }
                }
            }
            let workspace = workspace.upgrade()?;
            let summary = Summary {
                query: &query,
                options: &options,
                selection: false,
                line_filter: false,
                searched: files,
                grouping: &grouping,
            };
            Some(crate::results::show(
                &workspace, &summary, &searched, error, window, cx,
            ))
        })
        .ok()
        .flatten()
    }))
}

/// What a replace across documents did, for the status line.
pub(crate) enum ReplacedIn {
    /// The occurrences replaced, and the files left alone because they are reached through a
    /// link, at their name or as a folder, or their folder changed after the read.
    Done(usize, Vec<PathBuf>),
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
    ReplacedIn::Done(total, Vec::new())
}

/// Replace in Files (`replaceInFilelist`, `Notepad_plus.cpp:2069-2180`): every file of `scope`
/// replaced whole. An open document is replaced in its buffer, then saved when something was
/// replaced (`MainFileManager.saveBuffer`); any other file is written back through
/// `safe_save` against the very file read, and only when it loaded losslessly.
pub(crate) fn replace_in_files(
    workspace: &Entity<Workspace>,
    scope: Scope,
    query: String,
    replacement: String,
    options: Options,
    window: &mut Window,
    cx: &mut App,
) -> Option<Task<ReplacedIn>> {
    if !scope.folder.is_dir() {
        return None;
    }
    let paths = files_of(&scope);
    let Ok(canonical_root) = scope.folder.canonicalize() else {
        return None;
    };
    let open = open_by_path(workspace, cx);
    let whole = Options {
        wrap: true,
        in_selection: false,
        ..options.clone()
    };
    let mut total = 0;
    let mut on_disk = Vec::new();
    for path in paths {
        let Some((_, editor)) = open.iter().find(|(open, _)| *open == path) else {
            on_disk.push(path);
            continue;
        };
        match crate::find::replace_all(editor, &query, &replacement, &whole, window, cx) {
            Some(Replaced::Done(count, None)) if count > 0 => {
                total += count;
                let buffer = editor.read(cx).buffer().read(cx).as_singleton();
                let project = workspace.read(cx).project().clone();
                if let Some(buffer) = buffer {
                    let save = project.update(cx, |project, cx| project.save_buffer(buffer, cx));
                    cx.spawn(async move |_| {
                        if let Err(error) = save.await {
                            log::error!("Replace in Files: saving an open document: {error:#}");
                        }
                    })
                    .detach();
                }
            }
            Some(Replaced::Done(_, Some(error)) | Replaced::Failed(error)) => {
                return Some(Task::ready(ReplacedIn::Failed(error)));
            }
            _ => {}
        }
    }
    Some(cx.background_spawn(async move {
        replace_on_disk(
            &scope.folder,
            &canonical_root,
            on_disk,
            &Edit {
                query: &query,
                replacement: &replacement,
                options: &options,
            },
            total,
            |_, _| {},
        )
    }))
}

/// What Replace in Files replaces, file after file.
struct Edit<'a> {
    query: &'a str,
    replacement: &'a str,
    options: &'a Options,
}

/// Where Replace in Files is in one file, for the test hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moment {
    /// The walk listed the file; nothing of it is read yet.
    Listed,
    /// Its bytes are read; nothing is written yet.
    Read,
}

/// Replace in Files on the files no document shows, `total` occurrences already replaced in
/// open ones. `at(path, moment)` lets a test play another program.
fn replace_on_disk(
    root: &Path,
    canonical_root: &Path,
    on_disk: Vec<PathBuf>,
    edit: &Edit<'_>,
    mut total: usize,
    mut at: impl FnMut(&Path, Moment),
) -> ReplacedIn {
    let mut skipped = Vec::new();
    for path in on_disk {
        let Ok(relative) = path.strip_prefix(root) else {
            skipped.push(path);
            continue;
        };
        // Read and written under the canonical root, a path with no link in it: a link there
        // now, at the name or as any folder, refuses the read, and the binding holds the folder
        // the read opened, so a write after that folder was swapped is refused too.
        let real = canonical_root.join(relative);
        at(&path, Moment::Listed);
        let (bytes, binding) = match safe_save::read_bound_nofollow(&real) {
            Ok(read) => read,
            Err(safe_save::SaveError::ThroughLink { .. }) => {
                skipped.push(path);
                continue;
            }
            Err(_) => continue,
        };
        at(&path, Moment::Read);
        match files::replace(
            &bytes,
            &load_options(),
            edit.query,
            edit.replacement,
            edit.options,
        ) {
            Ok(Rewrite::Replaced { bytes, count }) => {
                match safe_save::write_atomically(&real, &bytes, &binding) {
                    Ok(_) => total += count,
                    Err(safe_save::SaveError::FileChangedOnDisk { .. }) => skipped.push(path),
                    Err(refused) => {
                        log::warn!("Replace in Files: {path:?} not written: {refused}")
                    }
                }
            }
            Ok(Rewrite::Skipped) => {
                log::info!("Replace in Files: {path:?} does not load losslessly; not rewritten")
            }
            Ok(Rewrite::Unchanged | Rewrite::Unencodable) => {}
            Err(error) => return ReplacedIn::Failed(error),
        }
    }
    ReplacedIn::Done(total, skipped)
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
    use crate::find_window::tests::{in_find_window, state, type_files_fields, type_query};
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
    /// behind it. A link back to a folder already being walked is not entered again.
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
            },
            cx,
        )
        .await;
        assert_eq!(
            text,
            format!(
                "Search \"ab\" (2 hits in 2 files of 2 searched) [Normal]\n  {} (1 hit)\n\
                 \tLine 1: ab\n  {} (1 hit)\n\tLine 1: x ab\n",
                root.join("a.txt").display(),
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
            let options = npp_core::search::Options::default();
            let done = super::replace_on_disk(
                &root,
                &root,
                vec![path.clone()],
                &super::Edit {
                    query: "ab",
                    replacement: "zz",
                    options: &options,
                },
                0,
                |_, at| {
                    if at == moment {
                        std::fs::rename(root.join("sub"), root.join("sub.aside")).expect("mv");
                        std::os::unix::fs::symlink(outside_root.join("sub"), root.join("sub"))
                            .expect("link");
                    }
                },
            );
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
                matches!(&done, super::ReplacedIn::Done(0, skipped) if *skipped == [path.clone()]),
                "{moment:?}"
            );
        }
    }
}
