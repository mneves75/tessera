//! The user's styles and themes (M4 ticket 5; chapter `docs/spec/02-formats/stylers.md`,
//! STYLE-USER-1, STYLE-GLOBAL-4, STYLE-THEME-1..3): the styles files read from Tessera's settings
//! folder, the Zed theme built from their global styles (ADR 0017), and the theme import.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Hsla, TaskExt as _};
use npp_core::{
    formats::{
        FormatError, MAX_FILE_BYTES,
        langs::{LangType, Langs},
        stylers::{Stylers, StylersFile},
    },
    lexer_setup,
    theme::global_colours,
    view_style::{STYLE_DEFAULT, ViewStyles},
};

use crate::highlight::Defaults;

/// Why an imported file was refused (STYLE-THEME-3).
#[derive(Debug)]
pub enum Refusal {
    /// The file could not be read or copied.
    Io(std::io::Error),
    /// It is not a styles file `StylersFile::parse` accepts: blank, malformed or too large.
    Format(FormatError),
    /// The file it would replace is a link out of its folder in the settings folder, to this
    /// place.
    Outside(PathBuf),
    /// Its extension is not `.xml`, so start-up would not list it.
    NotXml,
    /// The atomic write failed.
    Save(safe_save::SaveError),
}

impl std::error::Error for Refusal {}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Io(error) => write!(f, "{error}"),
            Refusal::Format(error) => write!(f, "not a styles file: {error}"),
            Refusal::Outside(place) => {
                write!(
                    f,
                    "the file there leads out of the settings folder, to {}",
                    place.display()
                )
            }
            Refusal::Save(error) => write!(f, "{error}"),
            Refusal::NotXml => write!(f, "not an .xml file"),
        }
    }
}

/// The styles Tessera paints with, read from the settings `folder` (STYLE-USER-1). The light
/// styles are `stylers.xml`, seeded from the model when missing (`Parameters.cpp:1525-1530`); the
/// dark are the user's `themes/DarkModeDefault.xml` when there is one (STYLE-APPEAR-1). A file
/// that cannot be read or does not parse leaves the shipped styles: upstream says so in a message
/// box and keeps none of it (`:1539-1557`); Tessera, with no window yet, logs it. The `themes`
/// folder is made too, ahead of M7. The files read come back too, for the Style Configurator's
/// save: the dark one is the shipped theme when the user has none.
pub fn load(folder: &Path) -> (Defaults, Files) {
    let mut defaults = Defaults::shipped();
    let mut files = Files {
        light: None,
        dark: Some(StylersFile::parse(crate::highlight::DARK).expect("shipped theme parses")),
    };
    if let Err(error) = std::fs::create_dir_all(folder.join(THEMES)) {
        log::error!("making {}: {error}", folder.join(THEMES).display());
    }
    let stylers = folder.join("stylers.xml");
    // Only where no entry is, a link leading nowhere included, and through the confined writer,
    // so a link planted meanwhile is not followed either.
    let missing = std::fs::symlink_metadata(&stylers)
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
    if missing && let Err(error) = write_confined(folder, &stylers, crate::highlight::STYLERS) {
        log::error!("seeding {}: {error}", stylers.display());
    }
    defaults.udls = crate::udls::load(folder);
    files.light = read(&stylers);
    if let Some(file) = &files.light {
        defaults.light = file.stylers.clone();
    }
    let dark = dark_path(folder);
    if dark.exists() {
        files.dark = read(&dark);
        if let Some(file) = &files.dark {
            defaults.dark = file.stylers.clone();
        }
    }
    (defaults, files)
}

/// The styles files as read, light and dark; `None` for one that failed to load, which the Style
/// Configurator never saves over.
pub struct Files {
    pub light: Option<StylersFile>,
    pub dark: Option<StylersFile>,
}

/// Where the dark styles are read and saved: the user's `themes/DarkModeDefault.xml`. An
/// installed theme saves to the user's themes folder under its own file name
/// (`Notepad_plus_Window.cpp:261-273`, `Parameters.cpp:8932-8937`).
fn dark_path(folder: &Path) -> PathBuf {
    folder.join(THEMES).join("DarkModeDefault.xml")
}

