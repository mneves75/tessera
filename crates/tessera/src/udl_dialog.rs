//! Language > User Defined Language > Define your language... (`IDM_LANG_USER_DLG`,
//! `NppCommands.cpp:1990-2040`): Notepad++'s `UserDefineDialog` (`UserDefineDialog.cpp`,
//! `UserDefineDialog.rc` at v8.9.9) as a workspace modal (UDL-DLG-1..6 in
//! `docs/spec/02-formats/udl.md`). It edits the languages `crate::udls` loaded and writes their
//! files through the settings door; an edit re-highlights the open documents of that language.

use std::path::{Path, PathBuf};

use editor::{Editor, EditorEvent};
use gpui::{
    App, ClickEvent, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    PromptLevel, SharedString, Subscription, Task, Window,
};
use npp_core::udl::{self, MAX_USER_LANGS, UdlFile, UserLang, fields};
use safe_save::{FileBinding, SaveError};
use ui::{Button, Label, LabelSize, ToggleState, h_flex, prelude::*, v_flex};
use workspace::{DismissDecision, ModalView, Workspace};

use crate::dialog;
use crate::themes::Themes;
use crate::udls::{self, Loaded};

/// The combo box's first entry, the language being defined before it is named
/// (`reloadLangCombo`, `:936-946`).
pub(crate) const UNNAMED: &str = "User Defined Language";
/// `langNameLenMax - 1` (`NppConstants.h:358`), the name field's limit (`StringDlg`, `:1367`).
const NAME_LIMIT: usize = 63;
/// `extsLenMax - 1` (`NppConstants.h:359`), the extension field's buffer (`:1182-1186`).
const EXT_LIMIT: usize = 255;
/// `UDLNewNameError` (`:1321-1325`).
pub(crate) const NAME_USED: &str =
    "This name is used by another language,\nplease give another one.";
const IMPORTED: &str = "Import successful.";
const IMPORT_FAILED: &str = "Failed to import.";
const EXPORTED: &str = "Export successful.";
const EXPORT_FAILED: &str = "Failed to export.";
/// `UDL_saveBeforeImport` (`:1456-1463`).
const SAVE_FIRST: &str =
    "Before exporting, save your language definition by clicking \"Save As...\" button";

/// The four tabs (`:1054-1057`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    Folder,
    Keywords,
    Comment,
    Operators,
}

const TABS: [(Tab, &str); 4] = [
    (Tab::Folder, "Folder & Default"),
    (Tab::Keywords, "Keywords Lists"),
    (Tab::Comment, "Comment & Number"),
    (Tab::Operators, "Operators & Delimiters"),
];

/// What a text field edits: the extension, one list as stored, or one field of the lists that
/// pack several (UDL-DLG-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Ext,
    List(usize),
    Comment(usize),
    Delimiter(usize),
}

/// A checkbox (`setPropertyByCheck`, `:114-122`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flag {
    IgnoreCase,
    FoldCompact,
    FoldComments,
    Prefix(usize),
}

/// A group of radio buttons and the value each sets (`CommentStyleDialog::run_dlgProc`,
/// `:465-500`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Radio {
    /// `_forcePureLC`: `PURE_LC_NONE`, `_BOL`, `_WSP` (`Parameters.h:79-81`).
    LineComment,
    /// `_decimalSeparator`: dot, comma, both.
    Decimal,
}

/// The name prompts (`StringDlg`, `:1298-1400`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Naming {
    Create,
    SaveAs,
    Rename,
}

struct Field {
    slot: Slot,
    label: String,
    editor: Entity<Editor>,
}

