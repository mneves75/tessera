//! Notepad++ v8.9.9's `session.xml` (chapter `docs/spec/02-formats/session.md`).
//!
//! The reader is `NppParameters::getSessionFromXmlTree` (`Parameters.cpp:3416-3755`) and the
//! writer is the document `NppParameters::writeSession` builds (`Parameters.cpp:4830-4959`).
//! Unlike `langs.xml` and `stylers.xml`, Notepad++ writes this file from its model into a new
//! document every time. Tessera does the same, then carries over from the file it read the
//! attributes and elements it does not know (SES-WRITE-2), matched by file name and line, never by
//! position.
//!
//! The file procedures (backup, check, quarantine) stay with the caller; [`load`] and
//! [`before_write`] decide them from the bytes on disk (SES-READ-1, SES-EX-2).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::FormatError;
use super::xml::{Limits, MAX_ELEMENT_ATTRIBUTES, Tree, pugi_int, pugi_llong, pugi_ullong};
use crate::doc::{Eol, UniMode};

/// `SESSION_BACKUP_EXT` (`Parameters.cpp:654`): `session.xml` is copied to this name before each
/// write.
pub const BACKUP_SUFFIX: &str = ".inCaseOfCorruption.bak";

/// A written file that failed its check is moved to this name (`Parameters.cpp:4996`).
pub const FAILED_SUFFIX: &str = ".fail2Load";

/// The reader's bounds for `session.xml` (SES-WRITE-3): very large sessions, about 140,000 tabs,
/// stay readable. The per-element, depth and namespace bounds are the other formats'.
const LIMITS: Limits = Limits {
    attributes: 4_000_000,
    nodes: 4_000_000,
};

/// `MapPosition::_maxPeekLenInKB` (`Parameters.h:102`), the default of `mapKByteInDoc`.
const MAX_PEEK_LEN_IN_KB: i64 = 512;

/// `Session` (`Parameters.h:159-171`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// 0 the main view, 1 the sub view.
    pub active_view: usize,
    pub main_view: View,
    pub sub_view: View,
    /// `<FileBrowser>`. The reader fills it when the element exists; the writer writes it only
    /// when it is `Some` (`_includeFileBrowser`, the caller's choice, `NppIO.cpp:2937`).
    pub file_browser: Option<FileBrowser>,
}

/// `<mainView>` or `<subView>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub active_index: usize,
    pub files: Vec<FileEntry>,
}

/// `sessionFileInfo` (`Parameters.h:123-149`): one tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// The full path, or the untitled name (`new 1`).
    pub file_name: String,
    pub position: Position,
    /// The Language menu's text, kept verbatim (LANG-SESSION-1).
    pub lang: String,
    /// A code page, -1 for none.
    pub encoding: i32,
    pub user_read_only: bool,
    /// Tail -f mode. Never read; the writer stores `userReadOnly` as
    /// `user_read_only && !monitoring` (`Parameters.cpp:4903`).
    pub monitoring: bool,
    /// The snapshot payload, empty when clean. Kept as written: the payload loader confines it
    /// to the backup folder (`Parameters.cpp:3575-3617`).
    pub backup_file_path: String,
    pub original_modified: FileTime,
    /// -1 none, 0 to 4 the tab colours 1 to 5; kept verbatim.
    pub tab_colour: i32,
    pub rtl: bool,
    pub pinned: bool,
    /// Written only when set (`Parameters.cpp:4912-4914`).
    pub untitled_tab_renamed: bool,
    pub map: MapPosition,
    /// Bookmarked lines (`<Mark line>`).
    pub marks: Vec<u64>,
    /// Folded header lines (`<Fold line>`).
    pub folds: Vec<u64>,
    /// Tessera's `tesseraFormat` (config.md CFG-DEV-12): the Unicode mode and EOL mode of the
    /// document a payload holds, so restore gives them back. Written only when set; Notepad++
    /// ignores it, and a session without it restores the payload's own format.
    pub payload_format: Option<PayloadFormat>,
    /// The `<File>` this entry was read from; the writer carries its unknown content.
    /// [`Origin::NONE`] for a new tab. A caller that rebuilds the session passes it through.
    pub origin: Origin,
}

/// The element of a [`SessionFile`]'s source an entry was read from, or none. It is valid only
/// for that file (or a clone of it); the writer ignores one from another file. Origins compare
/// equal: they say where an entry came from, not what it is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Origin(Option<(u64, usize)>);

impl Origin {
    /// Read from no file: a new tab or root.
    pub const NONE: Self = Self(None);
}

impl PartialEq for Origin {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Origin {}

/// Tells one parsed file from another, so an [`Origin`] never names an element of a different
/// file.
static NEXT_FILE_ID: AtomicU64 = AtomicU64::new(1);

impl FileEntry {
    /// An entry with `sessionFileInfo`'s defaults (`Parameters.h:134-148`).
    pub fn new(file_name: impl Into<String>) -> Self {
        Self {
            file_name: file_name.into(),
            position: Position::default(),
            lang: String::new(),
            encoding: -1,
            user_read_only: false,
            monitoring: false,
            backup_file_path: String::new(),
            original_modified: FileTime::default(),
            tab_colour: -1,
            rtl: false,
            pinned: false,
            untitled_tab_renamed: false,
            map: MapPosition::default(),
            marks: Vec::new(),
            folds: Vec::new(),
            payload_format: None,
            origin: Origin::NONE,
        }
    }
}

/// A payload's document format in `tesseraFormat` (CFG-DEV-12): its Unicode mode, and its EOL
/// mode, none for a document whose breaks never set one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadFormat {
    pub mode: UniMode,
    pub eol: Option<Eol>,
}

