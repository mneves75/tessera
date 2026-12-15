//! Notepad++'s `.workspace` files, the Project panels' format (docs/spec/02-formats/project.md,
//! 07-panels PRJ-*). Sources at v8.9.9: `src/WinControls/ProjectPanel/ProjectPanel.cpp` (`pp:`).

use std::path::{Component, Path, PathBuf};

use quick_xml::{
    escape::unescape,
    events::{BytesStart, Event},
};

/// The largest workspace file read (PRJ-FMT-7). Notepad++ sets no limit; Tessera refuses a
/// larger file so the panel never holds more than this in memory to parse it.
pub const MAX_FILE_BYTES: u64 = 16 << 20;

/// The deepest an element may sit, `<NotepadPlus>` being level 1 (PRJ-FMT-5). Notepad++ sets
/// no limit; Tessera refuses a deeper file so no tree walk can exhaust the stack.
pub const MAX_DEPTH: usize = 256;

/// A tree node under a project: a folder of nodes, or a file by its full path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Folder(Folder),
    File(String),
}

/// A named list of nodes: a project (a `<Project>`) or a folder in one (a `<Folder>`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub children: Vec<Node>,
    /// Whether the panel shows the children (the tree view's `TVIS_EXPANDED`); never read from
    /// or written to the file, so a workspace opens folded (pp:386 expands the root only).
    pub expanded: bool,
}

/// The label a file shows: its name (`PathFindFileName`, pp:589), after the last `/` or `\`.
#[must_use]
pub fn label(path: &str) -> &str {
    path.rfind(['/', '\\']).map_or(path, |at| &path[at + 1..])
}

/// What `GetDlgItemText` reads from Modify File Path's box into its `MAX_PATH` buffer
/// (pp:1446-1448): at most 259 UTF-16 units, cut before a pair the limit would split.
#[must_use]
pub fn edit_box_text(text: &str) -> &str {
    const UNITS: usize = 259;
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > UNITS {
            return &text[..at];
        }
    }
    text
}

/// A file's label edited to `new` (F2, `TVN_ENDLABELEDIT`, pp:690-722): the label's last
/// occurrence in the path (`rfind`, the name at its end) is replaced by `new`, so the node names
/// another file in the same folder. The file on disk is not touched.
#[must_use]
pub fn relabel(path: &str, new: &str) -> String {
    let old = label(path);
    match path.rfind(old) {
        Some(at) => format!("{}{new}{}", &path[..at], &path[at + old.len()..]),
        None => path.to_owned(),
    }
}

/// The workspace file's folder (`PathRemoveFileSpec`): everything before its last `/`.
fn folder_of(workspace: &str) -> &str {
    workspace.rfind('/').map_or("", |at| &workspace[..at])
}

/// `getRelativePath` (pp:533-546): when the workspace file's folder occurs in `file`, the text
/// after that folder's length, without one leading separator; otherwise `file` unchanged. Notepad++
/// looks for the folder anywhere in the path and does not check that it ends at a separator.
#[must_use]
pub fn relative_path(file: &str, workspace: &str) -> String {
    let folder = folder_of(workspace);
    if !file.contains(folder) {
        return file.to_owned();
    }
    let rest = file.get(folder.len()..).unwrap_or(file);
    rest.strip_prefix('/').unwrap_or(rest).to_owned()
}

/// `getAbsoluteFilePath` (pp:615-625): an absolute name stays; a relative one is appended to the
/// workspace file's folder, with `.` and `..` resolved as `PathAppend` does.
#[must_use]
pub fn absolute_path(name: &str, workspace: &str) -> String {
    if name.starts_with('/') {
        return name.to_owned();
    }
    let mut path = PathBuf::from(folder_of(workspace));
    for component in Path::new(name).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                path.pop();
            }
            other => path.push(other),
        }
    }
    path.to_string_lossy().into_owned()
}

