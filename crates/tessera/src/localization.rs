//! Localization (M7; chapter `docs/spec/13-a11y-l10n.md`, L10N-*): the user's `nativeLang.xml`,
//! read through the settings door at start-up (`Parameters.cpp:1622-1657`), relabels the menu bar
//! and the Preferences dialog. Preferences > General > Localization switches the language at
//! once, as Notepad++ does: it copies the chosen file over `nativeLang.xml` and reloads
//! (`preferenceDlg.cpp:919-945`, `Parameters.cpp:892-899`, `NppBigSwitch.cpp:1025-1039`).

use std::path::Path;

use gpui::App;
use npp_core::formats::{MAX_FILE_BYTES, native_lang::NativeLang};
use safe_save::settings::{self as door, Root};

use crate::themes::Themes;

/// The user's file in the settings folder (`Parameters.cpp:1628-1630`).
pub const NATIVE_LANG: &str = "nativeLang.xml";

#[path = "localization_files.rs"]
mod localization_files;

/// The localization folder Tessera ships, Notepad++'s `localization\` (`Notepad_plus_Window.cpp:
/// 220-227`): its 95 files, by name, in file-name order (L10N-SHIP-1).
pub const SHIPPED: &[(&str, &[u8])] = localization_files::FILES;

/// The shipped file named `name`.
pub fn shipped(name: &str) -> Option<&'static [u8]> {
    SHIPPED
        .iter()
        .find(|(file, _)| *file == name)
        .map(|(_, bytes)| *bytes)
}

pub struct Localization {
    english: NativeLang,
    current: Option<NativeLang>,
}

impl gpui::Global for Localization {}

impl Localization {
    /// Reads `nativeLang.xml` through `root`. A missing, refused or broken file gives English
    /// with no notice, as Notepad++ falls back to its resources (`Parameters.cpp:1651-1657`).
    pub fn load(root: Option<&Root>) -> Localization {
        let current = root
            .and_then(|root| root.read(Path::new(NATIVE_LANG), MAX_FILE_BYTES).ok())
            .and_then(|bytes| NativeLang::parse(&bytes).ok());
        Localization {
            english: shipped("english.xml")
                .and_then(|bytes| NativeLang::parse(bytes).ok())
                .unwrap_or_default(),
            current,
        }
    }

    /// `-L<code>`'s file for the run (`Parameters.cpp:1635-1641`): the shipped `file` in place of
    /// `nativeLang.xml`, which stays as it is; one that does not parse is English.
    pub fn starting_with(file: &str) -> Localization {
        Localization {
            current: shipped(file).and_then(|bytes| NativeLang::parse(bytes).ok()),
            ..Localization::load(None)
        }
    }

    /// The file the menus are relabeled with: none for English (`localization.cpp:173-176`).
    pub fn translation(&self) -> Option<&NativeLang> {
        self.current.as_ref().filter(|lang| !lang.is_english())
    }

    /// The dialog strings: the translation's, else English's.
    pub fn strings(&self) -> &NativeLang {
        self.translation().unwrap_or(&self.english)
    }

    /// The Localization list's selection: English unless a listed file is loaded
    /// (`preferenceDlg.cpp:791-800`).
    pub fn language(&self) -> &'static str {
        self.translation()
            .and_then(NativeLang::language)
            .unwrap_or("English")
    }
}

/// The active nativeLang file's default for newly opened documents.
pub(crate) fn default_document_rtl(cx: &App) -> bool {
    cx.try_global::<Localization>()
        .and_then(|localization| localization.current.as_ref())
        .is_some_and(|lang| lang.edit_zone_rtl)
}