/// `tesseraFormat`'s names, a mode then an EOL, one space apart.
const PAYLOAD_MODES: &[(UniMode, &str)] = &[
    (UniMode::Uni8Bit, "ansi"),
    (UniMode::Uni7Bit, "ascii"),
    (UniMode::Utf8, "utf8-bom"),
    (UniMode::Utf16Be, "utf16be-bom"),
    (UniMode::Utf16Le, "utf16le-bom"),
    (UniMode::Utf8NoBom, "utf8"),
    (UniMode::Utf16BeNoBom, "utf16be"),
    (UniMode::Utf16LeNoBom, "utf16le"),
];
const PAYLOAD_EOLS: &[(Option<Eol>, &str)] = &[
    (Some(Eol::Windows), "crlf"),
    (Some(Eol::Mac), "cr"),
    (Some(Eol::Unix), "lf"),
    (None, "none"),
];

impl PayloadFormat {
    /// The attribute's value.
    pub fn to_attribute(self) -> String {
        let mode = PAYLOAD_MODES
            .iter()
            .find(|(mode, _)| *mode == self.mode)
            .map_or("", |(_, name)| name);
        let eol = PAYLOAD_EOLS
            .iter()
            .find(|(eol, _)| *eol == self.eol)
            .map_or("", |(_, name)| name);
        format!("{mode} {eol}")
    }

    /// The format an attribute names; None for anything else, which restore then ignores.
    pub fn parse(value: &str) -> Option<PayloadFormat> {
        let (mode, eol) = value.split_once(' ')?;
        Some(PayloadFormat {
            mode: PAYLOAD_MODES.iter().find(|(_, name)| *name == mode)?.0,
            eol: PAYLOAD_EOLS.iter().find(|(_, name)| *name == eol)?.0,
        })
    }
}

/// `Position` (`Parameters.h:86-96`): the view's scroll and selection, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub first_visible_line: i64,
    pub start_pos: i64,
    pub end_pos: i64,
    pub x_offset: i64,
    pub sel_mode: i64,
    pub scroll_width: i64,
    pub offset: i64,
    pub wrap_count: i64,
}

impl Default for Position {
    fn default() -> Self {
        Self {
            first_visible_line: 0,
            start_pos: 0,
            end_pos: 0,
            x_offset: 0,
            sel_mode: 0,
            scroll_width: 1,
            offset: 0,
            wrap_count: 0,
        }
    }
}

/// `MapPosition` (`Parameters.h:99-120`): the Document Map, kept verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapPosition {
    pub first_visible_display_line: i64,
    pub first_visible_doc_line: i64,
    pub last_visible_doc_line: i64,
    pub nb_line: i64,
    pub higher_pos: i64,
    pub width: i64,
    pub height: i64,
    pub wrap_indent_mode: i64,
    pub kbyte_in_doc: i64,
    pub is_wrap: bool,
}

impl Default for MapPosition {
    fn default() -> Self {
        Self {
            first_visible_display_line: -1,
            first_visible_doc_line: -1,
            last_visible_doc_line: -1,
            nb_line: -1,
            higher_pos: -1,
            width: -1,
            height: -1,
            wrap_indent_mode: -1,
            kbyte_in_doc: MAX_PEEK_LEN_IN_KB,
            is_wrap: false,
        }
    }
}

/// `<FileBrowser>`: the Folder as Workspace panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileBrowser {
    pub selected_item: String,
    pub roots: Vec<BrowserRoot>,
}

/// `FileBrowserRootsInfo` (`Parameters.h:151-157`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserRoot {
    pub folder: String,
    /// In file order. Upstream keeps an `unordered_set`, so its write order is unspecified;
    /// Tessera keeps the order read.
    pub expanded: Vec<String>,
    /// The `<root>` this root was read from, as [`FileEntry::origin`].
    pub origin: Origin,
}

/// A Windows `FILETIME`: 100 ns intervals since 1601-01-01 UTC, as its two stored halves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FileTime {
    pub low: u32,
    pub high: u32,
}

impl FileTime {
    /// 1970-01-01 UTC (`EPOCH_DIFF`, `ScintillaComponent/Buffer.cpp:96`).
    pub const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

    pub fn from_ticks(ticks: u64) -> Self {
        Self {
            low: ticks as u32,
            high: (ticks >> 32) as u32,
        }
    }

    pub fn ticks(self) -> u64 {
        u64::from(self.high) << 32 | u64::from(self.low)
    }

    /// The interval that holds `time`, rounded toward the past to 100 ns; `None` before
    /// 1601-01-01 or past the last FILETIME.
    pub fn from_system_time(time: SystemTime) -> Option<Self> {
        let ticks = match time.duration_since(UNIX_EPOCH) {
            Ok(after) => u64::try_from(after.as_nanos() / 100)
                .ok()?
                .checked_add(Self::UNIX_EPOCH_TICKS)?,
            Err(before) => {
                let before = u64::try_from(before.duration().as_nanos().div_ceil(100)).ok()?;
                Self::UNIX_EPOCH_TICKS.checked_sub(before)?
            }
        };
        Some(Self::from_ticks(ticks))
    }

    /// The start of the interval; `None` only where `SystemTime` cannot hold it.
    pub fn to_system_time(self) -> Option<SystemTime> {
        let ticks = self.ticks();
        let nanos = |ticks: u64| {
            let nanos = u128::from(ticks) * 100;
            Duration::new(
                (nanos / 1_000_000_000) as u64,
                (nanos % 1_000_000_000) as u32,
            )
        };
        if ticks >= Self::UNIX_EPOCH_TICKS {
            UNIX_EPOCH.checked_add(nanos(ticks - Self::UNIX_EPOCH_TICKS))
        } else {
            UNIX_EPOCH.checked_sub(nanos(Self::UNIX_EPOCH_TICKS - ticks))
        }
    }
}

/// A session and the file it was read from, whose unknown content [`SessionFile::to_bytes`]
/// carries over (SES-WRITE-2).
///
/// To save a session rebuilt from the workspace, assign it to the `session` of the file that was
/// read (`file.session = rebuilt`), with each entry's and root's `origin` copied from the one it
/// came from: the file keeps what the origins point into. [`SessionFile::from`] starts with no
/// file, so every unknown attribute and element is dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFile {
    pub session: Session,
    tree: Option<Tree>,
    /// What an [`Origin`] names its file by; 0 for a session with no file.
    id: u64,
}

