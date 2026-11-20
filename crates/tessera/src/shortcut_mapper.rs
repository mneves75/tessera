//! Settings › Shortcut Mapper... (`IDM_SETTING_SHORTCUT_MAPPER`, `NppCommands.cpp:3498-3508`;
//! `WinControls/Grid/ShortcutMapper.cpp`) and the Shortcut dialog its Modify, Save Current
//! Recorded Macro and the Run dialog's Save... open (`Shortcut::run_dlgProc`,
//! `WinControls/shortcut/shortcut.cpp:534-706`), as workspace modals (CMD-DIALOG-1, CMD-MAP-1).
//! The rows and edits are `npp_core::shortcut_mapper`'s; changes go to `shortcuts.xml` through
//! `user_shortcuts::change`, which rebinds the keys.

use editor::{Editor, EditorEvent};
use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, MouseButton, Pixels,
    Point, PromptLevel, SharedString, Subscription, WeakEntity, Window, anchored, deferred,
};
use npp_core::keys::{
    Entry, Mapping, OptionLayout, Tab, Unbound, conflict_report, find_conflicts, is_valid_key, map,
    npp_key_string, parse_key_string,
};
use npp_core::menu::CommandId;
use npp_core::shortcut_mapper::{self as mapper, NO_KEY};
use npp_core::shortcuts::{DEFAULT_SHORTCUTS, KeyCombo, SCINTILLA_COMMANDS};
use ui::{
    Button, Color, ContextMenu, ContextMenuEntry, Label, LabelSize, h_flex, prelude::*, v_flex,
};
use workspace::{ModalView, Workspace};

use crate::dialog;

fn tab_index(tab: Tab) -> usize {
    Tab::ALL.iter().position(|t| *t == tab).unwrap_or(0)
}

/// The command a row binds, for the macOS layer's check: a Main menu row's command, a saved
/// macro's or Run command's id, a Scintilla command's linked menu command.
fn row_command(tab: Tab, index: usize) -> Option<CommandId> {
    match tab {
        Tab::MainMenu => DEFAULT_SHORTCUTS.get(index).map(|row| row.command),
        Tab::Macros => Some(npp_core::shortcuts::macro_command(index)),
        Tab::RunCommands => Some(npp_core::shortcuts::user_command(index)),
        Tab::PluginCommands => None,
        Tab::ScintillaCommands => {
            let linked = SCINTILLA_COMMANDS.get(index)?.menu_command;
            npp_core::menu::commands()
                .into_iter()
                .map(|(_, _, id)| id)
                .find(|id| id.value == linked)
        }
    }
}

/// A command's name for a conflict line: its menu label, or the saved macro's or command's name.
fn command_name(id: CommandId, file: &npp_core::formats::shortcuts::Shortcuts) -> String {
    let saved = |base: u32, names: Vec<&String>| {
        names
            .get((id.value - base) as usize)
            .map(|name| name.to_string())
    };
    match id.name {
        "ID_MACRO" => saved(
            npp_core::shortcuts::ID_MACRO,
            file.macros.iter().map(|m| &m.name).collect(),
        ),
        "ID_USER_CMD" => saved(
            npp_core::shortcuts::ID_USER_CMD,
            file.user_commands.iter().map(|c| &c.name).collect(),
        ),
        _ => npp_core::menu::commands()
            .into_iter()
            .find(|(_, _, found)| *found == id)
            .map(|(_, label, _)| mapper::plain(label)),
    }
    .unwrap_or_else(|| id.name.to_string())
}