pub(crate) struct UdlDialog {
    focus: FocusHandle,
    /// The UDL files, the first always `userDefineLang.xml`, and which need writing.
    files: Vec<Loaded>,
    dirty: Vec<bool>,
    /// `_pCurrentUserLang`, the combo box's first entry.
    unnamed: UserLang,
    /// 0 is [`UNNAMED`], `n` the n-th loaded language.
    selected: usize,
    tab: Tab,
    fields: Vec<Field>,
    naming: Option<(Naming, Entity<Editor>)>,
    /// The Styler while it is open (UDL-DLG-6).
    styler: Option<styler::Styler>,
    message: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for UdlDialog {}

impl ModalView for UdlDialog {
    /// Notepad++ writes the files at exit (`writeNeed2SaveUDL`, `Notepad_plus.cpp:1170`); Tessera
    /// writes them when the dialog closes (UDL-DLG-5).
    fn on_before_dismiss(&mut self, _: &mut Window, cx: &mut Context<Self>) -> DismissDecision {
        // Closing the Styler puts its style back (`WM_CLOSE`, `UserDefineDialog.cpp:2101-2113`).
        self.styler_cancel(cx);
        self.flush(cx);
        DismissDecision::Dismiss(true)
    }
}

impl Focusable for UdlDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Opens the dialog on [`UNNAMED`] and the first tab (`WM_INITDIALOG`, `:1046-1080`).
pub(crate) fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    dialog::open(workspace, window, cx, UdlDialog::new);
}

/// The fields of each tab, in the order the resource lays them out.
fn layout() -> Vec<(Tab, Slot, String)> {
    let mut rows = vec![(Tab::Folder, Slot::Ext, "Ext.:".to_owned())];
    for (group, base) in [
        ("Folding in code 1 style", 10),
        ("Folding in code 2 style (separators needed)", 13),
        ("Folding in comment style", 16),
    ] {
        for (k, part) in ["Open:", "Middle:", "Close:"].into_iter().enumerate() {
            rows.push((Tab::Folder, Slot::List(base + k), format!("{group} {part}")));
        }
    }
    for (k, group) in ["1st", "2nd", "3rd", "4th", "5th", "6th", "7th", "8th"]
        .into_iter()
        .enumerate()
    {
        rows.push((Tab::Keywords, Slot::List(19 + k), format!("{group} group")));
    }
    for (k, label) in [
        "Comment line style Open:",
        "Comment line style Continue character:",
        "Comment line style Close:",
        "Comment style Open:",
        "Comment style Close:",
    ]
    .into_iter()
    .enumerate()
    {
        rows.push((Tab::Comment, Slot::Comment(k), label.to_owned()));
    }
    for (k, label) in [
        "Prefix 1:",
        "Prefix 2:",
        "Extras 1:",
        "Extras 2:",
        "Suffix 1:",
        "Suffix 2:",
        "Range:",
    ]
    .into_iter()
    .enumerate()
    {
        rows.push((Tab::Comment, Slot::List(1 + k), label.to_owned()));
    }
    rows.push((Tab::Operators, Slot::List(8), "Operators 1".to_owned()));
    rows.push((
        Tab::Operators,
        Slot::List(9),
        "Operators 2 (separators required)".to_owned(),
    ));
    for d in 0..8 {
        for (k, part) in ["Open:", "Escape:", "Close:"].into_iter().enumerate() {
            rows.push((
                Tab::Operators,
                Slot::Delimiter(3 * d + k),
                format!("Delimiter {} style {part}", d + 1),
            ));
        }
    }
    rows
}

fn tab_of(slot: Slot) -> Tab {
    match slot {
        Slot::Ext => Tab::Folder,
        Slot::List(19..=26) => Tab::Keywords,
        Slot::List(10..=18) => Tab::Folder,
        Slot::List(1..=7) | Slot::Comment(_) => Tab::Comment,
        _ => Tab::Operators,
    }
}

/// The text a field shows for `lang` (`updateDlg` of each tab, `:249-262`, `:418-437`,
/// `:616-651`, `:653-696`).
fn value(lang: &UserLang, slot: Slot) -> String {
    match slot {
        Slot::Ext => lang.ext.clone(),
        Slot::List(i) => lang.lists[i].clone(),
        Slot::Comment(i) => fields::field(&lang.lists[0], i),
        Slot::Delimiter(i) => fields::field(&lang.lists[27], i),
    }
}