/// Where an appearance's styles are saved (STYLE-CONF-6).
pub fn save_path(folder: &Path, dark: bool) -> PathBuf {
    if dark {
        dark_path(folder)
    } else {
        folder.join("stylers.xml")
    }
}

/// The settings folder's themes, `themes/` as Notepad++ names it.
const THEMES: &str = "themes";

/// A styles file, or `None` with the reason logged.
fn read(path: &Path) -> Option<StylersFile> {
    match parse(path) {
        Ok(file) => Some(file),
        Err(error) => {
            log::error!("Load \"{}\" failed: {error}", path.display());
            None
        }
    }
}

/// `path` parsed as a styles file, its size checked before it is read.
fn parse(path: &Path) -> Result<StylersFile, Refusal> {
    parse_bytes(path).map(|(_, file)| file)
}

/// [`parse`], with the bytes read.
fn parse_bytes(path: &Path) -> Result<(Vec<u8>, StylersFile), Refusal> {
    let bytes = read_limited(path, MAX_FILE_BYTES)?;
    let file = StylersFile::parse(&bytes).map_err(Refusal::Format)?;
    Ok((bytes, file))
}

/// The bytes of the regular file at `path`, at most `limit` of them: a settings file Tessera
/// reads (styles, themes, UDLs). It is opened without waiting (`O_NONBLOCK`) and anything the
/// handle shows is not a regular file (a FIFO, a device such as `/dev/zero`, a folder) is refused
/// before a byte is read; the limit holds while reading from that one handle, so a file that
/// grows or is swapped is still bounded.
pub(crate) fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>, Refusal> {
    read_limited_with(path, limit, &mut || {})
}

/// [`read_limited`], with `before_open` run just before the file is opened: the window another
/// program can use to swap the file, which a test plays.
fn read_limited_with(
    path: &Path,
    limit: usize,
    before_open: &mut dyn FnMut(),
) -> Result<Vec<u8>, Refusal> {
    use std::io::Read as _;
    let not_a_file = || {
        Refusal::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ))
    };
    before_open();
    // O_NONBLOCK: opening a FIFO would wait for a writer. The handle's own kind decides, so a
    // file swapped after any earlier look is judged as opened. A regular file reads the same.
    let file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .map_err(Refusal::Io)?
    };
    if !file.metadata().map_err(Refusal::Io)?.is_file() {
        return Err(not_a_file());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(Refusal::Io)?;
    if bytes.len() > limit {
        return Err(Refusal::Format(FormatError::TooLarge(bytes.len())));
    }
    Ok(bytes)
}

/// `IDM_SETTING_IMPORTSTYLETHEMES` (STYLE-THEME-3): copies `source` into the settings `folder`'s
/// `themes`, under its own file name, replacing a file of that name as upstream's `CopyFile`
/// does (`Notepad_plus.cpp:7261-7300`). Upstream copies without reading; Tessera first refuses a
/// file that is no styles file, so a theme it lists always loads. A file that already is the
/// target is left as it is. The bytes go in through `safe_save`, and never through a link out of
/// `themes`.
pub fn import(folder: &Path, source: &Path) -> Result<PathBuf, Refusal> {
    if !is_theme_file(source) {
        return Err(Refusal::NotXml);
    }
    let (bytes, _) = parse_bytes(source)?;
    let name = source.file_name().ok_or_else(|| {
        Refusal::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "no file name",
        ))
    })?;
    let themes = folder.join(THEMES);
    std::fs::create_dir_all(&themes).map_err(Refusal::Io)?;
    let target = themes.join(name);
    // A theme imported from `themes` itself is already there, and is not rewritten.
    let same = |a: &Path, b: &Path| {
        let (Some(a), Some(b)) = (safe_save::FileId::of(a), safe_save::FileId::of(b)) else {
            return false;
        };
        a.is(&b)
    };
    if same(source, &target) {
        return Ok(target);
    }
    write_confined(folder, &target, &bytes)?;
    Ok(target)
}