/// Every conflict `keys` would have on row `index` of `tab` (`None`: a row being added there):
/// the rows of the five tabs with the same key, as the Shortcut Mapper finds them
/// (`findKeyConflicts`, `ShortcutMapper.cpp:1422-1615`); then the macOS layer (CMD-MAC-1): a key
/// that moves to its ⌃ form or has no Mac chord, a base binding the chord hides (`keymap::hides`,
/// CMD-KEY-2), and a menu command that keeps or takes the same keystroke after mapping
/// (`keymap::menu_layer`).
pub(crate) fn conflicts(
    tab: Tab,
    index: Option<usize>,
    keys: &[KeyCombo],
    cx: &App,
) -> Vec<String> {
    let file = crate::user_shortcuts::shortcuts(cx);
    let plugins = crate::plugins::items(cx);
    let mut rows = mapper::rows(&file, &plugins);
    let mut proposed = file.clone();
    let index = index.unwrap_or_else(|| {
        let list = &mut rows[tab_index(tab)];
        list.push(Entry {
            name: String::new(),
            keys: vec![NO_KEY],
        });
        match tab {
            Tab::Macros => proposed.macros.push(npp_core::formats::shortcuts::Macro {
                name: String::new(),
                key: NO_KEY,
                folder: String::new(),
                steps: Vec::new(),
            }),
            Tab::RunCommands => {
                proposed
                    .user_commands
                    .push(npp_core::formats::shortcuts::UserCommand {
                        name: String::new(),
                        key: NO_KEY,
                        folder: String::new(),
                        command: String::new(),
                    })
            }
            _ => {}
        }
        list.len() - 1
    });
    mapper::modify(&mut proposed, tab, index, keys, None, &plugins);
    let mut out = Vec::new();
    let mut same_key = false;
    for key in keys.iter().filter(|key| key.key != 0) {
        let found = find_conflicts(&rows, *key, tab, index);
        if !found.is_empty() {
            same_key = true;
            out.push(conflict_report(&rows, &found).replace("\r\n", "\n"));
        }
        let text = npp_key_string(*key);
        let chord = match map(*key, OptionLayout::TypesCharacters) {
            Mapping::None => continue,
            Mapping::Bound(chord) => chord,
            Mapping::Moved { to, .. } => {
                out.push(format!(
                    "{text} is taken by macOS here, so it is bound as {to}."
                ));
                to
            }
            Mapping::Unbound { why, .. } => {
                out.push(match why {
                    Unbound::NoMacKey => format!("{text} has no key on a Mac keyboard."),
                    Unbound::ControlFormReserved { to, .. } => {
                        format!("{text} and its {to} form are taken by macOS, so it is not bound.")
                    }
                });
                continue;
            }
        };
        for hidden in crate::keymap::hides(chord, cx) {
            out.push(format!(
                "{chord} hides the editing key {} ({}).",
                hidden.action,
                hidden.context.as_deref().unwrap_or("every context")
            ));
        }
    }
    if !same_key && let Some(id) = row_command(tab, index) {
        for conflict in crate::keymap::menu_layer(&proposed).conflicts {
            if conflict.kept == id || conflict.dropped == id {
                out.push(format!(
                    "{} is {}'s on a Mac, so {} is not bound to it.",
                    conflict.keystroke,
                    command_name(conflict.kept, &proposed),
                    command_name(conflict.dropped, &proposed)
                ));
            }
        }
    }
    out
}

/// What the Shortcut dialog edits.
pub(crate) struct Edit {
    pub title: String,
    /// The name field, for a macro or Run command (`_canModifyName`); `None` shows none.
    pub name: Option<String>,
    pub keys: Vec<KeyCombo>,
    pub tab: Tab,
    /// The row being changed; `None` for one being added.
    pub index: Option<usize>,
}

/// What OK does with the name and keys, once the dialog has closed.
pub(crate) type OnOk = Box<
    dyn FnOnce(Option<String>, Vec<KeyCombo>, &mut Workspace, &mut Window, &mut Context<Workspace>),
>;

/// The Shortcut dialog: a name for a macro or Run command, and the key, written as Notepad++
/// writes it (`Ctrl+Alt+Shift+F5`; several ` / `-separated for a Scintilla command). Notepad++'s
/// dialog has three checkboxes and a key list (deviation: one field, `parse_key_string`). The
/// conflicts show as the key changes (`updateConflictState`, `shortcut.cpp:518-532`).
pub(crate) struct ShortcutDialog {
    title: String,
    name: Option<Entity<Editor>>,
    key: Entity<Editor>,
    tab: Tab,
    index: Option<usize>,
    workspace: WeakEntity<Workspace>,
    on_ok: Option<OnOk>,
    error: Option<SharedString>,
    conflicts: Vec<String>,
    _edits: Subscription,
}

