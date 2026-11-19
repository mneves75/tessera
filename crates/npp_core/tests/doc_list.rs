//! DL-ROW-1 and DL-SORT-1 (07-panels): the Document List's columns and its header sort.

use npp_core::doc_list::{Column, Direction, Row, Sort, order, row};

fn r(name: &str, ext: &str, path: &str) -> Row {
    Row {
        name: name.to_owned(),
        ext: ext.to_owned(),
        path: path.to_owned(),
    }
}

/// DL-ROW-1: the name loses its extension, the extension keeps its dot, the path keeps its
/// trailing separator; `PathFindExtension` ignores a dot followed by a space and treats a leading
/// dot as the extension; an untitled document has only a name.
#[test]
fn a_row_splits_name_extension_and_folder_as_the_shell_does() {
    assert_eq!(
        row("/Users/a/src/main.rs"),
        r("main", ".rs", "/Users/a/src/")
    );
    assert_eq!(
        row("/Users/a/archive.tar.gz"),
        r("archive.tar", ".gz", "/Users/a/")
    );
    assert_eq!(row("/Users/a/Makefile"), r("Makefile", "", "/Users/a/"));
    assert_eq!(row("/Users/a/.bashrc"), r("", ".bashrc", "/Users/a/"));
    assert_eq!(
        row("/Users/a/notes.v2 final"),
        r("notes.v2 final", "", "/Users/a/")
    );
    assert_eq!(
        row("/Users/a/my.file.txt"),
        r("my.file", ".txt", "/Users/a/")
    );
    assert_eq!(row("/Users/a.b/readme"), r("readme", "", "/Users/a.b/"));
    assert_eq!(row("new 1"), r("new 1", "", ""));
}

/// DL-SORT-1: a header click on a new column sorts Up; the same column cycles Up, Down, None,
/// and None is the list's own order.
#[test]
fn a_header_click_cycles_up_down_and_the_lists_own_order() {
    let rows = [
        r("beta", ".txt", "/z/"),
        r("Alpha", ".rs", "/y/"),
        r("alpha", ".md", "/x/"),
        r("gamma", ".rs", "/w/"),
    ];
    let sort = Sort::default();
    assert_eq!(order(&rows, sort), [0, 1, 2, 3]);

    let sort = sort.click(Column::Name);
    assert_eq!(sort.direction, Direction::Up);
    assert_eq!(order(&rows, sort), [2, 1, 0, 3]);

    let sort = sort.click(Column::Name);
    assert_eq!(sort.direction, Direction::Down);
    assert_eq!(order(&rows, sort), [3, 0, 1, 2]);

    let sort = sort.click(Column::Name);
    assert_eq!(sort.direction, Direction::None);
    assert_eq!(order(&rows, sort), [0, 1, 2, 3]);

    // Down on Name, then a click on Ext starts Up again; equal extensions keep the list's order.
    let sort = sort
        .click(Column::Name)
        .click(Column::Name)
        .click(Column::Ext);
    assert_eq!(
        sort,
        Sort {
            column: Column::Ext,
            direction: Direction::Up
        }
    );
    assert_eq!(order(&rows, sort), [2, 1, 3, 0]);

    let sort = Sort::default().click(Column::Path);
    assert_eq!(order(&rows, sort), [3, 2, 1, 0]);
}
