//! PRJ-FMT-* (02-formats/project.md): Notepad++'s `.workspace` files.

use npp_core::project::{
    Folder, Node, absolute_path, folder_nodes, label, parse, relative_path, write,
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
    assert_eq!(write(&projects, WS), SAMPLE);
    assert_eq!(write(&[], WS), "<NotepadPlus />\r\n");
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
        folder_nodes(root),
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