impl ShortcutDialog {
    pub(crate) fn open(
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
        edit: Edit,
        on_ok: OnOk,
    ) {
        let weak = cx.entity().downgrade();
        dialog::open(workspace, window, cx, move |window, cx| {
            let name = edit
                .name
                .as_deref()
                .map(|name| dialog::field(name, window, cx));
            let text = if edit.keys.first().is_none_or(|key| key.key == 0) {
                String::new()
            } else {
                edit.keys
                    .iter()
                    .map(|key| npp_key_string(*key))
                    .collect::<Vec<_>>()
                    .join(" / ")
            };
            let key = dialog::field(&text, window, cx);
            let edits = cx.subscribe_in(&key, window, |this: &mut Self, _, event, _, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    this.refresh(cx);
                }
            });
            let mut this = Self {
                title: edit.title,
                name,
                key,
                tab: edit.tab,
                index: edit.index,
                workspace: weak,
                on_ok: Some(on_ok),
                error: None,
                conflicts: Vec::new(),
                _edits: edits,
            };
            this.refresh(cx);
            this
        });
    }

    /// The keys typed, or why they are not keys.
    fn keys(&self, cx: &App) -> Result<Vec<KeyCombo>, String> {
        let text = dialog::text(&self.key, cx);
        let parts: Vec<&str> = if self.tab == Tab::ScintillaCommands {
            text.split('/').collect()
        } else {
            vec![text.as_str()]
        };
        let mut keys = Vec::new();
        for part in parts {
            let key = parse_key_string(part).ok_or_else(|| {
                let shown: String = part.trim().chars().take(40).collect();
                format!("“{shown}” is not a key, such as Ctrl+Shift+F5.")
            })?;
            if !is_valid_key(key) {
                return Err(format!(
                    "{} needs Ctrl or Alt: a letter, digit, Space, Backspace or Enter alone types.",
                    npp_key_string(key)
                ));
            }
            if key.key != 0 && !keys.contains(&key) {
                keys.push(key);
            }
        }
        if keys.is_empty() {
            keys.push(NO_KEY);
        }
        Ok(keys)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.conflicts = match self.keys(cx) {
            Ok(keys) => conflicts(self.tab, self.index, &keys, cx),
            Err(_) => Vec::new(),
        };
        cx.notify();
    }

    pub(crate) fn confirm(
        &mut self,
        _: &menu::Confirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.name.as_ref().map(|name| dialog::text(name, cx));
        // OK stays disabled while the name is empty (`shortcut.cpp:552`, 642-693).
        if name.as_deref().is_some_and(|name| name.trim().is_empty()) {
            self.error = Some("Enter a name.".into());
            cx.notify();
            return;
        }
        let keys = match self.keys(cx) {
            Ok(keys) => keys,
            Err(message) => {
                self.error = Some(message.into());
                cx.notify();
                return;
            }
        };
        let Some(on_ok) = self.on_ok.take() else {
            return;
        };
        cx.emit(DismissEvent);
        let workspace = self.workspace.clone();
        // After the dialog has closed: OK may open the Shortcut Mapper again.
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |workspace, cx| on_ok(name, keys, workspace, window, cx))
                .ok();
        });
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    #[cfg(test)]
    pub(crate) fn set_fields(
        &self,
        name: Option<&str>,
        key: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let (Some(field), Some(name)) = (&self.name, name) {
            field.update(cx, |field, cx| field.set_text(name, window, cx));
        }
        self.key
            .update(cx, |field, cx| field.set_text(key, window, cx));
    }

    #[cfg(test)]
    pub(crate) fn shown_conflicts(&self) -> &[String] {
        &self.conflicts
    }
}

impl EventEmitter<DismissEvent> for ShortcutDialog {}

impl ModalView for ShortcutDialog {}

impl Focusable for ShortcutDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.as_ref().unwrap_or(&self.key).focus_handle(cx)
    }
}