/// Reads a workspace file (`openWorkSpace`, pp:341-389, and `buildTreeFrom`, pp:548-613): the
/// projects under `<NotepadPlus>`; `None` when that root or its first `<Project>` is missing.
/// Elements other than `Folder` and `File` are skipped; a missing `name` reads as empty. Attribute
/// whitespace is normalized to spaces, as pugixml's default `parse_wconv_attribute` does. Any
/// element nested deeper than [`MAX_DEPTH`] refuses the file, and so does a file that ends before
/// its elements close (PRJ-FMT-6), as pugixml's load does (`src/pugixml/pugixml.cpp:3586-3587`).
#[must_use]
pub fn parse(xml: &str, workspace: &str) -> Option<Vec<Folder>> {
    crate::formats::xml::check_bounds(xml, MAX_DEPTH).ok()?;
    let xml = xml.replace("\r\n", "\n").replace('\r', "\n");
    let mut reader = quick_xml::Reader::from_str(&xml);
    // The open elements: (tag, the folder it builds, or None for a skipped element).
    let mut stack: Vec<Option<Folder>> = Vec::new();
    let mut root_seen = false;
    let mut projects = Vec::new();
    loop {
        let event = reader.read_event().ok()?;
        let (start, empty) = match &event {
            Event::Start(start) => (Some(start), false),
            Event::Empty(start) => (Some(start), true),
            Event::End(_) => {
                let closed = stack.pop()?;
                close(closed, &mut stack, &mut projects);
                continue;
            }
            Event::Eof if stack.is_empty() => break,
            Event::Eof => return None,
            _ => continue,
        };
        let Some(start) = start else { continue };
        if stack.len() >= MAX_DEPTH {
            return None;
        }
        let tag = start.name().as_ref().to_vec();
        let opened = match (stack.len(), tag.as_slice()) {
            (0, b"NotepadPlus") if !root_seen => {
                root_seen = true;
                Some(Folder::default())
            }
            (1, b"Project") if is_open(&stack, 0) => Some(named(start)),
            (depth, b"Folder") if depth >= 2 && is_open(&stack, depth - 1) => Some(named(start)),
            (depth, b"File") if depth >= 2 && is_open(&stack, depth - 1) => {
                let name = attribute(start, b"name").unwrap_or_default();
                if let Some(Some(parent)) = stack.last_mut() {
                    parent
                        .children
                        .push(Node::File(absolute_path(&name, workspace)));
                }
                None
            }
            _ => None,
        };
        if empty {
            close(opened, &mut stack, &mut projects);
        } else {
            stack.push(opened);
        }
    }
    (!projects.is_empty()).then_some(projects)
}

fn is_open(stack: &[Option<Folder>], depth: usize) -> bool {
    stack.get(depth).is_some_and(Option::is_some)
}

/// An element ends: a project joins the list, a folder its parent.
fn close(closed: Option<Folder>, stack: &mut [Option<Folder>], projects: &mut Vec<Folder>) {
    let Some(folder) = closed else { return };
    match stack.len() {
        0 => {}
        1 => projects.push(folder),
        _ => {
            if let Some(Some(parent)) = stack.last_mut() {
                parent.children.push(Node::Folder(folder));
            }
        }
    }
}

fn named(start: &BytesStart) -> Folder {
    Folder {
        name: attribute(start, b"name").unwrap_or_default(),
        children: Vec::new(),
        expanded: false,
    }
}

fn attribute(start: &BytesStart, key: &[u8]) -> Option<String> {
    let attribute = start
        .attributes()
        .flatten()
        .find(|attribute| attribute.key.as_ref() == key)?;
    // Raw whitespace becomes spaces before escapes decode, so `&#9;` stays a tab.
    let raw = String::from_utf8_lossy(&attribute.value).replace(['\t', '\n'], " ");
    Some(unescape(&raw).map_or(raw.clone(), |text| text.into_owned()))
}

