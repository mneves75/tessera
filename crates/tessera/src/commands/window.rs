//! Tessera's handlers for the Window menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use std::cmp::Ordering;
use std::time::SystemTime;

use editor::Editor;
use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_WINDOW_SORT_FN_ASC",
    "IDM_WINDOW_SORT_FN_DSC",
    "IDM_WINDOW_SORT_FP_ASC",
    "IDM_WINDOW_SORT_FP_DSC",
    "IDM_WINDOW_SORT_FT_ASC",
    "IDM_WINDOW_SORT_FT_DSC",
    "IDM_WINDOW_SORT_FS_ASC",
    "IDM_WINDOW_SORT_FS_DSC",
    "IDM_WINDOW_SORT_FD_ASC",
    "IDM_WINDOW_SORT_FD_DSC",
];

/// The commands here whose handler reaches past the editor (ADR 0021; `tessera-cli run`
/// refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[];

/// The column a Sort By command compares, as `BufferEquivalent::compare` reads it
/// (WindowsDlg.cpp:176).
#[derive(Clone, Copy)]
enum Column {
    Name,
    Path,
    Language,
    Length,
    Modified,
}

/// One tab's sort keys.
struct Tab {
    name: String,
    path: String,
    language: String,
    length: usize,
    modified: SystemTime,
}
/// Performs `name`; every command here is done when it returns.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    perform(name, workspace, window, cx);
    super::done()
}

fn perform(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    // NppCommands.cpp:4128-4209: each builds a WindowsDlg, sorts its list and applies it.
    let (column, descending) = match name {
        "IDM_WINDOW_SORT_FN_ASC" => (Column::Name, false),
        "IDM_WINDOW_SORT_FN_DSC" => (Column::Name, true),
        "IDM_WINDOW_SORT_FP_ASC" => (Column::Path, false),
        "IDM_WINDOW_SORT_FP_DSC" => (Column::Path, true),
        "IDM_WINDOW_SORT_FT_ASC" => (Column::Language, false),
        "IDM_WINDOW_SORT_FT_DSC" => (Column::Language, true),
        "IDM_WINDOW_SORT_FS_ASC" => (Column::Length, false),
        "IDM_WINDOW_SORT_FS_DSC" => (Column::Length, true),
        "IDM_WINDOW_SORT_FD_ASC" => (Column::Modified, false),
        "IDM_WINDOW_SORT_FD_DSC" => (Column::Modified, true),
        _ => return,
    };
    sort_tabs(column, descending, workspace, window, cx);
}

