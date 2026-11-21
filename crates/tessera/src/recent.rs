//! The File menu's recent files (FILE-RECENT-1, `docs/spec/06-commands.md`): Notepad++'s
//! `LastRecentFileList` (`npp_core::recent_files`) fed by the documents Tessera closes, opens and
//! saves under another name, kept in `config.xml`'s `<History>` and written at quit with the
//! other preferences, through the settings door (`NppBigSwitch.cpp:3019-3026`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use editor::Editor;
use gpui::{App, Entity, EntityId, Global, TaskExt as _, Window};
use npp_core::recent_files::{self, RecentFiles};
use workspace::{ItemHandle, OpenOptions, OpenVisible, Pane, Workspace, pane::Event as PaneEvent};

use crate::preferences::Preferences;

/// The three commands `LastRecentFileList::updateMenu` adds (`menuCmdID.h:45`, `:126-127`); they
/// are not in `Notepad_plus.rc`'s menu, so not in the coverage table.
pub(crate) const COMMANDS: [(&str, npp_core::menu::CommandId); 3] = [
    (
        "Restore Recent Closed File",
        npp_core::menu::CommandId {
            name: "IDM_FILE_RESTORELASTCLOSEDFILE",
            value: 41021,
        },
    ),
    (
        "Open All Recent Files",
        npp_core::menu::CommandId {
            name: "IDM_OPEN_ALL_RECENT_FILE",
            value: 42040,
        },
    ),
    (
        "Empty Recent Files List",
        npp_core::menu::CommandId {
            name: "IDM_CLEAN_RECENT_FILE_LIST",
            value: 42041,
        },
    ),
];

/// The list, and the path each open document had when last seen, so a Save As knows the name
/// it left.
struct Recent {
    list: RecentFiles,
    paths: HashMap<EntityId, PathBuf>,
    /// Documents File › Rename is moving, whose new path is not a Save As.
    renaming: HashSet<EntityId>,
}

impl Global for Recent {}

fn field<'a>(cx: &'a App, entry: &str, attr: Option<&str>) -> &'a str {
    cx.global::<Preferences>()
        .config
        .value(entry, attr)
        .unwrap_or_default()
}

fn max(cx: &App) -> usize {
    field(cx, "History", Some("nbMaxFile")).parse().unwrap_or(0)
}

/// The list `config.xml` gives (`Notepad_plus.cpp:676-691`): with `CheckHistoryFiles`, a file
/// that is gone is dropped at launch.
pub fn init(cx: &mut App) {
    let check = field(cx, "CheckHistoryFiles", None) == "yes";
    let files = cx.global::<Preferences>().config.recent_files.clone();
    let list = RecentFiles::load(files.iter().map(String::as_str), max(cx), |file| {
        !check || Path::new(file).exists()
    });
    cx.set_global(Recent {
        list,
        paths: HashMap::new(),
        renaming: HashSet::new(),
    });
}

/// A Recent Files preference changed: the max drops the oldest (`setUserMaxNbLRF`,
/// `NppBigSwitch.cpp:3876-3879`) and the menu shows the new layout or labels
/// (`:3946-3958`).
pub fn apply(cx: &mut App) {
    if !cx.has_global::<Recent>() {
        return;
    }
    let max = max(cx);
    update(cx, |list| list.set_max(max));
}

/// Changes the list, puts it in the preferences `config.xml` is written from, and rebuilds the
/// menu.
fn update(cx: &mut App, change: impl FnOnce(&mut RecentFiles)) {
    if !cx.has_global::<Recent>() {
        return;
    }
    let recent = cx.global_mut::<Recent>();
    change(&mut recent.list);
    let files = recent.list.file_order();
    cx.global_mut::<Preferences>().config.recent_files = files;
    crate::menus::refresh(cx);
}

/// The File menu's labels, newest first (`BuildMenuFileName` with `History customLength`), and
/// whether they go in a "Recent Files" submenu (`History inSubMenu`).
pub fn menu(cx: &App) -> (Vec<String>, bool) {
    let Some(recent) = cx.try_global::<Recent>() else {
        return (Vec::new(), false);
    };
    let custom = field(cx, "History", Some("customLength"))
        .parse()
        .unwrap_or(-1);
    let labels = recent
        .list
        .items()
        .enumerate()
        .map(|(pos, path)| recent_files::label(pos, path, custom))
        .collect();
    (labels, field(cx, "History", Some("inSubMenu")) == "yes")
}