/// A message box's title and text as `NativeLangSpeaker::messageBox` shows it
/// (`localization.cpp:1493-1523`, L10N-MSG-1): the translation's `<MessageBox><key>` when it has
/// both a title and a message (`getMsgBoxLang`, `:1313-1338`), else the English defaults;
/// `$INT_REPLACE$` and `$STR_REPLACE$` filled in; an empty or `0` title is `common-error`'s;
/// "Notepad++" reads "Tessera" and Windows line breaks are new lines. Every prompt with a Notepad++
/// message box calls it, and `PROMPTS` lists them.
pub fn message(
    cx: &App,
    key: &str,
    title: &str,
    text: &str,
    int_info: i64,
    str_info: Option<&str>,
) -> (String, String) {
    let translation = cx
        .try_global::<Localization>()
        .and_then(Localization::translation);
    let (mut title, mut text) = translation
        .and_then(|lang| lang.message(key))
        .filter(|(title, text)| !title.is_empty() && !text.is_empty())
        .map_or_else(
            || (title.to_owned(), text.to_owned()),
            |(title, text)| (title.to_owned(), text.to_owned()),
        );
    for part in [&mut title, &mut text] {
        *part = part.replace("$INT_REPLACE$", &int_info.to_string());
        if let Some(info) = str_info {
            *part = part.replace("$STR_REPLACE$", info);
        }
    }
    if title.is_empty() || title == "0" {
        title = translation
            .and_then(|lang| lang.misc("common-error"))
            .unwrap_or("Error")
            .to_owned();
    }
    let tidy =
        |part: &str| crate::menus::rename_app(&part.replace("\r\n", "\n").replace('\r', "\n"));
    (tidy(&title), tidy(&text))
}

/// `doSaveOrNot`'s question about `name` and its buttons (L10N-MSG-2): Yes, No and Cancel, then
/// Yes to all and No to all when `multi`. The text is the translation's `<Dialog><DoSaveOrNot>`
/// `IDC_DOSAVEORNOTTEXT` item, else English's (`getDoSaveOrNotStrings`,
/// `localization.cpp:1191-1226`, `Notepad_plus.cpp:2606-2619`; `DoSaveOrNotBox::changeLang`,
/// `AboutDlg.cpp:867-886`), with `$STR_REPLACE$` filled in. The buttons are the box's items
/// (`IDYES`, `IDNO`, `IDCANCEL`, `IDRETRY`, `IDIGNORE`, set by `changeDlgLang`), each else English's;
/// Notepad++'s one-document question is a Windows message box with the system's buttons, which
/// macOS does not have, so it takes the box's names too.
pub fn save_question(cx: &App, name: &str, multi: bool) -> (String, Vec<String>) {
    /// `IDC_DOSAVEORNOTTEXT` (`resource.h:562`).
    const TEXT: u32 = 1761;
    const BUTTONS: [(u32, &str); 5] = [
        (6, "Yes"),
        (7, "No"),
        (2, "Cancel"),
        (4, "Yes to all"),
        (5, "No to all"),
    ];
    let dialog = cx
        .try_global::<Localization>()
        .and_then(Localization::translation)
        .and_then(|lang| lang.dialog("DoSaveOrNot"));
    let item = |id: u32| {
        dialog
            .and_then(|page| page.items.iter().find(|(item, _)| *item == id))
            .map(|(_, name)| name.as_str())
            .filter(|name| !name.is_empty())
    };
    // The one-document question (`getDoSaveOrNotStrings`) wants the box's title too.
    let titled = dialog.is_some_and(|page| page.title.as_deref().is_some_and(|t| !t.is_empty()));
    let text = crate::menus::rename_app(
        item(TEXT)
            .filter(|_| multi || titled)
            .unwrap_or("Save file \"$STR_REPLACE$\" ?"),
    )
    .replace("$STR_REPLACE$", name);
    let labels = BUTTONS
        .iter()
        .take(if multi { 5 } else { 3 })
        .map(|&(id, english)| {
            item(id).map_or_else(|| english.to_owned(), npp_core::formats::native_lang::plain)
        })
        .collect();
    (text, labels)
}

/// Where a prompt's text comes from (L10N-MSG-1).
#[cfg(test)]
enum Source {
    /// nativeLang `<MessageBox>` entries, through [`message`].
    MessageBox(&'static [&'static str]),
    /// No `<MessageBox>` entry: why.
    Own(&'static str),
    /// A `<Dialog>` box, through its own reader ([`save_question`], L10N-MSG-2).
    Dialog(&'static [&'static str]),
}