/// `WindowsDlg::sort` (WindowsDlg.cpp:1195) stable-sorts the active view's tabs; a tie on the
/// column falls back to the full path, and descending swaps the operands (WindowsDlg.cpp:161).
/// The document that was active stays active: `WDT_SORT` leaves `processed` unset
/// (NppBigSwitch.cpp:4550), so `doSort`'s `WDT_ACTIVATE` finds it at its new place
/// (WindowsDlg.cpp:1176). Zed keeps pinned tabs
/// first, so the pinned and unpinned groups are each sorted in place.
fn sort_tabs(
    column: Column,
    descending: bool,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let pane = workspace.active_pane().clone();
    let project = workspace.project().read(cx);
    let (mut tabs, pinned) = {
        let pane = pane.read(cx);
        let tabs: Vec<_> = pane
            .items()
            .map(|item| {
                let title = item.tab_content_text(0, cx).to_string();
                let abs_path = item
                    .project_path(cx)
                    .and_then(|path| project.absolute_path(&path, cx));
                let buffer = item
                    .act_as::<Editor>(cx)
                    .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton());
                let buffer = buffer.as_ref().map(|buffer| buffer.read(cx));
                let tab = Tab {
                    name: abs_path
                        .as_ref()
                        .and_then(|path| path.file_name())
                        .map_or(title.clone(), |name| name.to_string_lossy().into_owned()),
                    path: abs_path.map_or(title, |path| path.to_string_lossy().into_owned()),
                    language: buffer
                        .and_then(|buffer| buffer.language())
                        .map_or(String::new(), |language| language.name().to_string()),
                    length: buffer.map_or(0, |buffer| buffer.len()),
                    modified: buffer
                        .and_then(|buffer| buffer.file())
                        .and_then(|file| file.disk_state().mtime())
                        .map_or(SystemTime::UNIX_EPOCH, |mtime| mtime.timestamp_for_user()),
                };
                (item.item_id(), tab)
            })
            .collect();
        (tabs, pane.pinned_count())
    };
    let order = |a: &Tab, b: &Tab| {
        let (a, b) = if descending { (b, a) } else { (a, b) };
        let by_column = match column {
            Column::Name => numeric_cmp(&a.name, &b.name),
            Column::Language => numeric_cmp(&a.language, &b.language),
            Column::Length => a.length.cmp(&b.length),
            Column::Modified => a.modified.cmp(&b.modified),
            Column::Path => Ordering::Equal,
        };
        by_column.then_with(|| numeric_cmp(&a.path, &b.path))
    };
    let pinned = pinned.min(tabs.len());
    tabs[..pinned].sort_by(|(_, a), (_, b)| order(a, b));
    tabs[pinned..].sort_by(|(_, a), (_, b)| order(a, b));
    // `move_item` without activation keeps the active item active wherever it lands.
    for (index, (item, _)) in tabs.into_iter().enumerate() {
        workspace::move_item(&pane, &pane, item, index, false, window, cx);
    }
}