/// The buffer and file of an item that is a document with a file on disk.
fn document(item: &dyn ItemHandle, cx: &App) -> Option<(EntityId, PathBuf)> {
    let editor = item.act_as::<Editor>(cx)?;
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
    Some((buffer.entity_id(), path))
}

/// Whether a pane of any window still shows `path`.
fn shown(path: &Path, cx: &App) -> bool {
    cx.windows()
        .into_iter()
        .filter_map(|window| window.downcast::<workspace::MultiWorkspace>())
        .filter_map(|window| window.read(cx).ok())
        .flat_map(|multi| multi.workspaces().cloned().collect::<Vec<_>>())
        .any(|workspace| {
            workspace.read(cx).panes().iter().any(|pane| {
                pane.read(cx)
                    .items()
                    .any(|item| document(item.as_ref(), cx).is_some_and(|(_, p)| p == path))
            })
        })
}

/// Follows every pane of `workspace`, the ones made later included.
pub fn watch(workspace: &mut Workspace, window: &mut Window, cx: &mut gpui::Context<Workspace>) {
    for pane in workspace.panes().to_vec() {
        follow(&pane, window, cx);
    }
    cx.subscribe_in(
        &cx.entity(),
        window,
        |_, _, event: &workspace::Event, window, cx| {
            if let workspace::Event::PaneAdded(pane) = event {
                follow(pane, window, cx);
            }
        },
    )
    .detach();
}

fn follow(pane: &Entity<Pane>, window: &mut Window, cx: &mut gpui::Context<Workspace>) {
    cx.subscribe_in(pane, window, |_, pane, event, _, cx| match event {
        // `doOpen` takes an opened file off the list (`NppIO.cpp:297`).
        PaneEvent::AddItem { item } => {
            if let Some((buffer, path)) = document(item.as_ref(), cx) {
                if cx.has_global::<Recent>() {
                    cx.global_mut::<Recent>().paths.insert(buffer, path.clone());
                }
                update(cx, |list| list.remove(&path.to_string_lossy()));
            }
        }
        // `doClose` adds a closed file no view shows any more (`NppIO.cpp:950-953`). Checked once
        // the update is over, so a tab moved to another pane is not counted as closed.
        PaneEvent::RemovedItem { item } => {
            // Quit's closes while the session is remembered (`NppBigSwitch.cpp:2958-2962`).
            let locked = cx
                .try_global::<crate::commands::close::ClosingOnQuit>()
                .is_some_and(|closing| closing.lock_recent);
            if !locked && let Some((_, path)) = document(item.as_ref(), cx) {
                cx.defer(move |cx| {
                    if !shown(&path, cx) {
                        update(cx, |list| list.add(&path.to_string_lossy()));
                    }
                });
            }
        }
        // `fileSaveAs` adds the name a file leaves and takes off the one it takes
        // (`NppIO.cpp:2056-2066`); an untitled document leaves none. Zed's own `UserSavedItem`
        // does not come when Tessera refuses the save Zed runs after a Save As, so a document's
        // new path is noticed here. Rename (`fileRename`) leaves the list alone.
        PaneEvent::ChangeItemTitle => {
            let moved: Vec<(EntityId, PathBuf)> = pane
                .read(cx)
                .items()
                .filter_map(|item| document(item.as_ref(), cx))
                .filter(|(buffer, path)| {
                    cx.try_global::<Recent>()
                        .is_some_and(|recent| recent.paths.get(buffer) != Some(path))
                })
                .collect();
            for (buffer, path) in moved {
                let recent = cx.global_mut::<Recent>();
                let left = recent.paths.insert(buffer, path.clone());
                if recent.renaming.remove(&buffer) {
                    continue;
                }
                update(cx, |list| {
                    if let Some(left) = &left {
                        list.add(&left.to_string_lossy());
                    }
                    list.remove(&path.to_string_lossy());
                });
            }
        }
        _ => {}
    })
    .detach();
}