impl From<Session> for SessionFile {
    /// A session with no file behind it, as `writeSession` writes it: origins point nowhere and
    /// nothing is carried over.
    fn from(session: Session) -> Self {
        Self {
            session,
            tree: None,
            id: 0,
        }
    }
}

impl SessionFile {
    /// `NppXml::loadFile` then `getSessionFromXmlTree`. A file without `<NotepadPlus>` or without
    /// its `<Session>` is refused, as upstream returns false (`Parameters.cpp:3421-3427`).
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let tree = Tree::parse_with(bytes, LIMITS)?;
        let id = NEXT_FILE_ID.fetch_add(1, Ordering::Relaxed);
        let session = read(&tree, id)?;
        Ok(Self {
            session,
            tree: Some(tree),
            id,
        })
    }

    /// `writeSession`'s document (`Parameters.cpp:4863-4959`) saved by pugixml (`NppXml.h:47-48`),
    /// with the unknown attributes and elements of the file it was read from (SES-WRITE-2).
    ///
    /// SES-WRITE-3: every entry, root and path is written, as upstream writes them; a number past
    /// the reader's range is [`FormatError::OutOfRange`], and output past the reader's bounds is
    /// the bound's error, so the caller keeps the session it has. Whatever this returns, [`load`]
    /// reads back.
    pub fn to_bytes(&self) -> Result<Vec<u8>, FormatError> {
        in_range(&self.session)?;
        let bytes = write(&self.session, self.tree.as_ref(), self.id).to_bytes();
        read(&Tree::parse_with(&bytes, LIMITS)?, 0)?;
        Ok(bytes)
    }
}

/// Which file [`load`] read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Primary,
    /// `session.xml.inCaseOfCorruption.bak`.
    Backup,
}

/// A session [`load`] read, and from where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub file: SessionFile,
    pub source: Source,
}

/// `isFileSession` and `isFileWorkspace` (NppIO.cpp:2435-2481): whether `path`'s extension is
/// `defined`, config.xml's `sessionExt` or `workspaceExt`, with or without its dot, compared
/// without case (`_wcsicmp`). An empty `defined` matches nothing. The extension is
/// `PathFindExtension`'s: from the last dot of the file name, the whole name for `.name`.
pub fn has_defined_ext(path: &str, defined: &str) -> bool {
    if defined.is_empty() {
        return false;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some(dot) = name.rfind('.') else {
        return false;
    };
    let ext = &name[dot + 1..];
    let defined = defined.strip_prefix('.').unwrap_or(defined);
    ext.to_lowercase() == defined.to_lowercase()
}

/// Whether an internal panel open at the last exit (its `DockingManager` `PluginDlg` has
/// `isVisible="yes"`) opens again at launch (`Notepad_plus.cpp:897-933`). Under `-nosession`
/// only when Preferences' "Panel state and -nosession" keeps it: `keep` answers for a
/// `multiInst` attribute (`Parameters.cpp:6948-6961`). Project Panels' box keeps every other
/// internal panel, as the source's `showProjectPanel` reads.
pub fn panel_reopens(
    id: i32,
    visible: bool,
    no_session: bool,
    keep: impl Fn(&str) -> bool,
) -> bool {
    if !visible {
        return false;
    }
    if !no_session {
        return true;
    }
    const OWN: &[(i32, &str)] = &[
        (42052, "clipboardHistory"),  // IDM_EDIT_CLIPBOARDHISTORY_PANEL
        (44070, "documentList"),      // IDM_VIEW_DOCLIST
        (42051, "characterPanel"),    // IDM_EDIT_CHAR_PANEL
        (44085, "folderAsWorkspace"), // IDM_VIEW_FILEBROWSER
        (44080, "documentMap"),       // IDM_VIEW_DOC_MAP
        (44084, "fuctionList"),       // IDM_VIEW_FUNC_LIST
    ];
    match OWN.iter().find(|(own, _)| *own == id) {
        Some((_, attr)) => keep(attr),
        None => keep("projectPanels"),
    }
}

#[cfg(test)]
mod ext_tests {
    use super::{has_defined_ext, panel_reopens};

    /// Notepad_plus.cpp:897-933.
    #[test]
    fn panels_reopen_under_nosession_only_when_kept() {
        let none = |_: &str| false;
        let lists = |attr: &str| attr == "documentList";
        let projects = |attr: &str| attr == "projectPanels";
        assert!(panel_reopens(44070, true, false, none));
        assert!(!panel_reopens(44070, false, false, none));
        assert!(!panel_reopens(44070, true, true, none));
        assert!(panel_reopens(44070, true, true, lists));
        assert!(!panel_reopens(44084, true, true, lists));
        assert!(panel_reopens(44081, true, true, projects));
        assert!(!panel_reopens(44070, true, true, projects));
        assert!(!panel_reopens(44083, true, true, lists));
    }

    #[test]
    fn a_defined_extension_matches_with_or_without_its_dot() {
        assert!(has_defined_ext("/a/work.NPS", "nps"));
        assert!(has_defined_ext("/a/work.nps", ".nps"));
        assert!(!has_defined_ext("/a/work.nps", ""));
        assert!(!has_defined_ext("/a/work.nps.txt", "nps"));
        assert!(!has_defined_ext("/a.nps/work", "nps"));
        assert!(has_defined_ext("/a/.nps", "nps"));
        assert!(!has_defined_ext("/a/worknps", "nps"));
    }
}

/// SES-READ-1 and SES-EX-2: the session on disk, from `session.xml` (`primary`) or, when that is
/// absent or does not parse, from its corruption backup. `None` when neither exists.
///
/// Upstream also replaces the primary with the backup on disk (`Parameters.cpp:1845-1876`), which
/// consumes the backup; Tessera only reads it, so the last readable copy survives a failure that
/// follows. A backup that does not parse is an error, never a recovery.
pub fn load(primary: Option<&[u8]>, backup: Option<&[u8]>) -> Result<Option<Loaded>, FormatError> {
    let primary = match primary.map(SessionFile::parse) {
        Some(Ok(file)) => {
            return Ok(Some(Loaded {
                file,
                source: Source::Primary,
            }));
        }
        Some(Err(error)) => Some(error),
        None => None,
    };
    match (backup.map(SessionFile::parse), primary) {
        (Some(Ok(file)), _) => Ok(Some(Loaded {
            file,
            source: Source::Backup,
        })),
        (_, Some(error)) | (Some(Err(error)), None) => Err(error),
        (None, None) => Ok(None),
    }
}

/// What SES-WRITE-1's step 1 does before a new session is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeforeWrite {
    /// No primary and no readable backup: write without a backup.
    Nothing,
    /// Copy `session.xml` to the backup (`Parameters.cpp:4842-4858`).
    BackUpPrimary,
    /// The primary does not parse and the backup does: move the primary to `.fail2Load`, then
    /// copy the backup over `session.xml`. The corrupt bytes never replace the good backup.
    QuarantinePrimaryAndRestoreBackup,
    /// No primary, a readable backup (a recovery stopped after its quarantine): copy the backup
    /// to `session.xml` first, so a failed write can restore it.
    RestoreBackup,
    /// The primary does not parse and there is no readable backup: write without a backup.
    OverwriteCorruptPrimary,
}