impl UdlDialog {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut files = cx.global::<Themes>().files.udls.clone();
        if files.is_empty() {
            files.push(Loaded {
                rel: PathBuf::from(udls::DEFAULT_FILE),
                file: None,
            });
        }
        let unnamed = UserLang::new("new user define");
        let mut subscriptions = Vec::new();
        let mut built = Vec::new();
        for (_, slot, label) in layout() {
            let editor = if matches!(slot, Slot::List(19..=26)) {
                dialog::text_box(false, window, cx)
            } else {
                dialog::field("", window, cx)
            };
            editor.update(cx, |editor, cx| {
                editor.set_text(value(&unnamed, slot), window, cx)
            });
            subscriptions.push(cx.subscribe_in(
                &editor,
                window,
                move |this, _, event: &EditorEvent, _, cx| {
                    if matches!(event, EditorEvent::BufferEdited) {
                        this.edited(slot, cx);
                    }
                },
            ));
            built.push(Field {
                slot,
                label,
                editor,
            });
        }
        UdlDialog {
            focus: cx.focus_handle(),
            dirty: vec![false; files.len()],
            files,
            unnamed,
            selected: 0,
            tab: Tab::Folder,
            fields: built,
            naming: None,
            styler: None,
            message: None,
            _subscriptions: subscriptions,
        }
    }

    /// The loaded languages, in load order.
    pub(crate) fn names(&self) -> Vec<String> {
        udls::langs(&self.files)
            .into_iter()
            .map(|lang| lang.name)
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn selected(&self) -> usize {
        self.selected
    }

    #[cfg(test)]
    pub(crate) fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn editor(&self, slot: Slot) -> Option<Entity<Editor>> {
        self.fields
            .iter()
            .find(|field| field.slot == slot)
            .map(|field| field.editor.clone())
    }

    fn count(&self) -> usize {
        self.files
            .iter()
            .filter_map(|loaded| loaded.file.as_ref())
            .map(|file| file.langs.len())
            .sum()
    }

    /// The file and position of the `n`-th loaded language (0-based).
    fn locate(&self, mut n: usize) -> Option<(usize, usize)> {
        for (index, loaded) in self.files.iter().enumerate() {
            let Some(file) = &loaded.file else { continue };
            if n < file.langs.len() {
                return Some((index, n));
            }
            n -= file.langs.len();
        }
        None
    }

    fn lang(&self) -> &UserLang {
        match self.selected.checked_sub(1).and_then(|n| self.locate(n)) {
            Some((file, at)) => match &self.files[file].file {
                Some(udl) => &udl.langs[at],
                None => &self.unnamed,
            },
            None => &self.unnamed,
        }
    }

    /// The language shown, to change; its file then needs writing.
    fn lang_mut(&mut self) -> &mut UserLang {
        match self.selected.checked_sub(1).and_then(|n| self.locate(n)) {
            Some((file, at)) => {
                self.dirty[file] = true;
                match &mut self.files[file].file {
                    Some(udl) => &mut udl.langs[at],
                    None => &mut self.unnamed,
                }
            }
            None => &mut self.unnamed,
        }
    }

    /// `CBN_SELCHANGE` (`:1192-1198`): the fields show language `index` (0 is [`UNNAMED`]).
    pub(crate) fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = index.min(self.count());
        self.naming = None;
        self.show(window, cx);
    }

    pub(crate) fn select_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang().clone();
        for field in &self.fields {
            let text = value(&lang, field.slot);
            if field.editor.read(cx).text(cx) != text {
                field
                    .editor
                    .update(cx, |editor, cx| editor.set_text(text, window, cx));
            }
        }
        cx.notify();
    }

    /// `EN_CHANGE` (`:157-166`, `:1180-1187`): the field's text goes to the language, a packed
    /// list repacked from all its fields; a change re-highlights.
    fn edited(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let text = |slot: Slot, cx: &App| {
            self.fields
                .iter()
                .find(|field| field.slot == slot)
                .map(|field| field.editor.read(cx).text(cx))
                .unwrap_or_default()
        };
        let packed = |pick: fn(Slot) -> bool, cx: &App| {
            let texts: Vec<String> = self
                .fields
                .iter()
                .filter(|field| pick(field.slot))
                .map(|field| field.editor.read(cx).text(cx))
                .collect();
            fields::pack(&texts)
        };
        let (new, list) = match slot {
            Slot::Ext => (text(slot, cx).chars().take(EXT_LIMIT).collect(), None),
            Slot::List(i) => (text(slot, cx), Some(i)),
            Slot::Comment(_) => (packed(|slot| matches!(slot, Slot::Comment(_)), cx), Some(0)),
            Slot::Delimiter(_) => (
                packed(|slot| matches!(slot, Slot::Delimiter(_)), cx),
                Some(27),
            ),
        };
        let lang = self.lang();
        let old = match list {
            Some(i) => &lang.lists[i],
            None => &lang.ext,
        };
        if *old == new {
            return;
        }
        let lang = self.lang_mut();
        match list {
            Some(i) => lang.lists[i] = new,
            None => lang.ext = new,
        }
        self.changed(cx);
    }

    pub(crate) fn flag(&self, flag: Flag) -> bool {
        let lang = self.lang();
        match flag {
            Flag::IgnoreCase => lang.case_ignored,
            Flag::FoldCompact => lang.fold_compact,
            Flag::FoldComments => lang.allow_fold_of_comments,
            Flag::Prefix(k) => lang.prefix[k],
        }
    }

    pub(crate) fn toggle(&mut self, flag: Flag, cx: &mut Context<Self>) {
        let on = !self.flag(flag);
        let lang = self.lang_mut();
        match flag {
            Flag::IgnoreCase => lang.case_ignored = on,
            Flag::FoldCompact => lang.fold_compact = on,
            Flag::FoldComments => lang.allow_fold_of_comments = on,
            Flag::Prefix(k) => lang.prefix[k] = on,
        }
        self.changed(cx);
    }

    fn radio(&self, radio: Radio) -> i32 {
        match radio {
            Radio::LineComment => self.lang().force_pure_lc,
            Radio::Decimal => self.lang().decimal_separator,
        }
    }

    pub(crate) fn set_radio(&mut self, radio: Radio, value: i32, cx: &mut Context<Self>) {
        let lang = self.lang_mut();
        match radio {
            Radio::LineComment => lang.force_pure_lc = value,
            Radio::Decimal => lang.decimal_separator = value,
        }
        self.changed(cx);
    }

    /// Every editor paints again from the languages (`styleChange`); documents of a renamed or
    /// removed language take the new name.
    fn repaint(&mut self, renamed: Option<(&str, &str)>, cx: &mut Context<Self>) {
        crate::highlight::set_udls(udls::langs(&self.files), renamed, cx);
        cx.notify();
    }

    /// The language shown changed; the unnamed one paints no document.
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.selected > 0 {
            self.repaint(None, cx);
        }
        cx.notify();
    }

    /// Writes every changed file through the settings door (UDL-DLG-5).
    fn flush(&mut self, cx: &mut Context<Self>) {
        let mut failed = None;
        {
            let themes = cx.global::<Themes>();
            for (index, loaded) in self.files.iter().enumerate() {
                let Some(file) = loaded.file.as_ref().filter(|_| self.dirty[index]) else {
                    continue;
                };
                let written = match &themes.root {
                    Some(root) => root
                        .write(&loaded.rel, udl::write(file).as_bytes())
                        .map_err(|error| error.to_string()),
                    None => {
                        Err(crate::themes::Refusal::NoFolder(themes.folder.clone()).to_string())
                    }
                };
                match written {
                    Ok(()) => self.dirty[index] = false,
                    Err(error) => failed = Some(error),
                }
            }
        }
        if let Some(error) = failed {
            log::error!("{error}");
            self.message = Some(error.into());
        }
        cx.global_mut::<Themes>().files.udls = self.files.clone();
    }

    /// The name check of Create new, Save as and Rename (`isExistingUserLangName`,
    /// `Parameters.h:1563-1573`): an empty name or one any language has is taken.
    fn taken(&self, name: &str) -> bool {
        name.is_empty() || self.names().iter().any(|existing| existing == name)
    }

    /// Appends `langs` to `userDefineLang.xml`, where Notepad++ saves created and imported
    /// languages (`addUserLangToEnd`, `Parameters.cpp:5108-5124`; `writeDefaultUDL`,
    /// `:4619-4672`). A `userDefineLang.xml` that failed to load is not saved over.
    fn append(&mut self, langs: Vec<UserLang>) -> Result<usize, SharedString> {
        let path = self.files[0].rel.clone();
        let Some(file) = self.files[0].file.as_mut() else {
            return Err(format!(
                "“{}” failed to load, so it is not saved over.",
                path.display()
            )
            .into());
        };
        file.langs.extend(langs);
        self.dirty[0] = true;
        Ok(file.langs.len())
    }

    /// Create new... and Save as... (`IDC_ADDNEW_BUTTON`, `IDC_SAVEAS_BUTTON`, `:1353-1406`): a
    /// copy of [`UNNAMED`]'s language, or of the one shown, named `name`, selected. On
    /// [`UNNAMED`] Save as is Create new. An empty name does nothing.
    pub(crate) fn add(
        &mut self,
        name: &str,
        save_as: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name: String = name.chars().take(NAME_LIMIT).collect();
        if name.is_empty() {
            return;
        }
        if self.taken(&name) {
            self.message = Some(NAME_USED.into());
            cx.notify();
            return;
        }
        if self.count() >= MAX_USER_LANGS {
            return;
        }
        let mut lang = if save_as {
            self.lang().clone()
        } else {
            self.unnamed.clone()
        };
        lang.name = name;
        match self.append(vec![lang]) {
            Ok(at) => {
                self.message = None;
                self.flush(cx);
                self.select(at, window, cx);
                self.repaint(None, cx);
            }
            Err(error) => self.message = Some(error),
        }
        cx.notify();
    }

    /// Rename (`IDC_RENAME_BUTTON`, `:1298-1351`): the shown language takes `name`, and documents
    /// in it follow (`WM_RENAME_USERLANG`). Upstream returns before renaming when thirty
    /// languages are loaded (`:1328-1329`), and so does Tessera.
    pub(crate) fn rename(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected == 0 {
            return;
        }
        let name: String = name.chars().take(NAME_LIMIT).collect();
        if self.taken(&name) {
            self.message = Some(NAME_USED.into());
            cx.notify();
            return;
        }
        if self.count() >= MAX_USER_LANGS {
            return;
        }
        let old = std::mem::replace(&mut self.lang_mut().name, name.clone());
        self.message = None;
        self.flush(cx);
        self.repaint(Some((&old, &name)), cx);
        self.show(window, cx);
    }

    /// Remove (`IDC_REMOVELANG_BUTTON`, `:1261-1296`), once confirmed: the shown language goes,
    /// the one before it is selected, and documents in it lose it (`WM_REMOVE_USERLANG`). A
    /// file left with no language is written empty (UDL-DLG-5).
    pub(crate) fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((file, at)) = self.selected.checked_sub(1).and_then(|n| self.locate(n)) else {
            return;
        };
        let Some(udl) = self.files[file].file.as_mut() else {
            return;
        };
        let removed = udl.langs.remove(at);
        self.dirty[file] = true;
        self.message = None;
        self.flush(cx);
        self.repaint(Some((&removed.name, "")), cx);
        self.select(self.selected - 1, window, cx);
    }

    /// Import... (`IDC_IMPORT_BUTTON`, `:1408-1450`; `importUDLFromFile`,
    /// `Parameters.cpp:4414-4436`): the languages of the file at `path`, read through the
    /// settings door, are added to `userDefineLang.xml`; the selection stays.
    pub(crate) fn import(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let read = {
            let themes = cx.global::<Themes>();
            themes
                .root
                .as_ref()
                .and_then(|root| root.read_source(path, npp_core::api::MAX_FILE_BYTES).ok())
                .and_then(|source| udl::read(&source.bytes, self.count()))
        };
        let langs = read.map(|file| file.langs).unwrap_or_default();
        if langs.is_empty() {
            self.message = Some(IMPORT_FAILED.into());
            cx.notify();
            return;
        }
        let added = langs.len();
        match self.append(langs) {
            Ok(first_file) => {
                // The languages shown after `userDefineLang.xml`'s keep their selection.
                if self.selected > first_file - added {
                    self.selected += added;
                }
                self.message = Some(IMPORTED.into());
                self.flush(cx);
                self.repaint(None, cx);
                self.show(window, cx);
            }
            Err(error) => self.message = Some(error),
        }
        cx.notify();
    }

    /// Export... (`IDC_EXPORT_BUTTON`, `:1452-1496`; `exportUDLToFile`,
    /// `Parameters.cpp:4438-4452`): the shown language alone, in a new document, written through
    /// safe_save to the file the save panel chose (`approved`).
    pub(crate) fn export(
        &mut self,
        path: &Path,
        approved: Result<FileBinding, SaveError>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        if self.selected == 0 {
            self.message = Some(SAVE_FIRST.into());
            cx.notify();
            return Task::ready(());
        }
        let file = UdlFile {
            kept: UdlFile::new().kept,
            langs: vec![self.lang().clone()],
        };
        let writing = crate::fs::write_chosen(path, udl::write(&file).into_bytes(), approved, cx);
        cx.spawn(async move |this, cx| {
            let written = writing.await;
            this.update(cx, |this, cx| {
                this.message = Some(match written {
                    Ok(()) => EXPORTED.into(),
                    Err(error) => {
                        log::error!("{error:#}");
                        EXPORT_FAILED.into()
                    }
                });
                cx.notify();
            })
            .ok();
        })
    }

    fn start_naming(&mut self, naming: Naming, window: &mut Window, cx: &mut Context<Self>) {
        let naming = match naming {
            Naming::SaveAs if self.selected == 0 => Naming::Create,
            naming => naming,
        };
        let text = if naming == Naming::Rename {
            self.lang().name.clone()
        } else {
            String::new()
        };
        let field = dialog::field(&text, window, cx);
        window.focus(&field.focus_handle(cx), cx);
        self.naming = Some((naming, field));
        cx.notify();
    }

    fn confirm_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((naming, field)) = self.naming.take() else {
            return;
        };
        let name = dialog::text(&field, cx);
        match naming {
            Naming::Create => self.add(&name, false, window, cx),
            Naming::SaveAs => self.add(&name, true, window, cx),
            Naming::Rename => self.rename(&name, window, cx),
        }
    }

    fn ask_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // `UDLRemoveCurrentLang` (`UserDefineDialog.cpp:1263-1267`).
        let (title, text) = crate::localization::message(
            cx,
            "UDLRemoveCurrentLang",
            "Remove the current language",
            "Are you sure?",
            0,
            None,
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&text),
            &["Yes", "No"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |this, window, cx| this.remove(window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Import and Export start in the open and save folder (FILE-DIR-1,
    /// `UserDefineDialog.cpp:1410-1412`, `:1467-1470`).
    fn pick_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        };
        let paths = crate::commands::file::open_panel_on(window, None, options, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = paths
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| paths.into_iter().next())
            else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.import(&path, window, cx))
                .ok();
        })
        .detach();
    }

    fn pick_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected == 0 {
            self.message = Some(SAVE_FIRST.into());
            cx.notify();
            return;
        }
        let multi = window
            .root::<workspace::MultiWorkspace>()
            .flatten()
            .map(|multi| multi.downgrade());
        cx.spawn_in(window, async move |this, cx| {
            let Ok(chosen) = cx.update(|_, cx| {
                let folder = crate::commands::file::starting_folder_of(multi, cx);
                cx.prompt_for_new_path(&folder, None)
            }) else {
                return;
            };
            let Some(path) = chosen.await.ok().and_then(Result::ok).flatten() else {
                return;
            };
            cx.update(|_, cx| crate::commands::file::remember_folder(&path, cx))
                .ok();
            let approved = FileBinding::destination(&path);
            let Ok(task) = this.update(cx, |this, cx| this.export(&path, approved, cx)) else {
                return;
            };
            task.await;
        })
        .detach();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

