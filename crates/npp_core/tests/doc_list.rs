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

/// DL-ICON-1: the row's icon is monitored before read-only before unsaved (vfslv:247).
#[test]
fn a_rows_icon_is_monitored_then_read_only_then_unsaved() {
    use npp_core::doc_list::{Status, status};
    assert_eq!(status(false, false, false), Status::Saved);
    assert_eq!(status(false, false, true), Status::Unsaved);
    assert_eq!(status(false, true, true), Status::ReadOnly);
    assert_eq!(status(true, true, true), Status::Monitored);
}

/// DL-SEL-1: a plain click selects one row, Command toggles a row, Shift selects from the mark.
#[test]
fn clicks_select_one_toggle_or_extend_from_the_mark() {
    use npp_core::doc_list::click;
    let order = [1, 2, 3, 4];
    assert_eq!(
        click(&order, &[1], Some(1), 3, false, false),
        (vec![3], Some(3))
    );
    assert_eq!(
        click(&order, &[3], Some(3), 1, true, false),
        (vec![1, 3], Some(1))
    );
    assert_eq!(
        click(&order, &[1, 3], Some(1), 3, true, false),
        (vec![1], Some(3))
    );
    assert_eq!(
        click(&order, &[2], Some(2), 4, false, true),
        (vec![2, 3, 4], Some(2))
    );
    assert_eq!(
        click(&order, &[3], Some(3), 1, false, true),
        (vec![1, 2, 3], Some(3))
    );
    // No mark: Shift selects the row alone.
    assert_eq!(click(&order, &[], None, 2, false, true), (vec![2], Some(2)));
}

/// DL-MENU-2: Copy Selected Names and Pathnames end each name with CR LF (`buf2Clipboard`).
#[test]
fn copied_names_end_with_crlf() {
    use npp_core::doc_list::clipboard_text;
    assert_eq!(clipboard_text(["a.txt", "b.rs"]), "a.txt\r\nb.rs\r\n");
    assert_eq!(clipboard_text(["", "b.rs"]), "b.rs\r\n");
    assert_eq!(clipboard_text(Vec::<&str>::new()), "");
}

/// DL-KEY-2: Up and Down move to the row before or after the mark, clamped at the ends; with no
/// mark shown, either takes the first row.
#[test]
fn arrow_keys_step_from_the_mark_and_stop_at_the_ends() {
    let order = [10, 20, 30];
    assert_eq!(npp_core::doc_list::step(&order, Some(20), true), Some(30));
    assert_eq!(npp_core::doc_list::step(&order, Some(20), false), Some(10));
    assert_eq!(npp_core::doc_list::step(&order, Some(30), true), Some(30));
    assert_eq!(npp_core::doc_list::step(&order, Some(10), false), Some(10));
    assert_eq!(npp_core::doc_list::step(&order, None, false), Some(10));
    assert_eq!(
        npp_core::doc_list::step(&order, Some(99), true),
        Some(10),
        "a folded mark"
    );
    assert_eq!(npp_core::doc_list::step::<i32>(&[], None, true), None);
}
