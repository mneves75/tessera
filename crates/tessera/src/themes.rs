//! The user's styles and themes (M4 ticket 5; chapter `docs/spec/02-formats/stylers.md`,
//! STYLE-USER-1, STYLE-GLOBAL-4, STYLE-THEME-1..3): the styles files read from Tessera's settings
//! folder, the Zed theme built from their global styles (ADR 0017), and the theme import.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use gpui::{App, BorrowAppContext as _, FontStyle, FontWeight, Hsla, SharedString, TaskExt as _};
use npp_core::{
    formats::{
        FormatError, MAX_FILE_BYTES,
        langs::{LangType, Langs},
        stylers::{Colour, Stylers, StylersFile},
    },
    lexer_setup,
    theme::{
        Appearance, Choice, FontFace, ResolvedFont, core_text_weight_to_css, find_face,
        global_colours, resolve_font as resolve_catalog_font, style_name_weight,
    },
    view_style::{STYLE_DEFAULT, ViewStyles},
};
use safe_save::settings::{self as door, Root};
use settings::Settings as _;

use crate::highlight::Defaults;

/// Why an imported file or a save was refused (STYLE-THEME-3, STYLE-CONF-6).
#[derive(Debug)]
pub enum Refusal {
    /// The settings door refused it: a link, no regular file, too large, or a failed call.
    Settings(door::Error),
    /// It is not a styles file `StylersFile::parse` accepts: blank or malformed.
    Format(FormatError),
    /// Its extension is not `.xml`, so start-up would not list it.
    NotXml,
    /// The settings folder could not be opened at start-up.
    NoFolder(PathBuf),
}

impl std::error::Error for Refusal {}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Settings(error) => write!(f, "{error}"),
            Refusal::Format(error) => write!(f, "not a styles file: {error}"),
            Refusal::NotXml => write!(f, "not an .xml file"),
            Refusal::NoFolder(folder) => write!(
                f,
                "the settings folder “{}” could not be opened",
                folder.display()
            ),
        }
    }
}

impl From<door::Error> for Refusal {
    fn from(error: door::Error) -> Refusal {
        Refusal::Settings(error)
    }
}

/// What start-up refused in the settings folder, for the notice the first window shows: each a
/// settings file the door would not read (a link, no regular file, too large) and that was left
/// for the shipped one.
#[derive(Default)]
pub struct Notices(pub Vec<String>);

impl Notices {
    /// Logs `error` and keeps it for the notice; a missing file is no refusal.
    pub(crate) fn refused(&mut self, error: &door::Error) {
        if error.is_not_found() {
            return;
        }
        log::error!("{error}");
        self.0.push(error.to_string());
    }

    /// Logs `message` and keeps it for the notice.
    pub(crate) fn push(&mut self, message: String) {
        log::error!("{message}");
        self.0.push(message);
    }
}

/// The styles Tessera paints with, read from the settings folder `root` (STYLE-USER-1). The light
/// styles are `stylers.xml`, seeded from the factory styles when missing (`Parameters.cpp:1525-1530`), or
/// `choice`'s light theme in `themes`; the dark are `choice`'s dark theme in `themes`, the
/// shipped `DarkModeDefault.xml` when the user has none (STYLE-APPEAR-1). A file
/// that cannot be read or does not parse leaves the shipped styles: upstream says so in a message
/// box and keeps none of it (`:1539-1557`); Tessera logs it, and keeps a file the settings door
/// refuses for the first window's notice. The `themes` folder is made too. The files
/// read come back too, for the Style Configurator's save: the dark one is the shipped theme when
/// the user has none.
pub fn load(root: &Root, choice: &Choice, notices: &mut Notices) -> (Defaults, Files) {
    let mut defaults = Defaults::shipped();
    let mut files = Files {
        light: None,
        dark: Some(factory_styles(true).clone()),
        udls: Vec::new(),
    };
    if let Err(error) = root.create_dir(Path::new(THEMES)) {
        notices.refused(&error);
    }
    // Only where no entry is, a link leading nowhere included: the door's seed keeps any entry.
    match root.seed(Path::new(STYLERS), &factory_styles(false).to_bytes()) {
        Ok(door::Seeded::Kept) => upgrade_stylers_from_model(root),
        Ok(door::Seeded::Written) => {}
        Err(error) => notices.refused(&error),
    }
    files.udls = crate::udls::load(root, notices);
    defaults.udls = crate::udls::langs(&files.udls);
    let (light, dark) = styles(root, choice, notices);
    if let Some(file) = &light {
        defaults.light = file.stylers.clone();
    }
    if let Some(Some(file)) = &dark {
        defaults.dark = file.stylers.clone();
    }
    files.light = light;
    if let Some(dark) = dark {
        files.dark = dark;
    }
    (defaults, files)
}

/// `choice`'s light and dark styles files. The light: its theme in `themes`, `stylers.xml` when
/// it names none or that file is missing. The dark: `Some(None)` when it failed to load, `None`
/// when the user has no such file, so the shipped theme stays.
fn styles(
    root: &Root,
    choice: &Choice,
    notices: &mut Notices,
) -> (Option<StylersFile>, Option<Option<StylersFile>>) {
    let light_rel = light_rel(choice);
    let light = match parse(root, &light_rel) {
        Ok(file) => Some(file),
        Err(Refusal::Settings(error)) if error.is_not_found() && choice.light.is_some() => {
            log::error!("the light theme \"{}\" is missing", light_rel.display());
            read(root, Path::new(STYLERS), notices)
        }
        Err(refusal) => {
            failed(root, &light_rel, &refusal, notices);
            None
        }
    };
    let dark_rel = dark_rel(choice);
    let dark = match parse(root, &dark_rel) {
        Ok(file) => Some(Some(file)),
        Err(Refusal::Settings(error)) if error.is_not_found() => None,
        Err(refusal) => {
            failed(root, &dark_rel, &refusal, notices);
            Some(None)
        }
    };
    (light, dark)
}

/// `DarkMode`'s theme choice (STYLE-APPEAR-1), from `config.xml` once the preferences apply: an
/// appearance or a theme name that changed reloads the styles and restyles every view.
pub(crate) fn choose(config: &npp_core::formats::config::Config, cx: &mut App) {
    let choice = Choice::from_config(config);
    let dark_chrome_overridden = config
        .value("DarkMode", Some("colorTone"))
        .is_some_and(|tone| tone != "0");
    let Some(themes) = cx.try_global::<Themes>() else {
        return;
    };
    if themes.choice == choice && themes.dark_chrome_overridden == dark_chrome_overridden {
        return;
    }
    let files_changed = themes.choice.light != choice.light || themes.choice.dark != choice.dark;
    let (current, _) = crate::highlight::current(cx);
    let mut defaults = Defaults::clone(&current);
    let themes = cx.global_mut::<Themes>();
    themes.choice = choice.clone();
    themes.dark_chrome_overridden = dark_chrome_overridden;
    if files_changed && let Some(root) = &themes.root {
        let shipped = Defaults::shipped();
        let mut notices = Notices::default();
        let (light, dark) = styles(root, &choice, &mut notices);
        defaults.light = light
            .as_ref()
            .map_or(shipped.light, |file| file.stylers.clone());
        themes.files.light = light;
        match dark {
            Some(Some(file)) => {
                defaults.dark = file.stylers.clone();
                themes.files.dark = Some(file);
            }
            Some(None) => {
                defaults.dark = shipped.dark;
                themes.files.dark = None;
            }
            None => {
                defaults.dark = shipped.dark;
                themes.files.dark = Some(factory_styles(true).clone());
            }
        }
        themes.notices.0.extend(notices.0);
    }
    crate::highlight::set_dark(cx);
    crate::highlight::set_styles(defaults, cx);
}

/// Whether the dark styles paint: `DarkMode`'s choice, the system's mode for `enableWindowsMode`.
pub(crate) fn is_dark(cx: &App) -> bool {
    let system = theme::SystemAppearance::global(cx).0 == theme::Appearance::Dark;
    cx.try_global::<Themes>()
        .map_or(system, |themes| themes.choice.is_dark(system))
}

/// The styles files as read, light and dark; `None` for one that failed to load, which the Style
/// Configurator never saves over.
pub struct Files {
    pub light: Option<StylersFile>,
    pub dark: Option<StylersFile>,
    /// The UDL files as loaded, for the UDL dialog's saves (UDL-DLG-5).
    pub udls: Vec<crate::udls::Loaded>,
}

/// The light styles file, `stylers.xml`.
const STYLERS: &str = "stylers.xml";

/// Merges newer `stylers.model.xml` entries into an existing `stylers.xml` when its
/// `<NotepadPlus modelDate="…">` is older, backing up the prior file as `stylers.xml.bak-<YYYYMMDD>`
/// and saving through the settings door (`updateFromModelXml`, `Parameters.cpp:2195`).
fn upgrade_stylers_from_model(root: &Root) {
    upgrade_stylers_from_model_with(root, || {});
}

fn upgrade_stylers_from_model_with(root: &Root, before_write: impl FnOnce()) {
    let stylers = Path::new(STYLERS);
    let Ok((user_bytes, stamp)) = root.read_with_stamp(stylers, MAX_FILE_BYTES) else {
        return;
    };
    let Ok(user_xml) = std::str::from_utf8(&user_bytes) else {
        log::error!("stylers.xml is not UTF-8; skipping model merge");
        return;
    };
    let Ok(model_xml) = std::str::from_utf8(crate::highlight::STYLERS) else {
        return;
    };
    let merged = match npp_core::formats::stylers::merge_stylers_from_model(user_xml, model_xml) {
        Ok(Some(merged)) => merged,
        Ok(None) => return,
        Err(error) => {
            log::error!("stylers.xml model merge skipped: {error}");
            return;
        }
    };
    let Some(date) = local_yyyymmdd() else {
        log::error!("stylers.xml model merge skipped: local date unavailable");
        return;
    };
    before_write();
    let Some(backup_name) = ensure_stylers_backup(root, &date, &user_bytes) else {
        return;
    };
    match root.write_observed(stylers, merged.as_bytes(), stamp) {
        Ok(true) => prune_old_stylers_backups(root, &backup_name),
        Ok(false) => {
            log::warn!("stylers.xml changed concurrently; preserving newer save");
        }
        Err(error) => {
            log::error!("stylers.xml merge write failed ({error}); leaving stylers.xml untouched");
        }
    }
}