impl Render for ShortcutDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let info = if self.conflicts.is_empty() {
            "No conflicts . . .".to_string()
        } else {
            format!("CONFLICT FOUND!\n{}", self.conflicts.join("\n"))
        };
        dialog::frame("ShortcutDialog", &self.title, cx)
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .when_some(self.name.clone(), |frame, name| {
                frame.child(dialog::row("Name:", dialog::boxed(&name, cx)))
            })
            .child(dialog::row("Shortcut:", dialog::boxed(&self.key, cx)))
            .child(
                Label::new(info)
                    .size(LabelSize::Small)
                    .color(if self.conflicts.is_empty() {
                        Color::Muted
                    } else {
                        Color::Warning
                    }),
            )
            .children(dialog::error(self.error.as_ref()))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("shortcut-cancel", "Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(Button::new("shortcut-ok", "OK").on_click(
                        cx.listener(|this, _, window, cx| this.confirm(&menu::Confirm, window, cx)),
                    )),
            )
    }
}

/// The Shortcut Mapper: five tabs, the filter, the rows with their keys, Modify, Clear, Delete
/// and Close, and the selected row's conflicts below (`ShortcutMapper.cpp:305-535`, 760-790).
pub(crate) struct ShortcutMapper {
    tab: Tab,
    filter: Entity<Editor>,
    /// The selected row's index in its tab, unfiltered.
    selected: Option<usize>,
    workspace: WeakEntity<Workspace>,
    _filter_edits: Subscription,
    /// The rows' right-click menu, while open.
    menu: Option<RowMenu>,
}

struct RowMenu {
    menu: Entity<ContextMenu>,
    position: Point<Pixels>,
    #[cfg(test)]
    items: mapper::Buttons,
    _dismissed: Subscription,
}