/// The Style Configurator's save (STYLE-CONF-6): `bytes` written to the appearance's styles file
/// in the settings `folder` ([`save_path`]), never through a link out of its folder.
pub fn save_styles(folder: &Path, dark: bool, bytes: &[u8]) -> Result<PathBuf, Refusal> {
    let target = save_path(folder, dark);
    write_confined(folder, &target, bytes)?;
    Ok(target)
}

/// Writes `bytes` to `target`, a file of the settings `folder`, through `safe_save`, never
/// through a link: one at the file or a linked folder under `folder` is refused (`Outside` when
/// it leads out), whether it is there when the save starts or swapped in before the bytes land.
fn write_confined(folder: &Path, target: &Path, bytes: &[u8]) -> Result<(), Refusal> {
    write_confined_with(folder, target, bytes, &mut || {})
}

/// [`write_confined`], with `between` run after the confinement is settled and before the
/// write: the window another program can use, which a test plays.
fn write_confined_with(
    folder: &Path,
    target: &Path,
    bytes: &[u8],
    between: &mut dyn FnMut(),
) -> Result<(), Refusal> {
    let unresolved = || {
        Refusal::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "the settings folder cannot be resolved",
        ))
    };
    let relative = target
        .parent()
        .and_then(|parent| parent.strip_prefix(folder).ok())
        .ok_or_else(unresolved)?;
    let name = target.file_name().ok_or_else(unresolved)?;
    let expected = folder.canonicalize().map_err(Refusal::Io)?.join(relative);
    // Bound first, nothing followed: a link at the file or on the way out of `folder` is refused
    // here, and one put there later fails the write, which resolves the path again and finds
    // another folder or entry than the bound ones (`FileBinding::unfollowed`).
    let binding = safe_save::FileBinding::unfollowed(&expected, name).map_err(|error| {
        match safe_save::resolved(target).filter(|place| place.parent() != Some(&expected)) {
            Some(place) => Refusal::Outside(place),
            None => Refusal::Save(error),
        }
    })?;
    between();
    safe_save::write_atomically(&expected.join(name), bytes, &binding).map_err(Refusal::Save)?;
    Ok(())
}

/// A file the theme list takes: an `.xml` one (`Notepad_plus_Window.cpp:215-240`), which is also
/// what the import panel filters to (`NppCommands.cpp:3452`).
fn is_theme_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
}

/// The settings folder and the theme list (STYLE-THEME-2) for the app.
pub struct Themes {
    pub folder: PathBuf,
    pub list: Vec<npp_core::theme::Theme>,
    pub files: Files,
}

impl gpui::Global for Themes {}

/// Sets the theme list up from the settings `folder` and returns its styles (STYLE-USER-1,
/// STYLE-THEME-2). The user themes are the folder's `*.xml` files
/// (`Notepad_plus_Window.cpp:215-240`), by name. No installed themes are listed: the app bundle
/// ships no `themes` folder yet.
pub fn init(folder: &Path, cx: &mut App) -> Defaults {
    let (defaults, read) = load(folder);
    let themes = folder.join(THEMES);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&themes)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| is_theme_file(path))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let list =
        npp_core::theme::theme_list(&folder.join("stylers.xml"), Some((&themes, &files)), &[]);
    cx.set_global(Themes {
        folder: folder.to_owned(),
        list,
        files: read,
    });
    defaults
}