/// Seeds a private daily backup matching `user_bytes` before `stylers.xml` is replaced.
/// Uses `stylers.xml.bak-YYYYMMDD` first; if an earlier same-day backup holds different bytes
/// (e.g. from a superseded or aborted upgrade), falls back to a content-tagged daily name
/// `stylers.xml.bak-YYYYMMDD-<fnv64>` so the bytes about to be replaced are always preserved
/// without overwriting or deleting an earlier backup.
fn ensure_stylers_backup(root: &Root, date: &str, user_bytes: &[u8]) -> Option<String> {
    let primary = format!("{STYLERS}.bak-{date}");
    let fallback = format!("{STYLERS}.bak-{date}-{:016x}", fnv1a_64(user_bytes));
    for candidate in [primary, fallback] {
        let rel = Path::new(&candidate);
        match root.seed_private(rel, user_bytes) {
            Ok(door::Seeded::Written) => return Some(candidate),
            Ok(door::Seeded::Kept) => match root.read_with_stamp(rel, MAX_FILE_BYTES) {
                Ok((existing, _)) if existing == user_bytes => return Some(candidate),
                Ok(_) => continue,
                Err(error) => {
                    log::error!(
                        "stylers.xml backup path is invalid ({error}); leaving stylers.xml untouched"
                    );
                    return None;
                }
            },
            Err(error) => {
                log::error!("stylers.xml backup failed ({error}); leaving stylers.xml untouched");
                return None;
            }
        }
    }
    log::error!("stylers.xml backup collision; leaving stylers.xml untouched");
    None
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn local_yyyymmdd() -> Option<String> {
    // SAFETY: `time` with a null pointer only returns the current epoch seconds.
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    // SAFETY: `tm` is plain data; zeroed is valid for `localtime_r` to overwrite.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call; `localtime_r` is the reentrant form.
    let filled = unsafe { libc::localtime_r(&now, &mut tm) };
    if filled.is_null() {
        return None;
    }
    Some(format!(
        "{:04}{:02}{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    ))
}

fn is_stylers_backup_name(name: &str) -> bool {
    let prefix = "stylers.xml.bak-";
    let Some(rest) = name.strip_prefix(prefix) else {
        return false;
    };
    let bytes = rest.as_bytes();
    if bytes.len() == 8 {
        return bytes.iter().all(u8::is_ascii_digit);
    }
    if bytes.len() == 25 {
        return bytes[..8].iter().all(u8::is_ascii_digit)
            && bytes[8] == b'-'
            && bytes[9..]
                .iter()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    }
    false
}

fn prune_old_stylers_backups(root: &Root, keep_name: &str) {
    let Ok(listing) = root.list_own() else {
        return;
    };
    for file in listing.files {
        let Some(name) = file.to_str() else {
            continue;
        };
        if is_stylers_backup_name(name) && name != keep_name {
            let _ = root.remove(Path::new(name));
        }
    }
}

/// Where the dark styles are read and saved: the user's `themes/<darkThemeName>`. An installed
/// theme saves to the user's themes folder under its own file name
/// (`Notepad_plus_Window.cpp:261-273`, `Parameters.cpp:8932-8937`).
fn dark_rel(choice: &Choice) -> PathBuf {
    Path::new(THEMES).join(&choice.dark)
}

/// Where the light styles are read and saved: `themes/<lightThemeName>`, or `stylers.xml`.
fn light_rel(choice: &Choice) -> PathBuf {
    choice.light.as_ref().map_or_else(
        || PathBuf::from(STYLERS),
        |name| Path::new(THEMES).join(name),
    )
}

/// Where an appearance's styles are saved in the settings folder (STYLE-CONF-6).
fn save_rel(choice: &Choice, dark: bool) -> PathBuf {
    if dark {
        dark_rel(choice)
    } else {
        light_rel(choice)
    }
}

/// Where an appearance's styles are saved, as a path for messages (STYLE-CONF-6).
pub fn save_path(themes: &Themes, dark: bool) -> PathBuf {
    themes.folder.join(save_rel(&themes.choice, dark))
}

/// The settings folder's themes, `themes/` as Notepad++ names it.
const THEMES: &str = "themes";

/// A styles file, or `None` with the reason logged, and kept for the notice when the door
/// refused it.
fn read(root: &Root, rel: &Path, notices: &mut Notices) -> Option<StylersFile> {
    match parse(root, rel) {
        Ok(file) => Some(file),
        Err(refusal) => {
            failed(root, rel, &refusal, notices);
            None
        }
    }
}

fn failed(root: &Root, rel: &Path, refusal: &Refusal, notices: &mut Notices) {
    match refusal {
        Refusal::Settings(error) => notices.refused(error),
        _ => log::error!(
            "Load \"{}\" failed: {refusal}",
            root.path().join(rel).display()
        ),
    }
}

/// The settings file `rel` parsed as a styles file, read through the door to at most
/// `MAX_FILE_BYTES`.
fn parse(root: &Root, rel: &Path) -> Result<StylersFile, Refusal> {
    let bytes = root.read(rel, MAX_FILE_BYTES)?;
    StylersFile::parse(&bytes).map_err(Refusal::Format)
}

/// `IDM_SETTING_IMPORTSTYLETHEMES` (STYLE-THEME-3): copies `source` into the settings folder's
/// `themes`, under its own file name, replacing a file of that name as upstream's `CopyFile`
/// does (`Notepad_plus.cpp:7261-7300`). Upstream copies without reading; Tessera first refuses a
/// file that is no styles file, so a theme it lists always loads. The source, which the user
/// picked, is resolved once (links on its path followed: that is the file chosen), then read
/// with nothing followed: through the settings door when it is in the settings folder, opened
/// `O_NOFOLLOW_ANY` otherwise; the copy goes in through the door. A source that
/// already is the target's entry (not followed, one name only) is left as it is.
pub fn import(root: &Root, source: &Path) -> Result<PathBuf, Refusal> {
    if !is_theme_file(source) {
        return Err(Refusal::NotXml);
    }
    let read = root.read_source(source, MAX_FILE_BYTES)?;
    StylersFile::parse(&read.bytes).map_err(Refusal::Format)?;
    let name = source
        .file_name()
        .ok_or_else(|| Refusal::Settings(door::Error::Name(source.to_owned())))?;
    root.create_dir(Path::new(THEMES))?;
    let rel = Path::new(THEMES).join(name);
    if !root.holds(&rel, &read) {
        root.write(&rel, &read.bytes)?;
    }
    Ok(root.path().join(rel))
}

/// The Style Configurator's save (STYLE-CONF-6): `bytes` written through the settings door to
/// the appearance's styles file ([`save_path`]).
pub fn save_styles(
    root: &Root,
    choice: &Choice,
    dark: bool,
    bytes: &[u8],
) -> Result<PathBuf, Refusal> {
    let rel = save_rel(choice, dark);
    if rel.starts_with(THEMES) {
        root.create_dir(Path::new(THEMES))?;
    }
    root.write(&rel, bytes)?;
    Ok(root.path().join(rel))
}

/// A file the theme list takes: an `.xml` one (`Notepad_plus_Window.cpp:215-240`), which is also
/// what the import panel filters to (`NppCommands.cpp:3452`).
fn is_theme_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
}

/// The settings folder, its door, and the theme list (STYLE-THEME-2) for the app. `root` is
/// `None` when the folder could not be opened: the shipped styles are used and nothing is saved.
pub struct Themes {
    pub folder: PathBuf,
    pub root: Option<Root>,
    pub list: Vec<npp_core::theme::Theme>,
    pub files: Files,
    /// `config.xml`'s `DarkMode` choice the styles were read for.
    pub choice: Choice,
    dark_chrome_overridden: bool,
    style_preview: Option<(bool, Option<String>)>,
    /// What start-up refused, until the first window shows it ([`show_notices`]).
    pub notices: Notices,
}

impl Themes {
    pub(crate) fn set_style_preview(&mut self, dark: bool, name: Option<&str>) {
        self.style_preview = Some((dark, name.map(str::to_owned)));
    }

    pub(crate) fn clear_style_preview(&mut self) {
        self.style_preview = None;
    }
}

impl gpui::Global for Themes {}

/// Sets the theme list up from the settings `folder` and returns its styles (STYLE-USER-1,
/// STYLE-THEME-2). The user themes are the folder's `*.xml` files
/// (`Notepad_plus_Window.cpp:215-240`), by name; a link there is skipped and noticed. No
/// installed themes are listed: the app bundle ships no `themes` folder yet.
pub fn init(folder: &Path, cx: &mut App) -> Defaults {
    let mut notices = Notices::default();
    let choice = Choice {
        appearance: Appearance::System,
        ..Choice::default()
    };
    let root = match Root::open(folder) {
        Ok(root) => Some(root),
        Err(error) => {
            notices.refused(&error);
            None
        }
    };
    let (defaults, read, files) = match &root {
        Some(root) => {
            let (defaults, read) = load(root, &choice, &mut notices);
            (defaults, read, theme_files(root, &mut notices))
        }
        None => (
            Defaults::shipped(),
            Files {
                light: None,
                dark: None,
                udls: Vec::new(),
            },
            Vec::new(),
        ),
    };
    let themes = folder.join(THEMES);
    let list = npp_core::theme::theme_list(&folder.join(STYLERS), Some((&themes, &files)), &[]);
    cx.set_global(Themes {
        folder: folder.to_owned(),
        root,
        list,
        files: read,
        choice,
        dark_chrome_overridden: false,
        style_preview: None,
        notices,
    });
    defaults
}

/// The `themes` folder's `*.xml` files, by name, as paths; links skipped and noticed.
fn theme_files(root: &Root, notices: &mut Notices) -> Vec<PathBuf> {
    let listing = match root.list(Path::new(THEMES)) {
        Ok(listing) => listing,
        Err(error) => {
            notices.refused(&error);
            return Vec::new();
        }
    };
    for link in &listing.links {
        notices.refused(&door::Error::Link(root.path().join(THEMES).join(link)));
    }
    listing
        .files
        .iter()
        .map(|name| root.path().join(THEMES).join(name))
        .filter(|path| is_theme_file(path))
        .collect()
}

/// The first window's notice of what start-up refused in the settings folder, once: each file
/// named, and the shipped settings used in its place.
pub fn show_notices(window: &mut gpui::Window, cx: &mut App) {
    if !cx.has_global::<Themes>() {
        return;
    }
    let refused = std::mem::take(&mut cx.global_mut::<Themes>().notices.0);
    if refused.is_empty() {
        return;
    }
    let answer = window.prompt(
        gpui::PromptLevel::Warning,
        "Some settings files were refused, and the shipped settings are used in their place.",
        Some(&refused.join("\n")),
        &["OK"],
        cx,
    );
    gpui::AppContext::background_spawn(cx, answer).detach();
}

/// `IDM_SETTING_IMPORTSTYLETHEMES` for the chosen files (STYLE-THEME-3): each accepted file is
/// copied, and listed when its name is new (`NppCommands.cpp:3449-3472`). Returns the refused
/// files and why.
pub fn import_files(paths: &[PathBuf], cx: &mut App) -> Vec<(PathBuf, Refusal)> {
    let mut refused = Vec::new();
    let themes = cx.global_mut::<Themes>();
    for path in paths {
        let imported = match &themes.root {
            Some(root) => import(root, path),
            None => Err(Refusal::NoFolder(themes.folder.clone())),
        };
        match imported {
            Ok(copied) => {
                npp_core::theme::import(&mut themes.list, &copied);
            }
            Err(refusal) => refused.push((path.clone(), refusal)),
        }
    }
    refused
}

/// Settings > Import > Import style theme(s)...: the native panel, files only, several at once
/// (`addNppComponents`, `Notepad_plus.cpp:7261-7300`), then [`import_files`]. A refused file is
/// named in a warning; upstream copies without reading, so it has nothing to refuse.
/// The panel starts in the open and save folder (FILE-DIR-1).
pub fn import_command(window: &mut gpui::Window, cx: &mut gpui::Context<workspace::Workspace>) {
    let paths = crate::commands::file::open_panel(
        gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        },
        cx,
    );
    cx.spawn_in(window, async move |_, cx| {
        let Some(paths) = paths.await.ok().and_then(Result::ok).flatten() else {
            return anyhow::Ok(());
        };
        let refused = cx.update(|_, cx| import_files(&paths, cx))?;
        if refused.is_empty() {
            return anyhow::Ok(());
        }
        let detail = refused
            .iter()
            .map(|(path, why)| format!("{}: {why}", path.display()))
            .collect::<Vec<_>>()
            .join("\n");
        let answer = cx.update(|window, cx| {
            window.prompt(
                gpui::PromptLevel::Warning,
                "Some files are not style themes and were not imported.",
                Some(&detail),
                &["OK"],
                cx,
            )
        })?;
        answer.await.ok();
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Tessera's themes, one per appearance (STYLE-APPEAR-1).
pub const LIGHT: &str = "Tessera Light";
pub const DARK: &str = "Tessera Dark";
const ZED_LIGHT: &str = "One Light";
const ZED_DARK: &str = theme::DEFAULT_DARK_THEME;

/// `STYLE_LINENUMBER` and `STYLE_INDENTGUIDE` (`Scintilla.h`), set after `SCI_STYLECLEARALL`
/// (`ScintillaEditView.cpp:1750-1760`, `:2154-2174`), so a missing one is Default Style.
const STYLE_LINENUMBER: u8 = 33;
const STYLE_INDENTGUIDE: u8 = 37;

/// The Notepad++ factory lexer styles with the bundled One themes' editor surface and Lilex.
pub(crate) fn factory_styles(dark: bool) -> &'static StylersFile {
    static STYLES: LazyLock<[StylersFile; 2]> = LazyLock::new(|| {
        // Zed v1.28.1 assets/themes/one/one.json, editor.foreground and editor.background.
        [
            (crate::highlight::STYLERS, "242529", "FAFAFA"),
            (crate::highlight::DARK, "ACB2BE", "282C33"),
        ]
        .map(|(bytes, foreground, background)| {
            let mut file = StylersFile::parse(bytes).expect("shipped styles parse");
            let default = file
                .stylers
                .widgets
                .iter_mut()
                .find(|style| style.name == "Default Style")
                .expect("shipped styles have a Default Style");
            default.font_name = Some("Lilex".to_owned());
            // STYLE-FONT-2: 11 Windows points rounds to 15 pixels at 1x.
            default.font_size = 11;
            default.fg = Colour::from_attribute(foreground);
            default.bg = Colour::from_attribute(background);
            file
        })
    });
    &STYLES[usize::from(dark)]
}

fn active_styles(defaults: &Defaults, dark: bool) -> &Stylers {
    if dark {
        &defaults.dark
    } else {
        &defaults.light
    }
}

fn named_theme(dark: bool, cx: &App) -> bool {
    cx.try_global::<Themes>().is_some_and(|themes| {
        let name = match themes.style_preview.as_ref() {
            Some((preview_dark, name)) if *preview_dark == dark => name.as_deref(),
            _ if dark => Some(themes.choice.dark.as_str()),
            _ => themes.choice.light.as_deref(),
        };
        name.is_some_and(|name| !dark || !name.eq_ignore_ascii_case(npp_core::theme::DARK_THEME))
    })
}

fn plain_view(stylers: &Stylers, langs: &Langs, params: lexer_setup::Params) -> ViewStyles {
    ViewStyles::from_calls(&lexer_setup::define_doc_type(
        LangType::Text,
        langs,
        stylers,
        None,
        params,
    ))
}

fn uses_zed_palette(defaults: &Defaults, dark: bool, cx: &App) -> bool {
    let dark_chrome_overridden = dark
        && cx
            .try_global::<Themes>()
            .is_some_and(|themes| themes.dark_chrome_overridden);
    if named_theme(dark, cx) || dark_chrome_overridden {
        return false;
    }
    let stylers = active_styles(defaults, dark);
    let stock = &factory_styles(dark).stylers;
    if global_colours(stylers) != global_colours(stock) {
        return false;
    }
    let actual = plain_view(stylers, &defaults.langs, defaults.params);
    let stock = plain_view(stock, &defaults.langs, lexer_setup::Params::default());
    [STYLE_DEFAULT, STYLE_LINENUMBER, STYLE_INDENTGUIDE]
        .into_iter()
        .all(|id| {
            let actual = actual.style(id);
            let stock = stock.style(id);
            (actual.fg, actual.bg) == (stock.fg, stock.bg)
        })
}

/// Zed's theme for one appearance's styles (STYLE-GLOBAL-4, ADR 0017): Zed's own theme of that
/// appearance with the editor's colours replaced and an empty syntax table, so grammars add none.
fn zed_theme(
    name: &str,
    base: &theme::Theme,
    appearance: theme::Appearance,
    stylers: &Stylers,
    langs: &Langs,
    params: lexer_setup::Params,
) -> theme::Theme {
    let view = plain_view(stylers, langs, params);
    let global = global_colours(stylers);
    let mut theme = base.clone();
    theme.id = name.to_owned();
    theme.name = name.to_owned().into();
    theme.appearance = appearance;
    theme.styles.syntax = Arc::new(theme::SyntaxTheme::new([]));
    let colors = &mut theme.styles.colors;
    let default = view.style(STYLE_DEFAULT);
    colors.editor_background = hsla(default.bg);
    colors.editor_foreground = hsla(default.fg);
    let numbers = view.style(STYLE_LINENUMBER);
    colors.editor_gutter_background = hsla(numbers.bg);
    colors.editor_line_number = hsla(numbers.fg);
    colors.editor_active_line_number = hsla(numbers.fg);
    colors.editor_active_line_background = global.caret_line.map_or(hsla(default.bg), hsla);
    let guide = view.style(STYLE_INDENTGUIDE).fg;
    colors.editor_indent_guide = hsla(guide);
    colors.editor_indent_guide_active = hsla(guide);
    colors.editor_invisible = hsla(global.whitespace);
    colors.editor_wrap_guide = hsla(global.edge);
    colors.editor_active_wrap_guide = hsla(global.edge);
    if let Some(local) = theme.styles.player.0.first_mut() {
        local.cursor = hsla(global.caret);
        local.selection = hsla(global.selection_back);
    }
    theme
}

fn hsla([r, g, b]: [u8; 3]) -> Hsla {
    gpui::rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).into()
}

/// Default Style typography applied to Zed's editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AppliedDefaultFont {
    pub style: FontStyle,
    pub face_weight: FontWeight,
    pub face_italic: bool,
}

impl Default for AppliedDefaultFont {
    fn default() -> Self {
        Self {
            style: FontStyle::Normal,
            face_weight: FontWeight::NORMAL,
            face_italic: false,
        }
    }
}

/// Font family names the editor can draw with: CoreText's families plus Zed's embedded fonts, listed
/// once. Zed's `FontFamilyCache` reads them from every face descriptor, which costs about a second
/// on the main thread at launch; CoreText's own family list is the same set in tens of milliseconds.
pub(crate) fn installed_families(cx: &App) -> std::borrow::Cow<'static, [SharedString]> {
    // Tests draw with GPUI's test text system, which knows only the fonts they load.
    if cfg!(test) {
        let names = cx.text_system().all_font_names().into_iter();
        return std::borrow::Cow::Owned(names.map(SharedString::from).collect());
    }
    static FAMILIES: LazyLock<Vec<SharedString>> = LazyLock::new(collect_installed_families);
    std::borrow::Cow::Borrowed(&FAMILIES)
}

