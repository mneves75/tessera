//! PRJ-FMT-* (02-formats/project.md): Notepad++'s `.workspace` files.

use npp_core::project::{
    Folder, MAX_DEPTH, Node, absolute_path, folder_nodes, label, parse, relative_path, write,
};

const WS: &str = "/w/proj/site.workspace";

/// A file as Notepad++ v8.9.9 writes it (no declaration, four-space indent, ` />`, CRLF),
/// written from `writeWorkSpace` and pugixml's formatter, not from Tessera's output.
const SAMPLE: &str = "<NotepadPlus>\r\n    <Project name=\"Web &amp; API\">\r\n        <Folder name=\"src\">\r\n            <File name=\"src/index.html\" />\r\n            <Folder name=\"empty\" />\r\n        </Folder>\r\n        <File name=\"/etc/hosts\" />\r\n        <File name=\"notes &quot;v2&quot;.txt\" />\r\n    </Project>\r\n    <Project name=\"Second\" />\r\n</NotepadPlus>\r\n";

fn file(path: &str) -> Node {
    Node::File(path.to_owned())
}

fn folder(name: &str, children: Vec<Node>) -> Folder {
    Folder {
        name: name.to_owned(),
        children,
        expanded: false,
    }
}

/// PRJ-FMT-1 and PRJ-FMT-2: a workspace reads into its projects, folders and full paths, and
/// writes back byte for byte.
#[test]
fn a_workspace_reads_and_writes_back_byte_for_byte() {
    let projects = parse(SAMPLE, WS).expect("a workspace");
    assert_eq!(
        projects,
        [
            folder(
                "Web & API",
                vec![
                    Node::Folder(folder(
                        "src",
                        vec![
                            file("/w/proj/src/index.html"),
                            Node::Folder(folder("empty", vec![])),
                        ]
                    )),
                    file("/etc/hosts"),
                    file("/w/proj/notes \"v2\".txt"),
                ]
            ),
            folder("Second", vec![]),
        ]
    );
    assert_eq!(write(&projects, WS).as_deref(), Some(SAMPLE));
    assert_eq!(write(&[], WS).as_deref(), Some("<NotepadPlus />\r\n"));
}

/// PRJ-FMT-1: the root and a first `<Project>` are required; other elements are skipped; a
/// missing name is empty; raw tabs and line breaks in a name become spaces, `&#9;` stays a tab.
#[test]
fn reading_needs_the_root_and_a_project_and_skips_the_rest() {
    assert_eq!(parse("<Other />", WS), None);
    assert_eq!(parse("<NotepadPlus />", WS), None);
    assert_eq!(
        parse("<NotepadPlus><Folder name=\"x\"/></NotepadPlus>", WS),
        None
    );
    assert_eq!(parse("not xml <", WS), None);
    let xml = "<?xml version=\"1.0\"?>\n<NotepadPlus>\n<!-- c -->\n<Project>\n<Extra><File name=\"lost\"/></Extra>\n<File name=\"a\tb\nc&#9;d\"/>\n<Folder><File/></Folder>\n</Project>\n<Ignored/>\n</NotepadPlus>";
    assert_eq!(
        parse(xml, WS).expect("a workspace"),
        [folder(
            "",
            vec![
                file("/w/proj/a b c\td"),
                Node::Folder(folder("", vec![file("/w/proj")])),
            ]
        )]
    );
}

/// PRJ-FMT-3: names are relative to the workspace file's folder when that folder occurs in the
/// path, which Notepad++ does not check ends at a separator; `..` resolves on reading.
#[test]
fn paths_are_relative_to_the_workspace_folder_with_notepad_plus_pluss_quirks() {
    assert_eq!(relative_path("/w/proj/a.txt", WS), "a.txt");
    assert_eq!(relative_path("/w/proj/sub/b.txt", WS), "sub/b.txt");
    assert_eq!(relative_path("/other/c.txt", WS), "/other/c.txt");
    assert_eq!(relative_path("/w/projX/d.txt", WS), "X/d.txt");
    assert_eq!(absolute_path("sub/../a.txt", WS), "/w/proj/a.txt");
    assert_eq!(absolute_path("./b.txt", WS), "/w/proj/b.txt");
    assert_eq!(absolute_path("/abs/e.txt", WS), "/abs/e.txt");
    assert_eq!(label("/w/proj/a.txt"), "a.txt");
    assert_eq!(label("C:\\work\\win.txt"), "win.txt");
}