/// Every `window.prompt` of Tessera, by file, with its nativeLang keys or why it has none
/// (L10N-MSG-1). The table test counts the prompts in each file against it.
#[cfg(test)]
const PROMPTS: &[(&str, &str, Source)] = {
    use Source::{Dialog as D, MessageBox as M, Own};
    &[
        (
            "chars_in_range.rs",
            "Find Characters in Range: a bad range",
            M(&["FindCharRangeValueError"]),
        ),
        (
            "commands/close.rs",
            "Close All: save each unsaved document?",
            D(&["DoSaveOrNot"]),
        ),
        (
            "commands/close.rs",
            "Quit in snapshot mode: a document without a trusted backup",
            M(&["NoBackupDoSaveFile"]),
        ),
        (
            "commands/close.rs",
            "Close: discarded-untitled recovery could not be saved",
            Own("Tessera's local recovery feature (MAC-RESCUE-1)"),
        ),
        (
            "commands/column.rs",
            "Column Editor: the insert refused",
            Own("Tessera's refusal (a read-only document); Notepad++ inserts without asking"),
        ),
        (
            "commands/edit.rs",
            "Sort numerically: a line that is not a number",
            M(&["SortingError"]),
        ),
        (
            "commands/edit.rs",
            "Sort in locale order: several selections",
            M(&["SortLocaleMultiple"]),
        ),
        ("commands/edit.rs", "Column Mode Tip", M(&["ColumnModeTip"])),
        (
            "commands/edit.rs",
            "Open selected path: none there",
            M(&["FilePathNotFoundWarning"]),
        ),
        (
            "commands/file.rs",
            "Reload from Disk with changes",
            M(&["DocReloadWarning"]),
        ),
        (
            "commands/file.rs",
            "Move to Recycle Bin: the question",
            M(&["DoDeleteOrNot"]),
        ),
        (
            "commands/file.rs",
            "Move to Recycle Bin: the failure",
            M(&["DeleteFileFailed"]),
        ),
        (
            "commands/file.rs",
            "Read-only attribute: the failure",
            M(&["NoAdminRight2ChangeReadOnlyFileAttribute"]),
        ),
        (
            "commands/file.rs",
            "Rename: the failure",
            Own(
                "fileRename shows no message when the move fails (NppIO.cpp:2097-2268); Tessera names the system's reason",
            ),
        ),
        (
            "commands/file.rs",
            "Load Session: the failure",
            M(&["SessionFileInvalidError"]),
        ),
        (
            "commands/file.rs",
            "Rename an untitled tab: refused",
            M(&[
                "RenameTabTemporaryNameIsEmpty",
                "RenameTabTemporaryNameAlreadyInUse",
            ]),
        ),
        (
            "commands/file.rs",
            "Save Session: Folder as Workspace too",
            Own(
                "a checkbox on Notepad++'s save dialog (FAW-SESSION-1); GPUI's save panel takes no extra control",
            ),
        ),
        (
            "commands/help.rs",
            "Command Line Arguments",
            Own("a dialog in Notepad++ (Notepad_plus.rc:1436-1444)"),
        ),
        (
            "commands/help.rs",
            "Debug Info",
            Own("a dialog in Notepad++ (Notepad_plus.rc:1425-1434)"),
        ),
        (
            "commands/launch_flags.rs",
            "-loadingTime",
            Own("fixed English text in Notepad++ (Notepad_plus_Window.cpp:419-429)"),
        ),
        (
            "commands/macros.rs",
            "Playback refused",
            Own("Tessera's refusal of a step it cannot play"),
        ),
        (
            "commands/monitoring.rs",
            "Monitoring: a missing or unsaved file",
            M(&["DocNoExistToMonitor", "DocTooDirtyToMonitor"]),
        ),
        (
            "commands/run.rs",
            "View Current File in: no browser",
            M(&["ViewInBrowser"]),
        ),
        (
            "commands/run.rs",
            "Run: a Windows-only program",
            Own(
                "Notepad++'s ShellExecute failure box is English only (RunDlg.cpp:244-257); Tessera's says the program is Windows-only",
            ),
        ),
        (
            "commands/settings.rs",
            "Edit Popup ContextMenu",
            M(&["ContextMenuXmlEditWarning"]),
        ),
        (
            "commands/view.rs",
            "Summary",
            Own("a plain message box titled by MiscStrings `summary` (NppCommands.cpp:2901)"),
        ),
        (
            "configurator.rs",
            "Style Configurator: the save failure",
            Own("Tessera's settings door refusal; Notepad++ shows none"),
        ),
        (
            "configurator/theme_picker.rs",
            "Style Configurator: the theme switch with edits",
            M(&["SwitchUnsavedThemeWarning"]),
        ),
        (
            "configurator/theme_picker.rs",
            "Style Configurator: the theme load or save failure",
            Own("Tessera's settings door refusal to load or save the selected theme"),
        ),
        (
            "documents/external_change.rs",
            "VIEW-EXT-1: the file changed on disk",
            M(&["DoReloadOrNot", "DoReloadOrNotAndLooseChange"]),
        ),
        (
            "documents/external_change.rs",
            "VIEW-EXT-1: the file is gone",
            M(&["DoCloseOrNot"]),
        ),
        (
            "documents/save_revision.rs",
            "MAC-SAVE-2: a disk revision changed before Save",
            Own("Tessera's save-time confirmation follows the bound revision"),
        ),
        (
            "command_line.rs",
            "CLI-APP-1: a folder or wildcard argument matches more than 200 files",
            M(&["NbFileToOpenImportantWarning"]),
        ),
        (
            "documents/missing.rs",
            "VIEW-OPEN-1.2: create a file that does not exist?",
            M(&["CreateNewFileOrNot"]),
        ),
        (
            "documents/missing.rs",
            "VIEW-OPEN-1.2: its folder is missing, or the create failed",
            M(&["OpenFileNoFolderError", "CreateNewFileError"]),
        ),
        (
            "fs.rs",
            "FILE-BACKUP-1: the copy before a Save failed",
            M(&["FileBackupFailed"]),
        ),
        (
            "documents/large_file.rs",
            "Large-file mode: a file past 2 GB",
            M(&["WantToOpenHugeFile"]),
        ),
        (
            "lifecycle.rs",
            "Session placeholders for missing files",
            M(&[
                "FileInaccessibleUserSession",
                "FileInaccessibleDefaultSessionXml",
            ]),
        ),
        (
            "documents.rs",
            "Encoding change: save first, lose undo",
            M(&["SaveCurrentModifWarning", "LoseUndoAbilityWarning"]),
        ),
        (
            "documents.rs",
            "Save As or Save a Copy As onto an open document",
            M(&["FileAlreadyOpenedInNpp"]),
        ),
        (
            "documents.rs",
            "Save of a read-only document",
            M(&["ReadOnlyFileCannotBeSaved"]),
        ),
        (
            "documents.rs",
            "Save that loses characters",
            Own(
                "Tessera's question for text the code page cannot hold (ADR 0006); Notepad++ saves without asking",
            ),
        ),
        (
            "rescue.rs",
            "Rescued Documents: the rescue folder is unavailable",
            Own("Tessera's local recovery feature (MAC-RESCUE-1)"),
        ),
        (
            "find_window.rs",
            "Regex backward search refused",
            M(&["FindRegexBackwardDisabled"]),
        ),
        (
            "find_window.rs",
            "Replace in Files: confirm",
            Own(
                "MiscStrings `replace-in-files-confirm-*`, not a MessageBox entry (FindReplaceDlg.cpp:5647-5655)",
            ),
        ),
        (
            "find_window.rs",
            "Replace All in all opened documents: confirm",
            Own(
                "MiscStrings `replace-in-open-docs-confirm-*`, not a MessageBox entry (FindReplaceDlg.cpp:5680-5681)",
            ),
        ),
        (
            "links.rs",
            "A link Tessera refuses",
            Own(
                "Notepad++ opens every link with ShellExecute (NppNotification.cpp:376-430); Tessera refuses a folder, an application or a program (CFG-DEV-8)",
            ),
        ),
        (
            "links.rs",
            "A link outside the web, file transfer and mail",
            Own(
                "Notepad++ opens it unasked (NppNotification.cpp:376-430); Tessera asks first (CFG-DEV-8)",
            ),
        ),
        (
            "install_cli.rs",
            "Install Command Line Tool: replace what is at the place",
            Own("MAC-CLI-1, a Tessera-only command with no Notepad++ counterpart"),
        ),
        (
            "install_cli.rs",
            "Install Command Line Tool: the result or the error",
            Own("MAC-CLI-1, a Tessera-only command with no Notepad++ counterpart"),
        ),
        (
            "lifecycle.rs",
            "Launch: reopen the last session's documents",
            Own("MAC-LAUNCH-1, a Tessera-only question with no Notepad++ counterpart"),
        ),
        (
            "main.rs",
            "About",
            Own("the About dialog in Notepad++ (IDD_ABOUTBOX)"),
        ),
        (
            "main.rs",
            "Invalid directory",
            Own(
                "not translatable in Notepad++: it shows before nativeLang.xml is read, from the settings folder it is choosing (Parameters.cpp:1412-1413)",
            ),
        ),
        (
            "menus.rs",
            "Save All: the question first",
            Own(
                "Notepad++'s DoSaveAllBox dialog (IDD_SAVEALL, Notepad_plus.cpp:2630-2650), not a MessageBox",
            ),
        ),
        (
            "menus.rs",
            "Quit: a save refused",
            Own(
                "the refused save's own reason (K1-K10); Notepad++'s FileLockedWarning names another cause",
            ),
        ),
        (
            "panels/folder_workspace.rs",
            "Folder as Workspace: a sub-folder is a root",
            M(&["FolderAsWorspaceSubfolderExists"]),
        ),
        (
            "panels/folder_workspace.rs",
            "Folder as Workspace: files and folders dropped together",
            M(&["DroppingFolderAsProjectModeWarning"]),
        ),
        (
            "panels/project.rs",
            "Remove from project",
            M(&[
                "ProjectPanelRemoveFileFromProject",
                "ProjectPanelRemoveFolderFromProject",
            ]),
        ),
        (
            "panels/project.rs",
            "Open, New or Reload Workspace with edits; Reload with no file",
            M(&[
                "ProjectPanelOpenDoSaveDirtyWsOrNot",
                "ProjectPanelNewDoSaveDirtyWsOrNot",
                "ProjectPanelReloadDirty",
                "ProjectPanelReloadError",
            ]),
        ),
        (
            "panels/project.rs",
            "Hiding a workspace with edits",
            M(&["ProjectPanelChanged"]),
        ),
        (
            "panels/project.rs",
            "Open Workspace: not a workspace",
            M(&["ProjectPanelOpenFailed"]),
        ),
        (
            "panels/project.rs",
            "Save Workspace: the failure",
            M(&["ProjectPanelSaveError"]),
        ),
        (
            "plugins.rs",
            "A plugin stopped",
            Own(
                "Tessera's out-of-process plugin host (ADR 0020); Notepad++ loads plugins in process",
            ),
        ),
        (
            "plugins.rs",
            "A plugin's own message",
            Own("the plugin's text, as a plugin's MessageBox shows it"),
        ),
        (
            "plugins.rs",
            "A plugin asks to open a file",
            Own("Tessera's per-path consent (ADR 0020); Notepad++ plugins open files unasked"),
        ),
        (
            "plugins.rs",
            "A plugin command failed",
            Own("Tessera's plugin host reports the plugin's error; Notepad++ has none"),
        ),
        (
            "plugins.rs",
            "Import plugin(s): what was imported and refused",
            Own(
                "Notepad++'s NeedToRestartToLoadPlugins asks for a restart (NppCommands.cpp:3436-3445); an imported Tessera plugin needs none, only enabling in Plugins Admin, and each refused folder is named",
            ),
        ),
        (
            "plugins.rs",
            "Plugins Admin: remove a plugin",
            Own(
                "Tessera moves the plugin to the Trash at once; Notepad++'s Plugins Admin removes it on the next start",
            ),
        ),
        (
            "shortcut_mapper.rs",
            "Shortcut Mapper: delete",
            M(&["SCMapperDoDeleteOrNot"]),
        ),
        (
            "themes.rs",
            "Settings files refused at start-up",
            Own("Tessera's notice (CFG-DEV-3); Notepad++ says nothing"),
        ),
        (
            "themes.rs",
            "Import Style Themes: files refused",
            Own("Tessera's refusal; Notepad++ copies without checking"),
        ),
        (
            "udl_dialog.rs",
            "Define your language: remove",
            M(&["UDLRemoveCurrentLang"]),
        ),
        (
            "user_shortcuts.rs",
            "shortcuts.xml: the write refused",
            Own(
                "the settings door's refusal; Notepad++ writes shortcuts.xml at exit and shows no failure",
            ),
        ),
        (
            "user_shortcuts.rs",
            "shortcuts.xml: not trusted",
            M(&["ShortcutsXmlHMACMissing", "ShortcutsXmlTampered"]),
        ),
        (
            "user_shortcuts.rs",
            "shortcuts.xml: not signed",
            Own("Notepad++'s key, the MachineGuid, is never refused"),
        ),
        (
            "user_shortcuts.rs",
            "Validate shortcuts.xml: unreadable",
            Own(
                "Notepad++ validates the file it has loaded and has no failure to report; Tessera rereads it",
            ),
        ),
    ]
};