fn collect_installed_families() -> Vec<SharedString> {
    use core_foundation::array::{CFArray, CFArrayRef};
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::data::{CFData, CFDataRef};
    use core_foundation::string::{CFString, CFStringRef};
    use gpui::AssetSource as _;

    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        static kCTFontFamilyNameAttribute: CFStringRef;
        fn CTFontManagerCopyAvailableFontFamilyNames() -> CFArrayRef;
        fn CTFontManagerCreateFontDescriptorsFromData(data: CFDataRef) -> CFArrayRef;
        fn CTFontDescriptorCopyAttribute(
            descriptor: *const c_void,
            attribute: CFStringRef,
        ) -> CFTypeRef;
    }

    let mut families = std::collections::BTreeSet::new();
    // SAFETY: a Copy function takes no arguments and returns an owned array or null.
    let system = unsafe { CTFontManagerCopyAvailableFontFamilyNames() };
    if !system.is_null() {
        // SAFETY: the non-null array of CFStrings is owned (Create rule) and released once here.
        let system: CFArray<CFString> = unsafe { CFArray::wrap_under_create_rule(system) };
        families.extend(system.iter().map(|name| name.to_string()));
    }
    // GPUI keeps Zed's embedded fonts (`Assets::load_fonts`) in its own memory source, which
    // CoreText does not list.
    let fonts = assets::Assets.list("fonts").unwrap_or_else(|error| {
        log::error!("embedded fonts: {error:#}");
        Vec::new()
    });
    for path in fonts.iter().filter(|path| path.ends_with(".ttf")) {
        let Ok(Some(bytes)) = assets::Assets.load(path) else {
            continue;
        };
        let data = CFData::from_buffer(&bytes);
        // SAFETY: a Create function over a live CFData; the array is owned by the wrapper.
        let descriptors =
            unsafe { CTFontManagerCreateFontDescriptorsFromData(data.as_concrete_TypeRef()) };
        if descriptors.is_null() {
            continue;
        }
        // SAFETY: the non-null array is owned (Create rule) and released once here.
        let descriptors: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(descriptors) };
        for descriptor in descriptors.iter() {
            // SAFETY: a Copy function over a descriptor the array keeps alive.
            let name = unsafe {
                CTFontDescriptorCopyAttribute(descriptor.as_CFTypeRef(), kCTFontFamilyNameAttribute)
            };
            if name.is_null() {
                continue;
            }
            // SAFETY: the non-null attribute is owned (Copy rule) and released once here.
            let name = unsafe { CFType::wrap_under_create_rule(name) };
            if let Some(name) = name.downcast::<CFString>() {
                families.insert(name.to_string());
            }
        }
    }
    families.into_iter().map(SharedString::from).collect()
}