/// SES-EX-2's step 1, decided from the bytes on disk. Upstream copies whatever `session.xml`
/// holds over the backup (`Parameters.cpp:4842-4858`), so a corrupt primary would replace the last
/// readable session.
pub fn before_write(primary: Option<&[u8]>, backup: Option<&[u8]>) -> BeforeWrite {
    let backup_reads = backup.is_some_and(|bytes| SessionFile::parse(bytes).is_ok());
    match primary.map(|bytes| SessionFile::parse(bytes).is_ok()) {
        Some(true) => BeforeWrite::BackUpPrimary,
        Some(false) if backup_reads => BeforeWrite::QuarantinePrimaryAndRestoreBackup,
        Some(false) => BeforeWrite::OverwriteCorruptPrimary,
        None if backup_reads => BeforeWrite::RestoreBackup,
        None => BeforeWrite::Nothing,
    }
}

/// `getBoolAttribute` (`Parameters.cpp:718-729`) with the default `false`: true only for `yes`.
fn boolean(tree: &Tree, element: usize, name: &str) -> bool {
    tree.attribute(element, name) == Some("yes")
}

fn int(tree: &Tree, element: usize, name: &str, default: i32) -> i32 {
    tree.attribute(element, name).map_or(default, pugi_int)
}

/// `NppXml::int64Attribute` (`NppXml.h:193-195`).
fn llong(tree: &Tree, element: usize, name: &str, default: i64) -> i64 {
    tree.attribute(element, name).map_or(default, pugi_llong)
}

/// `NppXml::uint64Attribute` then `static_cast<DWORD>` (`Parameters.cpp:3619-3622`): the low
/// 32 bits.
fn dword(tree: &Tree, element: usize, name: &str) -> u32 {
    tree.attribute(element, name).map_or(0, pugi_ullong) as u32
}

/// The lines of the `<Mark>` or `<Fold>` children: `int64Attribute(line, -1)`, kept when above
/// -1 (`Parameters.cpp:3637-3655`).
fn lines(tree: &Tree, file: usize, name: &str) -> Vec<u64> {
    tree.children_named(file, name)
        .filter_map(|child| u64::try_from(llong(tree, child, "line", -1)).ok())
        .collect()
}

