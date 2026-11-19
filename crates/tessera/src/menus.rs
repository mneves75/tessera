//! The menu bar: Notepad++'s main menu (generated from `Notepad_plus.rc`, see `npp_core::menu`)
//! under the macOS application menu. A command Tessera does not perform yet stays visible and
//! disabled (docs/specs/rust-zed/spec.md, R5).

use crate::documents::EncodingCommand;
use editor::{Editor, actions as editor_actions};
use gpui::{
    Action, App, Menu, MenuItem, OsAction, PromptLevel, SharedString, SystemMenuType, TaskExt as _,
    Window, actions,
};
use npp_core::doc::{Eol, UniMode};
use npp_core::formats::langs::LangType;
use npp_core::formats::native_lang::{self, NativeLang};
use npp_core::lang_menu::{self, Pick};
use npp_core::menu::{CommandId, MAIN_MENU, MenuEntry};
use workspace::notifications::DetachAndPromptErr as _;
use workspace::{
    CloseAllItemsAndPanes, NewFile, OpenOptions, OpenVisible, Save, SaveAs, SaveIntent,
    SplitDirection, Workspace, pane, pane::CloseActiveItem,
};

actions!(
    tessera,
    [
        /// Shows the version and licence.
        About,
        /// Hides Tessera.
        Hide,
        /// Hides every other application.
        HideOthers,
        /// Shows every application.
        ShowAll,
        /// Quits Tessera, asking about unsaved documents first.
        Quit,
        /// Opens or focuses the AI panel.
        ToggleAiPanel,
        /// Saves every unsaved document and names the first one that cannot be saved.
        SaveAllDocuments,
    ]
);

/// A Notepad++ command that Tessera performs itself (no Zed action matches it).
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = tessera, no_json, no_register)]
pub struct NppCommand {
    pub id: CommandId,
}

/// A Notepad++ command Tessera does not perform yet. Nothing handles it, and that is what shows its
/// item disabled: GPUI's `validateMenuItem:` enables an item while its action type has a handler,
/// whatever the item's `disabled` flag says.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = tessera, no_json, no_register)]
pub struct NppMissing {
    pub id: CommandId,
}