/// The languages of [`SHIPPED`], as the Localization list names them.
pub fn languages() -> impl Iterator<Item = &'static str> {
    SHIPPED
        .iter()
        .filter_map(|(file, _)| npp_core::formats::native_lang::language_of(file))
}

/// Loads the user's localization from the themes' settings folder.
pub fn init(cx: &mut App) {
    let start_with = crate::commands::launch_flags::flags(cx).and_then(|line| line.localization);
    let localization = match start_with {
        Some(file) => Localization::starting_with(file),
        None => Localization::load(cx.global::<Themes>().root.as_ref()),
    };
    cx.set_global(localization);
}

/// Switches to `language`: its shipped file is written over `nativeLang.xml` through the door
/// and applied at once. Returns false for a language Tessera does not ship. With no settings
/// folder the switch lasts until quit.
pub fn switch(language: &str, cx: &mut App) -> door::Result<bool> {
    let Some((_, bytes)) = SHIPPED
        .iter()
        .find(|(file, _)| npp_core::formats::native_lang::language_of(file) == Some(language))
    else {
        return Ok(false);
    };
    if let Some(root) = &cx.global::<Themes>().root {
        root.write(Path::new(NATIVE_LANG), bytes)?;
    }
    cx.global_mut::<Localization>().current = NativeLang::parse(bytes).ok();
    crate::menus::refresh(cx);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_root() -> (tempfile::TempDir, Root) {
        let folder = tempfile::tempdir().expect("folder");
        let root = Root::open(&folder.path().canonicalize().expect("real")).expect("root");
        (folder, root)
    }

    /// `-L` (`winmain.cpp:275-282`, `Parameters.cpp:1635-1641`): the shipped file the code names,
    /// whatever `nativeLang.xml` says; English's is English.
    #[test]
    fn a_localization_flag_starts_with_the_shipped_file() {
        let file = npp_core::command_line::localization_file("fr_CA").expect("a file");
        assert_eq!(
            Some(Localization::starting_with(file).language()),
            npp_core::formats::native_lang::language_of("french.xml")
        );
        let file = npp_core::command_line::localization_file("en").expect("a file");
        assert_eq!(Localization::starting_with(file).language(), "English");
        assert_eq!(
            Localization::starting_with("nowhere.xml").language(),
            "English"
        );
    }

    /// L10N-LOAD-1: no file, a broken file or the English file is English; a translation is
    /// read through the door.
    #[test]
    fn native_lang_is_read_through_the_door() {
        let (_folder, root) = settings_root();
        assert_eq!(Localization::load(Some(&root)).language(), "English");
        assert!(Localization::load(None).translation().is_none());
        root.write(Path::new(NATIVE_LANG), b"<NotepadPlus><Native")
            .expect("write");
        assert_eq!(Localization::load(Some(&root)).language(), "English");
        root.write(
            Path::new(NATIVE_LANG),
            shipped("english.xml").expect("english"),
        )
        .expect("write");
        let english = Localization::load(Some(&root));
        assert!(english.translation().is_none(), "English is not applied");
        assert_eq!(english.strings().preference_title(), Some("Preferences"));
        root.write(
            Path::new(NATIVE_LANG),
            shipped("french.xml").expect("french"),
        )
        .expect("write");
        let french = Localization::load(Some(&root));
        assert_eq!(french.language(), "Français");
        assert_ne!(french.strings().preference_title(), Some("Preferences"));
    }

    /// L10N-SHIP-1: the Localization list names every shipped file, in file-name order, as
    /// Notepad++ lists its `localization\` folder (`Notepad_plus_Window.cpp:220-227`).
    #[test]
    fn shipped_languages_are_listed() {
        let listed: Vec<_> = languages().collect();
        assert_eq!(listed.len(), 95);
        assert_eq!(
            listed.len(),
            npp_core::formats::native_lang::LOCALIZATIONS.len()
        );
        for language in ["English", "Français", "Português (Brasil)", "日本語"] {
            assert!(listed.contains(&language), "{language} is listed");
        }
    }

    /// L10N-SHIP-1: the shipped list is the folder's files, so a file added there is shipped.
    #[test]
    fn the_shipped_list_is_the_folder() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("localization");
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .expect("folder")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        let shipped: Vec<&str> = SHIPPED.iter().map(|(name, _)| *name).collect();
        assert_eq!(shipped, names);
    }

    /// L10N-SHIP-1: every shipped file parses, is the language its name says, and relabels the
    /// menu bar: each top-level menu takes the file's name for it (L10N-MENU-1).
    #[test]
    fn every_shipped_file_parses_and_relabels_the_menus() {
        let state = crate::menus::MenuState::default();
        let english: Vec<String> = crate::menus::app_menus(&state, None)
            .iter()
            .map(|menu| menu.name.to_string())
            .collect();
        for (file, bytes) in SHIPPED {
            let lang = NativeLang::parse(bytes).unwrap_or_else(|error| panic!("{file}: {error}"));
            assert!(
                npp_core::formats::native_lang::language_of(file).is_some(),
                "{file} is listed"
            );
            // v8.9.9's azerbaijani.xml names itself `azerbaijan.xml`, a name the list does not
            // know: loaded, it selects English there, in Notepad++ too.
            if *file != "azerbaijani.xml" {
                assert_eq!(
                    lang.language(),
                    npp_core::formats::native_lang::language_of(file),
                    "{file}"
                );
            }
            let names: Vec<String> = crate::menus::app_menus(&state, Some(&lang))
                .iter()
                .map(|menu| menu.name.to_string())
                .collect();
            assert_eq!(names.len(), english.len(), "{file}");
            for menu_id in ["file", "edit", "search", "view", "settings"] {
                let expected = lang.entry(menu_id).map(|name| {
                    crate::menus::rename_app(&npp_core::formats::native_lang::plain(name))
                });
                if let Some(expected) = expected {
                    assert!(names.contains(&expected), "{file}: {expected} in {names:?}");
                }
            }
            if !lang.is_english() && file.contains("french") {
                assert_ne!(names, english, "{file} relabels");
            }
        }
    }
}