/// At quit, with `RememberLastSession` off, the documents Notepad++'s `fileCloseAll` closes join
/// the list in its order: the other views' tabs right to left, then the active view's
/// (`NppIO.cpp:1388-1398`), a file shown twice joining at its last close. With it on, the list is
/// locked while they close (`NppBigSwitch.cpp:2958-2970`), so it stays as it is.
pub fn before_quit(cx: &mut App) {
    if !cx.has_global::<Recent>() || field(cx, "RememberLastSession", None) != "no" {
        return;
    }
    let mut closing: Vec<PathBuf> = Vec::new();
    let workspaces: Vec<Entity<Workspace>> = cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<workspace::MultiWorkspace>())
        .filter_map(|window| window.read(cx).ok())
        .flat_map(|multi| multi.workspaces().cloned().collect::<Vec<_>>())
        .collect();
    for workspace in workspaces {
        let workspace = workspace.read(cx);
        let active = workspace.active_pane().clone();
        let mut panes: Vec<_> = workspace
            .panes()
            .iter()
            .filter(|pane| **pane != active)
            .cloned()
            .collect();
        panes.push(active);
        for pane in panes {
            let items: Vec<_> = pane
                .read(cx)
                .items()
                .map(|item| item.boxed_clone())
                .collect();
            for item in items.iter().rev() {
                if let Some((_, path)) = document(item.as_ref(), cx) {
                    closing.push(path);
                }
            }
        }
    }
    update(cx, |list| {
        for (at, path) in closing.iter().enumerate() {
            if !closing[at + 1..].contains(path) {
                list.add(&path.to_string_lossy());
            }
        }
    });
}

/// File › Rename is about to move `buffer`'s file: its new path is not a Save As.
pub fn renaming(buffer: EntityId, cx: &mut App) {
    if cx.has_global::<Recent>() {
        cx.global_mut::<Recent>().renaming.insert(buffer);
    }
}

