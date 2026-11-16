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

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::FormatError;
use super::xml::{Limits, Tree, pugi_int, pugi_llong, pugi_ullong};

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
            origin: Origin::NONE,
        }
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
/// carries over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFile {
    pub session: Session,
    tree: Option<Tree>,
    /// What an [`Origin`] names its file by; 0 for a session with no file.
    id: u64,
}

impl From<Session> for SessionFile {
    /// A session with no file behind it, as `writeSession` writes it.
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
    /// SES-WRITE-3: what the reader could not take back is left out and listed in
    /// [`Written::skipped`]; a number past the reader's range is [`FormatError::OutOfRange`], and
    /// output past the reader's bounds is the bound's error, so the caller keeps the session it
    /// has. Whatever this returns, [`load`] reads back.
    pub fn to_bytes(&self) -> Result<Written, FormatError> {
        let (session, skipped) = writable(&self.session)?;
        let bytes = write(&session, self.tree.as_ref(), self.id).to_bytes();
        read(&Tree::parse_with(&bytes, LIMITS)?, 0)?;
        Ok(Written { bytes, skipped })
    }
}

/// What [`SessionFile::to_bytes`] wrote, and what it left out (SES-WRITE-3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub bytes: Vec<u8>,
    pub skipped: Vec<Skipped>,
}

/// A part of the session left out of the file, by its place in the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Skipped {
    /// `files[index]` of view `view` (0 main, 1 sub).
    File { view: usize, index: usize },
    /// `file_browser.roots[index]`.
    Root { index: usize },
    /// `file_browser.roots[root].expanded[index]`.
    Expanded { root: usize, index: usize },
    /// `file_browser.selected_item`, written empty.
    SelectedItem,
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
fn kept_paths(folder: &str, paths: &[&str]) -> Vec<bool> {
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

/// Whether XML 1.0 can carry `text` (`Char`, XML 1.0 section 2.2). pugixml writes any character
/// (`pugixml.cpp:4018-4073`), so Notepad++ writes a file it then reads but other readers,
/// Tessera's included, refuse.
fn is_xml_text(text: &str) -> bool {
    text.chars().all(|c| {
        matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
    })
}

/// `session` less what the reader could not take back (SES-WRITE-3): an entry with a string XML
/// cannot carry (Tessera deviation: upstream writes it), a root the reader would skip, an
/// expanded path it would drop. A view's active index moves down by the entries left out before
/// it.
fn writable(session: &Session) -> Result<(Session, Vec<Skipped>), FormatError> {
    let int = |value: usize, field| {
        if value > i32::MAX as usize {
            Err(FormatError::OutOfRange(field))
        } else {
            Ok(())
        }
    };
    int(session.active_view, "activeView")?;
    let mut out = session.clone();
    let mut skipped = Vec::new();
    for (k, view) in [&mut out.main_view, &mut out.sub_view]
        .into_iter()
        .enumerate()
    {
        int(view.active_index, "activeIndex")?;
        let mut before_active = 0;
        let mut kept = Vec::with_capacity(view.files.len());
        for (index, entry) in std::mem::take(&mut view.files).into_iter().enumerate() {
            if entry
                .marks
                .iter()
                .chain(&entry.folds)
                .any(|&line| line > i64::MAX as u64)
            {
                return Err(FormatError::OutOfRange("line"));
            }
            if [&entry.file_name, &entry.lang, &entry.backup_file_path]
                .iter()
                .all(|text| is_xml_text(text))
            {
                kept.push(entry);
            } else {
                skipped.push(Skipped::File { view: k, index });
                if index < view.active_index {
                    before_active += 1;
                }
            }
        }
        view.files = kept;
        view.active_index -= before_active;
    }
    if let Some(browser) = &mut out.file_browser {
        if !is_xml_text(&browser.selected_item) {
            browser.selected_item.clear();
            skipped.push(Skipped::SelectedItem);
        }
        let mut roots = Vec::with_capacity(browser.roots.len());
        for (r, mut root) in std::mem::take(&mut browser.roots).into_iter().enumerate() {
            if root.folder.is_empty() || !is_xml_text(&root.folder) {
                skipped.push(Skipped::Root { index: r });
                continue;
            }
            // An unwritable path is dropped as an empty one would be.
            let paths: Vec<&str> = root
                .expanded
                .iter()
                .map(|path| if is_xml_text(path) { path.as_str() } else { "" })
                .collect();
            let kept = kept_paths(&root.folder, &paths);
            let mut index = 0;
            root.expanded.retain(|_| {
                index += 1;
                if !kept[index - 1] {
                    skipped.push(Skipped::Expanded {
                        root: r,
                        index: index - 1,
                    });
                }
                kept[index - 1]
            });
            roots.push(root);
        }
        browser.roots = roots;
    }
    Ok((out, skipped))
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
    out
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
