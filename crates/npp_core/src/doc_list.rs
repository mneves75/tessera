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