/// CoreText face descriptors available on the host, cached once.
pub(crate) fn core_text_faces() -> &'static [FontFace] {
    static FACES: LazyLock<Vec<FontFace>> = LazyLock::new(collect_core_text_faces);
    &FACES
}

fn collect_core_text_faces() -> Vec<FontFace> {
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use core_foundation_sys::array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef};
    use core_foundation_sys::base::{CFGetTypeID, CFRelease, CFTypeRef};
    use core_foundation_sys::dictionary::{
        CFDictionaryGetTypeID, CFDictionaryGetValue, CFDictionaryRef,
    };
    use core_foundation_sys::number::{
        CFNumberGetTypeID, CFNumberGetValue, CFNumberRef, kCFNumberFloat64Type, kCFNumberSInt32Type,
    };
    use core_foundation_sys::string::{CFStringGetTypeID, CFStringRef};

    const CT_FONT_TRAIT_ITALIC: u32 = 1 << 0;
    const CT_FONT_TRAIT_BOLD: u32 = 1 << 1;

    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        static kCTFontNameAttribute: CFStringRef;
        static kCTFontDisplayNameAttribute: CFStringRef;
        static kCTFontFamilyNameAttribute: CFStringRef;
        static kCTFontStyleNameAttribute: CFStringRef;
        static kCTFontTraitsAttribute: CFStringRef;
        static kCTFontWeightTrait: CFStringRef;
        static kCTFontSlantTrait: CFStringRef;
        static kCTFontSymbolicTrait: CFStringRef;

        fn CTFontCollectionCreateFromAvailableFonts(options: CFDictionaryRef) -> *const c_void;
        fn CTFontCollectionCreateMatchingFontDescriptors(collection: *const c_void) -> CFArrayRef;
        fn CTFontDescriptorCopyAttribute(
            descriptor: *const c_void,
            attribute: CFStringRef,
        ) -> CFTypeRef;
    }

    unsafe fn copy_string(descriptor: *const c_void, attr: CFStringRef) -> Option<String> {
        // SAFETY: `descriptor` is a valid `CTFontDescriptorRef` and `attr` is a CoreText key.
        let value = unsafe { CTFontDescriptorCopyAttribute(descriptor, attr) };
        if value.is_null() {
            return None;
        }
        // SAFETY: `value` is owned under Core Foundation's Create Rule and non-null.
        if unsafe { CFGetTypeID(value) != CFStringGetTypeID() } {
            // SAFETY: release non-string Core Foundation object owned by Create Rule.
            unsafe { CFRelease(value) };
            return None;
        }
        // SAFETY: `value` was verified to be a `CFStringRef` owned under Create Rule.
        Some(unsafe { CFString::wrap_under_create_rule(value as CFStringRef) }.to_string())
    }

    unsafe fn dict_f64(dict: CFDictionaryRef, key: CFStringRef) -> Option<f64> {
        // SAFETY: `dict` is a valid `CFDictionaryRef` and `key` is a CoreText trait key.
        let value = unsafe { CFDictionaryGetValue(dict, key.cast()) };
        // SAFETY: `value` is borrowed from `dict` and checked non-null before `CFGetTypeID`.
        if value.is_null() || unsafe { CFGetTypeID(value) != CFNumberGetTypeID() } {
            return None;
        }
        let mut out = 0.0f64;
        // SAFETY: `value` is a `CFNumberRef` and `out` is a valid writable `f64`.
        let ok = unsafe {
            CFNumberGetValue(
                value as CFNumberRef,
                kCFNumberFloat64Type,
                (&raw mut out).cast(),
            )
        };
        ok.then_some(out)
    }

    unsafe fn dict_u32(dict: CFDictionaryRef, key: CFStringRef) -> Option<u32> {
        // SAFETY: `dict` is a valid `CFDictionaryRef` and `key` is a CoreText trait key.
        let value = unsafe { CFDictionaryGetValue(dict, key.cast()) };
        // SAFETY: `value` is borrowed from `dict` and checked non-null before `CFGetTypeID`.
        if value.is_null() || unsafe { CFGetTypeID(value) != CFNumberGetTypeID() } {
            return None;
        }
        let mut out = 0i32;
        // SAFETY: `value` is a `CFNumberRef` and `out` is a valid writable `i32`.
        let ok = unsafe {
            CFNumberGetValue(
                value as CFNumberRef,
                kCFNumberSInt32Type,
                (&raw mut out).cast(),
            )
        };
        ok.then_some(out as u32)
    }

    unsafe fn read_face_traits(descriptor: *const c_void) -> (Option<f64>, f64, u32) {
        // SAFETY: `descriptor` is a valid `CTFontDescriptorRef`.
        let traits = unsafe { CTFontDescriptorCopyAttribute(descriptor, kCTFontTraitsAttribute) };
        if traits.is_null() {
            return (None, 0.0, 0);
        }
        // SAFETY: `traits` is non-null and owned under Core Foundation's Create Rule.
        let result = if unsafe { CFGetTypeID(traits) == CFDictionaryGetTypeID() } {
            let dict = traits as CFDictionaryRef;
            // SAFETY: `dict` was verified to be a `CFDictionaryRef` above.
            unsafe {
                (
                    dict_f64(dict, kCTFontWeightTrait),
                    dict_f64(dict, kCTFontSlantTrait).unwrap_or(0.0),
                    dict_u32(dict, kCTFontSymbolicTrait).unwrap_or(0),
                )
            }
        } else {
            (None, 0.0, 0)
        };
        // SAFETY: release `traits` owned under Create Rule before returning.
        unsafe { CFRelease(traits) };
        result
    }

    // SAFETY: CoreText collection and descriptor array follow CF Create Rule and are released below.
    unsafe {
        let collection = CTFontCollectionCreateFromAvailableFonts(std::ptr::null());
        if collection.is_null() {
            return Vec::new();
        }
        let array = CTFontCollectionCreateMatchingFontDescriptors(collection);
        CFRelease(collection);
        if array.is_null() {
            return Vec::new();
        }
        let count = CFArrayGetCount(array);
        let mut faces = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
        for index in 0..count {
            let descriptor = CFArrayGetValueAtIndex(array, index);
            if descriptor.is_null() {
                continue;
            }
            let Some(family) = copy_string(descriptor, kCTFontFamilyNameAttribute) else {
                continue;
            };
            let postscript_name = copy_string(descriptor, kCTFontNameAttribute).unwrap_or_default();
            let display_name =
                copy_string(descriptor, kCTFontDisplayNameAttribute).unwrap_or_default();
            let style_name = copy_string(descriptor, kCTFontStyleNameAttribute).unwrap_or_default();
            let (ct_weight, slant, symbolic) = read_face_traits(descriptor);
            let weight = ct_weight
                .map(|w| core_text_weight_to_css(w as f32))
                .or_else(|| style_name_weight(&style_name))
                .or_else(|| style_name_weight(&display_name))
                .unwrap_or(if symbolic & CT_FONT_TRAIT_BOLD != 0 {
                    700
                } else {
                    400
                });
            let italic = symbolic & CT_FONT_TRAIT_ITALIC != 0 || slant > 0.01;
            faces.push(FontFace {
                family,
                postscript_name,
                display_name,
                style_name,
                weight,
                italic,
            });
        }
        CFRelease(array.cast());
        faces
    }
}

/// Finds a CoreText catalog face by its PostScript name (case-insensitive).
pub(crate) fn face_by_postscript(name: &str) -> Option<&'static FontFace> {
    core_text_faces()
        .iter()
        .find(|face| face.postscript_name.eq_ignore_ascii_case(name))
}