/// Writes a workspace file (`writeWorkSpace`, pp:416-468, `buildProjectXml`, pp:470-498, saved by
/// `saveFileProject`, `src/NppXml.h:93-95`): no declaration, four-space indents, an element with no
/// children self-closed as `<X />`, files named relative to the workspace's folder, and CRLF line
/// ends (`format_save_file_text` on Windows). `None` when an element would sit deeper than
/// [`MAX_DEPTH`], which `parse` would refuse.
#[must_use]
pub fn write(projects: &[Folder], workspace: &str) -> Option<String> {
    let mut out = String::new();
    if projects.is_empty() {
        out.push_str("<NotepadPlus />\r\n");
        return Some(out);
    }
    out.push_str("<NotepadPlus>\r\n");
    for project in projects {
        write_folder("Project", project, 1, workspace, &mut out)?;
    }
    out.push_str("</NotepadPlus>\r\n");
    Some(out)
}

/// Writes `folder` at `depth` (`<NotepadPlus>` is 0, so the element's level is `depth + 1`).
fn write_folder(
    tag: &str,
    folder: &Folder,
    depth: usize,
    workspace: &str,
    out: &mut String,
) -> Option<()> {
    if depth >= MAX_DEPTH {
        return None;
    }
    let indent = "    ".repeat(depth);
    let name = escape(&folder.name);
    if folder.children.is_empty() {
        out.push_str(&format!("{indent}<{tag} name=\"{name}\" />\r\n"));
        return Some(());
    }
    out.push_str(&format!("{indent}<{tag} name=\"{name}\">\r\n"));
    for child in &folder.children {
        match child {
            Node::Folder(folder) => write_folder("Folder", folder, depth + 1, workspace, out)?,
            Node::File(path) => {
                if depth + 1 >= MAX_DEPTH {
                    return None;
                }
                let name = escape(&relative_path(path, workspace));
                out.push_str(&format!("{indent}    <File name=\"{name}\" />\r\n"));
            }
        }
    }
    out.push_str(&format!("{indent}</{tag}>\r\n"));
    Some(())
}

/// pugixml's attribute escaping: `&`, `<`, `>` and `"` by name, other control characters as
/// numeric references.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if (c as u32) < 32 => out.push_str(&format!("&#{};", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// "Add Files from Directory..." (`recursiveAddFilesFrom`, pp:1311-1366): each subfolder that is
/// not hidden becomes a folder, recursively, then the folder's files follow. Hidden here is a
/// name starting with a dot. Entries come in name order (NTFS lists them sorted). At most
/// `levels` levels of folders are added; deeper subfolders are left out, their files with them.
#[must_use]
pub fn folder_nodes(dir: &Path, levels: usize) -> Vec<Node> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = read.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name().to_string_lossy().to_lowercase());
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir {
            if levels > 0 && !name.starts_with('.') {
                folders.push(Node::Folder(Folder {
                    name,
                    children: folder_nodes(&path, levels - 1),
                    expanded: false,
                }));
            }
        } else {
            files.push(Node::File(path.to_string_lossy().into_owned()));
        }
    }
    folders.extend(files);
    folders
}

/// The node at `at` (`[p]` is project `p`, then child indices); `None` for `[]` or a path that
/// leaves the tree.
#[must_use]
pub fn node_at<'a>(projects: &'a [Folder], at: &[usize]) -> Option<NodeRef<'a>> {
    let (first, rest) = at.split_first()?;
    let mut node = NodeRef::Folder(projects.get(*first)?);
    for ix in rest {
        let NodeRef::Folder(folder) = node else {
            return None;
        };
        node = match folder.children.get(*ix)? {
            Node::Folder(inner) => NodeRef::Folder(inner),
            Node::File(path) => NodeRef::File(path),
        };
    }
    Some(node)
}

/// A node seen in place: a project or folder, or a file's path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeRef<'a> {
    Folder(&'a Folder),
    File(&'a str),
}

/// The list that holds the node at `at`: the projects for `[p]`, else its parent's children.
fn siblings_mut<'a>(projects: &'a mut Vec<Folder>, at: &[usize]) -> Option<Siblings<'a>> {
    let (last, parent) = at.split_last()?;
    if parent.is_empty() {
        return Some(Siblings::Projects(projects, *last));
    }
    let (first, rest) = parent.split_first()?;
    let mut folder = projects.get_mut(*first)?;
    for ix in rest {
        match folder.children.get_mut(*ix)? {
            Node::Folder(inner) => folder = inner,
            Node::File(_) => return None,
        }
    }
    Some(Siblings::Children(&mut folder.children, *last))
}