/// `NumericStringEquivalence::numstrcmp` (WindowsDlg.cpp:108): runs of digits compare by value,
/// and at an equal value the longer run (more leading zeros) first; other UTF-16 units compare
/// with ASCII letters folded to lower case.
fn numeric_cmp(a: &str, b: &str) -> Ordering {
    let (a, b): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
    let digit = |unit: u16| (u16::from(b'0')..=u16::from(b'9')).contains(&unit);
    let lower = |unit: u16| {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
            unit + 32
        } else {
            unit
        }
    };
    let (mut i, mut j) = (0, 0);
    loop {
        match (a.get(i), b.get(j)) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(&x), Some(&y)) if digit(x) && digit(y) => {
                let run = |s: &[u16], at: usize| {
                    at + s[at..].iter().take_while(|unit| digit(**unit)).count()
                };
                let (end_a, end_b) = (run(&a, i), run(&b, j));
                let value = |s: &[u16]| {
                    let start = s
                        .iter()
                        .take_while(|unit| **unit == u16::from(b'0'))
                        .count();
                    s[start..].to_vec()
                };
                let (value_a, value_b) = (value(&a[i..end_a]), value(&b[j..end_b]));
                let by_value = value_a
                    .len()
                    .cmp(&value_b.len())
                    .then(value_a.cmp(&value_b));
                let by_length = (end_b - j).cmp(&(end_a - i));
                match by_value.then(by_length) {
                    Ordering::Equal => (i, j) = (end_a, end_b),
                    unequal => return unequal,
                }
            }
            (Some(&x), Some(&y)) => match lower(x).cmp(&lower(y)) {
                Ordering::Equal => (i, j) = (i + 1, j + 1),
                unequal => return unequal,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use fs::Fs as _;
    use gpui::TestAppContext;

    use super::super::file::tests::{fake_fs, run, tabs, window_on};

    #[test]
    fn numeric_compare_is_notepad_plus_plus_numstrcmp() {
        use super::numeric_cmp;
        assert_eq!(numeric_cmp("b2", "B10"), Ordering::Less);
        assert_eq!(numeric_cmp("a", "B"), Ordering::Less);
        assert_eq!(numeric_cmp("file", "file1"), Ordering::Less);
        // Same value: the longer run of digits first.
        assert_eq!(numeric_cmp("x007", "x7"), Ordering::Less);
        assert_eq!(numeric_cmp("x7", "x7"), Ordering::Equal);
        // Only ASCII letters are folded: 'É' (0xC9) stays before 'é' (0xE9).
        assert_eq!(numeric_cmp("É", "é"), Ordering::Less);
        // A digit sorts before a letter by code unit.
        assert_eq!(numeric_cmp("1", "a"), Ordering::Less);
    }

    /// Each Sort By order, written from WindowsDlg.cpp's comparator. The files are created in
    /// the order listed, so their modification times rise in that order.
    #[gpui::test]
    async fn sort_by_orders_the_tabs_as_notepad_plus_plus(cx: &mut TestAppContext) {
        let files = [
            ("c.md", "cc"),
            ("z/a.rs", "aaaaa"),
            ("b10.txt", "b"),
            ("B2.txt", "bbb"),
        ];
        let fs = fake_fs(cx, &[]).await;
        fs.create_dir("/root/z".as_ref()).await.expect("folder");
        for (name, text) in files {
            fs.insert_file(format!("/root/{name}"), text.as_bytes().to_vec())
                .await;
        }
        let (window, workspace) = window_on(cx, fs, &files).await;
        let by_path = ["B2.txt", "b10.txt", "c.md", "a.rs"];
        let by_path_down = ["a.rs", "c.md", "b10.txt", "B2.txt"];
        let cases: [(&str, [&str; 4]); 10] = [
            (
                "IDM_WINDOW_SORT_FN_ASC",
                ["a.rs", "B2.txt", "b10.txt", "c.md"],
            ),
            (
                "IDM_WINDOW_SORT_FN_DSC",
                ["c.md", "b10.txt", "B2.txt", "a.rs"],
            ),
            ("IDM_WINDOW_SORT_FP_ASC", by_path),
            ("IDM_WINDOW_SORT_FP_DSC", by_path_down),
            // The test registry knows only Plain Text: the .md and .rs tabs have no language
            // name, which sorts first, and each tie falls back to the path.
            (
                "IDM_WINDOW_SORT_FT_ASC",
                ["c.md", "a.rs", "B2.txt", "b10.txt"],
            ),
            (
                "IDM_WINDOW_SORT_FT_DSC",
                ["b10.txt", "B2.txt", "a.rs", "c.md"],
            ),
            (
                "IDM_WINDOW_SORT_FS_ASC",
                ["b10.txt", "c.md", "B2.txt", "a.rs"],
            ),
            (
                "IDM_WINDOW_SORT_FS_DSC",
                ["a.rs", "B2.txt", "c.md", "b10.txt"],
            ),
            (
                "IDM_WINDOW_SORT_FD_ASC",
                ["c.md", "a.rs", "b10.txt", "B2.txt"],
            ),
            (
                "IDM_WINDOW_SORT_FD_DSC",
                ["B2.txt", "b10.txt", "a.rs", "c.md"],
            ),
        ];
        assert_eq!(
            cases.len(),
            super::STAYS_IN.len() + super::REACHES_OUT.len()
        );
        let active = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                let item = workspace.active_item(cx).expect("an active tab");
                item.tab_content_text(0, cx).to_string()
            })
        };
        assert_eq!(active(cx), "B2.txt", "the last file opened is active");
        for (name, order) in cases {
            run(cx, window, &workspace, name);
            assert_eq!(tabs(cx, &workspace), order, "{name}");
            assert_eq!(active(cx), "B2.txt", "{name} keeps the active document");
        }

        // A pinned tab stays first.
        workspace.update(cx, |workspace, cx| {
            workspace
                .active_pane()
                .update(cx, |pane, _| pane.set_pinned_count(1))
        });
        run(cx, window, &workspace, "IDM_WINDOW_SORT_FN_ASC");
        assert_eq!(tabs(cx, &workspace), ["B2.txt", "a.rs", "b10.txt", "c.md"]);
    }
}
