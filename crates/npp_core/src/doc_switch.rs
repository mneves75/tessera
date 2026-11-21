//! Switch to Next/Previous Document (`IDC_NEXT_DOC`, `IDC_PREV_DOC`, Ctrl+Tab and Ctrl+Shift+Tab;
//! `NppCommands.cpp:4037-4068`) and its document switcher (`TaskListDlg`), as rules over the
//! views' tabs (VIEW-SWITCH-1). `TaskList` turns the switcher on, `MRU` orders it by use
//! (`Parameters.cpp:6301-6308`).

/// A tab of the switcher's list: its view (0 the current one, 1 the other) and index there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub view: usize,
    pub index: usize,
}

/// The switcher's list and the row it opens on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    pub entries: Vec<Entry>,
    pub selected: usize,
}

/// Whether the command does anything: more than one tab in the visible views (`:4040-4045`).
pub fn switches(views: &[usize]) -> bool {
    views.iter().sum::<usize>() > 1
}

/// `activateNextDoc` (`Notepad_plus.cpp:4397-4422`), with the switcher off: the next (or, `back`,
/// previous) tab of the current view; past its end the other view's first tab when it is
/// visible, else this view's first; before its start the other view's last, else this one's.
/// `views` holds each visible view's tab count, the current view first; `current` is its active
/// tab. The result is the view and the tab to activate.
pub fn next_doc(views: &[usize], current: usize, back: bool) -> Entry {
    let here = views.first().copied().unwrap_or(0);
    let other = views.get(1).copied().filter(|&count| count > 0);
    if !back && current + 1 >= here {
        return match other {
            Some(_) => Entry { view: 1, index: 0 },
            None => Entry { view: 0, index: 0 },
        };
    }
    if back && current == 0 {
        return match other {
            Some(count) => Entry {
                view: 1,
                index: count - 1,
            },
            None => Entry {
                view: 0,
                index: here.saturating_sub(1),
            },
        };
    }
    Entry {
        view: 0,
        index: if back { current - 1 } else { current + 1 },
    }
}

/// The switcher's list (`getTaskListInfo`, `Notepad_plus.cpp:6018-6042`; `WM_GETTASKLISTINFO`,
/// `NppBigSwitch.cpp:1322-1362`): the current view's tabs, then the other view's. With `mru`
/// the list is sorted by last use, most recent first, and the current row is the first; without
/// it the current row is the active tab. The list opens on the row after the current one, or
/// before it (`back`), wrapping (`TaskListDlg.cpp:82-88`).
///
/// `recent[view][index]` is each tab's last use, larger for later; a tab never used sorts last.
pub fn list(recent: &[Vec<Option<usize>>], current: usize, mru: bool, back: bool) -> List {
    let mut entries: Vec<Entry> = recent
        .iter()
        .enumerate()
        .flat_map(|(view, tabs)| (0..tabs.len()).map(move |index| Entry { view, index }))
        .collect();
    let at = if mru {
        // `SortTaskListPred` (`NppBigSwitch.cpp:86-103`): a larger recent tag first.
        entries.sort_by_key(|entry| std::cmp::Reverse(recent[entry.view][entry.index]));
        0
    } else {
        entries
            .iter()
            .position(|entry| entry.view == 0 && entry.index == current)
            .unwrap_or(0)
    };
    let selected = if entries.is_empty() {
        0
    } else {
        step(at, entries.len(), back)
    };
    List { entries, selected }
}

/// `TaskList::moveSelection` (`TaskList.cpp:193-218`): one row on, or back, wrapping.
pub fn step(at: usize, len: usize, back: bool) -> usize {
    if len == 0 {
        0
    } else if back {
        (at + len - 1) % len
    } else {
        (at + 1) % len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(view: usize, index: usize) -> Entry {
        Entry { view, index }
    }

    /// `Notepad_plus.cpp:4397-4422`: on through the view, into the other one at either end.
    #[test]
    fn next_doc_crosses_into_the_other_view() {
        assert_eq!(next_doc(&[3], 0, false), e(0, 1));
        assert_eq!(next_doc(&[3], 2, false), e(0, 0));
        assert_eq!(next_doc(&[3], 0, true), e(0, 2));
        assert_eq!(next_doc(&[3, 2], 2, false), e(1, 0));
        assert_eq!(next_doc(&[3, 2], 0, true), e(1, 1));
        assert_eq!(next_doc(&[3, 2], 1, true), e(0, 0));
        assert!(!switches(&[1]) && switches(&[1, 1]));
    }

    /// `NppBigSwitch.cpp:1322-1362`, `TaskListDlg.cpp:82-88`: tab order opens past the active
    /// tab; MRU order opens on the document used before this one.
    #[test]
    fn the_switcher_lists_both_views_in_tab_or_mru_order() {
        let recent = vec![vec![Some(5), Some(9), None], vec![Some(7)]];
        let tabs = list(&recent, 1, false, false);
        assert_eq!(tabs.entries, vec![e(0, 0), e(0, 1), e(0, 2), e(1, 0)]);
        assert_eq!(tabs.selected, 2);
        assert_eq!(list(&recent, 0, false, true).selected, 3);
        let mru = list(&recent, 1, true, false);
        assert_eq!(mru.entries, vec![e(0, 1), e(1, 0), e(0, 0), e(0, 2)]);
        assert_eq!(mru.selected, 1);
        assert_eq!(list(&recent, 1, true, true).selected, 3);
        assert_eq!(step(3, 4, false), 0);
    }
}
