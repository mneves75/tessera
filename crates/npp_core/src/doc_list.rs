//! The Document List's rows and column sort (`VerticalFileSwitcher`, 07-panels DL-*), as pure
//! functions. Sources at v8.9.9: `src/WinControls/VerticalFileSwitcher/` (`vfs:` is
//! `VerticalFileSwitcher.cpp`, `vfslv:` is `VerticalFileSwitcherListView.cpp`).

use std::cmp::Ordering;

/// One document's columns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The file name without its extension (`PathFindFileName`, then `PathRemoveExtension` while
    /// the extension column shows, vfslv:141-147).
    pub name: String,
    /// The extension with its dot (`PathFindExtension`, vfslv:162), or empty.
    pub ext: String,
    /// The folder with its trailing separator (`_wsplitpath_s` drive and dir, vfslv:166-169), or
    /// empty for a document with no folder (an untitled `new 1`).
    pub path: String,
}

/// The columns, in their order on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Ext,
    Path,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// The list's own order: the active view's tabs, then the other view's.
    #[default]
    None,
    Up,
    Down,
}

/// The header's sort state (`_lastSortingColumn`, `_lastSortingDirection`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub column: Column,
    pub direction: Direction,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            column: Column::Name,
            direction: Direction::None,
        }
    }
}

impl Sort {
    /// A header click (`setHeaderOrder`, vfs:633-669, called at vfs:434-448): another column
    /// starts at Up; the same column goes Up, Down, None.
    #[must_use]
    pub fn click(self, column: Column) -> Self {
        let last = if self.column == column {
            self.direction
        } else {
            Direction::None
        };
        let direction = match last {
            Direction::None => Direction::Up,
            Direction::Up => Direction::Down,
            Direction::Down => Direction::None,
        };
        Self { column, direction }
    }
}

/// The rows of a document whose full path (or untitled name) is `full`.
#[must_use]
pub fn row(full: &str) -> Row {
    let (folder, file) = match full.rfind('/') {
        Some(at) => full.split_at(at + 1),
        None => ("", full),
    };
    let dot = extension_start(file);
    Row {
        name: file[..dot].to_owned(),
        ext: file[dot..].to_owned(),
        path: folder.to_owned(),
    }
}

/// Where `PathFindExtension` puts the extension: the last `.` with no space after it, else the
/// end. A name that starts with a dot is all extension (`.bashrc`).
fn extension_start(file: &str) -> usize {
    let mut dot = None;
    for (at, c) in file.char_indices() {
        match c {
            ' ' => dot = None,
            '.' => dot = Some(at),
            _ => {}
        }
    }
    dot.unwrap_or(file.len())
}

/// The display order of `rows` as indices into them (`ListViewCompareProc`, vfs:41-56): the
/// column's text compared, reversed for Down; ties keep the list's order. `None` is the list's
/// own order (vfs:441-445 reloads it).
#[must_use]
pub fn order(rows: &[Row], sort: Sort) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..rows.len()).collect();
    if sort.direction == Direction::None {
        return indices;
    }
    let text = |ix: usize| -> &str {
        let row = &rows[ix];
        match sort.column {
            Column::Name => &row.name,
            Column::Ext => &row.ext,
            Column::Path => &row.path,
        }
    };
    indices.sort_by(|a, b| {
        let result = compare(text(*a), text(*b));
        if sort.direction == Direction::Down {
            result.reverse()
        } else {
            result
        }
    });
    indices
}

/// `lstrcmp`'s word order, approximated: case-insensitive, and for text equal but for case, the
/// lowercase letter first.
fn compare(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| b.cmp(a))
}

/// A row's icon (`setItemIconStatus`, vfslv:247; `add`, vfslv:348): monitored first, then
/// read-only, then unsaved, else saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Saved,
    Unsaved,
    ReadOnly,
    Monitored,
}

/// `isMonitoringOn() ? 3 : (isReadOnly() ? 2 : (isDirty() ? 1 : 0))` (vfslv:247).
#[must_use]
pub fn status(monitored: bool, read_only: bool, dirty: bool) -> Status {
    if monitored {
        Status::Monitored
    } else if read_only {
        Status::ReadOnly
    } else if dirty {
        Status::Unsaved
    } else {
        Status::Saved
    }
}

/// A click on row `clicked` of a multi-selection list view (the list has no `LVS_SINGLESEL`,
/// vfslv:36-39): plain, it selects that row alone; with Command (Ctrl on Windows) it toggles that
/// row; with Shift it selects the rows from the mark to it, in `order`. Plain and toggling clicks
/// move the mark (`ListView_GetSelectionMark`); a Shift click keeps it. Returns the selection, in
/// `order`, and the mark.
#[must_use]
pub fn click<T: Copy + PartialEq>(
    order: &[T],
    selected: &[T],
    mark: Option<T>,
    clicked: T,
    toggle: bool,
    extend: bool,
) -> (Vec<T>, Option<T>) {
    let position = |row: T| order.iter().position(|other| *other == row);
    if extend && let (Some(from), Some(to)) = (mark.and_then(position), position(clicked)) {
        let (low, high) = (from.min(to), from.max(to));
        return (order[low..=high].to_vec(), mark);
    }
    if toggle {
        let mut rows: Vec<T> = order
            .iter()
            .copied()
            .filter(|row| selected.contains(row) != (*row == clicked))
            .collect();
        rows.retain(|row| position(*row).is_some());
        return (rows, Some(clicked));
    }
    (vec![clicked], Some(clicked))
}

/// Up or Down in the list, a report list view's own keys (vfs:473-488 leaves them to it): the
/// row after or before `mark` in `order`, the rows shown, clamped at the ends; with no mark among
/// them, either key takes the first row. The caller selects that row alone and marks it; nothing
/// switches. `None` when the list is empty.
#[must_use]
pub fn step<T: Copy + PartialEq>(order: &[T], mark: Option<T>, down: bool) -> Option<T> {
    let Some(at) = mark.and_then(|mark| order.iter().position(|row| *row == mark)) else {
        return order.first().copied();
    };
    let next = if down {
        (at + 1).min(order.len() - 1)
    } else {
        at.saturating_sub(1)
    };
    order.get(next).copied()
}

/// `buf2Clipboard` (`MISC/Common/Common.cpp:1061-1080`): each name followed by CR LF, an empty
/// name adding nothing until the text has some.
#[must_use]
pub fn clipboard_text<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut text = String::new();
    for name in names {
        text.push_str(name);
        if !text.is_empty() && !text.ends_with("\r\n") {
            text.push_str("\r\n");
        }
    }
    text
}