#[cfg(test)]
mod message_tests {
    use super::*;

    /// L10N-MSG-1's table: every `window.prompt` in Tessera's source is a row of [`PROMPTS`],
    /// file by file, and a row's keys are `<MessageBox>` entries of the shipped english.xml that
    /// its file passes to [`message`].
    #[test]
    fn every_prompt_names_its_message_box() {
        let english = NativeLang::parse(shipped("english.xml").expect("english")).expect("english");
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        let mut folders = vec![src.clone()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("src") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    files.push(path);
                }
            }
        }
        for path in files {
            let name = path
                .strip_prefix(&src)
                .expect("under src")
                .to_string_lossy()
                .into_owned();
            let text = std::fs::read_to_string(&path).expect("source");
            let prompts = text.matches(&["window", ".prompt("].concat()).count();
            let rows: Vec<_> = PROMPTS.iter().filter(|(file, ..)| *file == name).collect();
            assert_eq!(prompts, rows.len(), "{name}: prompts and PROMPTS rows");
            for (_, what, source) in rows {
                match source {
                    Source::MessageBox(keys) => {
                        for key in *keys {
                            assert!(
                                english.message(key).is_some(),
                                "{key} ({what}) in english.xml"
                            );
                            assert!(text.contains(&format!("\"{key}\"")), "{name} passes {key}");
                        }
                    }
                    Source::Dialog(keys) => {
                        for key in *keys {
                            assert!(
                                english.dialog(key).is_some(),
                                "{key} ({what}) in english.xml"
                            );
                        }
                    }
                    Source::Own(why) => assert!(!why.is_empty(), "{what}: why it has no key"),
                }
            }
        }
    }

    /// L10N-MSG-1: a message box takes the translation's title and text, else English's, with
    /// `$STR_REPLACE$` filled in and an empty title read as `common-error`'s.
    #[gpui::test]
    fn message_boxes_take_the_translation(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let english = message(cx, "ContextMenuXmlEditWarning", "T", "M", 0, None);
            assert_eq!(english, ("T".to_owned(), "M".to_owned()), "no localization");
            cx.set_global(Localization {
                english: NativeLang::parse(shipped("english.xml").expect("english"))
                    .expect("english"),
                current: NativeLang::parse(shipped("french.xml").expect("french")).ok(),
            });
            let (title, _) = message(cx, "ContextMenuXmlEditWarning", "T", "M", 0, None);
            assert_eq!(title, "Édition du Menu Contextuel");
            let missing = message(cx, "NoSuchBox", "", "$STR_REPLACE$ x", 0, Some("a"));
            assert_eq!(missing, ("Erreur".to_owned(), "a x".to_owned()));
        });
    }

    /// L10N-MSG-2: the save question takes the translation's `<Dialog><DoSaveOrNot>`, its text
    /// (`IDC_DOSAVEORNOTTEXT`) and its buttons (`Notepad_plus.cpp:2606-2628`,
    /// `getDoSaveOrNotStrings`, `localization.cpp:1191-1226`; `DoSaveOrNotBox::changeLang`,
    /// `AboutDlg.cpp:867-886`), else English's defaults.
    #[gpui::test]
    fn the_save_question_takes_the_translation(cx: &mut gpui::TestAppContext) {
        let strings = |labels: &[&str]| labels.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        cx.update(|cx| {
            assert_eq!(
                save_question(cx, "/a.txt", false),
                (
                    "Save file \"/a.txt\" ?".to_owned(),
                    strings(&["Yes", "No", "Cancel"])
                ),
                "no localization"
            );
            cx.set_global(Localization {
                english: NativeLang::parse(shipped("english.xml").expect("english"))
                    .expect("english"),
                current: NativeLang::parse(shipped("french.xml").expect("french")).ok(),
            });
            assert_eq!(
                save_question(cx, "/a.txt", false),
                (
                    "Sauvegarder le fichier « /a.txt » ?".to_owned(),
                    strings(&["Oui", "Non", "Annuler"])
                )
            );
            assert_eq!(
                save_question(cx, "/a.txt", true).1,
                strings(&["Oui", "Non", "Annuler", "Oui pour tout", "Non pour tout"])
            );
            // A file whose box has no text keeps the English question.
            cx.set_global(Localization {
                english: NativeLang::default(),
                current: NativeLang::parse(
                    b"<NotepadPlus><Native-Langue filename=\"x.xml\"><Dialog>\
                      <DoSaveOrNot title=\"T\"><Item id=\"6\" name=\"&amp;Ja\"/></DoSaveOrNot>\
                      </Dialog></Native-Langue></NotepadPlus>",
                )
                .ok(),
            });
            assert_eq!(
                save_question(cx, "/a.txt", false),
                (
                    "Save file \"/a.txt\" ?".to_owned(),
                    strings(&["Ja", "No", "Cancel"])
                )
            );
        });
    }
}