impl ShortcutMapper {
    pub(crate) fn show(
        tab: Tab,
        selected: Option<usize>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.entity().downgrade();
        dialog::open(workspace, window, cx, move |window, cx| {
            let filter = dialog::field("", window, cx);
            let edits = cx.subscribe_in(&filter, window, |this: &mut Self, _, event, _, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    this.selected = this.shown(cx).first().copied();
                    cx.notify();
                }
            });
            let mut this = Self {
                tab,
                filter,
                selected,
                workspace: weak,
                _filter_edits: edits,
                menu: None,
            };
            if this.selected.is_none() {
                this.selected = this.shown(cx).first().copied();
            }
            this
        });
    }

    fn rows(cx: &App) -> [Vec<Entry>; 5] {
        mapper::rows(
            &crate::user_shortcuts::shortcuts(cx),
            &crate::plugins::items(cx),
        )
    }

    /// The rows the filter shows, as indexes in the tab.
    fn shown(&self, cx: &App) -> Vec<usize> {
        mapper::filtered(&Self::rows(cx), self.tab, &dialog::text(&self.filter, cx))
    }

    pub(crate) fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.selected = self.shown(cx).first().copied();
        cx.notify();
    }

    pub(crate) fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = Some(index);
        cx.notify();
    }

    fn buttons(&self, cx: &App) -> mapper::Buttons {
        let rows = Self::rows(cx)[tab_index(self.tab)].len();
        let buttons = mapper::buttons(self.tab, rows);
        let selected = self.selected.is_some();
        mapper::Buttons {
            modify: buttons.modify && selected,
            clear: buttons.clear && selected,
            delete: buttons.delete && selected,
        }
    }

    /// The selected row's conflicts (`BGN_ROWCHANGED`, `ShortcutMapper.cpp:1328-1386`).
    fn info(&self, cx: &App) -> String {
        let Some(index) = self.selected else {
            return String::new();
        };
        let rows = Self::rows(cx);
        let Some(entry) = rows[tab_index(self.tab)].get(index) else {
            return String::new();
        };
        let found = conflicts(self.tab, Some(index), &entry.keys, cx);
        if found.is_empty() {
            "No shortcut conflicts for this item.".to_string()
        } else {
            found.join("\n")
        }
    }

    /// Modify (`ShortcutMapper.cpp:945-1100`): the Shortcut dialog for the row, then the Mapper
    /// again on the same row.
    pub(crate) fn modify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.buttons(cx).modify {
            return;
        }
        let (tab, Some(index)) = (self.tab, self.selected) else {
            return;
        };
        let rows = Self::rows(cx);
        let Some(entry) = rows[tab_index(tab)].get(index).cloned() else {
            return;
        };
        let named = matches!(tab, Tab::Macros | Tab::RunCommands);
        let plugins = crate::plugins::items(cx);
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                ShortcutDialog::open(
                    workspace,
                    window,
                    cx,
                    Edit {
                        title: entry.name.clone(),
                        name: named.then(|| entry.name.clone()),
                        keys: entry.keys.clone(),
                        tab,
                        index: Some(index),
                    },
                    Box::new(move |name, keys, _, window, cx| {
                        crate::user_shortcuts::change(
                            move |file| {
                                mapper::modify(file, tab, index, &keys, name.as_deref(), &plugins)
                            },
                            move |workspace, window, cx| {
                                ShortcutMapper::show(tab, Some(index), workspace, window, cx)
                            },
                            window,
                            cx,
                        )
                    }),
                )
            });
        });
    }

    /// Clear (`ShortcutMapper.cpp:822-943`).
    pub(crate) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.buttons(cx).clear {
            return;
        }
        let (tab, Some(index)) = (self.tab, self.selected) else {
            return;
        };
        let plugins = crate::plugins::items(cx);
        self.change(
            move |file| mapper::clear(file, tab, index, &plugins),
            window,
            cx,
        );
    }

    /// Delete, after Notepad++'s question (`ShortcutMapper.cpp:1103-1245`).
    pub(crate) fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.buttons(cx).delete {
            return;
        }
        let (tab, Some(index)) = (self.tab, self.selected) else {
            return;
        };
        // `SCMapperDoDeleteOrNot` (`ShortcutMapper.cpp:1109-1113`).
        let (title, text) = crate::localization::message(
            cx,
            "SCMapperDoDeleteOrNot",
            "Are you sure?",
            "Are you sure you want to delete this shortcut?",
            0,
            None,
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&text),
            &["OK", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await? != 0 {
                return anyhow::Ok(());
            }
            this.update_in(cx, |this, window, cx| {
                this.change(move |file| mapper::delete(file, tab, index), window, cx)
            })
        })
        .detach_and_log_err(cx);
    }

    /// Writes `edit` (`user_shortcuts::change`), then shows the rows it left, the selection on
    /// the row it had when that row is still there.
    fn change(
        &mut self,
        edit: impl FnOnce(&mut npp_core::formats::shortcuts::Shortcuts) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let _ = self.workspace.update(cx, |_, cx| {
            crate::user_shortcuts::change(
                edit,
                move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        let shown = this.shown(cx);
                        if this.selected.is_none_or(|row| !shown.contains(&row)) {
                            this.selected = shown.first().copied();
                        }
                        cx.notify();
                    });
                },
                window,
                cx,
            )
        });
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    #[cfg(test)]
    pub(crate) fn set_filter(&self, text: &str, window: &mut Window, cx: &mut App) {
        self.filter
            .update(cx, |field, cx| field.set_text(text, window, cx));
    }

    #[cfg(test)]
    pub(crate) fn visible(&self, cx: &App) -> Vec<(String, String)> {
        let rows = Self::rows(cx);
        self.shown(cx)
            .into_iter()
            .map(|index| {
                let entry = &rows[tab_index(self.tab)][index];
                (entry.name.clone(), mapper::key_text(entry))
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn info_text(&self, cx: &App) -> String {
        self.info(cx)
    }

    /// A right click on a row selects it, as BabyGrid's `WM_RBUTTONUP` moves the cursor row, and
    /// opens Modify, Delete and Clear, each enabled as `BGN_CELLRCLICKED` enables it
    /// (`ShortcutMapper.cpp:1256-1306`).
    pub(crate) fn deploy_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(index, cx);
        let rows = Self::rows(cx)[tab_index(self.tab)].len();
        let items = mapper::context_menu(self.tab, rows);
        let this = cx.entity().downgrade();
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            [
                ("Modify", MenuItem::Modify, items.modify),
                ("Delete", MenuItem::Delete, items.delete),
                ("Clear", MenuItem::Clear, items.clear),
            ]
            .into_iter()
            .fold(menu, |menu, (label, item, enabled)| {
                let this = this.clone();
                menu.item(ContextMenuEntry::new(label).disabled(!enabled).handler(
                    move |window, cx| {
                        this.update(cx, |this, cx| this.menu_action(item, window, cx))
                            .ok();
                    },
                ))
            })
        });
        window.focus(&menu.focus_handle(cx), cx);
        let dismissed = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.menu = None;
            cx.notify();
        });
        self.menu = Some(RowMenu {
            menu,
            position,
            #[cfg(test)]
            items,
            _dismissed: dismissed,
        });
        cx.notify();
    }

    /// The open right-click menu's items.
    #[cfg(test)]
    pub(crate) fn menu_items(&self) -> Option<mapper::Buttons> {
        self.menu.as_ref().map(|menu| menu.items)
    }

    /// A right-click menu item: the menu closes and the item acts on the selected row as its
    /// button does (`IDM_BABYGRID_MODIFY`, `_DELETE`, `_CLEAR`).
    pub(crate) fn menu_action(
        &mut self,
        item: MenuItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        match item {
            MenuItem::Modify => self.modify(window, cx),
            MenuItem::Delete => self.delete(window, cx),
            MenuItem::Clear => self.clear(window, cx),
        }
        cx.notify();
    }
}