/// `IDM_SETTING_IMPORTSTYLETHEMES` for the chosen files (STYLE-THEME-3): each accepted file is
/// copied, and listed when its name is new (`NppCommands.cpp:3449-3472`). Returns the refused
/// files and why.
pub fn import_files(paths: &[PathBuf], cx: &mut App) -> Vec<(PathBuf, Refusal)> {
    let mut refused = Vec::new();
    let themes = cx.global_mut::<Themes>();
    for path in paths {
        match import(&themes.folder, path) {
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
pub fn import_command(window: &mut gpui::Window, cx: &mut gpui::Context<workspace::Workspace>) {
    let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: None,
    });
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

/// `STYLE_LINENUMBER` and `STYLE_INDENTGUIDE` (`Scintilla.h`), set after `SCI_STYLECLEARALL`
/// (`ScintillaEditView.cpp:1750-1760`, `:2154-2174`), so a missing one is Default Style.
const STYLE_LINENUMBER: u8 = 33;
const STYLE_INDENTGUIDE: u8 = 37;

/// Zed's theme for one appearance's styles (STYLE-GLOBAL-4, ADR 0017): Zed's own theme of that
/// appearance with the editor's colours replaced and an empty syntax table, so grammars add none.
fn zed_theme(
    name: &str,
    base: &theme::Theme,
    appearance: theme::Appearance,
    stylers: &Stylers,
    langs: &Langs,
) -> theme::Theme {
    let view = ViewStyles::from_calls(&lexer_setup::define_doc_type(
        LangType::Text,
        langs,
        stylers,
        None,
    ));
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

/// STYLE-FONT-1 and -2: Default Style's face, Courier New and a face that is not installed
/// mapped to Menlo, and its size in Windows points times 96/72.
fn buffer_font(stylers: &Stylers, langs: &Langs, cx: &App) -> (String, f32) {
    let view = ViewStyles::from_calls(&lexer_setup::define_doc_type(
        LangType::Text,
        langs,
        stylers,
        None,
    ));
    let default = view.style(STYLE_DEFAULT);
    let face = match default.font.as_deref() {
        None | Some("") | Some("Courier New") => "Menlo".to_owned(),
        Some(face) if cx.text_system().all_font_names().iter().any(|n| n == face) => {
            face.to_owned()
        }
        Some(_) => "Menlo".to_owned(),
    };
    // Scintilla's own default size is 10 points (`Style.h:50`).
    let points = default.size.filter(|size| *size > 0).unwrap_or(10);
    (face, (points as f32 * 96. / 72.).round())
}

/// Puts `defaults`' themes in Zed's registry and selects them by the system appearance, with
/// the buffer font of the styles `dark` names.
pub fn apply(defaults: &Defaults, dark: bool, cx: &mut App) {
    let registry = theme::ThemeRegistry::global(cx);
    let base = |name: &str| {
        registry
            .get(name)
            .or_else(|_| registry.get(theme::DEFAULT_DARK_THEME))
            .map(|theme| theme.as_ref().clone())
    };
    let (Ok(light_base), Ok(dark_base)) = (base("One Light"), base(theme::DEFAULT_DARK_THEME))
    else {
        log::error!("no Zed theme to build Tessera's on");
        return;
    };
    registry.insert_themes([
        zed_theme(
            LIGHT,
            &light_base,
            theme::Appearance::Light,
            &defaults.light,
            &defaults.langs,
        ),
        zed_theme(
            DARK,
            &dark_base,
            theme::Appearance::Dark,
            &defaults.dark,
            &defaults.langs,
        ),
    ]);
    let stylers = if dark {
        &defaults.dark
    } else {
        &defaults.light
    };
    let (face, size) = buffer_font(stylers, &defaults.langs, cx);
    cx.update_global::<settings::SettingsStore, _>(|store, cx| {
        store.update_user_settings(cx, |content| {
            content.theme.theme = Some(settings::ThemeSelection::Dynamic {
                mode: settings::ThemeAppearanceMode::System,
                light: settings::ThemeName(LIGHT.into()),
                dark: settings::ThemeName(DARK.into()),
            });
            content.theme.buffer_font_family = Some(settings::FontFamilyName(face.into()));
            content.theme.buffer_font_size = Some(settings::FontSize(size));
        });
    });
    theme_settings::reload_theme(cx);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const MODEL: &[u8] = include_bytes!("../../npp_core/tests/fixtures/npp/stylers.model.xml");

    /// STYLE-THEME-2 and -3: the list starts with the user `stylers.xml` and the user themes;
    /// an import copies every accepted file and lists the new names only
    /// (`NppCommands.cpp:3449-3472`), and says which files it refused.
    #[gpui::test]
    fn import_lists_new_names(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(folder.path().join("themes")).expect("themes");
        std::fs::write(folder.path().join("themes/Old.xml"), MODEL).expect("old");
        let sources = tempfile::tempdir().expect("sources");
        let other = tempfile::tempdir().expect("other");
        let mine = sources.path().join("Mine.xml");
        let again = other.path().join("Mine.xml");
        let bad = sources.path().join("Bad.xml");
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
        cx.update(|cx| init(folder.path(), cx));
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
        assert!(folder.path().join("themes/Mine.xml").exists());
    }

    /// STYLE-THEME-3: importing a theme from the user `themes` folder itself, by any spelling,
    /// names the file it would replace; the import leaves that file as it is, not rewritten: the
    /// same inode, so a hard link to it still shares it.
    #[test]
    fn reimporting_an_installed_theme_keeps_it() {
        use std::os::unix::fs::MetadataExt as _;
        let folder = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(folder.path().join("themes")).expect("themes");
        let mine = folder.path().join("themes/Mine.xml");
        std::fs::write(&mine, MODEL).expect("mine");
        let inode = |path: &Path| std::fs::metadata(path).expect("there").ino();
        let before = inode(&mine);
        assert_eq!(import(folder.path(), &mine).expect("imported"), mine);
        let spelled = folder.path().join("themes/../themes/Mine.xml");
        import(folder.path(), &spelled).expect("imported");
        assert_eq!(inode(&mine), before, "not rewritten");
        assert_eq!(std::fs::read(&mine).expect("still there"), MODEL);
    }

    /// STYLE-THEME-3: a theme in the user `themes` folder that is a link out of it is not written
    /// through: the import is refused and the link's target keeps its bytes.
    #[test]
    fn import_never_writes_through_a_link_out_of_themes() {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(folder.path().join("themes")).expect("themes");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let victim = elsewhere.path().join("victim.xml");
        std::fs::write(&victim, b"keep").expect("victim");
        std::os::unix::fs::symlink(&victim, folder.path().join("themes/Mine.xml")).expect("link");
        let sources = tempfile::tempdir().expect("sources");
        let mine = sources.path().join("Mine.xml");
        std::fs::write(&mine, MODEL).expect("mine");
        assert!(matches!(
            import(folder.path(), &mine),
            Err(Refusal::Outside(_))
        ));
        assert_eq!(std::fs::read(&victim).expect("victim"), b"keep");
    }

    /// STYLE-CONF-6: a styles file that is a link out of the settings folder, or sits in a linked
    /// `themes` folder that leads out, is not written through: the save is refused and the
    /// link's target keeps its bytes.
    #[test]
    fn save_never_writes_through_a_link_out_of_the_settings_folder() {
        let folder = tempfile::tempdir().expect("folder");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let victim = elsewhere.path().join("victim.xml");
        std::fs::write(&victim, b"keep").expect("victim");
        std::os::unix::fs::symlink(&victim, folder.path().join("stylers.xml")).expect("link");
        std::os::unix::fs::symlink(elsewhere.path(), folder.path().join("themes")).expect("link");
        let dark = elsewhere.path().join("DarkModeDefault.xml");
        std::fs::write(&dark, b"keep").expect("dark");
        for appearance in [false, true] {
            assert!(matches!(
                save_styles(folder.path(), appearance, MODEL),
                Err(Refusal::Outside(_))
            ));
        }
        assert_eq!(std::fs::read(&victim).expect("victim"), b"keep");
        assert_eq!(std::fs::read(&dark).expect("dark"), b"keep");
        let plain = tempfile::tempdir().expect("plain");
        std::fs::create_dir_all(plain.path().join("themes")).expect("themes");
        for appearance in [false, true] {
            let path = save_styles(plain.path(), appearance, MODEL).expect("saved");
            assert_eq!(std::fs::read(path).expect("saved"), MODEL);
        }
    }

    /// STYLE-CONF-6, STYLE-THEME-3: confinement holds when the bytes are written, not only when
    /// it is checked. A link to a file outside swapped in for the styles file, or a linked folder
    /// swapped in for `themes`, between the check and the write is not written through.
    #[test]
    fn a_link_swapped_in_after_the_check_is_not_written_through() {
        let folder = tempfile::tempdir().expect("folder");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let victim = elsewhere.path().join("victim.xml");
        std::fs::write(&victim, b"keep").expect("victim");
        let stylers = folder.path().join("stylers.xml");
        std::fs::write(&stylers, b"old").expect("stylers");
        let swapped = write_confined_with(folder.path(), &stylers, MODEL, &mut || {
            std::fs::remove_file(&stylers).expect("remove");
            std::os::unix::fs::symlink(&victim, &stylers).expect("link");
        });
        assert!(swapped.is_err(), "{swapped:?}");
        assert_eq!(std::fs::read(&victim).expect("victim"), b"keep");

        let themes = folder.path().join(THEMES);
        std::fs::create_dir_all(&themes).expect("themes");
        let dark = dark_path(folder.path());
        std::fs::write(&dark, b"old").expect("dark");
        let outside = elsewhere.path().join("DarkModeDefault.xml");
        std::fs::write(&outside, b"keep").expect("outside");
        let swapped = write_confined_with(folder.path(), &dark, MODEL, &mut || {
            std::fs::rename(&themes, folder.path().join("themes.moved")).expect("move");
            std::os::unix::fs::symlink(elsewhere.path(), &themes).expect("link");
        });
        assert!(swapped.is_err(), "{swapped:?}");
        assert_eq!(std::fs::read(&outside).expect("outside"), b"keep");
    }

    /// STYLE-USER-1: start-up seeds a missing `stylers.xml` only where none is, never through a
    /// link: a `stylers.xml` that is a link leading nowhere is left alone, its missing target is
    /// not created, and the shipped styles are used.
    #[test]
    fn seeding_never_follows_a_dangling_link() {
        let folder = tempfile::tempdir().expect("folder");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let missing = elsewhere.path().join("created.xml");
        std::os::unix::fs::symlink(&missing, folder.path().join("stylers.xml")).expect("link");
        let (loaded, _) = load(folder.path());
        assert!(!missing.exists(), "the link's target is not created");
        assert!(
            std::fs::symlink_metadata(folder.path().join("stylers.xml"))
                .expect("still there")
                .file_type()
                .is_symlink()
        );
        assert_eq!(loaded.light, Defaults::shipped().light);
    }

    /// STYLE-USER-1, UDL-LOC-1: a settings file swapped for a FIFO just before it is opened is
    /// refused at once; opening never waits for a writer.
    #[test]
    fn a_fifo_swapped_in_before_the_open_is_refused_at_once() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("stylers.xml");
        std::fs::write(&path, MODEL).expect("stylers");
        let swapped = path.clone();
        let refused = within_seconds(move || {
            read_limited_with(&swapped, MAX_FILE_BYTES, &mut || {
                std::fs::remove_file(&swapped).expect("remove");
                let fifo = std::process::Command::new("mkfifo")
                    .arg(&swapped)
                    .status()
                    .expect("mkfifo");
                assert!(fifo.success());
            })
            .is_err()
        });
        assert!(refused, "a FIFO is refused");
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
        let folder = tempfile::tempdir().expect("folder");
        let zero = folder.path().join("Zero.xml");
        std::os::unix::fs::symlink("/dev/zero", &zero).expect("link");
        let refused = within_seconds(move || parse(&zero).is_err());
        assert!(refused, "a device is refused");
        let fifo = folder.path().join("Fifo.xml");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .expect("mkfifo")
                .success()
        );
        let refused = within_seconds(move || parse(&fifo).is_err());
        assert!(refused, "a FIFO is refused");
        let big = folder.path().join("Big.xml");
        std::fs::write(&big, vec![b' '; 11]).expect("big");
        assert!(matches!(
            read_limited(&big, 10),
            Err(Refusal::Format(FormatError::TooLarge(11)))
        ));
        assert_eq!(read_limited(&big, 11).expect("at the limit").len(), 11);
    }

    /// STYLE-THEME-3: only an `.xml` file is imported, the files start-up lists
    /// (`NppCommands.cpp:3452`), so an imported theme is still listed after a restart.
    #[test]
    fn import_takes_xml_only() {
        let folder = tempfile::tempdir().expect("folder");
        let sources = tempfile::tempdir().expect("sources");
        let text = sources.path().join("Mine.txt");
        std::fs::write(&text, MODEL).expect("text");
        assert!(matches!(import(folder.path(), &text), Err(Refusal::NotXml)));
        assert!(!folder.path().join("themes/Mine.txt").exists());
        let upper = sources.path().join("Mine.XML");
        std::fs::write(&upper, MODEL).expect("upper");
        import(folder.path(), &upper).expect("an XML file in any case");
    }

    /// STYLE-USER-1: a missing `stylers.xml` is the model, copied (`Parameters.cpp:1525-1530`);
    /// a present one is read; one that does not parse leaves the shipped styles.
    #[test]
    fn user_stylers_are_read_or_seeded() {
        let folder = tempfile::tempdir().expect("folder");
        let shipped = Defaults::shipped();
        let (loaded, _) = load(folder.path());
        assert_eq!(
            std::fs::read(folder.path().join("stylers.xml")).expect("seeded"),
            MODEL
        );
        assert!(
            folder.path().join("themes").is_dir(),
            "the themes folder exists"
        );
        assert_eq!(loaded.light, shipped.light);

        let own = String::from_utf8(MODEL.to_vec()).expect("utf-8").replacen(
            "bgColor=\"FFFFFF\"",
            "bgColor=\"123456\"",
            1,
        );
        std::fs::write(folder.path().join("stylers.xml"), &own).expect("write");
        let (loaded, _) = load(folder.path());
        assert_ne!(loaded.light, shipped.light, "the user's file is read");
        assert_eq!(
            loaded.light,
            StylersFile::parse(own.as_bytes()).expect("parses").stylers
        );

        std::fs::write(folder.path().join("stylers.xml"), b"<NotepadPlus>").expect("write");
        assert_eq!(
            load(folder.path()).0.light,
            shipped.light,
            "malformed falls back"
        );
    }

    /// STYLE-THEME-3: an import copies a styles file into the user `themes` folder and refuses a
    /// blank, malformed or oversized one, the size checked before anything is read.
    #[test]
    fn import_rejects_blank_malformed_huge() {
        let folder = tempfile::tempdir().expect("folder");
        let sources = tempfile::tempdir().expect("sources");
        let write = |name: &str, bytes: &[u8]| {
            let path = sources.path().join(name);
            std::fs::write(&path, bytes).expect("write");
            path
        };
        let good = write("Mine.xml", MODEL);
        let copied = import(folder.path(), &good).expect("imported");
        assert_eq!(copied, folder.path().join("themes/Mine.xml"));
        assert_eq!(std::fs::read(&copied).expect("copied"), MODEL);

        let blank = write("Blank.xml", b"");
        let malformed = write("Bad.xml", b"<NotepadPlus><LexerStyles>");
        let huge = sources.path().join("Huge.xml");
        std::fs::File::create(&huge)
            .and_then(|file| file.set_len(MAX_FILE_BYTES as u64 + 1))
            .expect("sparse file");
        for path in [&blank, &malformed, &huge] {
            assert!(
                matches!(import(folder.path(), path), Err(Refusal::Format(_))),
                "{path:?} refused"
            );
            let name = path.file_name().expect("a name");
            assert!(
                !folder.path().join("themes").join(name).exists(),
                "{name:?} not copied"
            );
        }
        let missing = sources.path().join("Missing.xml");
        assert!(matches!(
            import(folder.path(), &missing),
            Err(Refusal::Io(_))
        ));
    }
}