/// Opens `paths` as tabs in this window, the last one active, as `doOpen` and `switchToFile` do.
fn open(paths: Vec<PathBuf>, window: &mut Window, cx: &mut gpui::Context<Workspace>) {
    if paths.is_empty() {
        return;
    }
    cx.spawn_in(window, async move |workspace, cx| {
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_paths(
                    paths,
                    OpenOptions {
                        visible: Some(OpenVisible::None),
                        ..Default::default()
                    },
                    None,
                    window,
                    cx,
                )
            })?
            .await;
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// A recent file's menu item: `doOpen` on its path (`NppCommands.cpp:4302-4310`).
pub fn open_at(pos: usize, window: &mut Window, cx: &mut gpui::Context<Workspace>) {
    let path = cx
        .try_global::<Recent>()
        .and_then(|recent| recent.list.items().nth(pos).map(PathBuf::from));
    open(path.into_iter().collect(), window, cx);
}

/// Restore Recent Closed File, Open All Recent Files and Empty Recent Files List
/// (`NppCommands.cpp:4070-4089`, `:4279-4288`).
pub fn run(name: &str, window: &mut Window, cx: &mut gpui::Context<Workspace>) {
    let items: Vec<PathBuf> = cx
        .try_global::<Recent>()
        .map(|recent| recent.list.items().map(PathBuf::from).collect())
        .unwrap_or_default();
    match name {
        "IDM_FILE_RESTORELASTCLOSEDFILE" => {
            open(items.into_iter().take(1).collect(), window, cx);
        }
        // Oldest first, so the newest opened is the one shown.
        "IDM_OPEN_ALL_RECENT_FILE" => open(items.into_iter().rev().collect(), window, cx),
        "IDM_CLEAN_RECENT_FILE_LIST" => update(cx, RecentFiles::clear),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::TestAppContext;

    use crate::find::tests::{open, send};
    use crate::menus::NppCommand;

    fn command(name: &str) -> NppCommand {
        let (_, id) = super::COMMANDS
            .into_iter()
            .find(|(_, id)| id.name == name)
            .expect("a recent files command");
        NppCommand { id }
    }

    fn shown(cx: &mut TestAppContext) -> Vec<String> {
        cx.run_until_parked();
        cx.read(|cx| {
            crate::menus::shown(cx)
                .map(|state| state.recent.clone())
                .unwrap_or_default()
        })
    }

    fn saved(cx: &mut TestAppContext) -> Vec<String> {
        cx.read(|cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .recent_files
                .clone()
        })
    }

    fn tabs(
        window: gpui::WindowHandle<workspace::MultiWorkspace>,
        cx: &mut TestAppContext,
    ) -> usize {
        window
            .read_with(cx, |multi, cx| multi.workspace().read(cx).items(cx).count())
            .expect("window")
    }

    /// FILE-RECENT-1: closing a file puts it in the File menu as "1: path" and in `config.xml`'s
    /// `<History>` (`doClose`, `NppIO.cpp:950-953`); Restore Recent Closed File opens it again,
    /// which takes it off the list (`NppCommands.cpp:4279-4288`, `doOpen`, `NppIO.cpp:297`);
    /// Empty Recent Files List clears it (`:4087-4089`). Save As puts the name it leaves in front
    /// (`NppIO.cpp:2056-2066`).
    #[gpui::test]
    async fn closed_files_are_listed_and_restored(cx: &mut TestAppContext) {
        let (window, workspace, _editor, folder) = open(b"a\n", cx).await;
        let a = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("a.txt");
        let a_text = a.to_string_lossy().into_owned();
        assert!(shown(cx).is_empty());

        send(window, crate::find::tests::command("IDM_FILE_CLOSE"), cx);
        assert_eq!(shown(cx), [format!("1: {a_text}")]);
        assert_eq!(saved(cx), std::slice::from_ref(&a_text));

        send(window, command("IDM_FILE_RESTORELASTCLOSEDFILE"), cx);
        for _ in 0..200 {
            cx.run_until_parked();
            if shown(cx).is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(shown(cx).is_empty(), "the reopened file leaves the list");
        let reopened = workspace.read_with(cx, |workspace, cx| {
            workspace
                .items(cx)
                .any(|item| super::document(item.as_ref(), cx).is_some_and(|(_, p)| p == a))
        });
        assert!(reopened, "Restore opened a.txt");

        let b = a.with_file_name("b.txt");
        cx.dispatch_action(window.into(), workspace::SaveAs);
        cx.run_until_parked();
        let chosen = b.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        for _ in 0..400 {
            cx.run_until_parked();
            if b.exists() && !shown(cx).is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            shown(cx),
            [format!("1: {a_text}")],
            "Save As lists the name it left"
        );

        send(window, command("IDM_CLEAN_RECENT_FILE_LIST"), cx);
        assert!(shown(cx).is_empty());
        assert!(saved(cx).is_empty());
        assert!(tabs(window, cx) >= 1);
    }

    /// `History inSubMenu` puts the files in a "Recent Files" submenu, and `customLength` 0 shows
    /// only the file name (`lastRecentFileList.cpp:84-125`, `Common.cpp:650-710`); a lower
    /// `nbMaxFile` drops the oldest (`setUserMaxNbLRF`).
    #[gpui::test]
    async fn preferences_shape_the_list(cx: &mut TestAppContext) {
        let (window, _workspace, _editor, _folder) = open(b"a\n", cx).await;
        send(window, crate::find::tests::command("IDM_FILE_CLOSE"), cx);
        assert_eq!(shown(cx).len(), 1);
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            preferences.change("History", Some("customLength"), "0");
            preferences.change("History", Some("inSubMenu"), "yes");
            crate::preferences::apply(cx);
        });
        assert_eq!(shown(cx), ["1: a.txt"]);
        let in_submenu = cx.read(|cx| crate::menus::shown(cx).is_some_and(|s| s.recent_in_submenu));
        assert!(in_submenu);
        let file_menu = cx.read(|cx| {
            let state = crate::menus::shown(cx).cloned().expect("menus");
            let menus = crate::menus::app_menus(&state, None);
            menus
                .into_iter()
                .find(|menu| menu.name.as_ref() == "File")
                .expect("File")
                .items
                .into_iter()
                .filter_map(|item| match item {
                    gpui::MenuItem::Submenu(menu) => Some(menu.name.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        assert!(
            file_menu.contains(&"Recent Files".to_owned()),
            "{file_menu:?}"
        );
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            preferences.change("History", Some("nbMaxFile"), "0");
            crate::preferences::apply(cx);
        });
        assert!(shown(cx).is_empty(), "a max of 0 keeps none");
    }
}