/// `getSessionFromXmlTree` (`Parameters.cpp:3416-3755`), without the network-path questions
/// (SES-READ-1) and without the payload path's confinement, which the payload loader applies.
fn read(tree: &Tree, id: u64) -> Result<Session, FormatError> {
    let root = tree
        .root_element("NotepadPlus")
        .ok_or(FormatError::WrongRoot)?;
    let node = tree
        .first_child_named(root, "Session")
        .ok_or(FormatError::NoSession)?;
    let mut session = Session::default();
    if let Ok(view) = usize::try_from(int(tree, node, "activeView", -1)) {
        session.active_view = view;
    }
    for (name, view) in [
        ("mainView", &mut session.main_view),
        ("subView", &mut session.sub_view),
    ] {
        let Some(element) = tree.first_child_named(node, name) else {
            continue;
        };
        if let Ok(index) = usize::try_from(int(tree, element, "activeIndex", -1)) {
            view.active_index = index;
        }
        for file in tree.children_named(element, "File") {
            let Some(file_name) = tree.attribute(file, "filename") else {
                continue;
            };
            let at = |name: &str, default: i64| llong(tree, file, name, default);
            view.files.push(FileEntry {
                file_name: file_name.to_owned(),
                position: Position {
                    first_visible_line: at("firstVisibleLine", 0),
                    start_pos: at("startPos", 0),
                    end_pos: at("endPos", 0),
                    x_offset: at("xOffset", 0),
                    sel_mode: at("selMode", 0),
                    scroll_width: at("scrollWidth", 1),
                    offset: at("offset", 0),
                    wrap_count: at("wrapCount", 0),
                },
                lang: tree.attribute(file, "lang").unwrap_or("").to_owned(),
                encoding: int(tree, file, "encoding", -1),
                user_read_only: boolean(tree, file, "userReadOnly"),
                monitoring: false,
                backup_file_path: tree
                    .attribute(file, "backupFilePath")
                    .unwrap_or("")
                    .to_owned(),
                original_modified: FileTime {
                    low: dword(tree, file, "originalFileLastModifTimestamp"),
                    high: dword(tree, file, "originalFileLastModifTimestampHigh"),
                },
                tab_colour: int(tree, file, "tabColourId", -1),
                rtl: boolean(tree, file, "RTL"),
                pinned: boolean(tree, file, "tabPinned"),
                untitled_tab_renamed: boolean(tree, file, "untitleTabRenamed"),
                map: MapPosition {
                    first_visible_display_line: at("mapFirstVisibleDisplayLine", -1),
                    first_visible_doc_line: at("mapFirstVisibleDocLine", -1),
                    last_visible_doc_line: at("mapLastVisibleDocLine", -1),
                    nb_line: at("mapNbLine", -1),
                    higher_pos: at("mapHigherPos", -1),
                    width: at("mapWidth", -1),
                    height: at("mapHeight", -1),
                    wrap_indent_mode: at("mapWrapIndentMode", -1),
                    kbyte_in_doc: at("mapKByteInDoc", MAX_PEEK_LEN_IN_KB),
                    is_wrap: boolean(tree, file, "mapIsWrap"),
                },
                marks: lines(tree, file, "Mark"),
                folds: lines(tree, file, "Fold"),
                payload_format: tree
                    .attribute(file, "tesseraFormat")
                    .and_then(PayloadFormat::parse),
                origin: Origin(Some((id, file))),
            });
        }
    }
    if let Some(element) = tree.first_child_named(node, "FileBrowser") {
        let mut browser = FileBrowser {
            selected_item: tree
                .attribute(element, "latestSelectedItem")
                .unwrap_or("")
                .to_owned(),
            roots: Vec::new(),
        };
        // `Parameters.cpp:3667-3749`: a root needs a folder name; an expanded path must be
        // non-empty, start with the root and not repeat, all ignoring case.
        for root in tree.children_named(element, "root") {
            let folder = tree.attribute(root, "foldername").unwrap_or("");
            if folder.is_empty() {
                continue;
            }
            let paths: Vec<&str> = tree
                .children_named(root, "expanded")
                .map(|e| tree.attribute(e, "path").unwrap_or(""))
                .collect();
            let expanded = kept_paths(folder, &paths)
                .into_iter()
                .zip(paths)
                .filter(|&(kept, _)| kept)
                .map(|(_, path)| path.to_owned())
                .collect();
            browser.roots.push(BrowserRoot {
                folder: folder.to_owned(),
                expanded,
                origin: Origin(Some((id, root))),
            });
        }
        session.file_browser = Some(browser);
    }
    Ok(session)
}

/// The expanded paths of a root the reader keeps (`Parameters.cpp:3725-3743`): non-empty, under
/// the root and not seen before, ignoring case.
pub(super) fn kept_paths(folder: &str, paths: &[&str]) -> Vec<bool> {
    let root = folder.to_lowercase();
    let mut seen = std::collections::HashSet::new();
    paths
        .iter()
        .map(|path| {
            let lower = path.to_lowercase();
            !path.is_empty() && lower.starts_with(&root) && seen.insert(lower)
        })
        .collect()
}

/// The numbers the reader cannot read back (SES-WRITE-3): an active view or index past
/// `int`, a line past `long long`.
fn in_range(session: &Session) -> Result<(), FormatError> {
    if session.active_view > i32::MAX as usize {
        return Err(FormatError::OutOfRange("activeView"));
    }
    for view in [&session.main_view, &session.sub_view] {
        if view.active_index > i32::MAX as usize {
            return Err(FormatError::OutOfRange("activeIndex"));
        }
        if view
            .files
            .iter()
            .flat_map(|entry| entry.marks.iter().chain(&entry.folds))
            .any(|&line| line > i64::MAX as u64)
        {
            return Err(FormatError::OutOfRange("line"));
        }
    }
    Ok(())
}

/// The attributes `writeSession` writes on each element (`Parameters.cpp:4863-4959`); every
/// other attribute is unknown and carried over.
const SESSION_ATTRIBUTES: &[&str] = &["activeView"];
const VIEW_ATTRIBUTES: &[&str] = &["activeIndex"];
const FILE_ATTRIBUTES: &[&str] = &[
    "firstVisibleLine",
    "xOffset",
    "scrollWidth",
    "startPos",
    "endPos",
    "selMode",
    "offset",
    "wrapCount",
    "lang",
    "encoding",
    "userReadOnly",
    "filename",
    "backupFilePath",
    "originalFileLastModifTimestamp",
    "originalFileLastModifTimestampHigh",
    "tabColourId",
    "RTL",
    "tabPinned",
    "untitleTabRenamed",
    "tesseraFormat",
    "mapFirstVisibleDisplayLine",
    "mapFirstVisibleDocLine",
    "mapLastVisibleDocLine",
    "mapNbLine",
    "mapHigherPos",
    "mapWidth",
    "mapHeight",
    "mapKByteInDoc",
    "mapWrapIndentMode",
    "mapIsWrap",
];
const LINE_ATTRIBUTES: &[&str] = &["line"];
const BROWSER_ATTRIBUTES: &[&str] = &["latestSelectedItem"];
const ROOT_ATTRIBUTES: &[&str] = &["foldername"];
const EXPANDED_ATTRIBUTES: &[&str] = &["path"];

/// Carries what the old file held that this build does not write (SES-WRITE-2), keeping the
/// namespace of every prefix it carries: the old file's tree and each element's parent there.
struct Carrier<'a> {
    old: &'a Tree,
    parents: Vec<Option<usize>>,
    /// The declarations [`Carrier::declare`] added: the element and the attribute.
    added: RefCell<Vec<(usize, String)>>,
    /// The first node of each subtree [`Carrier::children`] copied.
    copies: RefCell<Vec<usize>>,
}

/// The prefix of a qualified name, if any; `xmlns` and `xml` are not namespace prefixes to bind.
fn prefix_of(name: &str) -> Option<&str> {
    name.split_once(':')
        .map(|(prefix, _)| prefix)
        .filter(|&prefix| prefix != "xmlns" && prefix != "xml")
}

/// The attribute that declares `prefix`; `None` is the default namespace.
fn declaration(prefix: Option<&str>) -> String {
    prefix.map_or_else(|| "xmlns".to_owned(), |prefix| format!("xmlns:{prefix}"))
}