/// PRJ-ADD-2: "Add Files from Directory" adds non-hidden subfolders recursively, then the files,
/// hidden files included.
#[test]
fn a_directory_adds_its_visible_folders_then_its_files() {
    let dir = tempfile::tempdir().expect("temporary folder");
    let root = dir.path();
    std::fs::create_dir_all(root.join("sub/deeper")).expect("folders");
    std::fs::create_dir(root.join(".git")).expect("hidden folder");
    for name in ["b.txt", "A.txt", ".env", "sub/inner.rs", ".git/config"] {
        std::fs::write(root.join(name), "x").expect("file");
    }
    let at = |name: &str| root.join(name).to_string_lossy().into_owned();
    assert_eq!(
        folder_nodes(root, MAX_DEPTH),
        [
            Node::Folder(folder(
                "sub",
                vec![
                    Node::Folder(folder("deeper", vec![])),
                    file(&at("sub/inner.rs")),
                ]
            )),
            file(&at(".env")),
            file(&at("A.txt")),
            file(&at("b.txt")),
        ]
    );
}

fn nested(folders: usize) -> String {
    let mut xml = String::from("<NotepadPlus><Project name=\"p\">");
    xml.push_str(&"<Folder name=\"f\">".repeat(folders));
    xml.push_str(&"</Folder>".repeat(folders));
    xml.push_str("</Project></NotepadPlus>");
    xml
}

/// PRJ-FMT-5: an element nested deeper than `MAX_DEPTH` levels (`<NotepadPlus>` is level 1)
/// refuses the file, so a crafted file 100,000 levels deep is refused without exhausting the
/// stack; a tree deeper than that is not written.
#[test]
fn a_workspace_nested_past_the_cap_is_refused() {
    assert_eq!(MAX_DEPTH, 256);
    assert_eq!(parse(&nested(100_000), WS), None);
    assert_eq!(parse(&nested(MAX_DEPTH - 1), WS), None);
    let deepest = parse(&nested(MAX_DEPTH - 2), WS).expect("at the cap");
    let written = write(&deepest, WS).expect("writable");
    assert_eq!(parse(&written, WS).as_ref(), Some(&deepest));

    let mut chain = Folder::default();
    for _ in 0..MAX_DEPTH {
        chain = folder("f", vec![Node::Folder(chain)]);
    }
    assert_eq!(write(&[chain], WS), None);
}

/// PRJ-ADD-2: a folder walk stops at its level budget: deeper subfolders are left out.
#[test]
fn a_directory_walk_stops_at_its_level_budget() {
    let dir = tempfile::tempdir().expect("temporary folder");
    let root = dir.path();
    std::fs::create_dir_all(root.join("sub/deeper")).expect("folders");
    std::fs::write(root.join("sub/inner.rs"), "x").expect("file");
    let inner = root.join("sub/inner.rs").to_string_lossy().into_owned();
    assert_eq!(
        folder_nodes(root, 1),
        [Node::Folder(folder("sub", vec![file(&inner)]))]
    );
    assert_eq!(folder_nodes(root, 0), []);
}

/// PRJ-FMT-6: a file that ends before every element is closed is refused, as pugixml's load is
/// (`status_end_element_mismatch` when the last tag is not closed, `src/pugixml/pugixml.cpp:3586-3587`,
/// checked by `openWorkSpace`, pp:357-360): no cut of a valid file reads as projects.
#[test]
fn a_truncated_workspace_is_refused() {
    let whole = "<NotepadPlus>\r\n    <Project name=\"A\">\r\n        <File name=\"a.txt\" />\r\n    </Project>\r\n    <Project name=\"B\" />\r\n</NotepadPlus>";
    assert!(parse(whole, WS).is_some());
    for cut in 0..whole.len() {
        assert_eq!(
            parse(&whole[..cut], WS),
            None,
            "cut at {cut}: {:?}",
            &whole[..cut]
        );
    }
}

fn tree() -> Vec<Folder> {
    vec![
        folder(
            "p0",
            vec![
                Node::Folder(folder("f", vec![file("/a")])),
                file("/b"),
                file("/c"),
            ],
        ),
        folder("p1", vec![]),
    ]
}