enum Siblings<'a> {
    Projects(&'a mut Vec<Folder>, usize),
    Children(&'a mut Vec<Node>, usize),
}

/// Move Up and Move Down (`IDM_PROJECT_MOVEUP`, `IDM_PROJECT_MOVEDOWN`, pp:1061-1073;
/// `TreeView::moveUp`, `moveDown`, `swapTreeViewItem`, `TreeView.cpp:599-678`): the node at `at`
/// swaps places with its previous or next sibling, a project with a project. Returns the node's
/// new address, or `None` (nothing changes) at the end of its list, for the root, or for an
/// address that is not in the tree.
pub fn move_sibling(projects: &mut Vec<Folder>, at: &[usize], up: bool) -> Option<Vec<usize>> {
    let (len, ix) = match siblings_mut(projects, at)? {
        Siblings::Projects(list, ix) => (list.len(), ix),
        Siblings::Children(list, ix) => (list.len(), ix),
    };
    if ix >= len {
        return None;
    }
    let other = if up { ix.checked_sub(1)? } else { ix + 1 };
    if other >= len {
        return None;
    }
    match siblings_mut(projects, at)? {
        Siblings::Projects(list, _) => list.swap(ix, other),
        Siblings::Children(list, _) => list.swap(ix, other),
    }
    let mut moved = at.to_vec();
    *moved.last_mut()? = other;
    Some(moved)
}

/// How many folder levels `node` holds: 0 for a file, 1 and its deepest child's for a folder.
fn folder_height(node: &Node) -> usize {
    match node {
        Node::File(_) => 0,
        Node::Folder(folder) => 1 + folder.children.iter().map(folder_height).max().unwrap_or(0),
    }
}

/// A drag and drop in the tree (`TreeView::dropItem`, `canBeDropped`, `moveTreeViewItem`,
/// `TreeView.cpp:506-597`; the panel's lists, pp:106-111): the node at `dragged` moves to the
/// end of the project or folder at `target`. Refused (`None`, nothing changes): dragging the
/// root or a project (`addCanNotDragOutList`), dropping on the root, a file (`canDropIn`), the
/// node itself, a node inside it, or the folder already holding it, and, Tessera's addition,
/// a drop that would nest folders past PRJ-FMT-5's [`MAX_DEPTH`] levels. Returns the node's
/// new address.
pub fn drop_node(
    projects: &mut Vec<Folder>,
    dragged: &[usize],
    target: &[usize],
) -> Option<Vec<usize>> {
    if dragged.len() < 2 || target.is_empty() || target.starts_with(dragged) {
        return None;
    }
    let (_, parent) = dragged.split_last()?;
    if parent == target {
        return None;
    }
    let NodeRef::Folder(_) = node_at(projects, target)? else {
        return None;
    };
    let height = match node_at(projects, dragged)? {
        NodeRef::Folder(folder) => folder_height(&Node::Folder(folder.clone())),
        NodeRef::File(_) => 0,
    };
    if target.len() + 1 + height >= MAX_DEPTH {
        return None;
    }
    let node = match siblings_mut(projects, dragged)? {
        Siblings::Children(list, ix) => list.remove(ix),
        Siblings::Projects(..) => return None,
    };
    // The removal shifts a later sibling of the dragged node, or a node inside one, up by one.
    let mut target = target.to_vec();
    let depth = parent.len();
    if target.len() > depth && target[..depth] == *parent && target[depth] > dragged[depth] {
        target[depth] -= 1;
    }
    let (first, rest) = target.split_first()?;
    let mut folder = projects.get_mut(*first)?;
    for ix in rest {
        match folder.children.get_mut(*ix)? {
            Node::Folder(inner) => folder = inner,
            Node::File(_) => return None,
        }
    }
    folder.children.push(node);
    target.push(folder.children.len() - 1);
    Some(target)
}