/// Labels that name the running application; the product name never contains "Notepad++".
fn label(entry_label: &'static str) -> &'static str {
    match entry_label {
        "About Notepad++" => "About Tessera",
        "Update Notepad++" => "Update Tessera",
        "Read-Only in Notepad++" => "Read-Only in Tessera",
        other => other,
    }
}

/// The Zed action that performs a Notepad++ command as Notepad++ does, when there is one.
fn zed_action(name: &str) -> Option<(Box<dyn Action>, Option<OsAction>)> {
    let plain = |action: Box<dyn Action>| Some((action, None));
    match name {
        "IDM_FILE_NEW" => plain(Box::new(NewFile)),
        "IDM_FILE_SAVE" => plain(Box::new(Save { save_intent: None })),
        "IDM_FILE_SAVEAS" => plain(Box::new(SaveAs)),
        "IDM_FILE_SAVEALL" => plain(Box::new(SaveAllDocuments)),
        "IDM_FILE_CLOSE" => plain(Box::new(CloseActiveItem {
            save_intent: None,
            close_pinned: false,
        })),
        "IDM_FILE_CLOSEALL" => plain(Box::new(CloseAllItemsAndPanes { save_intent: None })),
        "IDM_FILE_EXIT" => plain(Box::new(Quit)),
        "IDM_EDIT_UNDO" => Some((Box::new(editor_actions::Undo), Some(OsAction::Undo))),
        "IDM_EDIT_REDO" => Some((Box::new(editor_actions::Redo), Some(OsAction::Redo))),
        "IDM_EDIT_CUT" => Some((Box::new(editor_actions::Cut), Some(OsAction::Cut))),
        "IDM_EDIT_COPY" => Some((Box::new(editor_actions::Copy), Some(OsAction::Copy))),
        "IDM_EDIT_PASTE" => Some((Box::new(editor_actions::Paste), Some(OsAction::Paste))),
        "IDM_EDIT_DELETE" => plain(Box::new(editor_actions::Delete)),
        "IDM_EDIT_SELECTALL" => Some((
            Box::new(editor_actions::SelectAll),
            Some(OsAction::SelectAll),
        )),
        "IDM_SEARCH_FIND" => plain(Box::new(zed_actions::buffer_search::Deploy::find())),
        "IDM_SEARCH_REPLACE" => plain(Box::new(zed_actions::buffer_search::Deploy::replace())),
        "IDM_SEARCH_FINDNEXT" => plain(Box::new(search::SelectNextMatch)),
        "IDM_SEARCH_FINDPREV" => plain(Box::new(search::SelectPreviousMatch)),
        "IDM_SEARCH_GOTOLINE" => plain(Box::new(editor_actions::ToggleGoToLine)),
        "IDM_VIEW_WRAP" => plain(Box::new(editor_actions::ToggleSoftWrap)),
        "IDM_VIEW_ZOOMIN" => plain(Box::new(zed_actions::IncreaseBufferFontSize {
            persist: false,
        })),
        "IDM_VIEW_ZOOMOUT" => plain(Box::new(zed_actions::DecreaseBufferFontSize {
            persist: false,
        })),
        "IDM_VIEW_ZOOMRESTORE" => plain(Box::new(zed_actions::ResetBufferFontSize {
            persist: false,
        })),
        "IDM_VIEW_GOTO_ANOTHER_VIEW" => plain(Box::new(workspace::MoveItemToPaneInDirection {
            direction: SplitDirection::Right,
            focus: true,
            clone: false,
        })),
        "IDM_VIEW_CLONE_TO_ANOTHER_VIEW" => plain(Box::new(workspace::MoveItemToPaneInDirection {
            direction: SplitDirection::Right,
            focus: true,
            clone: true,
        })),
        "IDM_ABOUT" => plain(Box::new(About)),
        // The command wave's ZED rows (docs/specs/command-wave/map.md): each cites its
        // NppCommands.cpp line there, with what still differs.
        "IDM_FILE_OPEN_FOLDER" => plain(Box::new(zed_actions::editor::RevealInFileManager)),
        "IDM_FILE_CLOSEALL_BUT_CURRENT" => plain(Box::new(workspace::CloseInactiveTabsAndPanes {
            save_intent: None,
        })),
        "IDM_FILE_CLOSEALL_BUT_PINNED" => plain(Box::new(pane::CloseAllItems {
            save_intent: None,
            close_pinned: false,
        })),
        "IDM_FILE_CLOSEALL_TOLEFT" => {
            plain(Box::new(pane::CloseItemsToTheLeft { close_pinned: true }))
        }
        "IDM_FILE_CLOSEALL_TORIGHT" => {
            plain(Box::new(pane::CloseItemsToTheRight { close_pinned: true }))
        }
        "IDM_FILE_CLOSEALL_UNCHANGED" => {
            plain(Box::new(pane::CloseCleanItems { close_pinned: true }))
        }
        "IDM_EDIT_FULLPATHTOCLIP" => plain(Box::new(zed_actions::workspace::CopyPath)),
        "IDM_EDIT_FILENAMETOCLIP" => plain(Box::new(editor_actions::CopyFileName)),
        "IDM_EDIT_RMV_TAB" => plain(Box::new(editor_actions::Outdent)),
        "IDM_EDIT_UPPERCASE" => plain(Box::new(editor_actions::ConvertToUpperCase)),
        "IDM_EDIT_LOWERCASE" => plain(Box::new(editor_actions::ConvertToLowerCase)),
        "IDM_EDIT_INVERTCASE" => plain(Box::new(editor_actions::ConvertToOppositeCase)),
        "IDM_EDIT_DUP_LINE" => plain(Box::new(editor_actions::DuplicateLineDown)),
        "IDM_EDIT_LINE_UP" => plain(Box::new(editor_actions::MoveLineUp)),
        "IDM_EDIT_LINE_DOWN" => plain(Box::new(editor_actions::MoveLineDown)),
        "IDM_EDIT_AUTOCOMPLETE_CURRENTFILE" => plain(Box::new(editor_actions::ShowWordCompletions)),
        "IDM_EDIT_OPENSELECTEDFILETOEDIT" => plain(Box::new(editor_actions::OpenSelectedFilename)),
        "IDM_EDIT_MULTISELECTALL" => plain(Box::new(editor_actions::SelectAllMatches)),
        "IDM_EDIT_MULTISELECTNEXT" => plain(Box::new(editor_actions::SelectNext {
            replace_newest: false,
        })),
        "IDM_EDIT_MULTISELECTUNDO" => plain(Box::new(editor_actions::UndoSelection)),
        "IDM_EDIT_MULTISELECTSSKIP" => plain(Box::new(editor_actions::SelectNext {
            replace_newest: true,
        })),
        "IDM_EDIT_TOGGLEREADONLY" => plain(Box::new(workspace::ToggleReadOnlyFile)),
        "IDM_SEARCH_VOLATILE_FINDNEXT" => plain(Box::new(editor_actions::FindNextMatch)),
        "IDM_SEARCH_VOLATILE_FINDPREV" => plain(Box::new(editor_actions::FindPreviousMatch)),
        "IDM_SEARCH_GOTOMATCHINGBRACE" => plain(Box::new(editor_actions::MoveToEnclosingBracket)),
        "IDM_SEARCH_SELECTMATCHINGBRACES" => {
            plain(Box::new(editor_actions::SelectAroundDelimiters))
        }
        "IDM_SEARCH_TOGGLE_BOOKMARK" => plain(Box::new(editor_actions::ToggleBookmark)),
        "IDM_SEARCH_NEXT_BOOKMARK" => plain(Box::new(editor_actions::GoToNextBookmark)),
        "IDM_SEARCH_PREV_BOOKMARK" => plain(Box::new(editor_actions::GoToPreviousBookmark)),
        "IDM_VIEW_INDENT_GUIDE" => plain(Box::new(editor_actions::ToggleIndentGuides)),
        "IDM_VIEW_TAB1" | "IDM_VIEW_TAB_START" => plain(Box::new(pane::ActivateItem(0))),
        "IDM_VIEW_TAB2" => plain(Box::new(pane::ActivateItem(1))),
        "IDM_VIEW_TAB3" => plain(Box::new(pane::ActivateItem(2))),
        "IDM_VIEW_TAB4" => plain(Box::new(pane::ActivateItem(3))),
        "IDM_VIEW_TAB5" => plain(Box::new(pane::ActivateItem(4))),
        "IDM_VIEW_TAB6" => plain(Box::new(pane::ActivateItem(5))),
        "IDM_VIEW_TAB7" => plain(Box::new(pane::ActivateItem(6))),
        "IDM_VIEW_TAB8" => plain(Box::new(pane::ActivateItem(7))),
        "IDM_VIEW_TAB9" => plain(Box::new(pane::ActivateItem(8))),
        "IDM_VIEW_TAB_END" => plain(Box::new(pane::ActivateLastItem)),
        "IDM_VIEW_TAB_NEXT" => plain(Box::new(pane::ActivateNextItem { wrap_around: true })),
        "IDM_VIEW_TAB_PREV" => plain(Box::new(pane::ActivatePreviousItem { wrap_around: true })),
        "IDM_VIEW_TAB_MOVEFORWARD" => plain(Box::new(pane::SwapItemRight)),
        "IDM_VIEW_TAB_MOVEBACKWARD" => plain(Box::new(pane::SwapItemLeft)),
        "IDM_VIEW_SWITCHTO_OTHER_VIEW" => plain(Box::new(workspace::ActivateNextPane)),
        "IDM_VIEW_FOLDALL" => plain(Box::new(editor_actions::FoldAll)),
        "IDM_VIEW_UNFOLDALL" => plain(Box::new(editor_actions::UnfoldAll)),
        "IDM_VIEW_FOLD_CURRENT" => plain(Box::new(editor_actions::Fold)),
        "IDM_VIEW_UNFOLD_CURRENT" => plain(Box::new(editor_actions::UnfoldLines)),
        "IDM_VIEW_FOLD_1" => plain(Box::new(editor_actions::FoldAtLevel1)),
        "IDM_VIEW_FOLD_2" => plain(Box::new(editor_actions::FoldAtLevel2)),
        "IDM_VIEW_FOLD_3" => plain(Box::new(editor_actions::FoldAtLevel3)),
        "IDM_VIEW_FOLD_4" => plain(Box::new(editor_actions::FoldAtLevel4)),
        "IDM_VIEW_FOLD_5" => plain(Box::new(editor_actions::FoldAtLevel5)),
        "IDM_VIEW_FOLD_6" => plain(Box::new(editor_actions::FoldAtLevel6)),
        "IDM_VIEW_FOLD_7" => plain(Box::new(editor_actions::FoldAtLevel7)),
        "IDM_VIEW_FOLD_8" => plain(Box::new(editor_actions::FoldAtLevel8)),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn zed_performs(name: &str) -> bool {
    zed_action(name).is_some()
}

/// The line ending or encoding a Notepad++ format command sets.
#[derive(Debug, PartialEq)]
enum Conversion {
    /// Edit > EOL Conversion (`NppCommands.cpp:2974-2992`).
    Eol(Eol),
    /// The Encoding menu (ENC-MENU-1).
    Encoding(EncodingCommand),
}

fn conversion(name: &str, value: u32) -> Option<Conversion> {
    use EncodingCommand::{ConvertTo, EncodeIn};
    let encoding = |command| Some(Conversion::Encoding(command));
    match name {
        "IDM_FORMAT_TODOS" => Some(Conversion::Eol(Eol::Windows)),
        "IDM_FORMAT_TOUNIX" => Some(Conversion::Eol(Eol::Unix)),
        "IDM_FORMAT_TOMAC" => Some(Conversion::Eol(Eol::Mac)),
        // Encode in ANSI and Convert to ANSI stay disabled: every document is UTF-8 (ENC-SYS-1).
        "IDM_FORMAT_AS_UTF_8" => encoding(EncodeIn(UniMode::Utf8NoBom)),
        "IDM_FORMAT_UTF_8" => encoding(EncodeIn(UniMode::Utf8)),
        "IDM_FORMAT_UTF_16BE" => encoding(EncodeIn(UniMode::Utf16Be)),
        "IDM_FORMAT_UTF_16LE" => encoding(EncodeIn(UniMode::Utf16Le)),
        "IDM_FORMAT_CONV2_AS_UTF_8" => encoding(ConvertTo(UniMode::Utf8NoBom)),
        "IDM_FORMAT_CONV2_UTF_8" => encoding(ConvertTo(UniMode::Utf8)),
        "IDM_FORMAT_CONV2_UTF_16BE" => encoding(ConvertTo(UniMode::Utf16Be)),
        "IDM_FORMAT_CONV2_UTF_16LE" => encoding(ConvertTo(UniMode::Utf16Le)),
        _ => crate::documents::character_set(value)
            .and_then(|page| encoding(EncodingCommand::CharacterSet(page))),
    }
}

/// What a Notepad++ command does in Tessera today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// A Zed action performs it.
    Zed,
    /// Tessera's own handler performs it.
    Tessera,
    /// Shown disabled.
    Missing,
}

pub fn coverage(id: CommandId) -> Coverage {
    if zed_action(id.name).is_some() {
        Coverage::Zed
    } else if tessera_handles(id) {
        Coverage::Tessera
    } else {
        Coverage::Missing
    }
}

fn tessera_handles(id: CommandId) -> bool {
    crate::commands::handles(id.name)
        || id.name == "IDM_FILE_OPEN"
        || id.name == "IDM_SETTING_IMPORTSTYLETHEMES"
        || lang_menu::pick(id.value).is_some()
        || conversion(id.name, id.value).is_some()
}

/// A menu label: the localization file's, as a macOS label naming Tessera, else the
/// resource's (L10N-MENU-1).
fn text(english: &'static str, translated: Option<&str>) -> SharedString {
    match translated {
        Some(name) => native_lang::plain(name)
            .replace("Notepad++", "Tessera")
            .into(),
        None => label(english).into(),
    }
}

/// The items of `entries`, the menu at position `at` (`MenuPosition`), with the command
/// `checked` checked and the labels of `lang`.
fn menu_items(
    entries: &'static [MenuEntry],
    checked: Option<u32>,
    lang: Option<&NativeLang>,
    at: &[i32],
) -> Vec<MenuItem> {
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| match entry {
            MenuEntry::Separator => MenuItem::separator(),
            MenuEntry::Popup(name, items) => {
                let mut path = at.to_vec();
                path.push(index as i32);
                let position = |i: usize| path.get(i).copied().unwrap_or(-1);
                let translated = native_lang::sub_menu_id(position(0), position(1), position(2))
                    .and_then(|id| lang?.sub_entry(id));
                MenuItem::submenu(
                    Menu::new(text(name, translated))
                        .items(menu_items(items, checked, lang, &path)),
                )
            }
            MenuEntry::Item(name, id) => {
                let name = text(name, lang.and_then(|lang| lang.command(id.value)));
                match zed_action(id.name) {
                    Some((action, os_action)) => item(name, action, os_action),
                    // The same test the coverage table counts with, so the two cannot disagree.
                    None if coverage(*id) == Coverage::Missing => {
                        item(name, Box::new(NppMissing { id: *id }), None).disabled(true)
                    }
                    None => MenuItem::Action {
                        name,
                        action: Box::new(NppCommand { id: *id }),
                        os_action: None,
                        checked: checked == Some(id.value),
                        disabled: false,
                    },
                }
            }
        })
        .collect()
}

fn item(
    name: impl Into<SharedString>,
    action: Box<dyn Action>,
    os_action: Option<OsAction>,
) -> MenuItem {
    MenuItem::Action {
        name: name.into(),
        action,
        os_action,
        checked: false,
        disabled: false,
    }
}

/// The menu bar, with the command `checked` checked: the Language menu's item for the active
/// document (LANG-MENU-3). `udls` are the user-defined languages' names in load order, listed
/// before "User-Defined", the menu's last item (LANG-MENU-2, `Notepad_plus.cpp:668-675`).
/// `lang` relabels it (L10N-MENU-1, `changeMenuLang`, `localization.cpp:378-468`).
pub fn app_menus(checked: Option<u32>, udls: &[String], lang: Option<&NativeLang>) -> Vec<Menu> {
    let mut menus = vec![Menu::new("Tessera").items([
        item("About Tessera", Box::new(About), None),
        MenuItem::separator(),
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        item("Hide Tessera", Box::new(Hide), None),
        item("Hide Others", Box::new(HideOthers), None),
        item("Show All", Box::new(ShowAll), None),
        MenuItem::separator(),
        item("Quit Tessera", Box::new(Quit), None),
    ])];
    for (x, entry) in MAIN_MENU.iter().enumerate() {
        if let MenuEntry::Popup(name, items) = entry {
            let x = x as i32;
            let mut items = menu_items(items, checked, lang, &[x]);
            if *name == "Language" {
                let at = items.len().saturating_sub(1);
                items.splice(
                    at..at,
                    udls.iter().enumerate().map(|(index, name)| {
                        let value = lang_menu::IDM_LANG_USER + 1 + index as u32;
                        MenuItem::Action {
                            name: name.clone().into(),
                            action: Box::new(NppCommand {
                                id: CommandId {
                                    name: "IDM_LANG_USER",
                                    value,
                                },
                            }),
                            os_action: None,
                            checked: checked == Some(value),
                            disabled: false,
                        }
                    }),
                );
            }
            if *name == "Plugins" {
                items.push(MenuItem::separator());
                items.push(MenuItem::submenu(Menu::new("AI").items([item(
                    "Ask pi…",
                    Box::new(ToggleAiPanel),
                    None,
                )])));
            }
            let translated = native_lang::sub_menu_id(x, -1, -1).and_then(|id| lang?.entry(id));
            menus.push(Menu::new(text(name, translated)).items(items));
        }
    }
    menus
}

/// The Language menu item last checked, so a language switch rebuilds the same menu bar.
struct Checked(Option<u32>);

impl gpui::Global for Checked {}

/// Sets the menu bar, with `checked` checked, in the current localization.
pub fn set(checked: Option<u32>, cx: &mut App) {
    cx.set_global(Checked(checked));
    let udls = crate::highlight::udl_names(cx);
    let lang = cx
        .try_global::<crate::localization::Localization>()
        .and_then(|l| l.translation());
    let menus = app_menus(checked, &udls, lang);
    cx.set_menus(menus);
}

/// Rebuilds the menu bar after a language switch (`NPPM_INTERNAL_RELOADNATIVELANG`,
/// `NppBigSwitch.cpp:1025-1039`).
pub fn reload(cx: &mut App) {
    let checked = cx.try_global::<Checked>().and_then(|c| c.0);
    set(checked, cx);
}

/// Tessera's handlers for the Notepad++ commands no Zed action performs.
pub fn register(workspace: &mut Workspace) {
    workspace.register_action(|workspace, action: &NppCommand, window, cx| {
        run(workspace, action.id, window, cx);
    });
    workspace.register_action(save_all);
    crate::documents::register(workspace);
    workspace.register_action(|_, _: &zed_actions::IncreaseBufferFontSize, _, cx| {
        theme_settings::increase_buffer_font_size(cx);
    });
    workspace.register_action(|_, _: &zed_actions::DecreaseBufferFontSize, _, cx| {
        theme_settings::decrease_buffer_font_size(cx);
    });
    workspace.register_action(|_, _: &zed_actions::ResetBufferFontSize, _, cx| {
        theme_settings::reset_buffer_font_size(cx);
    });
}

/// Save All, as Notepad++'s: every unsaved document is saved in turn, and each one that cannot be
/// (the K1 refusal of a replaced file, a full disk, a read-only document) is named in one prompt,
/// as a single Save names it. Zed's own Save All only logs the failure, and offers Save As for a
/// read-only document (`pane.rs:2474-2493`).
pub(crate) fn save_all(
    workspace: &mut Workspace,
    _: &SaveAllDocuments,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) {
    let project = workspace.project().clone();
    let unsaved: Vec<_> = workspace
        .panes()
        .iter()
        .flat_map(|pane| {
            let pane_entity = pane.clone();
            pane.read(cx)
                .items()
                .filter(|item| item.is_dirty(cx))
                .map(move |item| (pane_entity.clone(), item.boxed_clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    window
        .spawn(cx, async move |cx| {
            // Every document is tried, as Notepad++ saves every tab in turn (NppIO.cpp:1972-1988);
            // a refusal never stops the documents after it.
            let mut refused = Vec::new();
            for (pane, item) in unsaved {
                // `fileSave` refuses a read-only document and Save All goes on (`NppIO.cpp:1777-1787`).
                let read_only = cx.update(|_, cx| {
                    item.act_as::<Editor>(cx)
                        .and_then(|editor| crate::documents::read_only_refusal(&editor, cx))
                })?;
                if let Some(refusal) = read_only {
                    // A document shown in two panes is named once.
                    if !refused.contains(&refusal) {
                        refused.push(refusal);
                    }
                    continue;
                }
                // A document shown in two panes is saved once.
                if cx.update(|_, cx| item.is_dirty(cx))?
                    && let Err(error) = workspace::Pane::save_item(
                        project.clone(),
                        pane,
                        &*item,
                        SaveIntent::SaveAll,
                        cx,
                    )
                    .await
                {
                    refused.push(format!("{error:#}"));
                }
            }
            if refused.is_empty() {
                anyhow::Ok(())
            } else {
                Err(anyhow::anyhow!(refused.join("\n\n")))
            }
        })
        .detach_and_prompt_err("Failed to save", window, cx, |_, _, _| None);
}

pub(crate) fn run(
    workspace: &mut Workspace,
    id: CommandId,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) {
    if crate::commands::run(id.name, workspace, window, cx) {
        return;
    }
    if id.name == "IDM_FILE_OPEN" {
        open_files(window, cx);
        return;
    }
    if id.name == "IDM_SETTING_IMPORTSTYLETHEMES" {
        crate::themes::import_command(window, cx);
        return;
    }
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    match lang_menu::pick(id.value) {
        Some(Pick::Lang(lang)) => {
            crate::highlight::pick(buffer, lang, cx);
            return;
        }
        // LANG-MENU-2: a UDL item sets the language and name, not "picked"
        // (`NppCommands.cpp:4312-4320`).
        Some(Pick::User(index)) => {
            if let Some(name) = crate::highlight::udl_names(cx).get(index) {
                crate::highlight::set_language(&buffer, LangType::User, name, cx);
            }
            return;
        }
        None => {}
    }
    let Some(conversion) = conversion(id.name, id.value) else {
        return;
    };
    match conversion {
        // An unsaved edit, as in Notepad++.
        Conversion::Eol(eol) => crate::documents::convert_eol(&buffer, eol, cx),
        Conversion::Encoding(command) => {
            crate::documents::run_encoding(workspace, buffer, command, window, cx)
        }
    }
}

/// File > Open: the chosen files open as tabs in this window, as in Notepad++.
fn open_files(window: &mut Window, cx: &mut gpui::Context<Workspace>) {
    // The native panel, files only (Zed's open prompt, with system prompts off, also offers folders).
    let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: None,
    });
    cx.spawn_in(window, async move |workspace, cx| {
        let Some(paths) = paths.await.ok().and_then(Result::ok).flatten() else {
            return anyhow::Ok(());
        };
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

/// Quits after asking about every unsaved document. If a document the user chose to save cannot be
/// saved, the app stays open and the refusal is named, as Save names it.
pub fn quit(_: &Quit, cx: &mut App) {
    let refused = cx
        .try_global::<crate::fs::RefusedSave>()
        .cloned()
        .unwrap_or_default();
    refused.take();
    cx.spawn(async move |cx| {
        let windows: Vec<_> = cx.update(|cx| {
            cx.windows()
                .into_iter()
                .filter_map(|window| window.downcast::<workspace::MultiWorkspace>())
                .collect()
        });
        if workspace::prepare_windows_to_quit(&windows, cx).await {
            cx.update(|cx| cx.quit());
        } else if let Some(message) = refused.take() {
            let front = cx.update(|cx| {
                cx.windows()
                    .into_iter()
                    .find_map(|window| window.downcast::<workspace::MultiWorkspace>())
            });
            if let Some(front) = front {
                let answer = front.update(cx, |_, window, cx| {
                    window.prompt(
                        PromptLevel::Critical,
                        "Failed to save",
                        Some(&message),
                        &["OK"],
                        cx,
                    )
                })?;
                answer.await.ok();
            }
        }
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Focusable as _;

    /// The menu bar's items carry `NppMissing` exactly for the commands the coverage table counts as
    /// missing, and `NppCommand` exactly for Tessera's own.
    #[test]
    fn missing_commands_carry_an_action_nothing_handles() {
        fn walk(items: &[MenuItem], names: &mut Vec<&'static str>) {
            for item in items {
                match item {
                    MenuItem::Action { action, .. } => names.push(action.name()),
                    MenuItem::Submenu(menu) => walk(&menu.items, names),
                    _ => {}
                }
            }
        }
        let mut names = Vec::new();
        for menu in app_menus(None, &[], None) {
            walk(&menu.items, &mut names);
        }
        let count = |kind| {
            npp_core::menu::commands()
                .iter()
                .filter(|(_, _, id)| coverage(*id) == kind)
                .count()
        };
        let named = |name| names.iter().filter(|n| **n == name).count();
        assert_eq!(named("tessera::NppMissing"), count(Coverage::Missing));
        assert_eq!(named("tessera::NppCommand"), count(Coverage::Tessera));
    }

    #[test]
    fn every_menu_command_has_a_coverage() {
        let commands = npp_core::menu::commands();
        assert_eq!(commands.len(), 480);
        let wired = commands
            .iter()
            .filter(|(_, _, id)| coverage(*id) != Coverage::Missing)
            .count();
        // The M0 set (spec R5): file, edit, search, view, conversions, languages, about.
        assert!(wired >= 40, "only {wired} commands wired");
    }

    /// docs/spec/command-coverage.md is this table; `TESSERA_UPDATE_COVERAGE=1` rewrites it.
    #[test]
    fn coverage_doc_is_current() {
        let commands = npp_core::menu::commands();
        let count = |kind| {
            commands
                .iter()
                .filter(|(_, _, id)| coverage(*id) == kind)
                .count()
        };
        let (zed, tessera) = (count(Coverage::Zed), count(Coverage::Tessera));
        let mut doc = format!(
            "# Command coverage\n\n\
             Generated by `cargo test -p tessera coverage_doc_is_current` (`TESSERA_UPDATE_COVERAGE=1` \
             rewrites it) from Notepad++ v8.9.9's main menu (`npp_core::menu`) and Tessera's command \
             map (`crates/tessera/src/menus.rs`). Do not edit.\n\n\
             Performed: {} of {} commands ({zed} by a Zed action, {tessera} by Tessera). The others \
             are shown disabled.\n\n\
             | Menu | Command | Id | Value | Status |\n|---|---|---|---|---|\n",
            zed + tessera,
            commands.len(),
        );
        for (path, name, id) in &commands {
            let status = match coverage(*id) {
                Coverage::Zed => "Zed",
                Coverage::Tessera => "Tessera",
                Coverage::Missing => match id.name {
                    "IDM_FORMAT_ANSI" | "IDM_FORMAT_CONV2_ANSI" => "disabled: ENC-SYS-1",
                    _ => "missing",
                },
            };
            let menu = path
                .iter()
                .map(|segment| label(segment))
                .collect::<Vec<_>>();
            doc.push_str(&format!(
                "| {} | {} | `{}` | {} | {status} |\n",
                menu.join(" › ").replace('|', "\\|"),
                label(name).replace('|', "\\|"),
                id.name,
                id.value,
            ));
        }
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/spec/command-coverage.md"
        );
        if std::env::var_os("TESSERA_UPDATE_COVERAGE").is_some() {
            std::fs::write(path, &doc).expect("write the coverage table");
        }
        let current = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            current == doc,
            "docs/spec/command-coverage.md is stale; run TESSERA_UPDATE_COVERAGE=1 cargo test -p tessera coverage_doc_is_current"
        );
    }

    #[test]
    fn labels_never_name_the_app_notepad_plus_plus() {
        assert_eq!(label("About Notepad++"), "About Tessera");
        assert_eq!(label("Read-Only in Notepad++"), "Read-Only in Tessera");
    }

    /// A workspace window set up as `main` sets Tessera up, holding one untitled editor.
    async fn window_with_an_editor(
        cx: &mut gpui::TestAppContext,
    ) -> (
        gpui::WindowHandle<workspace::MultiWorkspace>,
        gpui::Entity<Workspace>,
        gpui::Entity<Editor>,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let project = project::Project::test(app_state.fs.clone(), [], cx).await;
        let window =
            cx.add_window(|window, cx| workspace::MultiWorkspace::test_new(project, window, cx));
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &NewFile, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an untitled editor");
        (window, workspace, editor)
    }

    /// The ZED rows whose effect is text, as (IDM, text before, Notepad++'s text after). `ˇ` is the
    /// caret and `«…»` a selection. Each "after" is what the cited Notepad++ v8.9.9 code does.
    /// Indentation is Tessera's: 4 columns of spaces, as Notepad++ with "Replace by space".
    const TEXT_CASES: &[(&str, &str, &str)] = &[
        // NppCommands.cpp:2063: a caret takes one tab width off its line; a multi-line selection
        // takes SCI_BACKTAB (NppCommands.cpp:2074), which does so on every line.
        ("IDM_EDIT_RMV_TAB", "        abˇc", "    abc"),
        ("IDM_EDIT_RMV_TAB", "«    abc\n    defˇ»", "abc\ndef"),
        // An empty line has no indent to lose; a tab is one tab width of indent.
        ("IDM_EDIT_RMV_TAB", "«    abc\n\n\tdefˇ»", "abc\n\ndef"),
        // NppCommands.cpp:2169, 2173: the selection only (convertSelectedTextTo).
        ("IDM_EDIT_UPPERCASE", "«helloˇ» world", "HELLO world"),
        ("IDM_EDIT_LOWERCASE", "«HELLOˇ» World", "hello World"),
        // NppCommands.cpp:2193: INVERTCASE swaps letters; other characters pass through.
        ("IDM_EDIT_INVERTCASE", "«Hello, Worldˇ»!", "hELLO, wORLD!"),
        // NppCommands.cpp:2088: SCI_LINEDUPLICATE copies the caret's line below it.
        (
            "IDM_EDIT_DUP_LINE",
            "one\ntwˇo\nthree",
            "one\ntwo\ntwo\nthree",
        ),
        // NppCommands.cpp:2149, 2153: SCI_MOVESELECTEDLINESUP / DOWN.
        ("IDM_EDIT_LINE_UP", "one\ntwˇo\nthree", "two\none\nthree"),
        ("IDM_EDIT_LINE_DOWN", "one\ntwˇo\nthree", "one\nthree\ntwo"),
        (
            "IDM_EDIT_LINE_DOWN",
            "«one\ntwˇ»o\nthree",
            "three\none\ntwo",
        ),
    ];

    /// Each text command, sent as the menu sends it, edits the text as Notepad++ does.
    #[gpui::test]
    async fn text_commands_edit_as_notepad_plus_plus_does(cx: &mut gpui::TestAppContext) {
        let (window, _, editor) = window_with_an_editor(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        for (idm, before, after) in TEXT_CASES {
            let (action, _) = zed_action(idm).unwrap_or_else(|| panic!("{idm} has no action"));
            let (text, ranges) = util::test::marked_text_ranges(before, true);
            editor.update_in(cx, |editor, window, cx| {
                editor.set_text(text, window, cx);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges(ranges.into_iter().map(|range| {
                        editor::MultiBufferOffset(range.start)..editor::MultiBufferOffset(range.end)
                    }))
                });
                window.focus(&editor.focus_handle(cx), cx);
            });
            cx.update(|window, cx| window.dispatch_action(action, cx));
            cx.run_until_parked();
            let text = editor.read_with(cx, |editor, cx| editor.text(cx));
            assert_eq!(text, *after, "{idm} on {before:?}");
        }
    }

    /// Every other command a Zed action performs has a handler in a workspace window with an
    /// editor focused, so its menu item is enabled and does something. Only checked, never sent:
    /// Reveal in Finder would open Finder.
    #[gpui::test]
    async fn every_zed_mapped_command_is_handled_in_a_workspace_window(
        cx: &mut gpui::TestAppContext,
    ) {
        // Handled outside the workspace by `main` (`cx.on_action`, the search bar, Go to Line),
        // and checked by the tests of those paths.
        const OUTSIDE_THE_WORKSPACE: &[&str] = &[
            "IDM_FILE_EXIT",
            "IDM_ABOUT",
            "IDM_SEARCH_FIND",
            "IDM_SEARCH_REPLACE",
            "IDM_SEARCH_FINDNEXT",
            "IDM_SEARCH_FINDPREV",
            "IDM_SEARCH_GOTOLINE",
        ];
        let (window, _, editor) = window_with_an_editor(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            window.focus(&editor.focus_handle(cx), cx)
        });
        cx.run_until_parked();
        let commands = npp_core::menu::commands();
        let missing = commands
            .iter()
            .find(|(_, _, id)| coverage(*id) == Coverage::Missing)
            .expect("a missing command")
            .2;
        cx.update(|window, cx| {
            assert!(
                !window.is_action_available(&NppMissing { id: missing }, cx),
                "a missing command has no handler"
            );
            let unhandled: Vec<_> = commands
                .iter()
                .map(|(_, _, id)| id.name)
                .filter(|name| !TEXT_CASES.iter().any(|(idm, _, _)| idm == name))
                .filter(|name| !OUTSIDE_THE_WORKSPACE.contains(name))
                .filter_map(|name| zed_action(name).map(|(action, _)| (name, action)))
                .filter(|(_, action)| !window.is_action_available(&**action, cx))
                .map(|(name, _)| name)
                .collect();
            assert!(unhandled.is_empty(), "no handler for {unhandled:?}");
        });
    }

    /// Edit > EOL Conversion offers all three of Notepad++'s, Macintosh (CR) included (ENC-EOL-1).
    #[test]
    fn eol_conversions_cover_windows_unix_and_mac() {
        assert_eq!(
            conversion("IDM_FORMAT_TODOS", 0),
            Some(Conversion::Eol(Eol::Windows))
        );
        assert_eq!(
            conversion("IDM_FORMAT_TOUNIX", 0),
            Some(Conversion::Eol(Eol::Unix))
        );
        assert_eq!(
            conversion("IDM_FORMAT_TOMAC", 0),
            Some(Conversion::Eol(Eol::Mac))
        );
    }
}