/// Finds the PostScript name of the closest CoreText face for `(family, weight, italic)`.
pub(crate) fn postscript_for_family_weight(
    family: &str,
    weight: u16,
    italic: bool,
) -> Option<String> {
    let face = find_face(core_text_faces(), family, weight, italic)?;
    (!face.postscript_name.is_empty()).then(|| face.postscript_name.clone())
}

/// STYLE-FONT-1: resolve a `fontName` attribute across installed families and CoreText faces.
pub(crate) fn resolve_font(face: Option<&str>, installed: &[SharedString]) -> ResolvedFont {
    let families: Vec<&str> = installed.iter().map(SharedString::as_ref).collect();
    resolve_catalog_font(face, &families, core_text_faces)
}

/// STYLE-FONT-2: convert Windows points to macOS points at the same 1x pixel size.
pub(crate) fn font_pixels(points: Option<i32>) -> gpui::Pixels {
    // Scintilla's own default size is 10 points (`Style.h:50`).
    let points = points.filter(|size| *size > 0).unwrap_or(10);
    theme_settings::clamp_font_size(gpui::px((points as f32 * 96. / 72.).round()))
}

/// Selects One Light and One Dark where the editor palette is uncustomized, or the theme made
/// from each appearance's XML styles, with the active appearance's buffer typography.
pub fn apply(defaults: &Defaults, dark: bool, cx: &mut App) -> AppliedDefaultFont {
    let registry = theme::ThemeRegistry::global(cx);
    let [light_theme, dark_theme] = [
        (false, ZED_LIGHT, LIGHT, theme::Appearance::Light),
        (true, ZED_DARK, DARK, theme::Appearance::Dark),
    ]
    .map(|(dark, base_name, custom_name, appearance)| {
        if uses_zed_palette(defaults, dark, cx) {
            return base_name;
        }
        match registry.get(base_name).or_else(|_| registry.get(ZED_DARK)) {
            Ok(base) => {
                registry.insert_themes([zed_theme(
                    custom_name,
                    &base,
                    appearance,
                    active_styles(defaults, dark),
                    &defaults.langs,
                    defaults.params,
                )]);
                custom_name
            }
            Err(error) => {
                log::error!("no Zed theme to build Tessera's on: {error}");
                base_name
            }
        }
    });
    let view = plain_view(
        active_styles(defaults, dark),
        &defaults.langs,
        defaults.params,
    );
    let default = view.style(STYLE_DEFAULT);
    let resolved = resolve_font(default.font.as_deref(), &installed_families(cx));
    let face_weight = resolved.weight.unwrap_or(400);
    let effective_weight = if default.bold {
        face_weight.max(700)
    } else {
        face_weight
    };
    let size = font_pixels(default.size);
    let weight = settings::FontWeightContent(f32::from(effective_weight));
    // STYLE-APPEAR-1: Zed's own chrome follows the same choice.
    let mode = match cx
        .try_global::<Themes>()
        .map(|themes| themes.choice.appearance)
    {
        Some(Appearance::Light) => settings::ThemeAppearanceMode::Light,
        Some(Appearance::Dark) => settings::ThemeAppearanceMode::Dark,
        Some(Appearance::System) | None => settings::ThemeAppearanceMode::System,
    };
    let previous = theme_settings::ThemeSettings::get_global(cx);
    let old_size = previous.buffer_font_size_settings();
    let actual_size = previous.buffer_font_size(cx);
    let zoom = crate::configurator::preview_zoom(old_size, actual_size, cx)
        .unwrap_or_else(|| actual_size - old_size);
    cx.update_global::<settings::SettingsStore, _>(|store, cx| {
        update_user_settings(store, cx, |content| {
            content.theme.theme = Some(settings::ThemeSelection::Dynamic {
                mode,
                light: settings::ThemeName(light_theme.into()),
                dark: settings::ThemeName(dark_theme.into()),
            });
            content.theme.buffer_font_family =
                Some(settings::FontFamilyName(resolved.family.into()));
            content.theme.buffer_font_size = Some(settings::FontSize(f32::from(size)));
            content.theme.buffer_font_weight = Some(weight);
        });
    });
    theme_settings::reload_theme(cx);
    let new_size = theme_settings::ThemeSettings::get_global(cx).buffer_font_size_settings();
    // Zed's settings observer resets its absolute zoom when the base size changes.
    if new_size != old_size && zoom != gpui::Pixels::ZERO {
        let steps = f32::from(zoom).round().clamp(-100., 100.) as i64;
        crate::configurator::set_preview_zoom_pending(true, cx);
        cx.defer(move |cx| {
            if theme_settings::ThemeSettings::get_global(cx).buffer_font_size_settings() == new_size
            {
                crate::preferences::set_zoom_steps(steps, cx);
            }
            crate::configurator::set_preview_zoom_pending(false, cx);
        });
    }
    let face_italic = resolved.italic.unwrap_or(false);
    let italic = default.italic || face_italic;
    AppliedDefaultFont {
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        face_weight: FontWeight(f32::from(face_weight)),
        face_italic,
    }
}