/// PRJ-MOVE-1: Move Up and Down swap a node with its sibling, a project with a project, and
/// do nothing at the end of the list or for the root (`TreeView::moveUp`, `moveDown`).
#[test]
fn move_up_and_down_swap_siblings() {
    use npp_core::project::move_sibling;
    let mut projects = tree();
    assert_eq!(move_sibling(&mut projects, &[0, 2], true), Some(vec![0, 1]));
    assert_eq!(projects[0].children[1], file("/c"));
    assert_eq!(move_sibling(&mut projects, &[0, 0], true), None);
    assert_eq!(move_sibling(&mut projects, &[0, 2], false), None);
    assert_eq!(move_sibling(&mut projects, &[0], false), Some(vec![1]));
    assert_eq!(projects[0].name, "p1");
    assert_eq!(move_sibling(&mut projects, &[], true), None);
    assert_eq!(move_sibling(&mut projects, &[7, 0], true), None);
}

/// PRJ-DND-1: a drop moves a folder or file to the end of a project or folder; the root and
/// projects never move, and nothing drops on the root, a file, itself, inside itself or on
/// the folder holding it (`TreeView::canBeDropped`, pp:106-111).
#[test]
fn a_drop_moves_a_node_into_a_project_or_folder() {
    use npp_core::project::{MAX_DEPTH, drop_node};
    let mut projects = tree();
    let before = projects.clone();
    for (dragged, target) in [
        (&[0][..], &[1][..]),
        (&[0, 1][..], &[][..]),
        (&[0, 1][..], &[0, 2][..]),
        (&[0, 0][..], &[0, 0][..]),
        (&[0, 0][..], &[0, 0][..]),
        (&[0, 1][..], &[0][..]),
    ] {
        assert_eq!(
            drop_node(&mut projects, dragged, target),
            None,
            "{dragged:?} on {target:?}"
        );
    }
    assert_eq!(projects, before);
    // A file into the folder before it, then the folder into the other project.
    assert_eq!(
        drop_node(&mut projects, &[0, 2], &[0, 0]),
        Some(vec![0, 0, 1])
    );
    assert_eq!(projects[0].children.len(), 2);
    assert_eq!(drop_node(&mut projects, &[0, 0], &[1]), Some(vec![1, 0]));
    assert_eq!(projects[0].children, [file("/b")]);
    let Node::Folder(moved) = &projects[1].children[0] else {
        panic!("a folder");
    };
    assert_eq!(moved.children, [file("/a"), file("/c")]);
    // A folder into a later sibling's subtree lands where that sibling moved to.
    let mut projects = vec![folder(
        "p",
        vec![
            Node::Folder(folder("x", vec![])),
            Node::Folder(folder("y", vec![])),
        ],
    )];
    assert_eq!(
        drop_node(&mut projects, &[0, 0], &[0, 1]),
        Some(vec![0, 0, 0])
    );
    // Too deep: a chain of folders as deep as the cap allows refuses another level.
    let mut deep = Node::Folder(folder("leaf", vec![]));
    for _ in 0..MAX_DEPTH - 4 {
        deep = Node::Folder(folder("d", vec![deep]));
    }
    let mut projects = vec![folder("p", vec![deep, Node::Folder(folder("t", vec![]))])];
    assert_eq!(drop_node(&mut projects, &[0, 0], &[0, 1]), None);
}

/// PRJ-KEY-1: F2 on a file edits its label, which replaces the name at the end of its path
/// (pp:690-722); a path with no separator is all label.
#[test]
fn a_files_label_edit_renames_the_name_in_its_path() {
    assert_eq!(
        npp_core::project::relabel("/w/src/a.txt", "b.rs"),
        "/w/src/b.rs"
    );
    assert_eq!(
        npp_core::project::relabel("/w/a.txt/a.txt", "c"),
        "/w/a.txt/c",
        "the last occurrence"
    );
    assert_eq!(npp_core::project::relabel("a.txt", "b.txt"), "b.txt");
    assert_eq!(
        npp_core::project::relabel(r"C:\w\a.txt", "b.txt"),
        r"C:\w\b.txt"
    );
}

/// PRJ-PATH-1: Modify File Path's box gives at most `MAX_PATH - 1` UTF-16 units, cut before a
/// surrogate pair the limit would split (pp:1446-1448).
#[test]
fn the_path_box_gives_at_most_259_utf16_units() {
    let long = "a".repeat(300);
    assert_eq!(npp_core::project::edit_box_text(&long).len(), 259);
    assert_eq!(npp_core::project::edit_box_text("/w/a.txt"), "/w/a.txt");
    let pair = format!("{}\u{1F600}", "a".repeat(258));
    assert_eq!(npp_core::project::edit_box_text(&pair), "a".repeat(258));
    assert_eq!(npp_core::project::edit_box_text(""), "");
}