impl<'a> Carrier<'a> {
    fn new(old: &'a Tree) -> Self {
        Self {
            old,
            parents: old.parents(),
            added: RefCell::new(Vec::new()),
            copies: RefCell::new(Vec::new()),
        }
    }

    /// The URI `declaration` has at `element` of the old file: the nearest one on it or an
    /// ancestor.
    fn old_binding(&self, element: usize, declaration: &str) -> Option<&'a str> {
        let mut at = Some(element);
        while let Some(element) = at {
            if let Some(uri) = self.old.attribute(element, declaration) {
                return Some(uri);
            }
            at = self.parents[element];
        }
        None
    }

    /// Declares `prefix` on `target`, the last element of `scope` in the new file, when the
    /// binding it has at `old_at` in the old file is not already the one in force there. A
    /// declaration on `target` overrides a different binding of an ancestor.
    fn declare(
        &self,
        out: &mut Tree,
        scope: &[usize],
        target: usize,
        old_at: usize,
        prefix: Option<&str>,
    ) {
        let declaration = declaration(prefix);
        let source = self.old_binding(old_at, &declaration);
        let here = scope
            .iter()
            .rev()
            .find_map(|&element| out.attribute(element, &declaration))
            .map(str::to_owned);
        let wanted = match (prefix, source) {
            (Some(_), None) => return,
            (Some(_), Some(uri)) => uri,
            // The default namespace: none is the empty declaration.
            (None, source) => source.unwrap_or(""),
        };
        if here.as_deref().unwrap_or("") != wanted {
            out.set_attribute(target, &declaration, wanted);
            self.added.borrow_mut().push((target, declaration));
        }
    }

    /// Appends to the last element of `scope` the attributes of `old` not in `known`, in their
    /// order, with the declarations their prefixes need.
    fn attributes(&self, out: &mut Tree, scope: &[usize], old: Option<usize>, known: &[&str]) {
        let (Some(old), Some(&new)) = (old, scope.last()) else {
            return;
        };
        let mut prefixes = Vec::new();
        for (name, value) in self.old.attributes(old) {
            if known.contains(&name.as_str()) || out.attribute(new, name).is_some() {
                continue;
            }
            out.set_attribute(new, name, value);
            prefixes.extend(prefix_of(name));
        }
        for prefix in prefixes {
            self.declare(out, scope, new, old, Some(prefix));
        }
    }

    /// Copies under the last element of `scope` the child elements of `old` whose names are not
    /// in `known_children`, each with the declarations of the prefixes it uses that it inherited.
    fn children(
        &self,
        out: &mut Tree,
        scope: &[usize],
        old: Option<usize>,
        known_children: &[&str],
    ) {
        let (Some(old), Some(&new)) = (old, scope.last()) else {
            return;
        };
        for &child in self.old.children(old) {
            let Some(name) = self.old.element_name(child) else {
                continue;
            };
            if known_children.contains(&name) {
                continue;
            }
            let copy = out.append_copy(new, self.old, child);
            self.copies.borrow_mut().push(copy);
            let mut inner = scope.to_vec();
            inner.push(copy);
            for prefix in self.prefixes_used(child) {
                if self.old.attribute(child, &declaration(prefix)).is_none() {
                    self.declare(out, &inner, copy, old, prefix);
                }
            }
        }
    }

    /// The prefixes the subtree at `element` uses, `None` for an unprefixed element name (the
    /// default namespace); unprefixed attributes have no namespace.
    fn prefixes_used(&self, element: usize) -> Vec<Option<&'a str>> {
        let mut used: Vec<Option<&'a str>> = Vec::new();
        let mut add = |prefix: Option<&'a str>| {
            if !used.contains(&prefix) {
                used.push(prefix);
            }
        };
        let mut pending = vec![element];
        while let Some(element) = pending.pop() {
            let Some(name) = self.old.element_name(element) else {
                continue;
            };
            add(prefix_of(name));
            for (attribute, _) in self.old.attributes(element) {
                if let Some(prefix) = prefix_of(attribute) {
                    add(Some(prefix));
                }
            }
            pending.extend_from_slice(self.old.children(element));
        }
        used
    }
}

/// Old elements by a key, each handed out once, in file order.
struct Pool<K>(HashMap<K, VecDeque<usize>>);

impl<K: std::hash::Hash + Eq> Pool<K> {
    fn new(items: impl Iterator<Item = (K, usize)>) -> Self {
        let mut map: HashMap<K, VecDeque<usize>> = HashMap::new();
        for (key, item) in items {
            map.entry(key).or_default().push_back(item);
        }
        Self(map)
    }

    fn take(&mut self, key: &K) -> Option<usize> {
        self.0.get_mut(key)?.pop_front()
    }
}