/// Changes Zed's in-memory user settings. Zed's own `update_user_settings` is built only for its
/// tests (`settings_store.rs:533-552`); this is its body over the public `raw_user_settings` and
/// `set_user_settings`, so a release build has it.
pub fn update_user_settings(
    store: &mut settings::SettingsStore,
    cx: &mut App,
    update: impl FnOnce(&mut settings::SettingsContent),
) {
    let mut content = store
        .raw_user_settings()
        .cloned()
        .unwrap_or_default()
        .content;
    update(&mut content);
    match serde_json::to_string(&settings::UserSettingsContent {
        content,
        ..Default::default()
    }) {
        Ok(text) => {
            _ = store.set_user_settings(&text, cx);
        }
        Err(error) => log::error!("{error}"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const MODEL: &[u8] = include_bytes!("../../npp_core/tests/fixtures/npp/stylers.model.xml");

    /// A temporary folder by its real path: the settings door refuses a path with a link on it,
    /// and the system's temporary folder is under `/var`, a link.
    pub(crate) fn real_temp() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("folder");
        let real = dir.path().canonicalize().expect("real");
        (dir, real)
    }

    #[test]
    fn installed_families_are_every_face_family_and_the_embedded_fonts() {
        let families = collect_installed_families();
        let families: std::collections::BTreeSet<&str> =
            families.iter().map(AsRef::as_ref).collect();
        let faces: std::collections::BTreeSet<&str> = core_text_faces()
            .iter()
            .map(|face| face.family.as_str())
            .collect();
        let missing: Vec<_> = faces.difference(&families).collect();
        assert!(
            missing.is_empty(),
            "families the descriptor walk finds: {missing:?}"
        );
        assert!(families.contains("Lilex") && families.contains("IBM Plex Sans"));
    }

    /// A settings folder made in a new temporary folder, and its door.
    fn settings_root() -> (tempfile::TempDir, PathBuf, Root) {
        let (dir, real) = real_temp();
        let root = Root::open(&real).expect("opened");
        (dir, real, root)
    }

    /// STYLE-THEME-2 and -3: the list starts with the user `stylers.xml` and the user themes;
    /// an import copies every accepted file and lists the new names only
    /// (`NppCommands.cpp:3449-3472`), and says which files it refused.
    #[gpui::test]
    fn import_lists_new_names(cx: &mut gpui::TestAppContext) {
        let (_dir, folder) = real_temp();
        std::fs::create_dir_all(folder.join("themes")).expect("themes");
        std::fs::write(folder.join("themes/Old.xml"), MODEL).expect("old");
        let (_sources, sources) = real_temp();
        let (_other, other) = real_temp();
        let mine = sources.join("Mine.xml");
        let again = other.join("Mine.xml");
        let bad = sources.join("Bad.xml");
        std::fs::write(&mine, MODEL).expect("mine");
        std::fs::write(&again, MODEL).expect("again");
        std::fs::write(&bad, b"").expect("bad");
        let names = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                cx.global::<Themes>()
                    .list
                    .iter()
                    .map(|theme| theme.name.clone())
                    .collect::<Vec<_>>()
            })
        };
        cx.update(|cx| init(&folder, cx));
        assert_eq!(names(cx), [npp_core::theme::DEFAULT_THEME, "Old"]);
        let refused = cx.update(|cx| import_files(&[mine, bad.clone(), again], cx));
        assert_eq!(names(cx), [npp_core::theme::DEFAULT_THEME, "Old", "Mine"]);
        assert_eq!(
            refused
                .iter()
                .map(|(path, _)| path.clone())
                .collect::<Vec<_>>(),
            [bad]
        );
        assert!(folder.join("themes/Mine.xml").exists());
    }

    /// STYLE-THEME-3: importing a theme from the user `themes` folder itself, by any spelling,
    /// names the file it would replace; the import leaves that file as it is, not rewritten: the
    /// same inode.
    #[test]
    fn reimporting_an_installed_theme_keeps_it() {
        use std::os::unix::fs::MetadataExt as _;
        let (_dir, folder, root) = settings_root();
        std::fs::create_dir_all(folder.join("themes")).expect("themes");
        let mine = folder.join("themes/Mine.xml");
        std::fs::write(&mine, MODEL).expect("mine");
        let inode = |path: &Path| std::fs::metadata(path).expect("there").ino();
        let before = inode(&mine);
        assert_eq!(import(&root, &mine).expect("imported"), mine);
        let spelled = folder.join("themes/../themes/Mine.xml");
        import(&root, &spelled).expect("imported");
        assert_eq!(inode(&mine), before, "not rewritten");
        assert_eq!(std::fs::read(&mine).expect("still there"), MODEL);
    }

    /// STYLE-THEME-3: a theme in the user `themes` folder that is a link is not written through,
    /// even when it leads to the very file imported: the import is refused as a link and the
    /// link's target keeps its bytes.
    #[test]
    fn import_never_writes_through_a_link_in_themes() {
        let (_dir, folder, root) = settings_root();
        std::fs::create_dir_all(folder.join("themes")).expect("themes");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let victim = elsewhere.path().join("victim.xml");
        std::fs::write(&victim, b"keep").expect("victim");
        std::os::unix::fs::symlink(&victim, folder.join("themes/Mine.xml")).expect("link");
        let (_sources, sources) = real_temp();
        let mine = sources.join("Mine.xml");
        std::fs::write(&mine, MODEL).expect("mine");
        assert!(matches!(
            import(&root, &mine),
            Err(Refusal::Settings(door::Error::Link(_)))
        ));
        assert_eq!(std::fs::read(&victim).expect("victim"), b"keep");
        std::fs::remove_file(folder.join("themes/Mine.xml")).expect("unlink");
        std::os::unix::fs::symlink(&mine, folder.join("themes/Mine.xml")).expect("link");
        assert!(matches!(
            import(&root, &mine),
            Err(Refusal::Settings(door::Error::Link(_)))
        ));
    }

    /// STYLE-THEME-3: an import's source is never read through a link. One in the settings
    /// folder goes through the door (here a theme that links out is refused, and its outside
    /// bytes are not copied in), and one outside is opened with no link on its path. A
    /// destination that is a hard link to the source is no shortcut: the import copies the bytes
    /// in under a name of its own, and the source keeps its own.
    #[test]
    fn an_import_reads_its_source_without_links() {
        use std::os::unix::fs::MetadataExt as _;
        let (_dir, folder, root) = settings_root();
        let (_elsewhere, elsewhere) = real_temp();
        let outside = elsewhere.join("Outside.xml");
        std::fs::write(&outside, MODEL).expect("outside");
        std::fs::create_dir(folder.join("themes")).expect("themes");
        let inside = folder.join("themes/Evil.xml");
        std::os::unix::fs::symlink(&outside, &inside).expect("link");
        assert!(matches!(
            import(&root, &inside),
            Err(Refusal::Settings(door::Error::Link(_)))
        ));
        assert!(
            std::fs::symlink_metadata(&inside)
                .expect("still there")
                .file_type()
                .is_symlink(),
            "the link is not replaced with the outside bytes"
        );

        // A pick through a linked folder is the file it leads to.
        std::os::unix::fs::symlink(&elsewhere, elsewhere.join("alias")).expect("alias");
        let copied = import(&root, &elsewhere.join("alias/Outside.xml")).expect("imported");
        assert_eq!(std::fs::read(&copied).expect("copied"), MODEL);
        std::fs::remove_file(&copied).expect("removed");

        std::fs::hard_link(&outside, folder.join("themes/Outside.xml")).expect("hard link");
        let copied = import(&root, &outside).expect("imported");
        let meta = std::fs::metadata(&copied).expect("copied");
        assert_eq!(meta.nlink(), 1, "a name of its own");
        assert_ne!(
            meta.ino(),
            std::fs::metadata(&outside).expect("outside").ino()
        );
        assert_eq!(std::fs::read(&copied).expect("copied"), MODEL);
        assert_eq!(std::fs::read(&outside).expect("outside"), MODEL);
    }

    /// STYLE-CONF-6: a styles file that is a link, or sits in a linked `themes` folder, is not
    /// written through: the save is refused and the link's target keeps its bytes.
    #[test]
    fn save_never_writes_through_a_link_in_the_settings_folder() {
        let (_dir, folder, root) = settings_root();
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let victim = elsewhere.path().join("victim.xml");
        std::fs::write(&victim, b"keep").expect("victim");
        std::os::unix::fs::symlink(&victim, folder.join("stylers.xml")).expect("link");
        std::os::unix::fs::symlink(elsewhere.path(), folder.join("themes")).expect("link");
        let dark = elsewhere.path().join("DarkModeDefault.xml");
        std::fs::write(&dark, b"keep").expect("dark");
        for appearance in [false, true] {
            assert!(matches!(
                save_styles(&root, &Choice::default(), appearance, MODEL),
                Err(Refusal::Settings(door::Error::Link(_)))
            ));
        }
        assert_eq!(std::fs::read(&victim).expect("victim"), b"keep");
        assert_eq!(std::fs::read(&dark).expect("dark"), b"keep");
        let (_plain, _, plain) = settings_root();
        for appearance in [false, true] {
            let path = save_styles(&plain, &Choice::default(), appearance, MODEL).expect("saved");
            assert_eq!(std::fs::read(path).expect("saved"), MODEL);
        }
    }

    /// STYLE-USER-1: start-up seeds a missing `stylers.xml` only where no entry is: a
    /// `stylers.xml` that is a link leading nowhere is left alone, its missing target is not
    /// created, the shipped styles are used, and the link is in the notice.
    #[test]
    fn seeding_never_follows_a_dangling_link() {
        let (_dir, folder, root) = settings_root();
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let missing = elsewhere.path().join("created.xml");
        std::os::unix::fs::symlink(&missing, folder.join("stylers.xml")).expect("link");
        let mut notices = Notices::default();
        let (loaded, _) = load(&root, &Choice::default(), &mut notices);
        assert!(!missing.exists(), "the link's target is not created");
        assert!(
            std::fs::symlink_metadata(folder.join("stylers.xml"))
                .expect("still there")
                .file_type()
                .is_symlink()
        );
        assert_eq!(loaded.light, Defaults::shipped().light);
        assert!(
            notices
                .0
                .iter()
                .any(|notice| notice.contains("stylers.xml")),
            "{:?}",
            notices.0
        );
    }

    /// Runs `f` on another thread and fails when it has not returned within five seconds, so a
    /// read that never ends is a failure, not a hang.
    pub(crate) fn within_seconds<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || send.send(f()));
        receive
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the read ends")
    }

    /// STYLE-USER-1, STYLE-THEME-3: a styles file that is no regular file (a link to
    /// `/dev/zero`, a FIFO) is refused at once, never read to its end; one over the limit is
    /// refused from the bytes read, not the size the file reports.
    #[test]
    fn styles_reads_are_bounded() {
        let (_dir, folder) = real_temp();
        std::os::unix::fs::symlink("/dev/zero", folder.join("Zero.xml")).expect("link");
        let fifo = folder.join("Fifo.xml");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .expect("mkfifo")
                .success()
        );
        let read = folder.clone();
        let refused = within_seconds(move || {
            let root = Root::open(&read).expect("opened");
            [
                parse(&root, Path::new("Zero.xml")).is_err(),
                parse(&root, Path::new("Fifo.xml")).is_err(),
            ]
        });
        assert_eq!(refused, [true, true], "a device and a FIFO are refused");
        let root = Root::open(&folder).expect("opened");
        std::fs::write(folder.join("Big.xml"), vec![b' '; 11]).expect("big");
        assert!(matches!(
            root.read(Path::new("Big.xml"), 10),
            Err(door::Error::TooLarge { limit: 10, .. })
        ));
        assert_eq!(
            root.read(Path::new("Big.xml"), 11)
                .expect("at the limit")
                .len(),
            11
        );
    }

    /// STYLE-THEME-3: only an `.xml` file is imported, the files start-up lists
    /// (`NppCommands.cpp:3452`), so an imported theme is still listed after a restart.
    #[test]
    fn import_takes_xml_only() {
        let (_dir, folder, root) = settings_root();
        let (_sources, sources) = real_temp();
        let text = sources.join("Mine.txt");
        std::fs::write(&text, MODEL).expect("text");
        assert!(matches!(import(&root, &text), Err(Refusal::NotXml)));
        assert!(!folder.join("themes/Mine.txt").exists());
        let upper = sources.join("Mine.XML");
        std::fs::write(&upper, MODEL).expect("upper");
        import(&root, &upper).expect("an XML file in any case");
    }

    /// STYLE-USER-1: a missing `stylers.xml` is seeded from the factory styles; a present
    /// one is read, and one that does not parse leaves the factory styles.
    #[test]
    fn user_stylers_are_read_or_seeded() {
        let (_dir, folder, root) = settings_root();
        let shipped = Defaults::shipped();
        let mut notices = Notices::default();
        let (loaded, _) = load(&root, &Choice::default(), &mut notices);
        let seeded = std::fs::read(folder.join("stylers.xml")).expect("seeded");
        let seeded = StylersFile::parse(&seeded).expect("valid factory styles");
        let default = seeded
            .stylers
            .widget("Default Style")
            .expect("default style");
        assert_eq!(default.font_name.as_deref(), Some("Lilex"));
        assert_eq!(default.font_size, 11);
        assert!(folder.join("themes").is_dir(), "the themes folder exists");
        assert_eq!(loaded.light, shipped.light);
        assert!(notices.0.is_empty(), "{:?}", notices.0);

        let own = String::from_utf8(MODEL.to_vec()).expect("utf-8").replacen(
            "bgColor=\"FFFFFF\"",
            "bgColor=\"123456\"",
            1,
        );
        std::fs::write(folder.join("stylers.xml"), &own).expect("write");
        let (loaded, _) = load(&root, &Choice::default(), &mut notices);
        assert_ne!(loaded.light, shipped.light, "the user's file is read");
        assert_eq!(
            loaded.light,
            StylersFile::parse(own.as_bytes()).expect("parses").stylers
        );

        std::fs::write(folder.join("stylers.xml"), b"<NotepadPlus>").expect("write");
        assert_eq!(
            load(&root, &Choice::default(), &mut notices).0.light,
            shipped.light,
            "malformed falls back"
        );
    }

    /// STYLE-THEME-3: an import copies a styles file into the user `themes` folder and refuses a
    /// blank, malformed or oversized one, the size checked from the bytes read.
    #[test]
    fn import_rejects_blank_malformed_huge() {
        let (_dir, folder, root) = settings_root();
        let (_sources, sources) = real_temp();
        let write = |name: &str, bytes: &[u8]| {
            let path = sources.join(name);
            std::fs::write(&path, bytes).expect("write");
            path
        };
        let good = write("Mine.xml", MODEL);
        let copied = import(&root, &good).expect("imported");
        assert_eq!(copied, folder.join("themes/Mine.xml"));
        assert_eq!(std::fs::read(&copied).expect("copied"), MODEL);

        let blank = write("Blank.xml", b"");
        let malformed = write("Bad.xml", b"<NotepadPlus><LexerStyles>");
        let huge = sources.join("Huge.xml");
        std::fs::File::create(&huge)
            .and_then(|file| file.set_len(MAX_FILE_BYTES as u64 + 1))
            .expect("sparse file");
        for path in [&blank, &malformed, &huge] {
            assert!(
                matches!(
                    import(&root, path),
                    Err(Refusal::Format(_) | Refusal::Settings(door::Error::TooLarge { .. }))
                ),
                "{path:?} refused"
            );
            let name = path.file_name().expect("a name");
            assert!(
                !folder.join("themes").join(name).exists(),
                "{name:?} not copied"
            );
        }
        let missing = sources.join("Missing.xml");
        assert!(matches!(
            import(&root, &missing),
            Err(Refusal::Settings(error)) if error.is_not_found()
        ));
    }

    /// A settings file the door refuses (here `stylers.xml` and a theme that are links) is named
    /// in a notice the first window shows, once; the shipped styles are used. A settings folder
    /// on a path with a link is refused the same way, and nothing is read or made through it.
    #[gpui::test]
    fn refused_settings_files_are_noticed_once(cx: &mut gpui::TestAppContext) {
        let (_dir, folder) = real_temp();
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let outside = elsewhere.path().join("outside.xml");
        std::fs::write(&outside, MODEL).expect("outside");
        std::os::unix::fs::symlink(&outside, folder.join("stylers.xml")).expect("link");
        std::fs::create_dir(folder.join("themes")).expect("themes");
        std::os::unix::fs::symlink(&outside, folder.join("themes/Linked.xml")).expect("link");
        let defaults = cx.update(|cx| init(&folder, cx));
        assert_eq!(defaults.light, Defaults::shipped().light);
        let names: Vec<String> = cx.update(|cx| {
            cx.global::<Themes>()
                .list
                .iter()
                .map(|theme| theme.name.clone())
                .collect()
        });
        assert_eq!(
            names,
            [npp_core::theme::DEFAULT_THEME],
            "the link is not listed"
        );
        let window = cx.add_empty_window();
        window.update(show_notices);
        let (message, detail) = window.pending_prompt().expect("a notice");
        assert!(message.contains("refused"), "{message}");
        assert!(detail.contains("stylers.xml"), "{detail}");
        assert!(detail.contains("Linked.xml"), "{detail}");
        window.simulate_prompt_answer("OK");
        window.update(show_notices);
        assert!(!window.has_pending_prompt(), "shown once");

        let (_other, other) = real_temp();
        let linked = other.join("alias");
        std::os::unix::fs::symlink(&folder, &linked).expect("alias");
        cx.update(|cx| init(&linked.join("settings"), cx));
        assert!(
            !folder.join("settings").exists(),
            "nothing made through the link"
        );
        assert!(cx.update(|cx| cx.global::<Themes>().root.is_none()));
    }

    fn load_zed_test_palettes(cx: &mut gpui::TestAppContext) {
        use gpui::AssetSource as _;
        let one = assets::Assets
            .load("themes/one/one.json")
            .expect("bundled One theme family")
            .expect("One theme bytes");
        cx.update(|cx| {
            theme_settings::load_user_theme(&theme::ThemeRegistry::global(cx), &one)
                .expect("valid bundled palettes");
        });
    }

    /// STYLE-APPEAR-1 (`Parameters.cpp:7040-7100`, `Notepad_plus.cpp:8795-8835`): `DarkMode`'s
    /// `enable` paints the dark styles, read from `themes/<darkThemeName>`, which the Style
    /// Configurator then saves to; `enableWindowsMode` follows the system's mode; `enable` off
    /// paints the light styles whatever the system's mode.
    #[gpui::test]
    async fn the_dark_mode_fields_choose_the_styles(cx: &mut gpui::TestAppContext) {
        use theme::ActiveTheme as _;
        let (_folder, path) = crate::highlight::tests::file("a.c", "int x;\n");
        let (_, _, _editor) = crate::highlight::tests::window_with(path, cx).await;
        cx.run_until_parked();
        load_zed_test_palettes(cx);
        let folder = cx.update(|cx| cx.global::<Themes>().folder.clone());
        let mut obsidian = StylersFile::parse(crate::highlight::DARK).expect("parses");
        let marker = npp_core::formats::stylers::Colour::from_attribute("123456");
        obsidian
            .stylers
            .widgets
            .iter_mut()
            .filter(|style| style.id == i32::from(STYLE_DEFAULT))
            .for_each(|style| style.bg = marker);
        std::fs::create_dir_all(folder.join(THEMES)).expect("themes");
        std::fs::write(
            folder.join(THEMES).join("Obsidian.xml"),
            obsidian.to_bytes(),
        )
        .expect("write");
        let set = |pairs: &[(&str, &str)], cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                let preferences = cx.global_mut::<crate::preferences::Preferences>();
                for (attr, raw) in pairs {
                    assert!(preferences.change("DarkMode", Some(attr), raw), "{attr}");
                }
                crate::preferences::apply(cx);
            });
            cx.run_until_parked();
        };
        let system = |dark: bool, cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                *theme::SystemAppearance::global_mut(cx) = theme::SystemAppearance(if dark {
                    theme::Appearance::Dark
                } else {
                    theme::Appearance::Light
                });
                theme_settings::reload_theme(cx);
            });
            cx.run_until_parked();
        };
        let dark = |cx: &mut gpui::TestAppContext| cx.update(|cx| crate::highlight::current(cx).1);
        let editor_background =
            |cx: &mut gpui::TestAppContext| cx.update(|cx| cx.theme().colors().editor_background);
        system(false, cx);
        assert_eq!(cx.update(|cx| cx.theme().name.clone()), ZED_LIGHT);
        assert_eq!(editor_background(cx), hsla([0xfa, 0xfa, 0xfa]));
        system(true, cx);
        assert!(dark(cx), "a new profile follows the system");
        assert_eq!(cx.update(|cx| cx.theme().name.clone()), ZED_DARK);
        assert_eq!(editor_background(cx), hsla([0x28, 0x2c, 0x33]));
        set(&[("enableWindowsMode", "no"), ("enable", "no")], cx);
        system(true, cx);
        assert!(!dark(cx), "dark mode off: light, whatever the system");
        set(&[("enable", "yes"), ("darkThemeName", "Obsidian.xml")], cx);
        assert!(dark(cx));
        let painted_bg = cx.update(|cx| {
            crate::highlight::current(cx)
                .0
                .dark
                .widgets
                .iter()
                .find(|style| style.id == i32::from(STYLE_DEFAULT))
                .map(|style| style.bg)
        });
        assert_eq!(
            painted_bg,
            Some(marker),
            "the dark theme read from themes/Obsidian.xml"
        );
        assert_eq!(editor_background(cx), hsla([0x12, 0x34, 0x56]));
        let saved = cx.update(|cx| save_path(cx.global::<Themes>(), true));
        assert_eq!(saved, folder.join(THEMES).join("Obsidian.xml"));
        set(&[("enable", "no"), ("enableWindowsMode", "yes")], cx);
        assert!(dark(cx), "the system's mode, dark");
        system(false, cx);
        assert!(!dark(cx), "the system's mode, light");
    }

    /// `DarkMode colorTone` and `customColor*` colour the dark theme's tab bar, tabs, status
    /// bar, panels, text and borders (`preferences::dark_chrome`); the light theme keeps Zed's.
    #[gpui::test]
    async fn the_dark_tone_colours_the_dark_chrome(cx: &mut gpui::TestAppContext) {
        use theme::ActiveTheme as _;
        let (_folder, path) = crate::highlight::tests::file("a.c", "int x;\n");
        let (_, _, _editor) = crate::highlight::tests::window_with(path, cx).await;
        cx.run_until_parked();
        load_zed_test_palettes(cx);
        let set = |pairs: &[(&str, &str)], cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                let preferences = cx.global_mut::<crate::preferences::Preferences>();
                for (attr, raw) in pairs {
                    assert!(preferences.change("DarkMode", Some(attr), raw), "{attr}");
                }
                crate::preferences::apply(cx);
            });
            cx.run_until_parked();
        };
        let chrome = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                let colors = cx.theme().colors();
                [
                    colors.tab_bar_background,
                    colors.tab_active_background,
                    colors.tab_inactive_background,
                    colors.status_bar_background,
                    colors.panel_background,
                    colors.text,
                    colors.text_muted,
                    colors.border,
                    colors.text_disabled,
                    colors.border_focused,
                    colors.border_disabled,
                    colors.element_hover,
                    colors.ghost_element_hover,
                ]
            })
        };
        let rgb = |c: u32| -> Hsla { gpui::rgb(c).into() };
        set(&[("enableWindowsMode", "no"), ("enable", "yes")], cx);
        assert_eq!(cx.update(|cx| cx.theme().name.clone()), ZED_DARK);
        set(&[("colorTone", "1")], cx);
        assert_eq!(cx.update(|cx| cx.theme().name.clone()), DARK);
        assert_eq!(
            chrome(cx),
            [
                rgb(0x302020),
                rgb(0x483838),
                rgb(0x302020),
                rgb(0x302020),
                rgb(0x302020),
                rgb(0xE0E0E0),
                rgb(0xC0C0C0),
                rgb(0x908080),
                rgb(0x808080),
                rgb(0xAB9B9B),
                rgb(0x584848),
                rgb(0x554545),
                rgb(0x554545),
            ]
        );
        set(
            &[
                ("colorTone", "32"),
                ("customColorTop", &0x0011_2233u32.to_string()),
            ],
            cx,
        );
        assert_eq!(chrome(cx)[0], rgb(0x332211), "customColorTop, a COLORREF");
        set(&[("enable", "no")], cx);
        assert_eq!(cx.update(|cx| cx.theme().name.clone()), ZED_LIGHT);
        assert_ne!(chrome(cx)[0], rgb(0x332211), "the light theme is Zed's");
    }

    #[test]
    fn startup_merges_older_user_stylers_and_backs_up_prior_file() {
        let (_dir, folder, root) = settings_root();
        let prior = concat!(
            "<NotepadPlus modelDate=\"20200101\">\n",
            "  <LexerStyles>\n",
            "    <LexerType name=\"c\" desc=\"C\" ext=\"\">\n",
            "      <WordsStyle name=\"DEFAULT\" styleID=\"11\" fgColor=\"123456\" bgColor=\"FFFFFF\" />\n",
            "    </LexerType>\n",
            "  </LexerStyles>\n",
            "  <GlobalStyles>\n",
            "    <WidgetStyle name=\"Default Style\" styleID=\"32\" fgColor=\"654321\" bgColor=\"FAFAFA\" fontName=\"Lilex\" fontStyle=\"0\" fontSize=\"11\" />\n",
            "  </GlobalStyles>\n",
            "</NotepadPlus>\n",
        );
        std::fs::write(folder.join("stylers.xml"), prior).expect("write old stylers");
        std::fs::write(folder.join("stylers.xml.bak-19990101"), b"old backup")
            .expect("write old backup");

        let mut notices = Notices::default();
        let (defaults, _files) = load(&root, &Choice::default(), &mut notices);
        assert!(notices.0.is_empty(), "{:?}", notices.0);

        let date = local_yyyymmdd().expect("local date");
        let backup = folder.join(format!("stylers.xml.bak-{date}"));
        assert!(backup.is_file(), "backup created at {}", backup.display());
        assert_eq!(
            std::fs::read_to_string(&backup).expect("read backup"),
            prior,
            "backup matches pre-merge bytes"
        );
        assert!(
            !folder.join("stylers.xml.bak-19990101").exists(),
            "older backup pruned"
        );

        let upgraded = std::fs::read_to_string(folder.join("stylers.xml")).expect("read upgraded");
        assert!(
            upgraded.contains("modelDate=\"20260525\""),
            "modelDate updated"
        );
        assert_eq!(
            defaults
                .light
                .widget("Default Style")
                .expect("default")
                .fg
                .rgb(),
            Some([0x65, 0x43, 0x21]),
            "user customization preserved"
        );
        assert!(
            defaults.light.lexer("rust").is_some(),
            "missing model lexers merged"
        );
    }

    #[test]
    fn upgrade_stylers_from_model_preserves_concurrent_save() {
        let (_dir, folder, root) = settings_root();
        let old = concat!(
            "<NotepadPlus modelDate=\"20200101\">\n",
            "  <LexerStyles/>\n",
            "  <GlobalStyles/>\n",
            "</NotepadPlus>\n",
        );
        let concurrent = concat!(
            "<NotepadPlus modelDate=\"20260525\">\n",
            "  <LexerStyles/>\n",
            "  <GlobalStyles>\n",
            "    <WidgetStyle name=\"Default Style\" styleID=\"32\" fgColor=\"ABCDEF\" bgColor=\"123456\" />\n",
            "  </GlobalStyles>\n",
            "</NotepadPlus>\n",
        );
        std::fs::write(folder.join("stylers.xml"), old).expect("write old stylers");

        upgrade_stylers_from_model_with(&root, || {
            root.write(Path::new(STYLERS), concurrent.as_bytes())
                .expect("concurrent save");
        });

        let on_disk = std::fs::read_to_string(folder.join("stylers.xml")).expect("read stylers");
        assert_eq!(
            on_disk, concurrent,
            "concurrent save must not be overwritten"
        );
        let date = local_yyyymmdd().expect("local date");
        assert_eq!(
            std::fs::read_to_string(folder.join(format!("stylers.xml.bak-{date}")))
                .expect("daily backup kept intact"),
            old,
            "daily backup must remain intact instead of risking deletion of a winner's backup"
        );
    }

    #[test]
    fn upgrade_stylers_from_model_refuses_non_regular_backup_path() {
        let (_dir, folder, root) = settings_root();
        let old = concat!(
            "<NotepadPlus modelDate=\"20200101\">\n",
            "  <LexerStyles/>\n",
            "  <GlobalStyles/>\n",
            "</NotepadPlus>\n",
        );
        let date = local_yyyymmdd().expect("local date");
        let backup_path = folder.join(format!("stylers.xml.bak-{date}"));
        std::fs::write(folder.join("stylers.xml"), old).expect("write old stylers");

        // Directory at the daily backup path must cause upgrade to abort without modifying stylers.xml.
        std::fs::create_dir(&backup_path).expect("create dir at backup path");
        upgrade_stylers_from_model_with(&root, || {});
        assert_eq!(
            std::fs::read_to_string(folder.join("stylers.xml")).expect("read stylers"),
            old
        );
        std::fs::remove_dir(&backup_path).expect("remove dir");

        // Symlink at the daily backup path must also cause upgrade to abort without modifying stylers.xml.
        let target = folder.join("elsewhere.xml");
        std::fs::write(&target, "secret").expect("write symlink target");
        std::os::unix::fs::symlink(&target, &backup_path).expect("create symlink");
        upgrade_stylers_from_model_with(&root, || {});
        assert_eq!(
            std::fs::read_to_string(folder.join("stylers.xml")).expect("read stylers"),
            old
        );
        assert_eq!(
            std::fs::read_to_string(&target).expect("symlink target untouched"),
            "secret"
        );
    }

    #[test]
    fn upgrade_stylers_from_model_never_overwrites_or_removes_existing_daily_backup() {
        let (_dir, folder, root) = settings_root();
        let old = concat!(
            "<NotepadPlus modelDate=\"20200101\">\n",
            "  <LexerStyles/>\n",
            "  <GlobalStyles/>\n",
            "</NotepadPlus>\n",
        );
        let concurrent = concat!(
            "<NotepadPlus modelDate=\"20260525\">\n",
            "  <LexerStyles/>\n",
            "  <GlobalStyles>\n",
            "    <WidgetStyle name=\"Default Style\" styleID=\"32\" fgColor=\"ABCDEF\" bgColor=\"123456\" />\n",
            "  </GlobalStyles>\n",
            "</NotepadPlus>\n",
        );
        let date = local_yyyymmdd().expect("local date");
        let backup_rel = format!("stylers.xml.bak-{date}");
        let existing_backup = "<NotepadPlus modelDate=\"20190101\"/>\n";
        std::fs::write(folder.join("stylers.xml"), old).expect("write old stylers");

        // Case 1: daily backup appears concurrently (e.g. published by another writer) before
        // seed_private + write_observed abort; it must be neither overwritten nor removed.
        upgrade_stylers_from_model_with(&root, || {
            root.write_private(Path::new(&backup_rel), existing_backup.as_bytes())
                .expect("concurrent backup");
            root.write(Path::new(STYLERS), concurrent.as_bytes())
                .expect("concurrent stylers");
        });

        assert_eq!(
            std::fs::read_to_string(folder.join("stylers.xml")).expect("read stylers"),
            concurrent
        );
        assert_eq!(
            std::fs::read_to_string(folder.join(&backup_rel)).expect("read backup"),
            existing_backup,
            "existing daily backup must never be overwritten or removed on abort"
        );
    }

    #[test]
    fn upgrade_stylers_from_model_backs_up_newer_revision_after_stale_backup() {
        let (_dir, folder, root) = settings_root();
        let rev_a = concat!(
            "<NotepadPlus modelDate=\"20200101\">\n",
            "  <LexerStyles/>\n",
            "  <GlobalStyles>\n",
            "    <WidgetStyle name=\"Default Style\" styleID=\"32\" fgColor=\"111111\" bgColor=\"222222\" />\n",
            "  </GlobalStyles>\n",
            "</NotepadPlus>\n",
        );
        let rev_b = concat!(
            "<NotepadPlus modelDate=\"20200102\">\n",
            "  <LexerStyles/>\n",
            "  <GlobalStyles>\n",
            "    <WidgetStyle name=\"Default Style\" styleID=\"32\" fgColor=\"333333\" bgColor=\"444444\" />\n",
            "  </GlobalStyles>\n",
            "</NotepadPlus>\n",
        );
        std::fs::write(folder.join("stylers.xml"), rev_a).expect("write rev A");

        // Upgrade 1 reads rev A, pauses while user saves upgradeable rev B, then resumes:
        // it seeds the daily backup with A and aborts write_observed without clobbering B.
        upgrade_stylers_from_model_with(&root, || {
            root.write(Path::new(STYLERS), rev_b.as_bytes())
                .expect("save rev B");
        });
        assert_eq!(
            std::fs::read_to_string(folder.join("stylers.xml")).expect("read rev B"),
            rev_b
        );

        // Upgrade 2 runs the same day on rev B: it must NOT treat rev A's backup as rev B's,
        // must back up rev B before replacing stylers.xml, and prune the stale rev A backup.
        upgrade_stylers_from_model_with(&root, || {});
        let upgraded = std::fs::read_to_string(folder.join("stylers.xml")).expect("read upgraded");
        assert!(upgraded.contains("fgColor=\"333333\""), "rev B merged");
        assert!(
            upgraded.contains("modelDate=\"20260525\""),
            "modelDate bumped"
        );

        let backups: Vec<String> = std::fs::read_dir(&folder)
            .expect("list settings folder")
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| is_stylers_backup_name(name))
            .collect();
        assert_eq!(backups.len(), 1, "exactly one backup kept after upgrade");
        assert_eq!(
            std::fs::read_to_string(folder.join(&backups[0])).expect("read backup"),
            rev_b,
            "backup must hold the exact revision B bytes that were replaced"
        );
    }

    #[test]
    fn backup_names_require_ascii_dates_and_lowercase_hex_at_every_position() {
        for suffix in ["20261213", "20261213-0123456789abcdef"] {
            let prefix = "stylers.xml.bak-";
            assert!(is_stylers_backup_name(&format!("{prefix}{suffix}")));
            // 1df3fa81: include characters that straddle byte 8 without changing the length.
            for invalid in ["A", " ", "é", "界", "🗒"] {
                for start in 0..=suffix.len() - invalid.len() {
                    let mut altered = suffix.to_owned();
                    altered.replace_range(start..start + invalid.len(), invalid);
                    assert!(!is_stylers_backup_name(&format!("{prefix}{altered}")));
                }
            }
        }
    }
}