/// The right-click menu's items, in its order (`ShortcutMapper.cpp:1267-1269`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuItem {
    Modify,
    Delete,
    Clear,
}

impl EventEmitter<DismissEvent> for ShortcutMapper {}

impl ModalView for ShortcutMapper {}

impl Focusable for ShortcutMapper {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

impl Render for ShortcutMapper {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = Self::rows(cx);
        let at = tab_index(self.tab);
        let shown = self.shown(cx);
        let buttons = self.buttons(cx);
        let info = self.info(cx);
        let tabs = h_flex().gap_1().children(Tab::ALL.iter().map(|&tab| {
            dialog::choice(
                SharedString::from(format!("mapper-tab-{}", tab_index(tab))),
                tab.name(),
                tab == self.tab,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
        }));
        let plugins = crate::plugins::items(cx);
        let list = v_flex()
            .id("mapper-rows")
            .h(rems(18.))
            .overflow_y_scroll()
            .border_1()
            .border_color(cx.theme().colors().border)
            .children(shown.into_iter().map(|index| {
                let entry = &rows[at][index];
                let marked = entry
                    .keys
                    .iter()
                    .any(|key| !find_conflicts(&rows, *key, self.tab, index).is_empty());
                // The Category column, or the plugin's module (`ShortcutMapper.cpp:470-492`).
                let category = match self.tab {
                    Tab::MainMenu => Some(mapper::category(index)),
                    Tab::PluginCommands => plugins.get(index).map(|item| item.module.clone()),
                    _ => None,
                };
                h_flex()
                    .id(("mapper-row", index))
                    .px_1()
                    .gap_2()
                    .when(self.selected == Some(index), |row| {
                        row.bg(cx.theme().colors().element_selected)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.select(index, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            this.deploy_menu(index, event.position, window, cx)
                        }),
                    )
                    .child(div().w(rems(14.)).child(
                        Label::new(entry.name.clone()).color(if marked {
                            Color::Error
                        } else {
                            Color::Default
                        }),
                    ))
                    .child(
                        div()
                            .w(rems(10.))
                            .child(Label::new(mapper::key_text(entry))),
                    )
                    .children(category.map(|category| Label::new(category).color(Color::Muted)))
            }));
        dialog::frame("ShortcutMapper", "Shortcut mapper", cx)
            .w(rems(40.))
            .on_action(cx.listener(Self::cancel))
            .child(tabs)
            .child(list)
            .child(dialog::row("Filter:", dialog::boxed(&self.filter, cx)))
            .child(Label::new(info).size(LabelSize::Small).color(Color::Muted))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("mapper-modify", "Modify")
                            .disabled(!buttons.modify)
                            .on_click(cx.listener(|this, _, window, cx| this.modify(window, cx))),
                    )
                    .child(
                        Button::new("mapper-clear", "Clear")
                            .disabled(!buttons.clear)
                            .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx))),
                    )
                    .child(
                        Button::new("mapper-delete", "Delete")
                            .disabled(!buttons.delete)
                            .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                    )
                    .child(
                        Button::new("mapper-close", "Close")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    ),
            )
            .children(self.menu.as_ref().map(|menu| {
                deferred(anchored().position(menu.position).child(menu.menu.clone()))
                    .with_priority(1)
            }))
    }
}
