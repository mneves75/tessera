//! The File menu's recent files (FILE-RECENT-1, chapter `docs/spec/06-commands.md`):
//! `LastRecentFileList` (`lastRecentFileList.cpp`) and its menu labels (`BuildMenuFileName`,
//! `MISC/Common/Common.cpp:650-710`), as data. `config.xml` keeps the list in `<History>`
//! (`Parameters.cpp:3757-3777`, `:5532-5550`, `:5729-5745`).

use std::collections::VecDeque;

use crate::formats::config::MAX_RECENT_FILES;

/// `MAX_PATH`: the longest name a label shows whole (`Common.cpp:693-703`).
const MAX_PATH: usize = 260;

/// `NB_DEFAULT_LRF_CUSTOMLENGTH` (`NppConstants.h:342`): what "Customize Maximum Length" starts
/// at.
pub const DEFAULT_CUSTOM_LENGTH: i64 = 100;

/// `LastRecentFileList`: the paths, newest first, at most `max`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentFiles {
    items: VecDeque<String>,
    max: usize,
    locked: bool,
}

impl RecentFiles {
    /// The list `config.xml` gives: its `<File>` entries in the file's order, oldest first, each
    /// added in turn as `Notepad_plus::init` adds them (`Notepad_plus.cpp:684-691`), so the last
    /// is the newest; `keep` drops a file at launch (`CheckHistoryFiles`, `doesFileExist`).
    pub fn load<'a>(
        files: impl IntoIterator<Item = &'a str>,
        max: usize,
        keep: impl Fn(&str) -> bool,
    ) -> RecentFiles {
        let mut list = RecentFiles {
            items: VecDeque::new(),
            max: max.min(MAX_RECENT_FILES),
            locked: false,
        };
        for file in files.into_iter().take(MAX_RECENT_FILES) {
            if keep(file) {
                list.add(file);
            }
        }
        list
    }

    /// `add` (`lastRecentFileList.cpp:160-185`): to the front, moved there when it is in the list
    /// already, the oldest dropped past `max`; nothing with a max of 0 or while locked.
    pub fn add(&mut self, path: &str) {
        if self.max == 0 || self.locked {
            return;
        }
        self.remove(path);
        if self.items.len() >= self.max {
            self.items.pop_back();
        }
        self.items.push_front(path.to_owned());
    }

    /// `remove` (`:187-207`): an exact match (`wcscmp`), nothing while locked.
    pub fn remove(&mut self, path: &str) {
        if self.locked {
            return;
        }
        self.items.retain(|item| item != path);
    }

    /// `clear` (`:210-224`): Empty Recent Files List.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// `setUserMaxNbLRF` (`:248-266`): the oldest past `max` are dropped.
    pub fn set_max(&mut self, max: usize) {
        self.max = max.min(MAX_RECENT_FILES);
        self.items.truncate(self.max);
    }

    /// `setLock` (`lastRecentFileList.h:66-68`): the quit locks it while closing the documents a
    /// remembered session reopens (`NppBigSwitch.cpp:2958-2970`).
    pub fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
    }

    /// The paths, newest first.
    pub fn items(&self) -> impl ExactSizeIterator<Item = &str> {
        self.items.iter().map(String::as_str)
    }

    /// `getFirstItem`: what Restore Recent Closed File opens.
    pub fn first(&self) -> Option<&str> {
        self.items.front().map(String::as_str)
    }

    /// `saveLRFL` (`:269-279`): the paths as `<History>` keeps them, oldest first, so a load puts
    /// the newest in front again.
    pub fn file_order(&self) -> Vec<String> {
        self.items.iter().rev().cloned().collect()
    }
}

/// `BuildMenuFileName` (`Common.cpp:650-710`) with `ordinalNumber`: "n: " and the name `custom`
/// (`History customLength`) asks for: the whole path below 0, the file name at 0, the path cut
/// to `custom` characters above 0. A name of `MAX_PATH` characters or more keeps its first 127
/// and last 130 around "...". macOS menus have no mnemonics, so no `&` is put in or doubled.
pub fn label(pos: usize, path: &str, custom: i64) -> String {
    let name = match usize::try_from(custom) {
        Ok(0) => long(file_name(path)),
        Ok(max) => compact(path, max),
        Err(_) => long(path),
    };
    format!("{}: {name}", pos + 1)
}