impl Render for UdlDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        if let Some(styler) = self.styler_panel(cx) {
            return styler;
        }
        let named = self.selected > 0;
        let mut combo = h_flex().flex_wrap().gap_1().child(
            dialog::choice("udl-lang-0", UNNAMED, self.selected == 0).on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.select(0, window, cx)),
            ),
        );
        for (index, name) in self.names().into_iter().enumerate() {
            combo = combo.child(
                dialog::choice(
                    SharedString::from(format!("udl-lang-{}", index + 1)),
                    &name,
                    self.selected == index + 1,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select(index + 1, window, cx)
                })),
            );
        }
        let button = |id: &'static str, label: &'static str| Button::new(id, label);
        let actions = h_flex()
            .flex_wrap()
            .gap_1()
            .child(button("udl-create", "Create new...").on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| this.start_naming(Naming::Create, window, cx),
            )))
            .child(button("udl-save-as", "Save as...").on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| this.start_naming(Naming::SaveAs, window, cx),
            )))
            .when(named, |row| {
                row.child(button("udl-rename", "Rename").on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.start_naming(Naming::Rename, window, cx)
                    },
                )))
                .child(button("udl-remove", "Remove").on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.ask_remove(window, cx)),
                ))
            })
            .child(button("udl-import", "Import...").on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.pick_import(window, cx)),
            ))
            .child(button("udl-export", "Export...").on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.pick_export(window, cx)),
            ))
            .child(
                dialog::check(
                    "udl-ignore-case",
                    "Ignore case",
                    self.flag(Flag::IgnoreCase),
                )
                .on_click(
                    cx.listener(|this, _: &ToggleState, _, cx| this.toggle(Flag::IgnoreCase, cx)),
                ),
            )
            .when_some(
                self.fields
                    .iter()
                    .find(|field| field.slot == Slot::Ext)
                    .filter(|_| named),
                |row, field| {
                    row.child(Label::new(field.label.clone()))
                        .child(dialog::boxed(&field.editor, cx).w(rems(10.)))
                },
            );
        let naming = self.naming.as_ref().map(|(naming, field)| {
            let title = match naming {
                Naming::Create => "Create New Language...",
                Naming::SaveAs => "Save Current Language Name As...",
                Naming::Rename => "Rename Current Language Name",
            };
            v_flex()
                .gap_1()
                .child(Label::new(title))
                .child(dialog::row("Name", dialog::boxed(field, cx)))
                .child(
                    h_flex()
                        .gap_1()
                        .justify_end()
                        .child(button("udl-name-ok", "OK").on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| this.confirm_naming(window, cx),
                        )))
                        .child(button("udl-name-cancel", "Cancel").on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.naming = None;
                                cx.notify();
                            },
                        ))),
                )
        });
        let mut tabs = h_flex().gap_1();
        for (tab, label) in TABS {
            tabs = tabs.child(
                dialog::choice(
                    SharedString::from(format!("udl-tab-{label}")),
                    label,
                    self.tab == tab,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select_tab(tab, cx))),
            );
        }
        let mut body = v_flex().gap_1();
        for field in &self.fields {
            if field.slot == Slot::Ext || tab_of(field.slot) != self.tab {
                continue;
            }
            let boxed = if matches!(field.slot, Slot::List(19..=26)) {
                dialog::boxed(&field.editor, cx).h(rems(3.))
            } else {
                dialog::boxed(&field.editor, cx)
            };
            body = body.child(dialog::row(&field.label, boxed));
            if let Slot::List(k @ 19..=26) = field.slot {
                let flag = Flag::Prefix(k - 19);
                body = body.child(
                    dialog::check(
                        [
                            "udl-prefix-1",
                            "udl-prefix-2",
                            "udl-prefix-3",
                            "udl-prefix-4",
                            "udl-prefix-5",
                            "udl-prefix-6",
                            "udl-prefix-7",
                            "udl-prefix-8",
                        ][k - 19],
                        "Prefix mode",
                        self.flag(flag),
                    )
                    .on_click(
                        cx.listener(move |this, _: &ToggleState, _, cx| this.toggle(flag, cx)),
                    ),
                );
            }
        }
        match self.tab {
            Tab::Folder => {
                body = body.child(
                    dialog::check(
                        "udl-fold-compact",
                        "Fold compact (fold empty lines too)",
                        self.flag(Flag::FoldCompact),
                    )
                    .on_click(cx.listener(|this, _: &ToggleState, _, cx| {
                        this.toggle(Flag::FoldCompact, cx)
                    })),
                );
            }
            Tab::Comment => {
                body = body.child(
                    dialog::check(
                        "udl-fold-comments",
                        "Allow folding of comments",
                        self.flag(Flag::FoldComments),
                    )
                    .on_click(cx.listener(|this, _: &ToggleState, _, cx| {
                        this.toggle(Flag::FoldComments, cx)
                    })),
                );
                for (radio, title, choices) in [
                    (
                        Radio::LineComment,
                        "Line comment position",
                        [
                            "Allow anywhere",
                            "Force at beginning of line",
                            "Allow preceding whitespace",
                        ],
                    ),
                    (
                        Radio::Decimal,
                        "Decimal separator",
                        ["Dot", "Comma", "Both"],
                    ),
                ] {
                    let mut row = h_flex().gap_1().child(Label::new(title));
                    for (value, label) in (0..).zip(choices) {
                        row = row.child(
                            dialog::choice(
                                SharedString::from(format!("udl-{title}-{value}")),
                                label,
                                self.radio(radio) == value,
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| this.set_radio(radio, value, cx),
                            )),
                        );
                    }
                    body = body.child(row);
                }
            }
            Tab::Keywords | Tab::Operators => {}
        }
        body = body.child(self.styler_buttons(cx));
        v_flex()
            .key_context("UdlDialog")
            .track_focus(&self.focus)
            .w(rems(48.))
            .p_3()
            .gap_2()
            .elevation_3(cx)
            .child(Label::new("User Defined Language v2.1").size(LabelSize::Large))
            .child(dialog::row("User language:", combo))
            .child(actions)
            .children(naming)
            .child(tabs)
            .child(
                div()
                    .id("udl-tab")
                    .max_h(rems(28.))
                    .overflow_y_scroll()
                    .child(body),
            )
            .children(self.message.clone().map(Label::new))
            .child(
                h_flex().justify_end().child(
                    button("udl-close", "Close")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                ),
            )
            .on_action(cx.listener(|this, _: &menu::Cancel, _, cx| this.close(cx)))
            .into_any_element()
    }
}

mod styler;

#[cfg(test)]
mod tests;
