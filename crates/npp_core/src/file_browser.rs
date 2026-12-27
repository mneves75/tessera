//! Folder as Workspace (07-panels, FAW-*): which folders the panel may hold as roots. Source:
//! `src/WinControls/FileBrowser/fileBrowser.cpp` (`fb:`) at v8.9.9, with `/` for Windows' `\`.

/// What adding a folder does to the panel's roots (`FileBrowser::addRootFolder`, fb:1047-1089).
#[derive(Debug, PartialEq, Eq)]
pub enum AddRoot {
    /// A new root, the folder without its trailing separator.
    Added(String),
    /// The folder is a root already: nothing changes.
    AlreadyRoot,
    /// The folder is inside this root: the panel selects it there and adds no root.
    InsideRoot(String),
    /// This root is inside the folder: refused until that root is removed.
    ContainsRoot(String),
}

/// Adds `folder` to `roots` as Notepad++ does: one trailing separator is dropped, then each
/// root in order is compared, case-sensitively, as the same folder, a folder holding `folder`, or
/// a folder inside it (fb:1052-1088).
pub fn add_root(roots: &[String], folder: &str) -> AddRoot {
    let folder = folder.strip_suffix('/').unwrap_or(folder);
    for root in roots {
        if root == folder {
            return AddRoot::AlreadyRoot;
        }
        if is_related(root, folder) {
            return AddRoot::InsideRoot(root.clone());
        }
        if is_related(folder, root) {
            return AddRoot::ContainsRoot(root.clone());
        }
    }
    AddRoot::Added(folder.to_owned())
}

/// `isRelatedRootFolder` (fb:109-127): `sub` starts with `root`, and the component at `root`'s
/// last index is the same in both, so `/a/b` holds `/a/b/c` but not `/a/bc`.
fn is_related(root: &str, sub: &str) -> bool {
    if root.is_empty() || sub.is_empty() || !sub.starts_with(root) {
        return false;
    }
    let root_parts: Vec<&str> = root.split('/').collect();
    let sub_parts: Vec<&str> = sub.split('/').collect();
    let last = root_parts.len() - 1;
    sub_parts.get(last) == Some(&root_parts[last])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    /// FAW-ROOT-1.
    #[test]
    fn a_folder_is_added_once_and_never_nested_in_another_root() {
        let existing = roots(&["/src/app", "/notes"]);
        assert_eq!(
            add_root(&existing, "/src/lib/"),
            AddRoot::Added("/src/lib".into())
        );
        assert_eq!(add_root(&existing, "/src/app/"), AddRoot::AlreadyRoot);
        assert_eq!(
            add_root(&existing, "/src/app/ui"),
            AddRoot::InsideRoot("/src/app".into())
        );
        assert_eq!(
            add_root(&existing, "/src"),
            AddRoot::ContainsRoot("/src/app".into())
        );
        // A shared prefix is not a parent: `/src/app` does not hold `/src/apple`.
        assert_eq!(
            add_root(&existing, "/src/apple"),
            AddRoot::Added("/src/apple".into())
        );
        // Compared case-sensitively, as `std::wstring::find` does.
        assert_eq!(
            add_root(&existing, "/Notes"),
            AddRoot::Added("/Notes".into())
        );
    }
}