/// `PathFindFileName`: what follows the last separator.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `Common.cpp:693-703`: a name of `MAX_PATH` characters or more keeps its first
/// `MAX_PATH / 2 - 3` and last `MAX_PATH / 2` around "...".
fn long(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() < MAX_PATH {
        return name.to_owned();
    }
    let head: String = chars[..MAX_PATH / 2 - 3].iter().collect();
    let tail: String = chars[chars.len() - MAX_PATH / 2..].iter().collect();
    format!("{head}...{tail}")
}

/// `PathCompactPathEx(…, max + 1)` (`Common.cpp:684-689`), a Windows function with no source in
/// Notepad++: at most `max` characters, the path's start, "...", then the separator and file
/// name; a file name too long for that is cut, "..." after it.
fn compact(path: &str, max: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max {
        return path.to_owned();
    }
    let name: Vec<char> = file_name(path).chars().collect();
    // The separator before the name, when there is one.
    let tail = if name.len() < chars.len() {
        name.len() + 1
    } else {
        name.len()
    };
    if tail + 3 > max {
        let kept: String = name.iter().take(max.saturating_sub(3)).collect();
        return format!("{kept}...");
    }
    let head: String = chars[..max - 3 - tail].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{head}...{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `config.xml` holds the oldest first; the load puts the last entry in front, drops a file
    /// `keep` refuses and keeps the newest `max` (`Notepad_plus.cpp:684-691`, `add`).
    #[test]
    fn load_puts_the_files_last_entry_first() {
        let list = RecentFiles::load(["/a", "/b", "/gone", "/c"], 2, |f| f != "/gone");
        assert_eq!(list.items().collect::<Vec<_>>(), ["/c", "/b"]);
        assert_eq!(list.file_order(), ["/b", "/c"], "saved oldest first");
        let back = RecentFiles::load(list.file_order().iter().map(String::as_str), 2, |_| true);
        assert_eq!(back, list, "a save and a load give the same list");
    }

    /// `add` moves a path already listed to the front and drops the oldest past the max;
    /// `remove` takes an exact match; a max of 0 or a lock keeps the list as it is.
    #[test]
    fn add_bumps_and_drops_the_oldest() {
        let mut list = RecentFiles::load([], 3, |_| true);
        for path in ["/a", "/b", "/c", "/a", "/d"] {
            list.add(path);
        }
        assert_eq!(list.items().collect::<Vec<_>>(), ["/d", "/a", "/c"]);
        list.remove("/A");
        assert_eq!(list.items().len(), 3, "exact match only");
        list.remove("/a");
        assert_eq!(list.first(), Some("/d"));
        list.set_locked(true);
        list.add("/e");
        list.remove("/d");
        assert_eq!(list.items().collect::<Vec<_>>(), ["/d", "/c"], "locked");
        list.set_locked(false);
        list.set_max(1);
        assert_eq!(list.items().collect::<Vec<_>>(), ["/d"]);
        list.set_max(0);
        list.add("/f");
        assert_eq!(list.items().len(), 0, "a max of 0 keeps nothing");
    }

    /// `BuildMenuFileName`: "n: " then the full path (-1), the file name (0) or the path cut
    /// to the custom length, the file name kept; a name of `MAX_PATH` or more is cut in the
    /// middle.
    #[test]
    fn labels_follow_the_custom_length() {
        let path = "/Users/me/projects/notes/today.txt";
        assert_eq!(label(0, path, -1), format!("1: {path}"));
        assert_eq!(label(9, path, 0), "10: today.txt");
        assert_eq!(label(10, path, 0), "11: today.txt");
        assert_eq!(label(0, path, 20), "1: /Users/.../today.txt");
        assert_eq!(label(0, path, 20).chars().count(), 23);
        assert_eq!(label(0, path, 100), format!("1: {path}"));
        assert_eq!(
            label(0, "/x/averyveryverylongname.txt", 10),
            "1: averyve..."
        );
        let deep = format!("/{}", "d".repeat(300));
        let shown = label(0, &deep, -1);
        assert_eq!(shown.chars().count(), 3 + 127 + 3 + 130);
        assert!(shown.contains("..."));
    }
}