/// `writeSession`'s document for `session`, carrying over what `previous` holds that this build
/// does not know (SES-WRITE-2). Each element's unknown attributes are carried as it is made, so a
/// carried subtree below sees every declaration in force.
fn write(session: &Session, previous: Option<&Tree>, id: u64) -> Tree {
    let empty = Tree::with_declaration();
    let old = previous.unwrap_or(&empty);
    let carrier = Carrier::new(old);
    let old_root = old.root_element("NotepadPlus");
    let old_session = old_root.and_then(|r| old.first_child_named(r, "Session"));
    let old_views = ["mainView", "subView"]
        .map(|name| old_session.and_then(|s| old.first_child_named(s, name)));

    // An entry carries the content of the element it was read from, wherever it now is.
    let origin = |origin: Origin, name: &str| {
        origin
            .0
            .filter(|&(file, _)| file == id && id != 0)
            .map(|(_, element)| element)
            .filter(|&e| old.element_name(e) == Some(name))
    };
    let views = [&session.main_view, &session.sub_view];

    let mut out = Tree::with_declaration();
    let root = out.append_element(None, "NotepadPlus");
    carrier.attributes(&mut out, &[root], old_root, &[]);
    let node = out.append_element(Some(root), "Session");
    out.set_attribute(node, "activeView", &session.active_view.to_string());
    carrier.attributes(&mut out, &[root, node], old_session, SESSION_ATTRIBUTES);
    for k in 0..2 {
        let name = ["mainView", "subView"][k];
        let view = out.append_element(Some(node), name);
        out.set_attribute(view, "activeIndex", &views[k].active_index.to_string());
        let scope = [root, node, view];
        carrier.attributes(&mut out, &scope, old_views[k], VIEW_ATTRIBUTES);
        for entry in &views[k].files {
            write_file(
                &mut out,
                &carrier,
                &scope,
                entry,
                origin(entry.origin, "File"),
            );
        }
        carrier.children(&mut out, &scope, old_views[k], &["File"]);
    }
    let old_browser = old_session.and_then(|s| old.first_child_named(s, "FileBrowser"));
    if let Some(browser) = &session.file_browser {
        let element = out.append_element(Some(node), "FileBrowser");
        out.set_attribute(element, "latestSelectedItem", &browser.selected_item);
        let scope = [root, node, element];
        carrier.attributes(&mut out, &scope, old_browser, BROWSER_ATTRIBUTES);
        for root_entry in &browser.roots {
            let child = out.append_element(Some(element), "root");
            out.set_attribute(child, "foldername", &root_entry.folder);
            let scope = [root, node, element, child];
            let old_root = origin(root_entry.origin, "root");
            carrier.attributes(&mut out, &scope, old_root, ROOT_ATTRIBUTES);
            let mut paths = Pool::new(old_root.into_iter().flat_map(|r| {
                old.children_named(r, "expanded")
                    .filter_map(|e| old.attribute(e, "path").map(|path| (path, e)))
            }));
            for path in &root_entry.expanded {
                let expanded = out.append_element(Some(child), "expanded");
                out.set_attribute(expanded, "path", path);
                let scope = [root, node, element, child, expanded];
                let old_expanded = paths.take(&path.as_str());
                carrier.attributes(&mut out, &scope, old_expanded, EXPANDED_ATTRIBUTES);
                carrier.children(&mut out, &scope, old_expanded, &[]);
            }
            carrier.children(&mut out, &scope, old_root, &["expanded"]);
        }
        carrier.children(&mut out, &scope, old_browser, &["root"]);
    }
    carrier.children(
        &mut out,
        &[root, node],
        old_session,
        &["mainView", "subView", "FileBrowser"],
    );
    carrier.children(&mut out, &[root], old_root, &["Session"]);
    hoist(&mut out, &carrier.added.take(), &carrier.copies.take());
    out
}

/// A declaration the writer added that may still move up: its attribute, its URI, and the
/// elements that hold it.
struct Pending {
    declaration: String,
    uri: String,
    holders: Vec<usize>,
}

/// The prefix an attribute declares: `Some(None)` for `xmlns`, `Some(Some(p))` for `xmlns:p`.
fn declared_prefix(attribute: &str) -> Option<Option<&str>> {
    if attribute == "xmlns" {
        Some(None)
    } else {
        attribute.strip_prefix("xmlns:").map(Some)
    }
}

/// SES-WRITE-2: moves each declaration in `added` to the nearest element the writer emitted that
/// all its holders with the same binding share, so moved content needs one declaration where it
/// would otherwise need one per tab. Bottom-up over the emitted elements: when two or more
/// children offer the same binding it moves onto the element, and a single offer passes up
/// unchanged. Nothing moves onto an element that declares or uses the prefix itself, or past a
/// child that relies on the binding in force above it. An unprefixed name uses the default
/// namespace, so a default declaration never moves onto an emitted element. Copied subtrees are
/// left as copied.
fn hoist(out: &mut Tree, added: &[(usize, String)], copies: &[usize]) {
    if added.is_empty() {
        return;
    }
    let parents = out.parents();
    let count = out.len();
    let mut copied = vec![false; count];
    for &copy in copies {
        copied[copy] = true;
    }
    // A parent's index is always below its children's.
    for node in 0..count {
        if let Some(parent) = parents[node]
            && copied[parent]
        {
            copied[node] = true;
        }
    }
    let mut added_on: HashMap<usize, Vec<&str>> = HashMap::new();
    for (element, declaration) in added {
        added_on.entry(*element).or_default().push(declaration);
    }
    // Per element: the prefixes its subtree uses under no declaration of its own, and the
    // declarations it offers its parent.
    let mut free: Vec<Vec<Option<String>>> = vec![Vec::new(); count];
    let mut pending: Vec<Vec<Pending>> = (0..count).map(|_| Vec::new()).collect();
    for element in (0..count).rev() {
        let Some(name) = out.element_name(element) else {
            continue;
        };
        let mut uses: Vec<Option<String>> = vec![prefix_of(name).map(str::to_owned)];
        for (attribute, _) in out.attributes(element) {
            let prefix = prefix_of(attribute).map(str::to_owned);
            if prefix.is_some() && !uses.contains(&prefix) {
                uses.push(prefix);
            }
        }
        let children: Vec<usize> = out
            .children(element)
            .iter()
            .copied()
            .filter(|&c| out.element_name(c).is_some())
            .collect();
        let mut offers: Vec<(usize, Pending)> = Vec::new();
        for &child in &children {
            offers.extend(
                std::mem::take(&mut pending[child])
                    .into_iter()
                    .map(|p| (child, p)),
            );
        }
        let mut mine: Vec<Pending> = Vec::new();
        if !copied[element] {
            offers.sort_by(|a, b| a.1.declaration.cmp(&b.1.declaration));
            for group in offers.chunk_by(|a, b| a.1.declaration == b.1.declaration) {
                let declaration = group[0].1.declaration.clone();
                let prefix = declared_prefix(&declaration).map(|p| p.map(str::to_owned));
                let Some(prefix) = prefix else { continue };
                if out.attribute(element, &declaration).is_some() || uses.contains(&prefix) {
                    continue;
                }
                // A child that offers the declaration declares the prefix, so none of the
                // children may use it unbound.
                if children.iter().any(|c| free[*c].contains(&prefix)) {
                    continue;
                }
                // The binding most children offer; the others keep their own.
                let mut uris: Vec<&str> = group.iter().map(|(_, p)| p.uri.as_str()).collect();
                uris.sort_unstable();
                let uri = uris
                    .chunk_by(|a, b| a == b)
                    .max_by_key(|run| run.len())
                    .map(|run| run[0].to_owned())
                    .unwrap_or_default();
                let takers: Vec<usize> = group
                    .iter()
                    .filter(|(_, p)| p.uri == uri)
                    .map(|&(child, _)| child)
                    .collect();
                let holders: Vec<usize> = group
                    .iter()
                    .filter(|(_, p)| p.uri == uri)
                    .flat_map(|(_, p)| p.holders.iter().copied())
                    .collect();
                // Not onto an element the reader would then refuse for its attribute count.
                if takers.len() >= 2 && out.attributes(element).len() < MAX_ELEMENT_ATTRIBUTES {
                    out.set_attribute(element, &declaration, &uri);
                    for &holder in &holders {
                        out.remove_attribute(holder, &declaration);
                    }
                    mine.push(Pending {
                        declaration,
                        uri,
                        holders: vec![element],
                    });
                } else {
                    mine.push(Pending {
                        declaration,
                        uri,
                        holders,
                    });
                }
            }
        }
        for &declaration in added_on.get(&element).into_iter().flatten() {
            if let Some(uri) = out.attribute(element, declaration) {
                mine.push(Pending {
                    declaration: declaration.to_owned(),
                    uri: uri.to_owned(),
                    holders: vec![element],
                });
            }
        }
        let mut here = uses;
        for &child in &children {
            for prefix in std::mem::take(&mut free[child]) {
                if !here.contains(&prefix) {
                    here.push(prefix);
                }
            }
        }
        here.retain(|prefix| {
            out.attribute(element, &declaration(prefix.as_deref()))
                .is_none()
        });
        free[element] = here;
        pending[element] = mine;
    }
}

/// One `<File>` (`Parameters.cpp:4891-4938`), then what its old entry held that this build does
/// not know: `<Mark>` and `<Fold>` content follows its line.
fn write_file(
    out: &mut Tree,
    carrier: &Carrier,
    scope: &[usize],
    entry: &FileEntry,
    old_file: Option<usize>,
) {
    let old = carrier.old;
    let file = out.append_element(scope.last().copied(), "File");
    let yes_no = |value: bool| if value { "yes" } else { "no" };
    let p = &entry.position;
    let m = &entry.map;
    let mut attributes: Vec<(&str, String)> = vec![
        ("firstVisibleLine", p.first_visible_line.to_string()),
        ("xOffset", p.x_offset.to_string()),
        ("scrollWidth", p.scroll_width.to_string()),
        ("startPos", p.start_pos.to_string()),
        ("endPos", p.end_pos.to_string()),
        ("selMode", p.sel_mode.to_string()),
        ("offset", p.offset.to_string()),
        ("wrapCount", p.wrap_count.to_string()),
        ("lang", entry.lang.clone()),
        ("encoding", entry.encoding.to_string()),
        (
            "userReadOnly",
            yes_no(entry.user_read_only && !entry.monitoring).into(),
        ),
        ("filename", entry.file_name.clone()),
        ("backupFilePath", entry.backup_file_path.clone()),
        (
            "originalFileLastModifTimestamp",
            entry.original_modified.low.to_string(),
        ),
        (
            "originalFileLastModifTimestampHigh",
            entry.original_modified.high.to_string(),
        ),
        ("tabColourId", entry.tab_colour.to_string()),
        ("RTL", yes_no(entry.rtl).into()),
        ("tabPinned", yes_no(entry.pinned).into()),
    ];
    if entry.untitled_tab_renamed {
        attributes.push(("untitleTabRenamed", "yes".into()));
    }
    if let Some(format) = entry.payload_format {
        attributes.push(("tesseraFormat", format.to_attribute()));
    }
    attributes.extend([
        (
            "mapFirstVisibleDisplayLine",
            m.first_visible_display_line.to_string(),
        ),
        (
            "mapFirstVisibleDocLine",
            m.first_visible_doc_line.to_string(),
        ),
        ("mapLastVisibleDocLine", m.last_visible_doc_line.to_string()),
        ("mapNbLine", m.nb_line.to_string()),
        ("mapHigherPos", m.higher_pos.to_string()),
        ("mapWidth", m.width.to_string()),
        ("mapHeight", m.height.to_string()),
        ("mapKByteInDoc", m.kbyte_in_doc.to_string()),
        ("mapWrapIndentMode", m.wrap_indent_mode.to_string()),
        ("mapIsWrap", yes_no(m.is_wrap).into()),
    ]);
    for (name, value) in &attributes {
        out.set_attribute(file, name, value);
    }
    let mut scope = scope.to_vec();
    scope.push(file);
    carrier.attributes(out, &scope, old_file, FILE_ATTRIBUTES);
    for (name, lines) in [("Mark", &entry.marks), ("Fold", &entry.folds)] {
        let mut pool = Pool::new(old_file.into_iter().flat_map(|f| {
            old.children_named(f, name).filter_map(|c| {
                u64::try_from(llong(old, c, "line", -1))
                    .ok()
                    .map(|line| (line, c))
            })
        }));
        for &line in lines {
            let child = out.append_element(Some(file), name);
            out.set_attribute(child, "line", &line.to_string());
            let old_line = pool.take(&line);
            scope.push(child);
            carrier.attributes(out, &scope, old_line, LINE_ATTRIBUTES);
            carrier.children(out, &scope, old_line, &[]);
            scope.pop();
        }
    }
    carrier.children(out, &scope, old_file, &["Mark", "Fold"]);
}
