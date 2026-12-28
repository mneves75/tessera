//! Notepad++'s identity of each open document (docs/specs/m1-encodings/plan.md, Spine): its
//! UniMode, code page, EOL mode and the breaks whose ending differs from it, kept per buffer
//! while Zed's rope holds UTF-8 text with LF breaks only.
//!
//! `TesseraFs` calls the read doors below. A read decodes with `npp_core::doc::load` and hands Zed
//! the text behind a UTF-8 BOM, which skips Zed's own detection. The buffer adopts the decoded
//! format when Zed adds or reloads it with exactly the decoded text. A save is the buffer's own:
//! Zed hands it to Tessera's writer with the buffer (ADR 0018), and [`Documents::begin_save`]
//! encodes the buffer's text in its document's format in the turn the save starts.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    hash::{Hash as _, Hasher as _},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use editor::Editor;
use gpui::{
    App, Context, Entity, EntityId, Global, PromptLevel, Subscription, TextDirection, WeakEntity,
    Window,
};
use language::{Buffer, BufferEvent, Capability};
use npp_core::{
    codepage::CodePage,
    doc::{self, DecodeError, Encoding, Eol, Format, LoadOptions, UniMode},
    file_state,
    formats::langs::{DETECT_BLOCK_BYTES, LangType, lang_from_text_beginning},
};
use project::buffer_store::{AttachLoadedBuffer, BufferLoads, BufferStore, BufferStoreEvent};
use safe_save::{FileBinding, FileId, NodeIdentity, SaveError, within::FolderMaker};
use text::{Anchor, BufferSnapshot, ToOffset as _};
use ui::prelude::*;
use workspace::notifications::DetachAndPromptErr as _;
use workspace::{ItemSavePath, SaveIntent, StatusItemView, Workspace, item::ItemHandle};

pub(crate) mod external_change;
pub(crate) mod large_file;
pub(crate) mod missing;
pub(crate) mod open_as;
mod save_revision;

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// `defaultCodepage()`: 1252, never this Mac's locale
/// (ENC-SYS-1, `Parameters.h:1706-1715`).
const DEFAULT_CODE_PAGE: u32 = 1252;

/// Encoding > ANSI's code page (ENC-SYS-1, a CFG-DEV deviation): the one Windows gives the
/// system locale of this Mac's first preferred language (`NSLocale.preferredLanguages`), 1252
/// when there is none.
pub(crate) fn ansi_code_page() -> CodePage {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    let tag = autoreleasepool(|_| {
        // SAFETY: Foundation calls with the argument and return types their selectors declare;
        // UTF8String is read while the autorelease pool lives.
        unsafe {
            let languages: Retained<AnyObject> = msg_send![class!(NSLocale), preferredLanguages];
            let first: Option<Retained<AnyObject>> = msg_send![&*languages, firstObject];
            let first = first?;
            let utf8: *const std::ffi::c_char = msg_send![&*first, UTF8String];
            (!utf8.is_null()).then(|| {
                std::ffi::CStr::from_ptr(utf8)
                    .to_string_lossy()
                    .into_owned()
            })
        }
    })
    .unwrap_or_default();
    CodePage::new(npp_core::codepage::ansi_for_language(&tag))
        .unwrap_or_else(|_| CodePage::new(DEFAULT_CODE_PAGE).expect("1252 has a table"))
}

/// How many of a buffer's latest texts a save may match (plan, "CR-only, lone CR, mixed").
const SNAPSHOTS: usize = 8;

/// Decoded reads a load may build a buffer from, at most. A read stays until a buffer adopts it
/// or every load of its path has ended, never dropped while one may still adopt it (Codex review
/// of e49ba0b, P2); a load's read past this many is refused instead. Project search reads through
/// `open_sync` too and never makes a buffer, so its reads are not kept.
const PENDING_READS: usize = 64;

/// ENC-LOAD-1 with Preferences > MISC > Autodetect character encoding on, as Notepad++ ships.
/// A document's load reads the switch instead ([`Documents::load_options`]).
pub(crate) fn load_options(encoding: Encoding) -> LoadOptions {
    LoadOptions {
        encoding,
        autodetect: true,
        default_code_page: CodePage::new(DEFAULT_CODE_PAGE).expect("1252 has a table"),
    }
}

/// What a read door decoded for a path, until a buffer with that text adopts it.
#[derive(Clone)]
struct Read {
    path: PathBuf,
    text: TextId,
    /// A load of the path was waiting when the read was made: only such a read builds a buffer
    /// (a project search's never does).
    load: bool,
    /// Another read a buffer could have been built from decoded to the same text from another
    /// file, so which of them it was is unknown: whoever adopts either is unbound (ADR 0018, the
    /// one rule: ambiguous reads bind nothing).
    contested: bool,
    /// The format that writes the text back, or None when Rust text cannot hold the bytes.
    format: Option<Format>,
    /// Why the document opens read-only (ENC-EX-7), if it does.
    read_only: Option<String>,
    /// The bytes are exactly what Tessera last wrote for the document claiming the path.
    own: bool,
    /// The file the path named at this read: the remembered place the document claims.
    place: Option<FileId>,
    /// The read's binding (hardening K1): the adopting document's from adoption on.
    binding: Bound,
    /// LANG-HEAD-1 on the raw first block, before decoding (`Buffer.cpp:2239`, `:2275-2279`).
    sniffed: LangType,
    /// The file's size in bytes, for large-file mode (`Buffer.cpp:975-983`).
    size: u64,
}

/// A K1 binding and when it was taken. Reads and writes take their stamps from one sequence under
/// the door's lock, so a reload read before a save is never adopted over the save's binding
/// (Codex review of 0d335d2, finding 3).
#[derive(Clone)]
struct Bound {
    binding: FileBinding,
    stamp: u64,
}

impl Bound {
    /// Stamped now: call it under the door's lock.
    fn now(binding: FileBinding) -> Self {
        Self {
            binding,
            stamp: NEXT_SAVE.fetch_add(1, Ordering::SeqCst),
        }
    }
}

/// A reload's read of a document's file, until its buffer adopts the text or the reload ends
/// without it (ADR 0016): the file's binding takes effect only on adoption, so an abandoned reload
/// leaves K1 bound to the file the buffer still shows.
struct Reload {
    buffer: EntityId,
    read: Read,
}

/// What Tessera last wrote for a document: the path, the bytes, the format, exceptions placed,
/// that wrote them, and the snapshot whose format that was. It vouches for the document's file
/// only while the document's path is this one.
#[derive(Clone)]
struct Wrote {
    path: PathBuf,
    bytes: TextId,
    format: Format,
    snapshot: BufferSnapshot,
}

/// A frozen save's base while its write waits ([`Document::queued`]).
#[derive(Clone)]
struct Queued {
    save: u64,
    path: PathBuf,
    base: FileBinding,
    /// A named approval applies to its original destination or revision.
    pinned_base: bool,
}

/// What a Save As panel approved at the path it returned, taken in the panel's turn.
#[derive(Clone)]
enum Approved {
    /// The file there, or no file in the folder there.
    Entry(FileBinding),
    /// No folder there yet.
    Unmade(Unmade),
    /// The destination could not be looked up: the save is refused.
    Refused(SaveError),
}

impl Approved {
    fn at(path: &Path) -> Self {
        match FileBinding::destination(path) {
            Ok(destination) => Self::Entry(destination),
            Err(error) => Unmade::of(path).map_or(Self::Refused(error), Self::Unmade),
        }
    }
}

#[derive(Clone)]
struct PendingFormat {
    encoding: Option<(UniMode, Option<CodePage>, bool)>,
    eol: Option<Eol>,
}

struct ApprovedSaveAs {
    path: PathBuf,
    destination: Approved,
    revision: Option<SaveRevision>,
    allow_loss: bool,
    pending: Option<PendingFormat>,
    /// No user approved this path: the write may only create it.
    create_only: bool,
}

/// The nearest folder above a Save As destination that existed when its panel returned, by
/// identity. Its write makes the missing folders itself, so a folder or a link someone else puts
/// in their place is refused rather than followed (Codex review of e49ba0b, P2).
#[derive(Clone, Debug)]
pub(crate) struct Unmade {
    ancestor: PathBuf,
    folder: NodeIdentity,
    /// The folders to make under it, as the panel's path names them.
    missing: PathBuf,
}

impl Unmade {
    /// The nearest existing folder above `path`, when `path`'s own folder does not exist.
    fn of(path: &Path) -> Option<Unmade> {
        let parent = path.parent()?;
        let mut at = parent;
        loop {
            match std::fs::metadata(at) {
                Ok(found) if found.is_dir() && at != parent => {
                    return Some(Unmade {
                        ancestor: at.to_path_buf(),
                        folder: NodeIdentity::of_metadata(&found),
                        missing: parent.strip_prefix(at).ok()?.to_path_buf(),
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => at = at.parent()?,
                _ => return None,
            }
        }
    }

    /// Whether the folder above is still the one the panel saw.
    fn holds(&self) -> bool {
        std::fs::metadata(&self.ancestor)
            .is_ok_and(|found| found.is_dir() && NodeIdentity::of_metadata(&found) == self.folder)
    }

    /// Makes every missing folder under the one above, each one new, and binds `path` to no file
    /// in the last of them; the writer then refuses `path` unless its folder is that one, however
    /// Zed spells it. Each folder is made with `mkdirat` relative to its parent's descriptor and
    /// opened from it with `O_NOFOLLOW`, and the binding is that descriptor's identity, never a
    /// sample by path (Codex review of 79041cd, P2): a folder or link put in place of one made is
    /// another folder, which the writer refuses. Anything already at one of their names, a link
    /// included, refuses the write: no folder Tessera did not make here is written into. Call it
    /// under the door's lock.
    pub(crate) fn make(&self, path: &Path) -> Result<FileBinding, SaveError> {
        let refused = |error: std::io::Error| match error.raw_os_error() {
            Some(libc::EEXIST | libc::ESTALE | libc::ENOTDIR | libc::ELOOP | libc::ENOENT) => {
                SaveError::FileChangedOnDisk {
                    path: path.to_path_buf(),
                }
            }
            _ => SaveError::WriteFailed {
                path: path.to_path_buf(),
                reason: format!("its folder could not be created: {error}"),
            },
        };
        let mut folder = FolderMaker::open(&self.ancestor, self.folder).map_err(refused)?;
        let mut made = self.ancestor.clone();
        for step in self.missing.components() {
            folder = folder.make(step.as_os_str()).map_err(refused)?;
            made.push(step);
            #[cfg(test)]
            after_make(&made);
        }
        Ok(FileBinding::Absent {
            folder: Some(folder.identity()),
            previous: None,
        })
    }
}

/// What another program does in a test after [`Unmade::make`] makes a folder.
#[cfg(test)]
type AfterMake = Box<dyn FnMut(&Path)>;

#[cfg(test)]
std::thread_local! {
    /// What runs on this thread after [`Unmade::make`] makes each folder: another program.
    static AFTER_MAKE: std::cell::RefCell<Option<AfterMake>> = std::cell::RefCell::new(None);
}

#[cfg(test)]
fn after_make(made: &Path) {
    let taken = AFTER_MAKE.with(|slot| slot.borrow_mut().take());
    if let Some(mut then) = taken {
        then(made);
        AFTER_MAKE.with(|slot| *slot.borrow_mut() = Some(then));
    }
}

/// A claim on a file: its name, and the file that name stood for when Tessera last read or wrote
/// it (`None` when it did not resolve then).
#[derive(Clone)]
struct Claim {
    path: PathBuf,
    remembered: Option<FileId>,
}

/// One save of one buffer, taken in the turn Zed starts it (`buffer_store.rs:402-406`, ADR 0018):
/// the bytes are that buffer's text in that buffer's format, whatever happens before they land.
pub struct Ticket {
    buffer: EntityId,
    path: PathBuf,
    save_as: bool,
    /// The document's path when the save started.
    from: Option<PathBuf>,
    /// The file the target named when the save started.
    place: Option<FileId>,
    pub(crate) bytes: Vec<u8>,
    format: Format,
    snapshot: BufferSnapshot,
    /// This save among all saves, naming its Save As claim.
    save: u64,
    /// The file the bytes are based on, taken as they were frozen: the document's binding for a
    /// Save, the destination as the Save As panel left it for a Save As (no file, or the file the
    /// user chose to replace), or why that destination could not be looked up (a Save As into a
    /// folder not made yet then writes only in the folders it makes, [`Ticket::unmade`]).
    base: Result<FileBinding, SaveError>,
    revision_check: Option<save_revision::Check>,
    /// A Save As whose folder did not exist when its panel returned: the folder above it that
    /// did, which the write makes the rest under.
    unmade: Option<Unmade>,
    /// The write may only create its file ([`Documents::approve_new`]).
    create_only: bool,
    /// Format/EOL change to commit only once `door.write` lands on disk.
    pending: Option<PendingFormat>,
    /// Live format epoch when the ticket was prepared; prevents a delayed write from overwriting
    /// a newer user encoding/EOL change made while the save was in flight.
    format_epoch: u64,
    /// Set once the save failed or was dropped (`SaveClaim`): its write must claim nothing.
    abandoned: Arc<AtomicBool>,
    #[cfg(test)]
    pub(crate) seq: usize,
}

impl Ticket {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn buffer(&self) -> EntityId {
        self.buffer
    }

    pub(crate) fn save_id(&self) -> u64 {
        self.save
    }

    pub(crate) fn expected_revision(
        &self,
        binding: &FileBinding,
    ) -> Option<safe_save::FileRevision> {
        match self.revision_check? {
            save_revision::Check::Bound => binding.revision(),
            save_revision::Check::Approved(revision) => Some(revision),
        }
    }

    /// Whether the write may only create its file.
    pub(crate) fn create_only(&self) -> bool {
        self.create_only
    }

    /// The folder a Save As into folders not made yet makes them under ([`Unmade::make`]).
    pub(crate) fn unmade(&self) -> Option<&Unmade> {
        self.unmade.as_ref()
    }

    /// Whether the save was dropped or failed before its write.
    pub(crate) fn abandoned(&self) -> bool {
        self.abandoned.load(Ordering::SeqCst)
    }
}

/// Every write that reached the disk, in order, for the tests' oracle.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Journal {
    next: std::sync::atomic::AtomicUsize,
    pub(crate) landed: Mutex<Vec<Landed>>,
    refused: std::sync::atomic::AtomicUsize,
    reads: std::sync::atomic::AtomicUsize,
    queued: std::sync::atomic::AtomicUsize,
}

#[cfg(test)]
impl Journal {
    /// A number from the one sequence saves start and the tests sample on.
    pub(crate) fn next(&self) -> usize {
        self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    }

    /// The number `next` gives next, without taking it.
    pub(crate) fn peek(&self) -> usize {
        self.next.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The open door finished a read.
    pub(crate) fn read(&self) {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// How many reads the open door has finished.
    pub(crate) fn reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A write starts waiting for the door's lock (`up`), or has it (`!up`).
    pub(crate) fn queue(&self, up: bool) {
        if up {
            self.queued
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        } else {
            self.queued
                .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// How many writes are waiting for the door's lock: while a held read keeps it, a write
    /// counted here is decided only after the read releases it.
    pub(crate) fn queued(&self) -> usize {
        self.queued.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The door refused a write.
    pub(crate) fn refused(&self) {
        self.refused
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// How many writes the door has finished with, landed or refused: a test waits on this off
    /// the executor, so no Zed task runs between two writes.
    pub(crate) fn handled(&self) -> usize {
        self.lock().len() + self.refused.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The landed writes; the door holds this while it writes, so what the disk holds is here.
    pub(crate) fn lock(&self) -> MutexGuard<'_, Vec<Landed>> {
        self.landed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// One write that landed: the sequence number its save started at (None for a write through
/// `Fs`), the path and the bytes. Neither the writer nor what the save captured is kept: the
/// tests' oracle learns the writer from the buffer Zed handed the hook, and works out the bytes
/// from what it sampled itself.
#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct Landed {
    pub(crate) seq: Option<usize>,
    pub(crate) path: PathBuf,
    pub(crate) bytes: Vec<u8>,
}

/// A text's length and hash: adoption compares the buffer with what the door decoded without
/// keeping every searched file's text.
#[derive(Clone, Copy, PartialEq, Eq)]
struct TextId(usize, u64);

impl TextId {
    fn of_chunks<'a>(chunks: impl Iterator<Item = &'a str>) -> Self {
        let mut hasher = std::hash::DefaultHasher::new();
        let mut len = 0;
        for chunk in chunks {
            len += chunk.len();
            hasher.write(chunk.as_bytes());
        }
        len.hash(&mut hasher);
        TextId(len, hasher.finish())
    }

    fn of(text: &str) -> Self {
        Self::of_chunks(std::iter::once(text))
    }

    fn of_bytes(bytes: &[u8]) -> Self {
        let mut hasher = std::hash::DefaultHasher::new();
        hasher.write(bytes);
        bytes.len().hash(&mut hasher);
        TextId(bytes.len(), hasher.finish())
    }
}

/// One adopted document.
struct Document {
    /// Its buffer, to ask whether a reload of it is in flight.
    buffer: WeakEntity<Buffer>,
    /// Text direction belongs to the buffer, including when it is cloned into both views.
    direction: Option<TextDirection>,
    /// None while the document is untitled.
    path: Option<PathBuf>,
    /// The file `path` named when Tessera last read or wrote it.
    place: Option<FileId>,
    /// "new N" while untitled, once an editor shows it (`Buffer.cpp:1747`).
    untitled: Option<usize>,
    /// The name File › Rename gave an untitled tab (`NppIO.cpp:2134-2186`), in place of "new N".
    tab_name: Option<String>,
    /// The missing file a session placeholder stands for (`newPlaceholderDocument`).
    placeholder: Option<PathBuf>,
    /// `tab_name` is the first line's (*useContentAsTabName*), not File › Rename's.
    content_named: bool,
    /// The mode, code page and EOL mode; `exceptions` is left empty here.
    format: Option<Format>,
    /// Incremented whenever the live format, EOL conversions, or line-ending exceptions change.
    format_epoch: u64,
    /// The breaks that differ from the EOL mode, each anchored to its `\n`, so edits elsewhere move
    /// them, deleting the break drops it and undoing the deletion brings it back.
    exceptions: Vec<(Anchor, Eol)>,
    read_only: Option<String>,
    /// The buffer's latest texts, newest last.
    snapshots: VecDeque<BufferSnapshot>,
    /// What Tessera last wrote for it.
    written: Option<Wrote>,
    /// Files its Save As writes landed on that Zed has not given it yet, one entry per write: each
    /// is the document's from the moment its bytes land (`Documents::landed`) until Zed gives the
    /// buffer the file (`buffer_store.rs:465`, [`Documents::file_changed`]) or the save fails,
    /// with the binding the write left, which becomes the document's with the file.
    saved_as: Vec<(u64, Claim, Bound)>,
    /// The binding of the file at `path` whose bytes the buffer shows (hardening K1): its own
    /// read or write (a Save, a landed Save As, or a Save a Copy As onto its own file), never
    /// another document's, so neither a twin's reload nor a twin's write rebinds it (Codex review
    /// of 0d335d2, finding 1; Codex on 97c9b96, P1). Save, Save a Copy As and Move to Recycle Bin
    /// all ask it, never a path map. None for a document with no path, or one whose path Tessera
    /// could not bind: its save is refused.
    binding: Option<Bound>,
    /// Its saves whose bytes are frozen and whose writes have not run, each with the file its
    /// write may replace (ADR 0018, the one rule). One of its own writes landing on that file
    /// moves every such base onto the file it wrote, so its queued saves land in turn.
    queued: Vec<Queued>,
    /// An anchor in the text the buffer was first built from: no undo can remove that text, so a
    /// conversion marker placed on it never overlaps an undoable edit (plan, ticket 1 results).
    base: Option<Anchor>,
    /// Edit > EOL Conversion, oldest first.
    conversions: Vec<Conversion>,
    /// The options the next reload decodes with (Encoding > Character sets: uchardet off).
    forced: Option<LoadOptions>,
    /// The exact revision, format and path accepted for a lossy write (MAC-SAVE-1).
    lossy_confirmed: Option<SaveRevision>,
    /// One-shot "Save as UTF-8" choice for the in-flight save; applied only once `door.write` lands.
    pending_utf8: Option<SaveRevision>,
    /// Deferred `forget_history` for a landed Save As that changed encoding from Unicode.
    forget_history_for: Option<(u64, BufferSnapshot)>,
    /// The next reload is the one Zed starts when the file changed under a clean buffer
    /// (`BufferEvent::ReloadNeeded`, `buffer.rs:1809`; `project.rs:4130-4133`), such as after
    /// Tessera's own write. Only that reload may keep the format Tessera wrote.
    watched: bool,
    /// Tessera started the next reload (VIEW-EXT-1's Yes or silent reload): a watched reload
    /// of bytes Tessera did not write is refused unless armed ([`Documents::arm_reload`]).
    armed: bool,
    /// What the document last knew of its file (`Buffer::checkFileState`'s state), taken when it
    /// was read or written; None while untitled.
    known: Option<file_state::Known>,
    /// Large-file mode (`Buffer::_isLargeFile`, `Buffer.cpp:975-1001`), set when the file is read.
    large: bool,
    /// Notepad++'s language for the document (ADR 0017), which decides its colours; Zed's
    /// `Language` is only the mapped built-in. A reload keeps it (`Buffer.cpp:1097`).
    language: LangType,
    /// The user-defined language's name when `language` is `LangType::User`, else empty
    /// (`Buffer::_userLangExt`, `Buffer.cpp:319-327`). A reload keeps it.
    user_name: String,
    /// The language was picked from the Language menu, so a new name does not decide it again
    /// (LANG-USER-1, `_hasLangBeenSetFromMenu`, `Buffer.cpp:349`).
    picked: bool,
}

/// `NewDocDefaultSettings`' `lang`, `udl` and `codepage` (`Parameters.cpp:6562-6567`), as a new
/// document takes them (`Buffer.cpp:107-114`, `:1812-1849`; CFG-APPLY-1).
struct NewDocument {
    language: LangType,
    user_name: String,
    code_page: Option<CodePage>,
}

impl NewDocument {
    fn read(cx: &App) -> Self {
        let value = |name: &str| {
            cx.try_global::<crate::preferences::Preferences>()
                .and_then(|preferences| {
                    preferences
                        .config
                        .value("NewDocDefaultSettings", Some(name))
                })
                .map(str::to_owned)
        };
        let number = |name: &str| value(name).and_then(|raw| raw.trim().parse::<i64>().ok());
        let language = number("lang")
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| LangType::ALL.get(index).copied())
            .unwrap_or(LangType::Text);
        let udl = value("udl").unwrap_or_default();
        // `:1816-1847`: the user language with no name, or with the name of a user language no
        // longer installed, is Normal Text.
        let (language, user_name) = match language {
            LangType::User if udl.is_empty() || !crate::highlight::udl_names(cx).contains(&udl) => {
                (LangType::Text, String::new())
            }
            LangType::User => (LangType::User, udl),
            other => (other, String::new()),
        };
        let code_page = number("codepage")
            .filter(|page| *page != -1)
            .and_then(|page| u32::try_from(page).ok())
            .and_then(|page| CodePage::new(page).ok());
        Self {
            language,
            user_name,
            code_page,
        }
    }
}

/// One EOL conversion: every break takes `eol` (`NppCommands.cpp:2974-2992`, `SCI_CONVERTEOLS`).
struct Conversion {
    eol: Eol,
    /// How many of the document's exceptions it overrides: those placed before it. A break given
    /// its own ending later ([`Documents::apply_view_edits`]) keeps it while the conversion applies.
    overrides: usize,
    /// The character the marker transaction replaced with itself: while the marker is applied
    /// that character is hidden, so undo and redo of the marker switch the conversion. None when
    /// the conversion changed no break and so made no marker; it then always applies.
    replaced: Option<Anchor>,
}

impl Conversion {
    fn applies(&self, snapshot: &BufferSnapshot) -> bool {
        self.replaced
            .is_none_or(|replaced| !replaced.is_valid(snapshot))
    }
}

impl Document {
    /// The encoding and EOL mode `snapshot`'s text is written in, and how many of the oldest
    /// exceptions a conversion replaced. The exceptions are left out: a document can have one per
    /// line, and the status bar asks after every edit.
    fn mode_at(&self, snapshot: &BufferSnapshot) -> Option<(Format, usize)> {
        let mut format = self.format.clone()?;
        // Undo is last in, first out, so the newest conversion that applies decides; after it no
        // break differs from its EOL.
        let conversion = self
            .conversions
            .iter()
            .rev()
            .find(|conversion| conversion.applies(snapshot));
        if let Some(conversion) = conversion {
            format.eol = Some(conversion.eol);
        }
        let overridden = conversion.map_or(0, |conversion| conversion.overrides);
        Some((format, overridden))
    }

    /// The format that writes `snapshot`'s text, with its exceptions where they are now.
    fn format_at(&self, snapshot: &BufferSnapshot) -> Option<Format> {
        let (mut format, overridden) = self.mode_at(snapshot)?;
        let mut exceptions: Vec<(usize, Eol)> = self.exceptions[overridden..]
            .iter()
            .filter(|(anchor, _)| anchor.is_valid(snapshot))
            .map(|(anchor, eol)| (anchor.to_offset(snapshot), *eol))
            .collect();
        exceptions.sort_by_key(|&(offset, _)| offset);
        exceptions.dedup_by_key(|&mut (offset, _)| offset);
        format.exceptions = exceptions;
        Some(format)
    }
}

/// Why a save was refused. Its text names the path once and ends without a period, as Zed's
/// "Failed to save" prompt adds one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The buffer saved is no document Tessera opened.
    Unclaimed(PathBuf),
    /// The document opened read-only (ENC-EX-7).
    ReadOnly(PathBuf, String),
    /// Edit › Read-Only, or a file Tessera may not write, refused as Notepad++'s `fileSave` refuses
    /// it (`NppIO.cpp:1777-1787`).
    ReadOnlyFile(PathBuf),
    /// A write through `Fs`, not the document writer, reached an open document's path, so its
    /// format would be lost.
    Raw(PathBuf),
    /// The text cannot be written in the document's format.
    Unencodable(PathBuf, String),
    /// The code page cannot hold some characters and nobody chose to save anyway (MAC-SAVE-1).
    Lossy(PathBuf, String),
    /// Save As chose a file another tab has open (`NppIO.cpp:2048-2088`).
    Open(PathBuf),
    /// Tessera cannot tell which file the document's text came from (two files read for it
    /// decoded to one text, or a rename onto another file), so a Save could overwrite a file it
    /// never read (ADR 0018, the one rule).
    Unbound(PathBuf),
    /// A Save As whose destination is not what its panel returned: another file, or one where
    /// there was none, or no panel at all, so it could replace a file nobody chose to replace.
    Unapproved(PathBuf),
    /// View edits made against a text the buffer no longer has ([`Documents::apply_view_edits`]).
    Stale(PathBuf),
    /// A document was edited after its Save As choices were approved.
    SaveRevisionChanged(PathBuf),
    /// File › Move to Recycle Bin refused, with the reason (`NppIO.cpp:2346-2380`).
    NotTrashed(PathBuf, &'static str),
    /// File › Rename refused, with the reason (`NppIO.cpp:2097-2133`).
    NotRenamed(PathBuf, &'static str),
}

/// The characters a code page cannot hold (MAC-SAVE-1): how many, and the first with its line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lost {
    count: usize,
    first: char,
    line: usize,
}

struct SaveRevision {
    snapshot: BufferSnapshot,
    format: Format,
    path: Option<PathBuf>,
}

#[derive(Clone, Copy)]
enum LossyChoice {
    SaveAnyway,
    Utf8,
}

impl SaveRevision {
    fn matches(&self, snapshot: &BufferSnapshot, format: &Format, path: Option<&Path>) -> bool {
        self.snapshot.version() == snapshot.version()
            && &self.format == format
            && self.path.as_deref() == path
    }

    fn lossy_message(&self, format: &Format) -> Option<String> {
        let lost = Lost::of_chunks(self.snapshot.as_rope().chunks(), format.code_page?)?;
        Some(lost.describe(&encoding_name(format)))
    }
}

fn ascii_roundtrip_masks() -> &'static Vec<(u32, u128)> {
    static MASKS: std::sync::OnceLock<Vec<(u32, u128)>> = std::sync::OnceLock::new();
    MASKS.get_or_init(|| {
        let mut out: Vec<(u32, u128)> = CodePage::all()
            .map(|page| (page.number(), compute_ascii_mask(page)))
            .collect();
        out.sort_unstable_by_key(|&(num, _)| num);
        out
    })
}

fn compute_ascii_mask(page: CodePage) -> u128 {
    let mut mask = 0u128;
    for byte in 0u8..=127 {
        let buf = [byte];
        if let Ok(one) = std::str::from_utf8(&buf)
            && page.decode(&page.encode(one)) == one
        {
            mask |= 1u128 << u32::from(byte);
        }
    }
    mask
}

fn ascii_mask_for(page: CodePage) -> u128 {
    let masks = ascii_roundtrip_masks();
    masks
        .binary_search_by_key(&page.number(), |&(num, _)| num)
        .map_or_else(|_| compute_ascii_mask(page), |idx| masks[idx].1)
}

fn is_char_lossless(page: CodePage, character: char, cache: &mut [(char, bool); 1024]) -> bool {
    let slot = &mut cache[(character as usize) & 1023];
    if slot.0 == character {
        return slot.1;
    }
    let mut buf = [0u8; 4];
    let one = character.encode_utf8(&mut buf);
    let ok = page.decode(&page.encode(one)) == *one;
    *slot = (character, ok);
    ok
}

fn record_lost(lost: &mut Option<Lost>, character: char, line: usize) {
    match lost {
        Some(lost) => lost.count += 1,
        None => {
            *lost = Some(Lost {
                count: 1,
                first: character,
                line,
            });
        }
    }
}

impl Lost {
    fn of(text: &str, page: CodePage) -> Option<Self> {
        Self::of_chunks(std::iter::once(text), page)
    }

    fn of_chunks<'a>(chunks: impl Iterator<Item = &'a str>, page: CodePage) -> Option<Self> {
        let ascii_mask = ascii_mask_for(page);
        let all_ascii_ok = ascii_mask == u128::MAX;
        let mut lost: Option<Lost> = None;
        let mut lines_before = 1usize;
        let mut cache = [('\0', false); 1024];

        for chunk in chunks {
            if lost.is_none() && all_ascii_ok && chunk.is_ascii() {
                lines_before += byte_newlines(chunk.as_bytes());
                continue;
            }
            if all_ascii_ok {
                let bytes = chunk.as_bytes();
                let mut idx = 0usize;
                while idx < bytes.len() {
                    let Some(rel) = bytes[idx..].iter().position(|&b| b >= 0x80) else {
                        if lost.is_none() {
                            lines_before += byte_newlines(&bytes[idx..]);
                        }
                        break;
                    };
                    if lost.is_none() {
                        lines_before += byte_newlines(&bytes[idx..idx + rel]);
                    }
                    let at = idx + rel;
                    let character = chunk[at..].chars().next().unwrap_or('\0');
                    if !is_char_lossless(page, character, &mut cache) {
                        record_lost(&mut lost, character, lines_before);
                    }
                    idx = at + character.len_utf8();
                }
            } else {
                for character in chunk.chars() {
                    if character == '\n' {
                        if lost.is_none() {
                            lines_before += 1;
                        }
                        continue;
                    }
                    let ok = if character.is_ascii() {
                        (ascii_mask & (1u128 << (character as u32))) != 0
                    } else {
                        is_char_lossless(page, character, &mut cache)
                    };
                    if !ok {
                        record_lost(&mut lost, character, lines_before);
                    }
                }
            }
        }
        lost
    }

    fn describe(&self, encoding: &str) -> String {
        let characters = if self.count == 1 {
            "character"
        } else {
            "characters"
        };
        format!(
            "{} {characters} cannot be saved in {encoding}, the first “{}” on line {}",
            self.count, self.first, self.line
        )
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Unclaimed(path) => write!(
                f,
                "“{}” is not a document Tessera opened, so its encoding is unknown. It was not saved",
                path.display()
            ),
            Refusal::ReadOnly(path, reason) => write!(
                f,
                "“{}” is open read-only: {reason}. It was not saved",
                path.display()
            ),
            Refusal::ReadOnlyFile(path) => write!(
                f,
                "{}",
                safe_save::SaveError::NotWritable { path: path.clone() }
                    .to_string()
                    .trim_end_matches('.')
            ),
            Refusal::Raw(path) => write!(
                f,
                "“{}” would have been saved without its encoding and line endings. It was not saved",
                path.display()
            ),
            Refusal::Lossy(path, lost) => write!(
                f,
                "“{}”: {lost}; Save asks first. It was not saved",
                path.display()
            ),
            Refusal::Open(path) => write!(
                f,
                "“{}” is already open in another tab or is being loaded. It was not saved; try again after the load finishes",
                path.display()
            ),
            Refusal::Unbound(path) => write!(
                f,
                "Tessera cannot tell whether “{}” is still the file it read, so saving could overwrite another file. It was not saved; Save As still works",
                path.display()
            ),
            Refusal::Unapproved(path) => write!(
                f,
                "“{}” changed after it was chosen in the Save As panel, so saving could replace a file nobody chose to replace. It was not saved; Save As again",
                path.display()
            ),
            Refusal::Stale(path) => write!(
                f,
                "“{}” changed while it was searched. Nothing was replaced",
                path.display()
            ),
            Refusal::SaveRevisionChanged(path) => write!(
                f,
                "“{}” changed while Save As was being prepared. It was not saved",
                path.display()
            ),
            Refusal::Unencodable(path, reason) => write!(
                f,
                "“{}” cannot be written in its encoding ({reason}). It was not saved",
                path.display()
            ),
            Refusal::NotTrashed(path, reason) => write!(
                f,
                "“{}” {reason}. It was not moved to the Trash",
                path.display()
            ),
            Refusal::NotRenamed(path, reason) => {
                write!(f, "“{}” {reason}. It was not renamed", path.display())
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReloadKind {
    Forced(LoadOptions),
    Armed,
    Watched,
}

/// Request-bound reload authorization captured on the calling thread before a blocking read runs,
/// so concurrent twin-window reads cannot steal each other's forced/armed/watched authorization
/// regardless of worker completion order.
#[derive(Clone, Copy)]
pub struct ReloadClaim {
    buffer: EntityId,
    kind: ReloadKind,
}

#[derive(Default)]
struct State {
    reads: VecDeque<Read>,
    documents: HashMap<EntityId, Document>,
    /// Files Zed is loading a buffer for (`BufferLoads`), one entry per load.
    loading: Vec<(u64, Claim)>,
    /// Documents a character set or Encode in is reading again: an editor opened meanwhile
    /// starts locked (`run_encoding`).
    reinterpreting: HashSet<EntityId>,
    /// Reloads read and not yet adopted, kept apart from `reads` so no search read evicts one.
    reloads: Vec<Reload>,
    /// Ordered armed/watched reload triggers so twin buffers on one path stay isolated.
    reload_triggers: VecDeque<(EntityId, ReloadKind)>,
    /// The destination each buffer's Save As panel returned, as it was the moment the panel
    /// returned: the file the user chose to replace, or none.
    approved: HashMap<EntityId, ApprovedSaveAs>,
    overwrite: Option<save_revision::Approval>,
    /// config.xml's `largeFileRestriction`, kept for the load door's threads.
    restriction: npp_core::large_file::Restriction,
    huge: large_file::Huge,
    open_as: open_as::Door,
    /// config.xml's `DetectEncoding` is `no` (ENC-LOAD-3), kept for the load door's threads.
    no_encoding_detection: bool,
}

impl Documents {
    /// A document's load options: uchardet runs unless `DetectEncoding` is `no`
    /// (`Buffer.cpp:2258-2262`; ENC-LOAD-3).
    pub(crate) fn load_options(&self, encoding: Encoding) -> LoadOptions {
        LoadOptions {
            autodetect: !self.lock().no_encoding_detection,
            ..load_options(encoding)
        }
    }
}

impl State {
    /// The reservation table (Codex m1h): every claim on a file, with the document holding it.
    /// A document claims its path and each Save As write of it that landed and is not adopted
    /// yet, and the file each reload of it read until the buffer adopts it or the reload ends; a
    /// file Zed is loading a buffer for is claimed by nobody yet. A read that builds no buffer (a
    /// project search) claims nothing.
    ///
    /// A Save As claim is added under the door's lock, as its write lands, and a reload's claim
    /// as its read is decoded. A load's claim is
    /// added on the main thread without it, before the load's read: safe because that read takes
    /// the door's lock, so a write let through before the claim lands before the read and is what
    /// the document reads. Claims are dropped under this registry's lock alone (adoption, a load
    /// ending, a release, an abandoned save). The main thread never takes the door's lock.
    fn claims(&self) -> impl Iterator<Item = (Option<EntityId>, &Path, Option<&FileId>)> {
        let documents = self.documents.iter().flat_map(|(&id, document)| {
            let path = document
                .path
                .as_deref()
                .map(|path| (Some(id), path, document.place.as_ref()));
            let saved_as = document.saved_as.iter().map(move |(_, claim, _)| {
                (Some(id), claim.path.as_path(), claim.remembered.as_ref())
            });
            path.into_iter().chain(saved_as)
        });
        let reloads = self.reloads.iter().map(|reload| {
            (
                Some(reload.buffer),
                reload.read.path.as_path(),
                reload.read.place.as_ref(),
            )
        });
        let loading = self
            .loading
            .iter()
            .map(|(_, claim)| (None, claim.path.as_path(), claim.remembered.as_ref()));
        documents.chain(reloads).chain(loading)
    }

    /// A claimed file that `path` is, or that lies inside the folder `path`, unless `asking`
    /// holds it too: a document always writes its own file, which one file open in two windows
    /// (two documents) shares. Files compare as `safe_save::FileId`s taken now, since every save
    /// swaps a new inode in.
    fn claimant(&self, path: &Path, asking: Option<EntityId>) -> Option<PathBuf> {
        self.claimant_of(path, FileId::of(path), asking, None)
    }

    /// [`State::claimant`] for `target`, the file `path` names as the caller found it. `own`, when
    /// given, is the caller's decision that `target` is the asker's own file, in place of its name.
    fn claimant_of(
        &self,
        path: &Path,
        target: Option<FileId>,
        asking: Option<EntityId>,
        own: Option<bool>,
    ) -> Option<PathBuf> {
        // A target that cannot be resolved is refused, even to its owner: its file is unknown.
        let Some(target) = target else {
            return Some(path.to_path_buf());
        };
        let touched: Vec<_> = self
            .claims()
            .filter(|(_, claim, remembered)| touches(&target, path, claim, *remembered))
            .collect();
        // A pending load has no document yet. Even an existing owner must wait until its
        // read has registered, otherwise the new buffer could open clean over stale bytes.
        if let Some((_, path, _)) = touched.iter().find(|(holder, _, _)| holder.is_none()) {
            return Some(path.to_path_buf());
        }
        // The asker's own file is the one its name is (literally or resolved now): a match only
        // through a remembered id never exempts, since the file system reuses inodes. Passing the
        // claims only lets the write reach the one rule, which then decides it by identity.
        let by_name =
            |claim: &Path| claim == path || FileId::of(claim).is_some_and(|now| target.is(&now));
        let own = own.unwrap_or_else(|| {
            touched
                .iter()
                .any(|(holder, claim, _)| *holder == asking && by_name(claim))
        });
        if asking.is_some() && own {
            return None;
        }
        // Name another holder's claim when there is one: it is the reason for the refusal.
        touched
            .iter()
            .find(|(holder, _, _)| *holder != asking)
            .or(touched.first())
            .map(|(_, claim, _)| claim.to_path_buf())
    }
}

static NEXT_SAVE: AtomicU64 = AtomicU64::new(0);

/// A save's claim on its file. Zed gives the buffer the file only after the save task returns
/// (`buffer_store.rs:465`). The writer returns this guard with its file; Zed keeps it through
/// adoption. Every end (adoption, failure or cancellation) releases exactly this save's claim.
pub struct SaveClaim {
    documents: Arc<Documents>,
    buffer: EntityId,
    save: u64,
    abandoned: Arc<AtomicBool>,
}

impl Drop for SaveClaim {
    fn drop(&mut self) {
        let mut state = self.documents.lock();
        self.abandoned.store(true, Ordering::SeqCst);
        if let Some(document) = state.documents.get_mut(&self.buffer) {
            document.saved_as.retain(|(save, _, _)| *save != self.save);
            document.queued.retain(|queued| queued.save != self.save);
        }
    }
}

/// A file claimed while Zed loads a buffer for it, released when the load ends however it ends:
/// the buffer added, the read failed, no buffer built (a binary file) or the load dropped.
pub(crate) struct Loading {
    documents: Arc<Documents>,
    id: u64,
}

impl Drop for Loading {
    fn drop(&mut self) {
        let mut state = self.documents.lock();
        let Some(at) = state.loading.iter().position(|(id, _)| *id == self.id) else {
            return;
        };
        let (_, claim) = state.loading.remove(at);
        // With the other files it remembers (`Documents::open`).
        state.loading.retain(|(id, _)| *id != self.id);
        // A load's reads may build its buffer until it ends; once no load of the path waits, no
        // buffer is built from them.
        if !state
            .loading
            .iter()
            .any(|(_, other)| other.path == claim.path)
        {
            state.reads.retain(|read| read.path != claim.path);
        }
    }
}

/// The registry, shared by `TesseraFs` (its doors run on background threads) and the app.
#[derive(Default)]
pub struct Documents(Mutex<State>, #[cfg(test)] pub(crate) Journal);

impl Documents {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Every update leaves the maps whole; a panic elsewhere does not poison them.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `open_sync`: every text read decodes (plan, "Read doors"). A read a load waits for is
    /// refused past [`PENDING_READS`] of them, so none is dropped while a buffer may adopt it.
    pub fn open(&self, path: &Path, bytes: &[u8], binding: FileBinding) -> anyhow::Result<Vec<u8>> {
        let options = self.load_options(Encoding::Undecided);
        let (text, mut read) = self.decode(path, bytes, binding, options, None);
        let decoded = [BOM, text.as_bytes()].concat();
        let mut state = self.lock();
        read.load = state.loading.iter().any(|(_, claim)| claim.path == path);
        // No buffer is built from a read no load waits for (a project search's).
        if !read.load {
            return Ok(decoded);
        }
        if state.reads.len() >= PENDING_READS {
            anyhow::bail!(
                "Tessera is opening too many files at once, so “{}” was not opened. Open it again",
                path.display()
            );
        }
        // `open_sync` names only the path, so a read cannot be told from another load's read of
        // the same path. Each load of it keeps every file read there while it loads: claiming a
        // file too many is safe, losing the one a load read is not (ADR 0018, Claims).
        let mut also = Vec::new();
        for (id, claim) in &mut state.loading {
            if claim.path != path {
                continue;
            }
            match claim.remembered {
                None => claim.remembered = read.place.clone(),
                Some(_) if read.place.is_some() && !also.iter().any(|(load, _)| load == id) => {
                    also.push((
                        *id,
                        Claim {
                            path: path.to_path_buf(),
                            remembered: read.place.clone(),
                        },
                    ));
                }
                Some(_) => {}
            }
        }
        state.loading.extend(also);
        state.reads.push_back(read);
        Ok(decoded)
    }

    /// Decode one new buffer as Encoding › Character sets does (NppCommands.cpp:3150–3198).
    /// The returned binding belongs to this load even when another read produced identical text.
    pub(crate) fn open_with_code_page(
        self: &Arc<Self>,
        path: &Path,
        bytes: &[u8],
        binding: FileBinding,
        code_page: CodePage,
        loading: Loading,
    ) -> (String, AttachLoadedBuffer) {
        let options = LoadOptions {
            autodetect: false,
            ..load_options(Encoding::CodePage(code_page))
        };
        let (text, read) = self.decode(path, bytes, binding, options, None);
        if let Some((_, claim)) = self
            .lock()
            .loading
            .iter_mut()
            .find(|(id, _)| *id == loading.id)
        {
            claim.remembered = read.place.clone();
        }
        let documents = self.clone();
        let attach = Box::new(move |buffer: &Entity<Buffer>, cx: &mut App| {
            documents.adopt_read(buffer, Some(read), cx);
            drop(loading);
        });
        (text, attach)
    }

    /// `load_bytes`: a path an open document claims is decoded from that document's code page
    /// (ENC-RELOAD-1); any other path (an image) gets its bytes as they are.
    ///
    /// Zed reloads a file after some of Tessera's own saves (a watcher event that arrives after a
    /// later save). Notepad++ never reloads its own save, so bytes that are exactly what Tessera
    /// last wrote keep the format that wrote them instead of being detected again (an EOL mode
    /// re-read from a file whose first break is an exception would change).
    ///
    /// The read's `binding` waits with the decoded read for the buffer to adopt it
    /// ([`Documents::adopt`]); it comes back when no document claims the path.
    /// Claims the oldest pending reload authorization for a specific `buffer` at `path` on the
    /// initiating thread before spawning blocking disk I/O (ADR 0018). Always scopes the returned
    /// claim to `buffer` when `buffer` is a registered document at `path`, so a twin buffer's
    /// watched reload can never steal another twin's `Forced` or `Armed` authorization.
    pub fn claim_reload_for(&self, buffer: EntityId, path: &Path) -> Option<ReloadClaim> {
        let mut state = self.lock();
        let is_registered = state
            .documents
            .get(&buffer)
            .is_some_and(|document| document.path.as_deref() == Some(path));
        if !is_registered {
            return None;
        }
        if let Some(pos) = state
            .reload_triggers
            .iter()
            .position(|(id, _)| *id == buffer)
        {
            let (_, kind) = state
                .reload_triggers
                .remove(pos)
                .expect("position is in range");
            if matches!(kind, ReloadKind::Forced(_))
                && let Some(document) = state.documents.get_mut(&buffer)
            {
                document.forced = None;
            }
            return Some(ReloadClaim { buffer, kind });
        }
        let document = state.documents.get_mut(&buffer).expect("registered");
        let kind = if let Some(forced) = document.forced.take() {
            ReloadKind::Forced(forced)
        } else if document.armed {
            ReloadKind::Armed
        } else if document.watched {
            ReloadKind::Watched
        } else {
            // Explicit reload (`File › Reload`, `View › Monitoring`, or direct `buffer.reload`):
            // not a watcher event, so allow reloading changed bytes while keeping the claim
            // strictly bound to `buffer`.
            ReloadKind::Armed
        };
        Some(ReloadClaim { buffer, kind })
    }

    /// Claims the oldest pending reload authorization for `path` on the initiating thread before
    /// spawning blocking disk I/O.
    pub fn claim_reload(&self, path: &Path) -> Option<ReloadClaim> {
        let mut state = self.lock();
        let pos = state.reload_triggers.iter().position(|(id, _)| {
            state
                .documents
                .get(id)
                .is_some_and(|document| document.path.as_deref() == Some(path))
        })?;
        let (buffer, kind) = state
            .reload_triggers
            .remove(pos)
            .expect("position is in range");
        if matches!(kind, ReloadKind::Forced(_))
            && let Some(document) = state.documents.get_mut(&buffer)
        {
            document.forced = None;
        }
        Some(ReloadClaim { buffer, kind })
    }

    pub fn reload(
        &self,
        path: &Path,
        bytes: Vec<u8>,
        binding: FileBinding,
        claim: Option<ReloadClaim>,
    ) -> anyhow::Result<(Vec<u8>, Option<FileBinding>)> {
        let mut state = self.lock();
        let mut twins: Vec<EntityId> = state
            .documents
            .iter()
            .filter(|(_, document)| document.path.as_deref() == Some(path))
            .map(|(&id, _)| id)
            .collect();
        if twins.is_empty() {
            return Ok((bytes, Some(binding)));
        }
        twins.sort_unstable();
        // Bytes Tessera last wrote at the path, for any document there.
        let tessera_wrote = state.documents.values().any(|document| {
            document.written.as_ref().is_some_and(|written| {
                written.path == path && written.bytes == TextId::of_bytes(&bytes)
            })
        });
        let autodetect = !state.no_encoding_detection;
        let bytes_id = TextId::of_bytes(&bytes);
        let options_for = |document: &Document| {
            let code_page = document.format.as_ref().and_then(|format| format.code_page);
            let encoding = code_page.map_or(Encoding::Undecided, Encoding::CodePage);
            LoadOptions {
                autodetect,
                ..load_options(encoding)
            }
        };
        let kept_for = |document: &Document, watched: bool| {
            document
                .written
                .as_ref()
                .filter(|_| watched)
                .filter(|written| written.path == path)
                .filter(|written| written.bytes == bytes_id)
                .map(|written| written.format.clone())
        };
        let claim = claim.filter(|claim| twins.contains(&claim.buffer));
        let (buffer, options, kept, refused, exclusive) = if let Some(claim) = claim {
            let has_more_watched = state.reload_triggers.iter().any(|&(other, other_kind)| {
                other == claim.buffer && other_kind == ReloadKind::Watched
            });
            let document = state.documents.get_mut(&claim.buffer).expect("twin exists");
            match claim.kind {
                ReloadKind::Forced(forced) => (claim.buffer, forced, None, false, true),
                ReloadKind::Armed => {
                    let watched = std::mem::take(&mut document.watched);
                    let kept = kept_for(document, watched);
                    let options = options_for(document);
                    (claim.buffer, options, kept, false, true)
                }
                ReloadKind::Watched => {
                    let armed = document.armed;
                    let kept = kept_for(document, true);
                    if !has_more_watched {
                        document.watched = false;
                    }
                    let refused = !armed && !tessera_wrote;
                    let options = options_for(document);
                    (claim.buffer, options, kept, refused, true)
                }
            }
        } else if let Some(pos) = state
            .reload_triggers
            .iter()
            .position(|(id, _)| twins.contains(id))
        {
            let (id, kind) = state
                .reload_triggers
                .remove(pos)
                .expect("position is in range");
            let has_more_watched = state
                .reload_triggers
                .iter()
                .any(|&(other, other_kind)| other == id && other_kind == ReloadKind::Watched);
            let document = state.documents.get_mut(&id).expect("twin exists");
            match kind {
                ReloadKind::Forced(forced) => {
                    document.forced = None;
                    (id, forced, None, false, true)
                }
                ReloadKind::Armed => {
                    let watched = std::mem::take(&mut document.watched);
                    let kept = kept_for(document, watched);
                    let options = options_for(document);
                    (id, options, kept, false, true)
                }
                ReloadKind::Watched => {
                    let armed = document.armed;
                    let kept = kept_for(document, true);
                    if !has_more_watched {
                        document.watched = false;
                    }
                    let refused = !armed && !tessera_wrote;
                    let options = options_for(document);
                    (id, options, kept, refused, true)
                }
            }
        } else if let Some(forced_id) = twins
            .iter()
            .copied()
            .find(|id| state.documents.get(id).is_some_and(|d| d.forced.is_some()))
        {
            let forced = state
                .documents
                .get_mut(&forced_id)
                .and_then(|document| document.forced.take())
                .expect("forced was checked");
            (forced_id, forced, None, false, true)
        } else if let Some(armed_id) = twins
            .iter()
            .copied()
            .find(|id| state.documents.get(id).is_some_and(|d| d.armed))
        {
            let document = state.documents.get_mut(&armed_id).expect("twin exists");
            let watched = std::mem::take(&mut document.watched);
            let kept = kept_for(document, watched);
            let options = options_for(document);
            (armed_id, options, kept, false, true)
        } else if let Some(watched_id) = twins.iter().copied().find(|id| {
            state
                .documents
                .get(id)
                .is_some_and(|d| d.watched && !d.armed)
        }) {
            let document = state.documents.get_mut(&watched_id).expect("twin exists");
            document.watched = false;
            let kept = kept_for(document, true);
            let refused = !tessera_wrote;
            let options = options_for(document);
            (watched_id, options, kept, refused, true)
        } else {
            let id = twins[0];
            let document = state.documents.get(&id).expect("twin exists");
            let options = options_for(document);
            (id, options, None, false, false)
        };
        drop(state);
        let (text, read) = self.decode(path, &bytes, binding, options, kept);
        let decoded = [BOM, text.as_bytes()].concat();
        let mut state = self.lock();
        // A watched reload that changes no text (a new mode or time alone) still runs: the
        // buffer takes the file's read-only attribute from it.
        let same_text = state
            .documents
            .get(&buffer)
            .and_then(|document| document.snapshots.back())
            .is_some_and(|snapshot| TextId::of_chunks(snapshot.as_rope().chunks()) == read.text);
        if refused && !same_text {
            anyhow::bail!(
                "{}: changed on disk; Tessera's external change check decides the reload",
                path.display()
            );
        }
        // Only deliver the decoded read to authorized twin(s): a forced, armed, or watched reload
        // targets its own buffer (never an unarmed watched twin); an ordinary reload reaches
        // non-watched twins on the path.
        let holders: Vec<EntityId> = if exclusive {
            vec![buffer]
        } else {
            state
                .documents
                .iter()
                .filter(|&(&id, document)| {
                    id == buffer
                        || (document.path.as_deref() == Some(path)
                            && (!document.watched || document.armed))
                })
                .map(|(&id, _)| id)
                .collect()
        };
        for holder in holders {
            state.reloads.push(Reload {
                buffer: holder,
                read: read.clone(),
            });
        }
        Ok((decoded, None))
    }

    /// Whether `path`'s current size would trigger the 2 GB warning under current preferences.
    pub(crate) fn asks_before_opening(&self, path: &Path) -> bool {
        let Ok(size) = std::fs::metadata(path).map(|metadata| metadata.len()) else {
            return false;
        };
        self.lock().restriction.asks_before_opening(size)
    }

    /// Whether the 2 GB confirmation warning is active (not suppressed).
    pub(crate) fn asks_for_huge(&self) -> bool {
        !self.lock().restriction.suppress_2gb_warning
    }

    /// The place a claim remembers is the file the bound read read (`FileId::bound`).
    fn decode(
        &self,
        path: &Path,
        bytes: &[u8],
        binding: FileBinding,
        options: LoadOptions,
        kept: Option<Format>,
    ) -> (String, Read) {
        // MAC-INSPECT-1: transparently decompress .gz/.bz2 archives read-only with a 64 MiB cap
        // so a plain Save never overwrites a compressed file with uncompressed bytes.
        let (effective_bytes, archive_read_only): (std::borrow::Cow<'_, [u8]>, Option<String>) =
            if crate::tessera_defaults::transparent_compressed_enabled()
                && let Some(kind) = npp_core::inspect::detect_compressed(path, bytes)
            {
                match npp_core::inspect::decompress_bounded(bytes, kind, 64 << 20) {
                    Ok(plain) => (
                        std::borrow::Cow::Owned(plain),
                        Some("opened read-only from compressed archive; copy to a new document to edit or save uncompressed".into()),
                    ),
                    Err(err) => (
                        std::borrow::Cow::Borrowed(bytes),
                        Some(format!("compressed archive could not be expanded: {err}")),
                    ),
                }
            } else {
                (std::borrow::Cow::Borrowed(bytes), None)
            };
        let bytes = effective_bytes.as_ref();
        let sniffed = lang_from_text_beginning(&bytes[..bytes.len().min(DETECT_BLOCK_BYTES)]);
        let loaded = doc::load(bytes, &options);
        let (text, format, mut read_only, own) = match loaded {
            Ok(loaded)
                if archive_read_only.is_none()
                    && kept.as_ref().is_some_and(|kept| {
                        doc::encode(&loaded.text, kept).is_ok_and(|written| written == bytes)
                    }) =>
            {
                (loaded.text, kept, None, true)
            }
            Ok(loaded) if loaded.lossless => (loaded.text, Some(loaded.format), None, false),
            Ok(loaded) => {
                let reason = format!(
                    "saving it as {} would change its bytes",
                    encoding_name(&loaded.format)
                );
                (loaded.text, Some(loaded.format), Some(reason), false)
            }
            Err(error) => (
                lossy_text(bytes, &error),
                None,
                Some(error.to_string()),
                false,
            ),
        };
        if archive_read_only.is_some() {
            read_only = archive_read_only;
        }
        let read = Read {
            path: path.to_path_buf(),
            text: TextId::of(&text),
            load: false,
            contested: false,
            format,
            read_only,
            own,
            place: FileId::bound(path, &binding),
            binding: Bound::now(binding),
            sniffed,
            size: bytes.len() as u64,
        };
        (text, read)
    }

    /// The binding K1 checks a document's save against (ADR 0018, the one rule): the file its
    /// bytes were based on when they were frozen, or the file the document's own later writes put
    /// in that file's place ([`Documents::landed`]). Never what the path names now.
    pub(crate) fn save_binding(&self, ticket: &Ticket) -> Result<FileBinding, SaveError> {
        let state = self.lock();
        let document =
            state
                .documents
                .get(&ticket.buffer)
                .ok_or_else(|| SaveError::WriteFailed {
                    path: ticket.path.clone(),
                    reason: "its document was closed".into(),
                })?;
        if let Some(queued) = document
            .queued
            .iter()
            .find(|queued| queued.save == ticket.save)
        {
            return Ok(queued.base.clone());
        }
        // A Save As into folders not made yet is bound by the door as it makes them
        // ([`Unmade::make`]); any other base that could not be looked up refuses the save.
        ticket.base.clone()
    }

    /// Approves a Save As of `buffer` to `path` that no panel chose (MAC-QUIT-1): only where there
    /// is no file, so the write creates one and never replaces any. False when something is there
    /// or it cannot be looked up. Call it in the turn that starts the save.
    pub(crate) fn approve_new(&self, buffer: EntityId, path: &Path) -> bool {
        let destination = Approved::at(path);
        let free = matches!(
            destination,
            Approved::Entry(FileBinding::Absent { .. }) | Approved::Unmade(_)
        );
        if free {
            let approved = ApprovedSaveAs {
                path: path.to_path_buf(),
                destination,
                revision: None,
                allow_loss: false,
                pending: None,
                create_only: true,
            };
            self.lock().approved.insert(buffer, approved);
        }
        free
    }

    /// Model the panel's approval in tests that start a write directly.
    #[cfg(test)]
    pub(crate) fn approve(&self, buffer: EntityId, path: &Path) {
        let approved = ApprovedSaveAs {
            path: path.to_path_buf(),
            destination: Approved::at(path),
            revision: None,
            allow_loss: false,
            pending: None,
            create_only: false,
        };
        self.lock().approved.insert(buffer, approved);
    }

    /// A save starts: the buffer's text and format now, encoded, or why it is not written. Refused
    /// are a buffer that is no document, a read-only one (ENC-EX-7, or any but a Save As), text its code page cannot hold that
    /// nobody chose to save anyway (MAC-SAVE-1), and a Save As onto a file another tab has open
    /// (`NppIO.cpp:2048-2088`).
    pub fn begin_save(
        &self,
        buffer: &Entity<Buffer>,
        save_as: bool,
        path: &Path,
        cx: &App,
    ) -> Result<Ticket, Refusal> {
        let snapshot = buffer.read(cx).text_snapshot();
        let id = buffer.entity_id();
        let mut state = self.lock();
        let approval = match state.approved.entry(id) {
            std::collections::hash_map::Entry::Occupied(entry)
                if save_as && entry.get().path == path =>
            {
                Some(entry.remove())
            }
            _ => None,
        };
        let refused = |refusal: fn(PathBuf) -> Refusal| refusal(path.to_path_buf());
        let document = state
            .documents
            .get(&id)
            .ok_or_else(|| refused(Refusal::Unclaimed))?;
        if let Some(reason) = &document.read_only {
            return Err(Refusal::ReadOnly(path.to_path_buf(), reason.clone()));
        }
        // Zed's Save, Save All and close never save it (`Editor::can_save`), but a direct save
        // does: the Encoding menu's "Save Current Modification" (`NppCommands.cpp:3169-3172`).
        if !save_as && buffer.read(cx).capability() != Capability::ReadWrite {
            return Err(refused(Refusal::ReadOnlyFile));
        }
        if state.claimant(path, Some(id)).is_some() {
            return Err(refused(Refusal::Open));
        }
        let revision_check = if let Some(ApprovedSaveAs {
            destination: Approved::Entry(binding),
            ..
        }) = approval.as_ref()
        {
            panel_revision(binding, cx).map(save_revision::Check::Approved)
        } else {
            save_revision::ticket_check(state.overwrite.as_ref(), document, id, path, save_as, cx)?
        };
        // The file these bytes are based on. A Save writes over the file the document last read
        // and took, or last wrote; one whose base is unknown (a conflicted read, a rename onto
        // another file) is refused. A Save As writes where the panel's destination was.
        let mut allow_loss = false;
        let mut pending = None;
        let mut create_only = false;
        let (base, unmade) = if save_as {
            // The destination as the panel returned it, which it must still be: the user approved
            // replacing that file, or writing where there was none (Codex review of e49ba0b, P1).
            let approved = approval.ok_or_else(|| refused(Refusal::Unapproved))?;
            if let Some(revision) = &approved.revision
                && !document.format_at(&snapshot).is_some_and(|format| {
                    revision.matches(&snapshot, &format, document.path.as_deref())
                })
            {
                return Err(refused(Refusal::SaveRevisionChanged));
            }
            allow_loss = approved.allow_loss;
            pending = approved.pending;
            create_only = approved.create_only;
            let now = FileBinding::destination(path);
            match &approved.destination {
                Approved::Entry(approved) => {
                    if !now.is_ok_and(|now| same_entry(approved, &now)) {
                        return Err(refused(Refusal::Unapproved));
                    }
                    (Ok(approved.clone()), None)
                }
                // Folders not made yet (Zed would create them, `fs.rs:1027`): still not made, under
                // the same folder; the write makes them (`Unmade::make`).
                Approved::Unmade(unmade) => {
                    if now.is_ok() || !unmade.holds() {
                        return Err(refused(Refusal::Unapproved));
                    }
                    let unmade_yet = SaveError::WriteFailed {
                        path: path.to_path_buf(),
                        reason: "its folder is not made yet".into(),
                    };
                    (Err(unmade_yet), Some(unmade.clone()))
                }
                Approved::Refused(error) => (Err(error.clone()), None),
            }
        } else if document.path.as_deref() == Some(path) {
            let bound = document.binding.as_ref();
            let bound = bound.ok_or_else(|| refused(Refusal::Unbound))?;
            (Ok(bound.binding.clone()), None)
        } else {
            let saved = document.saved_as.iter().rev();
            let mut written = saved.filter(|(_, claim, _)| claim.path == path);
            let (_, _, bound) = written.next().ok_or_else(|| refused(Refusal::Unbound))?;
            (Ok(bound.binding.clone()), None)
        };
        if !save_as
            && let Some(utf8_rev) = &document.pending_utf8
            && document.format_at(&snapshot).is_some_and(|format| {
                utf8_rev.matches(&snapshot, &format, document.path.as_deref())
            })
        {
            pending = Some(PendingFormat {
                encoding: Some((UniMode::Utf8NoBom, None, false)),
                eol: None,
            });
        }
        let (format, bytes) = encoded_with(
            document,
            &snapshot,
            path,
            crate::tessera_defaults::WARN_ON_LOSSY_SAVE.get(cx) && !allow_loss,
            pending.as_ref(),
        )?;
        let from = document.path.clone();
        let format_epoch = document.format_epoch;
        let save = NEXT_SAVE.fetch_add(1, Ordering::SeqCst);
        if let Some(document) = state.documents.get_mut(&id) {
            document.pending_utf8 = None;
            if let Ok(base) = &base {
                document.queued.push(Queued {
                    save,
                    path: path.to_path_buf(),
                    base: base.clone(),
                    pinned_base: save_as
                        || matches!(revision_check, Some(save_revision::Check::Approved(_))),
                });
            }
        }
        Ok(Ticket {
            buffer: id,
            path: path.to_path_buf(),
            save_as,
            from,
            place: FileId::of(path),
            bytes,
            format,
            snapshot,
            save,
            base,
            revision_check,
            unmade,
            create_only,
            pending,
            format_epoch,
            abandoned: Arc::default(),
            #[cfg(test)]
            seq: self.1.next(),
        })
    }

    /// The ticket's bytes landed at its path, under the door's lock. The document records them
    /// only while they are its file's: a save that lands after its buffer moved to another path
    /// vouches for nothing. A Save As's file is the document's from now on, though Zed gives the
    /// buffer the file only later ([`Documents::file_changed`]).
    /// `written` is the binding of the file the write published, the document's from now on.
    pub fn landed(&self, ticket: &Ticket, written: FileBinding) {
        // VIEW-EXT-1: Tessera's own write is no other program's change, for any document on
        // the path, a twin in another window included.
        let on_disk = external_change::published(&written);
        let mut state = self.lock();
        for document in state.documents.values_mut() {
            if document.path.as_deref() == Some(ticket.path.as_path()) {
                document.known = Some(file_state::Known::read(on_disk));
            }
        }
        let place = FileId::bound(&ticket.path, &written).or_else(|| ticket.place.clone());
        let written = Bound::now(written);
        let Some(document) = state.documents.get_mut(&ticket.buffer) else {
            return;
        };
        // Chaining: the entry this write replaced is now the one it wrote, for every queued
        // plain Save of this document based on that entry at this path, so they land in turn. An
        // entry is a folder, a final name and a file: a hard link of the same file under another
        // name is another entry, which a chain never moves a save onto (Codex review of e49ba0b,
        // P2). A queued Save As stays frozen at what its panel approved (Codex review of
        // 79041cd, P2).
        let at = document
            .queued
            .iter()
            .position(|queued| queued.save == ticket.save);
        if let Some(replaced) = at.map(|at| document.queued.remove(at).base) {
            chain(
                &mut document.queued,
                &ticket.path,
                &replaced,
                &written.binding,
            );
        }
        if document.path.as_deref() == Some(ticket.path.as_path()) {
            document.place = place.clone();
            document.binding = Some(written.clone());
        }
        // An abandoned save's flag is set under this lock too, so its claim never outlives it.
        if ticket.save_as
            && !ticket.abandoned.load(Ordering::SeqCst)
            && document.path.as_deref() != Some(ticket.path.as_path())
        {
            document.saved_as.push((
                ticket.save,
                Claim {
                    path: ticket.path.clone(),
                    remembered: place,
                },
                written,
            ));
        }
        let current = document.path.as_deref() == Some(ticket.path.as_path())
            || ticket.save_as && document.path == ticket.from;
        if current {
            if document.format_epoch == ticket.format_epoch
                && let Some(pending) = &ticket.pending
            {
                if let Some((mode, code_page, empty_undo)) = pending.encoding {
                    if let Some(format) = document.format.as_mut() {
                        format.mode = mode;
                        format.code_page = code_page;
                    }
                    if empty_undo {
                        document.forget_history_for = Some((ticket.save, ticket.snapshot.clone()));
                    }
                }
                if let Some(eol) = pending.eol {
                    if let Some(format) = document.format.as_mut() {
                        format.eol = Some(eol);
                    }
                    document.exceptions.clear();
                    document.conversions.clear();
                }
                document.format_epoch = document.format_epoch.wrapping_add(1);
            }
            document.written = Some(Wrote {
                path: ticket.path.clone(),
                bytes: TextId::of_bytes(&ticket.bytes),
                format: ticket.format.clone(),
                snapshot: ticket.snapshot.clone(),
            });
        }
    }

    /// Commits main-thread side effects (undo-history reset and status refresh) only after a
    /// save's bytes have landed on disk.
    pub(crate) fn commit_landed(&self, buffer: &Entity<Buffer>, save: u64, cx: &mut App) {
        let forget = {
            let mut state = self.lock();
            state
                .documents
                .get_mut(&buffer.entity_id())
                .and_then(|document| {
                    let matches = document
                        .forget_history_for
                        .as_ref()
                        .is_some_and(|(id, _)| *id == save);
                    matches
                        .then(|| document.forget_history_for.take())
                        .flatten()
                })
        };
        if let Some((_, snapshot)) = forget
            && buffer.read(cx).version() == *snapshot.version()
        {
            forget_history(buffer, cx);
        }
        buffer.update(cx, |_, cx| cx.notify());
    }

    /// The ticket's claim on its file, held while its save runs (`SaveClaim`).
    pub fn claim_of(self: &Arc<Self>, ticket: &Ticket) -> SaveClaim {
        SaveClaim {
            documents: self.clone(),
            buffer: ticket.buffer,
            save: ticket.save,
            abandoned: ticket.abandoned.clone(),
        }
    }

    /// File › Save a Copy As starts (`NppCommands.cpp:452-454`, `fileSaveAs(BUFFER_INVALID, true)`):
    /// the buffer's text in its document's format now, encoded as Save encodes it. The document
    /// changes in nothing: Notepad++ returns before it renames or cleans the buffer
    /// (`Buffer.cpp:1706-1710`). Refused as Save As refuses: a buffer that is no document, one
    /// open read-only for its bytes (ENC-EX-7), and text its code page cannot hold (MAC-SAVE-1).
    /// Edit › Read-Only does not refuse it, as it does not refuse Save As. Call it in the turn the
    /// panel returns: the destination is frozen here, as Save As's is ([`Documents::approve`]), so
    /// the background write never decides what it may replace (Codex review of 79041cd, P1). The
    /// destination's claims are checked under the door's lock ([`Copy`]).
    #[cfg(test)]
    pub fn copy_of(
        &self,
        buffer: &Entity<Buffer>,
        destination: &Path,
        cx: &App,
    ) -> Result<Copy, Refusal> {
        let snapshot = buffer.read(cx).text_snapshot();
        let id = buffer.entity_id();
        let state = self.lock();
        let document = state
            .documents
            .get(&id)
            .ok_or_else(|| Refusal::Unclaimed(destination.to_path_buf()))?;
        if let Some(reason) = &document.read_only {
            return Err(Refusal::ReadOnly(destination.to_path_buf(), reason.clone()));
        }
        let (_, bytes) = encoded_with(
            document,
            &snapshot,
            destination,
            crate::tessera_defaults::WARN_ON_LOSSY_SAVE.get(cx),
            None,
        )?;
        let approved = FileBinding::destination(destination);
        let revision = approved
            .as_ref()
            .ok()
            .and_then(|binding| panel_revision(binding, cx));
        Ok(Copy {
            buffer: id,
            bytes,
            approved,
            revision,
        })
    }

    /// Under the door's lock, before a copy is written: refused when another document claims the
    /// destination, as Save As is (`NppIO.cpp:2048-2055`). Its own file is the document's to
    /// write, as Notepad++ lets a copy go there (`NppIO.cpp:2053`). `bound` is the destination's
    /// file as the copy bound it, which the claims are checked against in place of what the path
    /// resolves to now, and `own` says whether that binding is the document's own bound entry:
    /// the only way the destination is its own file, since a path never decides who owns one.
    pub(crate) fn copy_claimant(
        &self,
        copy: &Copy,
        destination: &Path,
        bound: Option<FileId>,
        own: bool,
    ) -> Option<PathBuf> {
        self.lock()
            .claimant_of(destination, bound, Some(copy.buffer), Some(own))
    }

    /// The binding of the document a copy is of, which decides whether the destination is its
    /// own file.
    pub(crate) fn copy_binding(&self, copy: &Copy) -> Option<(PathBuf, FileBinding)> {
        let state = self.lock();
        let document = state.documents.get(&copy.buffer)?;
        Some((
            document.path.clone()?,
            document.binding.as_ref()?.binding.clone(),
        ))
    }

    /// What `buffer`'s document is bound to (K1): its own latest adopted read or landed write,
    /// `None` while unbound (ADR 0018, the one rule).
    pub(crate) fn binding_of(&self, buffer: EntityId) -> Option<FileBinding> {
        let state = self.lock();
        let bound = state.documents.get(&buffer)?.binding.as_ref()?;
        Some(bound.binding.clone())
    }

    /// A copy landed on its own document's file, under the door's lock: it is that document's own
    /// write, so the document is bound to the file written and remembers it, its next Save meets
    /// that inode, and its queued Saves based on the entry the copy replaced chain onto it, as
    /// after its own Save (ADR 0018, Chaining; Codex review of 79041cd, P3). Only this document:
    /// another document bound to the file replaced shows bytes it never read, so it stays bound
    /// to its own read until it reloads (the one rule).
    pub(crate) fn copied(&self, copy: &Copy, written: &FileBinding) {
        let written = Bound::now(written.clone());
        let mut state = self.lock();
        if let Some(document) = state.documents.get_mut(&copy.buffer)
            && let Some(path) = document.path.clone()
        {
            if let Some(replaced) = &document.binding {
                chain(
                    &mut document.queued,
                    &path,
                    &replaced.binding,
                    &written.binding,
                );
            }
            document.place = FileId::bound(&path, &written.binding);
            document.binding = Some(written);
        }
    }

    /// Under the door's lock, before File › Move to Recycle Bin trashes `path`: it must be
    /// `buffer`'s document's file and no one else's claim, neither another window's document nor
    /// a load or Save As in flight (`NppIO.cpp:2346-2380` closes the one buffer in every view).
    pub(crate) fn sole_claimant(&self, buffer: EntityId, path: &Path) -> Result<(), Refusal> {
        let refused = |reason| Refusal::NotTrashed(path.to_path_buf(), reason);
        let state = self.lock();
        if state
            .documents
            .get(&buffer)
            .is_none_or(|document| document.path.as_deref() != Some(path))
        {
            return Err(refused("is not a document Tessera has open"));
        }
        let Some(target) = FileId::of(path) else {
            return Err(refused("cannot be found"));
        };
        let shared = state.claims().any(|(holder, claim, remembered)| {
            holder != Some(buffer) && touches(&target, path, claim, remembered)
        });
        if shared {
            return Err(refused("is also open in another window or is being loaded"));
        }
        Ok(())
    }

    /// Under the door's lock, before File › Rename moves `from` to `to`: `from` must be `buffer`'s
    /// document's file and claimed by no load, Save As or reload in flight (another window's
    /// document on the same file follows the rename, [`Documents::file_changed`]), and no one may
    /// claim `to`.
    pub(crate) fn renaming(&self, buffer: EntityId, from: &Path, to: &Path) -> Result<(), Refusal> {
        let refused = |reason| Refusal::NotRenamed(from.to_path_buf(), reason);
        let state = self.lock();
        if state
            .documents
            .get(&buffer)
            .is_none_or(|document| document.path.as_deref() != Some(from))
        {
            return Err(refused("is not a document Tessera has open"));
        }
        let Some(target) = FileId::of(from) else {
            return Err(refused("cannot be found"));
        };
        // A document's own path is the only claim that may stay on the file.
        let busy = state.claims().any(|(holder, claim, remembered)| {
            let own_path = holder.is_some_and(|holder| {
                state
                    .documents
                    .get(&holder)
                    .is_some_and(|document| document.path.as_deref() == Some(claim))
            });
            !own_path && touches(&target, from, claim, remembered)
        });
        if busy {
            return Err(refused("is being loaded or saved"));
        }
        if state.claimant(to, None).is_some() {
            return Err(Refusal::Open(to.to_path_buf()));
        }
        Ok(())
    }

    /// File › Rename moved `buffer`'s document's file to `to`, under the door's lock: the document
    /// is at `to` from now on, bound to the file it moved (as after its own Save), before Zed gives
    /// the buffer the new file.
    pub(crate) fn renamed(&self, buffer: EntityId, to: &Path, moved: FileBinding) {
        let mut state = self.lock();
        if let Some(document) = state.documents.get_mut(&buffer) {
            document.place = FileId::bound(to, &moved);
            document.binding = Some(Bound::now(moved));
            document.path = Some(to.to_path_buf());
        }
    }

    /// The document's file went to the Trash, under the door's lock: it claims nothing from now
    /// on, before Zed closes its tabs and drops the buffer.
    pub(crate) fn trashed(&self, buffer: EntityId) {
        self.lock().documents.remove(&buffer);
    }

    /// The file at `path` is claimed until what this returns is dropped (`BufferLoads`).
    pub(crate) fn loading(self: &Arc<Self>, path: &Path) -> Loading {
        let id = NEXT_SAVE.fetch_add(1, Ordering::SeqCst);
        // Remembers its place at the bound read (`Documents::decode`).
        self.lock().loading.push((
            id,
            Claim {
                path: path.to_path_buf(),
                remembered: None,
            },
        ));
        Loading {
            documents: self.clone(),
            id,
        }
    }

    /// The claims that wait on Zed: loads and Save As writes not adopted yet.
    #[cfg(test)]
    pub(crate) fn waiting_claims(&self) -> usize {
        let state = self.lock();
        state.loading.len()
            + state
                .documents
                .values()
                .map(|document| document.saved_as.len())
                .sum::<usize>()
    }

    /// Reloads read and not yet adopted or ended.
    #[cfg(test)]
    pub(crate) fn pending_reloads(&self) -> usize {
        self.lock().reloads.len()
    }

    /// Sets the file `buffer`'s document remembers, as an inode reused by the file system would.
    #[cfg(test)]
    pub(crate) fn remember(&self, buffer: EntityId, place: Option<FileId>) {
        if let Some(document) = self.lock().documents.get_mut(&buffer) {
            document.place = place;
        }
    }

    /// Who else claims `path`'s file, or a file inside the folder `path`: the claim, if anyone
    /// but `asking` holds one ([`State::claimant`]). `None` asks for a write that is no
    /// document's save.
    pub fn claimant(&self, path: &Path, asking: Option<EntityId>) -> Option<PathBuf> {
        self.lock().claimant(path, asking)
    }

    /// Another document that has `path` open, compared as files, not spellings.
    fn open_elsewhere(&self, buffer: EntityId, path: &Path) -> Option<EntityId> {
        open_elsewhere(&self.lock(), buffer, path)
    }

    /// The buffer takes the format its path's last read decoded, if its text is that read's text
    /// (plan, "Adoption"); otherwise it keeps what it had.
    fn adopt(&self, buffer: &Entity<Buffer>, cx: &mut App) {
        self.adopt_read(buffer, None, cx);
    }

    fn adopt_read(&self, buffer: &Entity<Buffer>, exact: Option<Read>, cx: &mut App) {
        let Some(path) = abs_path(buffer, cx) else {
            return;
        };
        let snapshot = buffer.read(cx).text_snapshot();
        let text = TextId::of_chunks(snapshot.as_rope().chunks());
        let id = buffer.entity_id();
        let mut state = self.lock();
        let read = if let Some(read) = exact {
            if read.path != path || read.text != text {
                return;
            }
            read
        } else if state.reloads.iter().any(|reload| reload.buffer == id) {
            // A reload Zed took: one of this buffer's reads with its text is the one applied, and
            // every reload of the buffer ends here. Only then does its binding take effect; with
            // no read of that text, K1 keeps the old one and a save is refused. `load_bytes` names
            // only the path, so when reads of two entries match, which one was applied is unknown
            // and the document is unbound (ADR 0018, the one rule). Two hard links of one file are
            // two entries (Codex review of 79041cd, P2).
            let candidate = |reload: &Reload| {
                reload.buffer == id && reload.read.path == path && reload.read.text == text
            };
            let mut taken = state
                .reloads
                .iter()
                .rfind(|reload| candidate(reload))
                .map(|reload| reload.read.clone());
            if let Some(taken) = &mut taken {
                taken.contested |= state.reloads.iter().any(|reload| {
                    candidate(reload)
                        && !same_entry(&reload.read.binding.binding, &taken.binding.binding)
                });
            }
            state.reloads.retain(|reload| reload.buffer != id);
            let Some(taken) = taken else {
                return;
            };
            // The read served this buffer's reload, so no other document waits for it: a twin
            // that never reloads (a dirty one) would otherwise keep its copy, and its claim,
            // for good (Codex review of 0d335d2, finding 2). A contested read may be a twin's
            // own, so the twin keeps its copy and is unbound too.
            if !taken.contested {
                let stamp = taken.binding.stamp;
                state
                    .reloads
                    .retain(|reload| reload.read.binding.stamp != stamp);
            }
            taken
        } else {
            if state.documents.contains_key(&id) {
                return;
            }
            // An open: built from a load's read of the path with the buffer's text, the newest
            // one taken, even while another load of the path waits with a different file's.
            let candidate = |read: &Read| read.load && read.path == path && read.text == text;
            let Some(at) = state.reads.iter().rposition(candidate) else {
                return;
            };
            let mut read = state.reads.remove(at).expect("position is in range");
            // Loads whose reads decode to this text from another entry cannot be told apart
            // (`open_sync` names only the path): none of them is bound. An entry is a folder, a
            // final name and a file, so two loads of one link that read two hard links of one
            // file contest each other too: neither adopts the other's name (Codex review of
            // 79041cd, P2).
            for other in state.reads.iter_mut() {
                if candidate(other) && !same_entry(&other.binding.binding, &read.binding.binding) {
                    other.contested = true;
                    read.contested = true;
                }
            }
            read
        };
        // Its own save read back changes nothing: the document keeps its exceptions, conversions
        // and undo-reachable formats (ENC-EX-8).
        if read.own
            && let Some(document) = state.documents.get_mut(&buffer.entity_id())
        {
            if newer(document.binding.as_ref(), &read.binding) {
                document.place = read.place;
                document.binding = (!read.contested).then_some(read.binding);
            }
            if document
                .snapshots
                .back()
                .is_none_or(|newest| newest.version() != snapshot.version())
            {
                if document.snapshots.len() == SNAPSHOTS {
                    document.snapshots.pop_front();
                }
                document.snapshots.push_back(snapshot);
            }
            // Zed marks the buffer clean when the text matches (`buffer.rs:1756`), even when an
            // Undo since the write left it in another format: the version written stays the
            // saved one.
            let on_disk = document
                .written
                .as_ref()
                .filter(|written| Some(&written.path) == document.path.as_ref())
                .map(|written| written.snapshot.version().clone());
            drop(state);
            if let Some(on_disk) = on_disk
                && *buffer.read(cx).saved_version() != on_disk
            {
                buffer.update(cx, |buffer, cx| {
                    let mtime = buffer.saved_mtime();
                    buffer.did_save(on_disk, mtime, cx);
                });
            }
            return;
        }
        let exceptions = read
            .format
            .as_ref()
            .map(|format| {
                format
                    .exceptions
                    .iter()
                    .map(|&(offset, eol)| (snapshot.anchor_after(offset), eol))
                    .collect()
            })
            .unwrap_or_default();
        let format = read.format.map(|format| Format {
            exceptions: Vec::new(),
            ..format
        });
        let previous = state.documents.get(&buffer.entity_id());
        let was_read_only = previous.is_some_and(|document| document.read_only.is_some());
        let written = previous.and_then(|document| document.written.clone());
        let saved_as = previous.map_or_else(Vec::new, |document| document.saved_as.clone());
        let queued = previous.map_or_else(Vec::new, |document| document.queued.clone());
        // What the file held on the descriptor that read these bytes, never a racy path stat.
        let known = Some(file_state::Known::read(external_change::published(
            &read.binding.binding,
        )));
        // A save that landed after this read keeps its binding and place.
        let (place, binding) = match previous {
            Some(document) if !newer(document.binding.as_ref(), &read.binding) => {
                (document.place.clone(), document.binding.clone())
            }
            _ => (read.place, (!read.contested).then_some(read.binding)),
        };
        // Large-file mode: no detection from the content (`Buffer.cpp:2274-2275`), and the flag
        // the load sets (`Buffer.cpp:981-983`).
        let restriction = state.restriction;
        let sniffed = if restriction.detects_language(read.size) {
            read.sniffed
        } else {
            LangType::Text
        };
        let language = previous.map_or(sniffed, |document| document.language);
        let large = restriction.is_large(read.size);
        let picked = previous.is_some_and(|document| document.picked);
        let user_name = previous.map_or_else(String::new, |document| document.user_name.clone());
        let direction = previous.map_or_else(
            || crate::localization::default_document_rtl(cx).then_some(TextDirection::RightToLeft),
            |document| document.direction,
        );
        // Notepad++ empties undo whenever it loads a file (`Buffer.cpp:2118`, `2217-2219`), so the
        // text read is the new base: no undo can remove it, and a conversion marker placed on it
        // is never lost to the reload's own edit.
        let base = (!snapshot.is_empty()).then(|| snapshot.anchor_after(0));
        let read_only = read.read_only;
        let capability = match (&read_only, was_read_only) {
            (Some(_), _) => Some(Capability::Read),
            (None, true) => Some(Capability::ReadWrite),
            (None, false) => None,
        };
        state.documents.insert(
            buffer.entity_id(),
            Document {
                buffer: buffer.downgrade(),
                direction,
                path: Some(path),
                place,
                untitled: None,
                tab_name: None,
                placeholder: None,
                content_named: false,
                format,
                format_epoch: 0,
                exceptions,
                read_only,
                snapshots: VecDeque::from([snapshot]),
                written,
                saved_as,
                binding,
                queued,
                base,
                conversions: Vec::new(),
                forced: None,
                lossy_confirmed: None,
                pending_utf8: None,
                forget_history_for: None,
                watched: false,
                armed: false,
                known,
                large,
                language,
                user_name,
                picked,
            },
        );
        drop(state);
        forget_history(buffer, cx);
        if let Some(capability) = capability {
            buffer.update(cx, |buffer, cx| buffer.set_capability(capability, cx));
        }
    }

    /// A reload ended. One Zed abandoned for text typed while it read (ADR 0016) leaves the
    /// buffer as it was, saved at the version the reload began from (`buffer.rs:1769`), so its
    /// read is dropped; one it took leaves the buffer saved at its current version.
    fn reloaded(&self, buffer: &Entity<Buffer>, cx: &mut App) {
        let id = buffer.entity_id();
        {
            let mut state = self.lock();
            if let Some(document) = state.documents.get_mut(&id) {
                document.armed = false;
                document.watched = false;
            }
            state.reload_triggers.retain(|&(other, _)| other != id);
        }
        let taken = {
            let buffer = buffer.read(cx);
            *buffer.saved_version() == buffer.version()
        };
        if taken {
            self.adopt(buffer, cx);
        } else {
            let id = buffer.entity_id();
            let mut state = self.lock();
            let own: Vec<u64> = state
                .reloads
                .iter()
                .filter(|reload| reload.buffer == id)
                .map(|reload| reload.read.binding.stamp)
                .collect();
            state.reloads.retain(|reload| reload.buffer != id);
            // With one record, that read was this reload's own: the twins' copies of it go too.
            // With more, which was its own is unknown, and a twin's copy is kept (it only claims
            // a file too many).
            if let [stamp] = own[..] {
                state
                    .reloads
                    .retain(|reload| reload.read.binding.stamp != stamp);
            }
        }
        self.drop_idle_reloads(cx);
    }

    /// A reload's read is filed for every document on its path, since `load_bytes` names only
    /// the path; only a document with a reload in flight can adopt one. When a reload ends, every
    /// other document drops what was filed for it, so a twin that never reloads (a dirty one)
    /// keeps no claim (Codex review of 23369d5, finding 4).
    fn drop_idle_reloads(&self, cx: &App) {
        let mut state = self.lock();
        let state = &mut *state;
        let documents = &state.documents;
        state.reloads.retain(|reload| {
            documents.get(&reload.buffer).is_some_and(|document| {
                document
                    .buffer
                    .upgrade()
                    .is_some_and(|buffer| buffer.read(cx).is_reloading())
            })
        });
    }

    fn edited(&self, buffer: &Entity<Buffer>, cx: &App) {
        let mut state = self.lock();
        if let Some(document) = state.documents.get_mut(&buffer.entity_id()) {
            // The edits of one update arrive together, each seeing the same final text: keep one.
            let snapshot = buffer.read(cx).text_snapshot();
            if document
                .snapshots
                .back()
                .is_some_and(|newest| newest.version() == snapshot.version())
            {
                return;
            }
            if document.snapshots.len() == SNAPSHOTS {
                document.snapshots.pop_front();
            }
            document.snapshots.push_back(snapshot);
        }
    }

    fn released(&self, buffer: EntityId, cx: &App) {
        let mut state = self.lock();
        state.documents.remove(&buffer);
        state.approved.remove(&buffer);
        state.reloads.retain(|reload| reload.buffer != buffer);
        state.reload_triggers.retain(|&(other, _)| other != buffer);
        drop(state);
        self.drop_idle_reloads(cx);
    }

    /// A buffer with no file is a new document in the New Document format, `config.xml`'s
    /// `NewDocDefaultSettings` (`Buffer.cpp:107-114`, ENC-EOL-1, CFG-APPLY-1).
    fn register_untitled(&self, buffer: &Entity<Buffer>, cx: &mut App) {
        if buffer.read(cx).file().is_some() {
            return;
        }
        let (mode, eol) = crate::preferences::new_document(cx);
        let defaults = NewDocument::read(cx);
        // `Buffer.cpp:111-113`: a code page makes the document ANSI in it.
        let mode = if defaults.code_page.is_some() {
            UniMode::Utf8NoBom
        } else {
            mode
        };
        let snapshot = buffer.read(cx).text_snapshot();
        let direction =
            crate::localization::default_document_rtl(cx).then_some(TextDirection::RightToLeft);
        let mut state = self.lock();
        state.documents.insert(
            buffer.entity_id(),
            Document {
                buffer: buffer.downgrade(),
                direction,
                path: None,
                place: None,
                untitled: None,
                tab_name: None,
                placeholder: None,
                content_named: false,
                format: Some(Format {
                    mode,
                    code_page: defaults.code_page,
                    eol,
                    exceptions: Vec::new(),
                }),
                format_epoch: 0,
                exceptions: Vec::new(),
                read_only: None,
                base: (!snapshot.is_empty()).then(|| snapshot.anchor_after(0)),
                snapshots: VecDeque::from([snapshot]),
                written: None,
                saved_as: Vec::new(),
                binding: None,
                queued: Vec::new(),
                conversions: Vec::new(),
                forced: None,
                lossy_confirmed: None,
                pending_utf8: None,
                forget_history_for: None,
                watched: false,
                armed: false,
                known: None,
                large: false,
                language: defaults.language,
                user_name: defaults.user_name,
                picked: false,
            },
        );
    }

    /// "new N" for an untitled document an editor shows; the number is taken on first call.
    /// Only the project's buffers are documents: a search field's buffer is not.
    pub(crate) fn untitled_title(&self, buffer: &Entity<Buffer>) -> Option<String> {
        let mut state = self.lock();
        let used: Vec<usize> = state
            .documents
            .values()
            .filter_map(|document| document.untitled)
            .collect();
        let document = state.documents.get_mut(&buffer.entity_id())?;
        if document.path.is_some() {
            return None;
        }
        let number = *document
            .untitled
            .get_or_insert_with(|| doc::next_untitled_number(&used));
        Some(
            document
                .tab_name
                .clone()
                .unwrap_or_else(|| format!("new {number}")),
        )
    }

    /// File › Rename on an untitled document names its tab (`NppIO.cpp:2180`,
    /// `buf->setFileName`); its "new N" number stays taken, as Notepad++ keeps it.
    pub(crate) fn rename_tab(&self, buffer: EntityId, name: &str) {
        if let Some(document) = self.lock().documents.get_mut(&buffer)
            && document.path.is_none()
        {
            document.tab_name = Some(name.to_owned());
            document.content_named = false;
        }
    }

    /// *useContentAsTabName* (`NppNotification.cpp:55-64`; `useFirstLineAsTabName`,
    /// `NppIO.cpp:2213-2262`): an untitled document no File › Rename named takes `name`, its
    /// first line's ([`npp_core::doc::content_tab_name`]), unless it is empty, is the name it
    /// has, or another tab has it (`findBufferByName`, without case). Returns the name its tabs
    /// show while it is named from its content.
    pub(crate) fn name_from_content(&self, buffer: EntityId, name: &str) -> Option<String> {
        let mut state = self.lock();
        let shown = |document: &Document| {
            document
                .tab_name
                .clone()
                .or_else(|| document.untitled.map(|number| format!("new {number}")))
        };
        let document = state.documents.get(&buffer)?;
        let named_by_user = document.tab_name.is_some() && !document.content_named;
        if document.path.is_some() || document.placeholder.is_some() || named_by_user {
            return None;
        }
        let current = shown(document);
        let taken = state.documents.iter().any(|(id, other)| {
            *id != buffer
                && other.path.is_none()
                && shown(other).is_some_and(|other| other.to_lowercase() == name.to_lowercase())
        });
        let document = state.documents.get_mut(&buffer)?;
        if !name.is_empty() && current.as_deref() != Some(name) && !taken {
            document.tab_name = Some(name.to_owned());
            document.content_named = true;
        }
        document
            .content_named
            .then(|| document.tab_name.clone())
            .flatten()
    }

    /// A restored untitled tab (VIEW-LAUNCH-1) takes its session name: "new N" keeps its number
    /// when no other document holds it, and any other name is the tab's, as Rename gives it.
    pub(crate) fn restore_untitled(&self, buffer: EntityId, name: &str) {
        let mut state = self.lock();
        let number = name
            .strip_prefix("new ")
            .and_then(|number| number.parse::<usize>().ok())
            .filter(|number| {
                state
                    .documents
                    .iter()
                    .all(|(id, document)| *id == buffer || document.untitled != Some(*number))
            });
        if let Some(document) = state.documents.get_mut(&buffer)
            && document.path.is_none()
        {
            match number {
                Some(number) => {
                    document.untitled = Some(number);
                    document.tab_name = None;
                }
                None => document.tab_name = Some(name.to_owned()),
            }
        }
    }

    /// A session entry whose file is missing becomes Notepad++'s placeholder
    /// (`newPlaceholderDocument`, `Buffer.cpp:1861-1905`; `checkFileState`, 492-500): an empty,
    /// clean untitled document whose tab is the file's name, read-only, and written back to the
    /// session under the file's path.
    pub(crate) fn make_placeholder(&self, buffer: EntityId, path: &Path) {
        if let Some(document) = self.lock().documents.get_mut(&buffer)
            && document.path.is_none()
        {
            document.placeholder = Some(path.to_path_buf());
            document.tab_name = Some(path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ));
            document.read_only = Some("the file is missing".to_owned());
        }
    }

    /// The missing file `buffer` stands for, when it is a session placeholder.
    pub(crate) fn placeholder(&self, buffer: EntityId) -> Option<PathBuf> {
        self.lock().documents.get(&buffer)?.placeholder.clone()
    }

    /// A snapshot's draft put back at launch (VIEW-LAUNCH-1): `text` replaces the buffer's and
    /// the document takes `format`, its exceptions anchored at their breaks and no EOL
    /// conversion left, unsaved, so the next save writes what the snapshot held. A read-only
    /// document or a buffer that is no document only takes the text.
    pub(crate) fn restore_draft(
        &self,
        buffer: &Entity<Buffer>,
        text: String,
        format: Format,
        cx: &mut App,
    ) {
        buffer.update(cx, |buffer, cx| {
            let end = buffer.len();
            buffer.edit([(0..end, text)], None, cx);
        });
        let snapshot = buffer.read(cx).text_snapshot();
        let mut state = self.lock();
        let Some(document) = state.documents.get_mut(&buffer.entity_id()) else {
            return;
        };
        if document.read_only.is_some() {
            return;
        }
        document.exceptions = format
            .exceptions
            .iter()
            .map(|&(at, eol)| (snapshot.anchor_after(at), eol))
            .collect();
        document.conversions.clear();
        document.format = Some(Format {
            exceptions: Vec::new(),
            ..format
        });
        document.format_epoch = document.format_epoch.wrapping_add(1);
        drop(state);
        // The same text in another format is still a change to save.
        if !buffer.read(cx).has_unsaved_edits() {
            self.mark_unsaved(buffer, cx);
        }
        buffer.update(cx, |_, cx| cx.notify());
    }

    /// An encoding command's reload of the document is pending.
    pub(crate) fn reinterpreting(&self, buffer: EntityId) -> bool {
        self.lock().reinterpreting.contains(&buffer)
    }

    /// Zed gave the buffer a file (`buffer_store.rs:443`): the document's path is the buffer's.
    /// File › Rename calls it too: Zed tells nothing when a single-file worktree's file moves,
    /// since its path within the worktree stays empty (`Buffer::file_updated`).
    pub(crate) fn file_changed(&self, buffer: &Entity<Buffer>, cx: &mut App) {
        if let Some(path) = abs_path(buffer, cx)
            && let Some(document) = self.lock().documents.get_mut(&buffer.entity_id())
        {
            if document.path.as_ref() != Some(&path) {
                // A Save As's file is the place and binding its write left. Any other path is a
                // rename (Codex review of 23369d5, finding 2).
                let saved = document
                    .saved_as
                    .iter()
                    .rev()
                    .find(|(_, claim, _)| claim.path == path);
                match saved {
                    Some((_, claim, bound)) => {
                        document.known = Some(file_state::Known::read(external_change::published(
                            &bound.binding,
                        )));
                        (document.place, document.binding) =
                            (claim.remembered.clone(), Some(bound.clone()));
                    }
                    None => {
                        // A rename stamps the new path (`Buffer::setFileName`, `updateTimeStamp`).
                        document.known =
                            Some(file_state::Known::read(external_change::on_disk(&path)));
                        // One look at the new name. The document follows only onto the very file
                        // its binding is, by identity: a name, folded or not, never stands in
                        // for it (Codex review of 2521491, P1 2). Any other file there is one it
                        // never read, so it is unbound: Save is refused, Save As still works.
                        let now = FileBinding::destination(&path).ok();
                        let bound = document.binding.as_ref().map(|bound| &bound.binding);
                        if let (
                            Some(FileBinding::File {
                                file: previous,
                                revision,
                                ..
                            }),
                            Some(FileBinding::File {
                                folder,
                                file,
                                name,
                                permissions,
                                ..
                            }),
                        ) = (bound, now)
                            && *previous == file
                        {
                            // The name changed. Its current mtime has not been accepted.
                            let followed = FileBinding::File {
                                folder,
                                file,
                                name,
                                permissions,
                                revision: *revision,
                            };
                            document.place = FileId::bound(&path, &followed);
                            document.binding = Some(Bound::now(followed));
                        } else {
                            document.binding = None;
                        }
                    }
                }
            }
            document.path = Some(path);
            document.untitled = None;
        }
    }

    /// The status bar's view of a buffer: the read-only reason, the encoding name and the EOL.
    fn status(&self, buffer: EntityId) -> Option<Status> {
        let state = self.lock();
        let document = state.documents.get(&buffer)?;
        let format = document
            .snapshots
            .back()
            .and_then(|snapshot| document.mode_at(snapshot))
            .map(|(format, _)| format);
        Some(Status {
            read_only: document.read_only.clone(),
            encoding: format.as_ref().map(encoding_name),
            eol: format.map(|format| eol_name(format.eol.unwrap_or(Eol::Unix))),
        })
    }

    /// Edit > EOL Conversion (`NppCommands.cpp:2974-2992`): every break takes `eol`, as an unsaved
    /// edit Edit > Undo takes back (plan, "Conversions dirty"). Scintilla's `SCI_CONVERTEOLS`
    /// changes nothing when no break differs, so neither does this, beyond the EOL mode.
    fn convert_eol(&self, buffer: &Entity<Buffer>, eol: Eol, cx: &mut App) {
        // A read-only document keeps its endings (`NppCommands.cpp:2984`).
        if buffer.read(cx).capability() != Capability::ReadWrite {
            return;
        }
        let snapshot = buffer.read(cx).text_snapshot();
        let history_empty = buffer.read(cx).peek_undo_stack().is_none();
        let mut state = self.lock();
        let Some(document) = state.documents.get_mut(&buffer.entity_id()) else {
            return;
        };
        if document.read_only.is_some() {
            return;
        }
        let Some(current) = document.format_at(&snapshot) else {
            return;
        };
        let mode = current.eol.unwrap_or(Eol::Unix);
        let differs = eol_differs(&snapshot, mode, &current.exceptions, eol);
        if !differs {
            if current.eol != Some(eol) {
                document.conversions.push(Conversion {
                    eol,
                    overrides: document.exceptions.len(),
                    replaced: None,
                });
                document.format_epoch = document.format_epoch.wrapping_add(1);
            }
            drop(state);
            buffer.update(cx, |_, cx| cx.notify());
            return;
        }
        let Some(marker) = marker_for(document, &snapshot, history_empty) else {
            // Nothing left of the loaded text: the conversion applies at once, outside undo.
            document.conversions.push(Conversion {
                eol,
                overrides: document.exceptions.len(),
                replaced: None,
            });
            document.format_epoch = document.format_epoch.wrapping_add(1);
            drop(state);
            buffer.update(cx, |_, cx| cx.notify());
            return;
        };
        // The edit drops redo, so an undone conversion can never apply again.
        document
            .conversions
            .retain(|conversion| conversion.applies(&snapshot));
        document.conversions.push(Conversion {
            eol,
            overrides: document.exceptions.len(),
            replaced: Some(snapshot.anchor_after(marker.0)),
        });
        document.format_epoch = document.format_epoch.wrapping_add(1);
        drop(state);
        apply_marker(buffer, marker, cx);
    }

    /// Sets the document's mode and code page, outside undo, as `change` says.
    fn set_format(
        &self,
        buffer: &Entity<Buffer>,
        mode: UniMode,
        code_page: Option<CodePage>,
        change: Change,
        cx: &mut App,
    ) {
        if change == Change::Quiet {
            let mut state = self.lock();
            if let Some(document) = state.documents.get_mut(&buffer.entity_id())
                && let Some(format) = document.format.as_mut()
            {
                format.mode = mode;
                format.code_page = code_page;
                document.format_epoch = document.format_epoch.wrapping_add(1);
            }
            drop(state);
            buffer.update(cx, |_, cx| cx.notify());
            return;
        }
        let mut state = self.lock();
        let Some(document) = state.documents.get_mut(&buffer.entity_id()) else {
            return;
        };
        if document.read_only.is_some() {
            return;
        }
        let Some(format) = document.format.as_mut() else {
            return;
        };
        format.mode = mode;
        format.code_page = code_page;
        document.format_epoch = document.format_epoch.wrapping_add(1);
        drop(state);
        self.mark_unsaved(buffer, cx);
        if change == Change::UnsavedEmptyingUndo {
            forget_history(buffer, cx);
        }
    }

    /// Makes the document unsaved outside undo: a marker transaction, forgotten.
    fn mark_unsaved(&self, buffer: &Entity<Buffer>, cx: &mut App) {
        let snapshot = buffer.read(cx).text_snapshot();
        let history_empty = buffer.read(cx).peek_undo_stack().is_none();
        let mut state = self.lock();
        let Some(document) = state.documents.get_mut(&buffer.entity_id()) else {
            return;
        };
        let marker = marker_for(document, &snapshot, history_empty);
        if marker.is_some() {
            document
                .conversions
                .retain(|conversion| conversion.applies(&snapshot));
        }
        drop(state);
        match marker {
            Some(marker) => {
                if let Some(id) = apply_marker(buffer, marker, cx) {
                    buffer.update(cx, |buffer, _| buffer.forget_transaction(id));
                }
            }
            // A document of line breaks only has no character to mark: the format changes,
            // the buffer stays clean (ENC-EX-8).
            None => buffer.update(cx, |_, cx| cx.notify()),
        }
    }

    /// Zed marks saved the version it took when Save started (`buffer_store.rs:402-406`, `453`),
    /// but the bytes on disk are those of the last write, encoded from the snapshot Tessera
    /// matched, which a conversion in between may have changed. The registry knows which
    /// version that was, so it becomes Zed's saved version: the buffer is clean exactly when it
    /// is structurally what is on disk, and an Undo past it dirties it, with or without any
    /// character left to carry a marker.
    fn saved(&self, buffer: &Entity<Buffer>, cx: &mut App) {
        let saved = buffer.read(cx).saved_version().clone();
        let on_disk = {
            let state = self.lock();
            let Some(written) = state
                .documents
                .get(&buffer.entity_id())
                .and_then(|document| {
                    document
                        .written
                        .as_ref()
                        .filter(|written| Some(&written.path) == document.path.as_ref())
                })
            else {
                return;
            };
            written.snapshot.version().clone()
        };
        // `did_save` emits `Saved` again, and this returns on the equal versions then.
        if on_disk != saved {
            buffer.update(cx, |buffer, cx| {
                let mtime = buffer.saved_mtime();
                buffer.did_save(on_disk, mtime, cx);
            });
        }
    }

    /// A read of `path` through `load_bytes` failed: the reload it served is over.
    pub fn read_failed(&self, path: &Path, claim: Option<ReloadClaim>) {
        let mut state = self.lock();
        if let Some(claim) = claim {
            let has_more_watched = state
                .reload_triggers
                .iter()
                .any(|&(other, kind)| other == claim.buffer && kind == ReloadKind::Watched);
            if !has_more_watched && let Some(document) = state.documents.get_mut(&claim.buffer) {
                document.watched = false;
            }
            return;
        }
        if let Some(pos) = state.reload_triggers.iter().position(|(id, _)| {
            state
                .documents
                .get(id)
                .is_some_and(|document| document.path.as_deref() == Some(path))
        }) {
            let (id, _) = state
                .reload_triggers
                .remove(pos)
                .expect("position is in range");
            let has_more_watched = state
                .reload_triggers
                .iter()
                .any(|&(other, kind)| other == id && kind == ReloadKind::Watched);
            if !has_more_watched && let Some(document) = state.documents.get_mut(&id) {
                document.watched = false;
            }
            return;
        }
        for document in state.documents.values_mut() {
            if document.path.as_deref() == Some(path) {
                document.watched = false;
            }
        }
    }

    fn watched(&self, buffer: &Entity<Buffer>) {
        let id = buffer.entity_id();
        let mut state = self.lock();
        if let Some(document) = state.documents.get_mut(&id) {
            document.watched = true;
            if !document.armed {
                state.reload_triggers.push_back((id, ReloadKind::Watched));
            }
        }
    }

    /// The next reload of the document decodes with `options` (Encoding > Character sets and
    /// Encode in with a code page reload with uchardet off, `NppCommands.cpp:3083-3085`, `3196-3198`).
    fn force_next_reload(&self, buffer: EntityId, options: Option<LoadOptions>) -> bool {
        let mut state = self.lock();
        if !state.documents.contains_key(&buffer) {
            return false;
        }
        state.reload_triggers.retain(|&(id, kind)| {
            !(id == buffer
                && (matches!(kind, ReloadKind::Forced(_))
                    || (options.is_some() && kind == ReloadKind::Watched)))
        });
        if let Some(options) = options {
            state
                .reload_triggers
                .push_back((buffer, ReloadKind::Forced(options)));
        }
        if let Some(document) = state.documents.get_mut(&buffer) {
            if options.is_some() {
                document.watched = false;
            }
            document.forced = options;
        }
        true
    }

    fn save_revision(&self, buffer: &Entity<Buffer>, cx: &App) -> Option<SaveRevision> {
        let snapshot = buffer.read(cx).text_snapshot();
        let state = self.lock();
        let document = state.documents.get(&buffer.entity_id())?;
        Some(SaveRevision {
            format: document.format_at(&snapshot)?,
            path: document.path.clone(),
            snapshot,
        })
    }

    fn revision_is_current(
        &self,
        buffer: &Entity<Buffer>,
        revision: &SaveRevision,
        cx: &App,
    ) -> bool {
        self.save_revision(buffer, cx).is_some_and(|current| {
            revision.matches(&current.snapshot, &current.format, current.path.as_deref())
        })
    }

    /// What MAC-SAVE-1 asks about before Save, if the document's code page cannot hold its text.
    fn lossy(&self, buffer: &Entity<Buffer>, cx: &App) -> Option<(String, SaveRevision)> {
        if !crate::tessera_defaults::WARN_ON_LOSSY_SAVE.get(cx) {
            return None;
        }
        let snapshot = buffer.read(cx).text_snapshot();
        let state = self.lock();
        let document = state.documents.get(&buffer.entity_id())?;
        let format = document.format_at(&snapshot)?;
        if document
            .lossy_confirmed
            .as_ref()
            .is_some_and(|approved| approved.matches(&snapshot, &format, document.path.as_deref()))
        {
            return None;
        }
        let revision = SaveRevision {
            snapshot,
            format,
            path: document.path.clone(),
        };
        revision
            .lossy_message(&revision.format)
            .map(|message| (message, revision))
    }

    fn arm_lossy(
        self: &Arc<Self>,
        buffer: &Entity<Buffer>,
        revision: SaveRevision,
        answer: LossyChoice,
        cx: &App,
    ) -> Option<PendingEncodingGuard> {
        let current = buffer.read(cx).text_snapshot();
        let mut state = self.lock();
        let document = state.documents.get_mut(&buffer.entity_id())?;
        let format = document.format_at(&current)?;
        if !revision.matches(&current, &format, document.path.as_deref()) {
            return None;
        }
        match answer {
            LossyChoice::SaveAnyway => {
                document.lossy_confirmed = Some(revision);
                Some(PendingEncodingGuard { documents: None })
            }
            LossyChoice::Utf8 => {
                document.pending_utf8 = Some(revision);
                Some(PendingEncodingGuard {
                    documents: Some((self.clone(), buffer.entity_id())),
                })
            }
        }
    }

    /// A document's format now, exceptions included, and whether it is read-only: ENC-EX-7,
    /// Edit › Read-Only or a file Tessera may not write. None for a buffer that is no document;
    /// an undecodable document has no format.
    pub(crate) fn format_of(
        &self,
        buffer: &Entity<Buffer>,
        cx: &App,
    ) -> Option<(Option<Format>, bool)> {
        let (format, read_only) = self.current(buffer, cx)?;
        Some((
            format,
            read_only || buffer.read(cx).capability() != Capability::ReadWrite,
        ))
    }

    /// Applies `applied`, edits of the Notepad++ view of `based_on` in `format` turned into LF
    /// edits and exceptions (M3 plan, "Coordinates"), to `buffer` as one undoable edit that leaves the
    /// document unsaved. A break whose bytes change but whose `\n` stays is replaced with itself,
    /// so its old ending goes and comes back with Undo, as an edited break's does. Refused, with
    /// the buffer unchanged: a read-only document, as [`Documents::begin_save`] refuses it, a
    /// buffer that is no document, and one whose text or format changed since: an EOL conversion
    /// of text no marker can carry changes the format alone (`convert_eol`).
    pub(crate) fn apply_view_edits(
        &self,
        buffer: &Entity<Buffer>,
        based_on: &BufferSnapshot,
        format: &Format,
        applied: &npp_core::doc::Applied,
        cx: &mut App,
    ) -> Result<(), Refusal> {
        self.apply_view_edits_tx(buffer, based_on, format, applied, cx)
            .map(|_| ())
    }

    pub(crate) fn apply_view_edits_tx(
        &self,
        buffer: &Entity<Buffer>,
        based_on: &BufferSnapshot,
        format: &Format,
        applied: &npp_core::doc::Applied,
        cx: &mut App,
    ) -> Result<Option<language::TransactionId>, Refusal> {
        if let Some(refusal) = self.read_only(buffer, cx) {
            return Err(refusal);
        }
        let (edits, new_breaks) = {
            let state = self.lock();
            let id = buffer.entity_id();
            let path = name(state.documents.get(&id), buffer, cx);
            let document = state
                .documents
                .get(&id)
                .ok_or_else(|| Refusal::Unclaimed(path.clone()))?;
            if buffer.read(cx).version() != *based_on.version() {
                return Err(Refusal::Stale(path));
            }
            // The version is `based_on`'s, so this is the format now.
            if document.format_at(based_on).as_ref() != Some(format) {
                return Err(Refusal::Stale(path));
            }
            let format = format.clone();
            let mode = format.eol.unwrap_or(Eol::Unix);
            let old: HashMap<usize, Eol> = format.exceptions.into_iter().collect();
            let new: HashMap<usize, Eol> = applied.exceptions.iter().copied().collect();
            let ending =
                |map: &HashMap<usize, Eol>, at: usize| map.get(&at).copied().unwrap_or(mode);
            // Every break outside the edits keeps its `\n`; one whose ending changes is replaced
            // with itself, its offset after the edits being `at + delta`.
            let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
            let mut pending = applied.edits.iter().peekable();
            let mut delta: isize = 0;
            for (at, _) in based_on.text().match_indices('\n') {
                while let Some((range, text)) = pending.next_if(|(range, _)| range.end <= at) {
                    delta += text.len() as isize - range.len() as isize;
                    edits.push((range.clone(), text.clone()));
                }
                if pending.peek().is_some_and(|(range, _)| range.start <= at) {
                    continue;
                }
                let after = (at as isize + delta) as usize;
                if ending(&old, at) != ending(&new, after) {
                    edits.push((at..at + 1, "\n".to_string()));
                }
            }
            edits.extend(pending.cloned());
            // The breaks the edits write: the exceptions there need anchors in the new text.
            let mut delta: isize = 0;
            let written: Vec<std::ops::Range<usize>> = edits
                .iter()
                .map(|(range, text)| {
                    let start = (range.start as isize + delta) as usize;
                    delta += text.len() as isize - range.len() as isize;
                    start..start + text.len()
                })
                .collect();
            let new_breaks: Vec<(usize, Eol)> = applied
                .exceptions
                .iter()
                .copied()
                .filter(|(at, _)| written.iter().any(|range| range.contains(at)))
                .collect();
            (edits, new_breaks)
        };
        if edits.is_empty() {
            return Ok(None);
        }
        let tx_id = buffer.update(cx, |buffer, cx| {
            buffer.finalize_last_transaction();
            buffer.start_transaction();
            buffer.edit(edits, None, cx);
            let tx_id = buffer.end_transaction(cx);
            buffer.finalize_last_transaction();
            tx_id
        });
        let snapshot = buffer.read(cx).text_snapshot();
        let mut state = self.lock();
        if let Some(document) = state.documents.get_mut(&buffer.entity_id()) {
            document.exceptions.extend(
                new_breaks
                    .into_iter()
                    .map(|(at, eol)| (snapshot.anchor_after(at), eol)),
            );
            document.format_epoch = document.format_epoch.wrapping_add(1);
        }
        Ok(tx_id)
    }

    /// Why `buffer` may be neither changed nor saved but by Save As, as `fileSave` refuses it
    /// before its untitled branch (`NppIO.cpp:1777-1792`): ENC-EX-7's reason, or Edit › Read-Only
    /// and a file Tessera may not write.
    fn read_only(&self, buffer: &Entity<Buffer>, cx: &App) -> Option<Refusal> {
        let state = self.lock();
        let document = state.documents.get(&buffer.entity_id());
        let path = name(document, buffer, cx);
        if let Some(reason) = document.and_then(|document| document.read_only.clone()) {
            return Some(Refusal::ReadOnly(path, reason));
        }
        (buffer.read(cx).capability() != Capability::ReadWrite)
            .then_some(Refusal::ReadOnlyFile(path))
    }

    /// Whether Save refuses `buffer` (Notepad++'s `isReadOnly`).
    pub(crate) fn is_read_only(&self, buffer: &Entity<Buffer>, cx: &App) -> bool {
        self.read_only(buffer, cx).is_some()
    }

    fn current(&self, buffer: &Entity<Buffer>, cx: &App) -> Option<(Option<Format>, bool)> {
        let snapshot = buffer.read(cx).text_snapshot();
        let state = self.lock();
        let document = state.documents.get(&buffer.entity_id())?;
        Some((document.format_at(&snapshot), document.read_only.is_some()))
    }

    /// The document's language, or None when the buffer is no document (as `begin_save`
    /// refuses it, `Refusal::Unclaimed`).
    pub fn language(&self, buffer: EntityId) -> Option<LangType> {
        Some(self.lock().documents.get(&buffer)?.language)
    }

    pub(crate) fn rtl(&self, buffer: EntityId) -> Option<bool> {
        Some(self.lock().documents.get(&buffer)?.direction == Some(TextDirection::RightToLeft))
    }

    fn direction(&self, buffer: EntityId) -> Option<TextDirection> {
        self.lock().documents.get(&buffer)?.direction
    }

    pub(crate) fn set_rtl(
        &self,
        buffer: EntityId,
        rtl: bool,
        cx: &mut App,
    ) -> Option<TextDirection> {
        let mut state = self.lock();
        let document = state.documents.get_mut(&buffer)?;
        let direction = if rtl {
            TextDirection::RightToLeft
        } else {
            TextDirection::LeftToRight
        };
        document.direction = Some(direction);
        drop(state);
        cx.defer(move |cx| {
            let Some(documents) = global(cx) else { return };
            let direction = documents.direction(buffer);
            for editor in editors_of(buffer, cx) {
                editor.update(cx, |editor, cx| editor.set_text_direction(direction, cx));
            }
        });
        Some(direction)
    }

    /// The document's user-defined language name, empty unless its language is
    /// `LangType::User` with one; None when the buffer is no document.
    pub fn user_name(&self, buffer: EntityId) -> Option<String> {
        Some(self.lock().documents.get(&buffer)?.user_name.clone())
    }

    /// Sets the document's language and, for `LangType::User`, its UDL name (`user_name`, empty
    /// for another language); false when the buffer is no document.
    pub fn set_language(&self, buffer: EntityId, language: LangType, user_name: &str) -> bool {
        match self.lock().documents.get_mut(&buffer) {
            Some(document) => {
                document.language = language;
                document.user_name = if language == LangType::User {
                    user_name.to_owned()
                } else {
                    String::new()
                };
                true
            }
            None => false,
        }
    }

    /// Every document in the user-defined language `from` takes `to` (`WM_RENAME_USERLANG`,
    /// `NppBigSwitch.cpp:457-475`; `WM_REMOVE_USERLANG`, `:439-455`, passes an empty `to`).
    pub fn rename_user_lang(&self, from: &str, to: &str) {
        for document in self.lock().documents.values_mut() {
            if document.language == LangType::User && document.user_name == from {
                document.user_name = to.to_owned();
            }
        }
    }

    /// Whether the document's language was picked from the menu; None when the buffer is no
    /// document.
    pub fn picked(&self, buffer: EntityId) -> Option<bool> {
        Some(self.lock().documents.get(&buffer)?.picked)
    }

    /// Marks the document's language as picked from the menu, or not; false when the buffer is
    /// no document.
    pub fn set_picked(&self, buffer: EntityId, picked: bool) -> bool {
        match self.lock().documents.get_mut(&buffer) {
            Some(document) => {
                document.picked = picked;
                true
            }
            None => false,
        }
    }

    pub(crate) fn format(&self, buffer: EntityId) -> Option<Format> {
        let state = self.lock();
        let document = state.documents.get(&buffer)?;
        document.format_at(document.snapshots.back()?)
    }
}

/// Panel destinations use their own captured revision rather than the source buffer's.
fn panel_revision(binding: &FileBinding, cx: &App) -> Option<safe_save::FileRevision> {
    if crate::tessera_defaults::CONFIRM_OVERWRITE_CHANGED_FILE.get(cx) {
        binding.revision()
    } else {
        None
    }
}

/// What Save writes for `snapshot` at `path`: its text in the document's format now, with its
/// exceptions where they are (ENC-SAVE-1), unless its code page cannot hold the text and nobody
/// chose to save anyway (MAC-SAVE-1). Save and Save a Copy As both encode through here.
fn encoded_with(
    document: &Document,
    snapshot: &BufferSnapshot,
    path: &Path,
    warn: bool,
    pending: Option<&PendingFormat>,
) -> Result<(Format, Vec<u8>), Refusal> {
    // Only an undecodable document has no format, and it is read-only.
    let mut format = document
        .format_at(snapshot)
        .ok_or_else(|| Refusal::Unclaimed(path.to_path_buf()))?;
    if let Some(pending) = pending {
        if let Some((mode, code_page, _)) = pending.encoding {
            format.mode = mode;
            format.code_page = code_page;
        }
        if let Some(eol) = pending.eol {
            format.eol = Some(eol);
            format.exceptions.clear();
        }
    }
    let text = snapshot.text();
    if warn
        && let Some(page) = format.code_page
        && !document
            .lossy_confirmed
            .as_ref()
            .is_some_and(|approved| approved.matches(snapshot, &format, Some(path)))
        && let Some(lost) = Lost::of(&text, page)
    {
        return Err(Refusal::Lossy(
            path.to_path_buf(),
            lost.describe(&encoding_name(&format)),
        ));
    }
    let bytes = encode_for_save(&text, &format, path)?;
    Ok((format, bytes))
}

fn encode_for_save(text: &str, format: &Format, path: &Path) -> Result<Vec<u8>, Refusal> {
    doc::encode(text, format)
        .map_err(|error| Refusal::Unencodable(path.to_path_buf(), error.to_string()))
}

/// A Save a Copy As in flight: the document copied, the bytes Save would write for it, and the
/// destination as its panel returned it: no file in that folder, or the file the user agreed to
/// replace. The write goes only there (K1).
pub struct Copy {
    buffer: EntityId,
    pub(crate) bytes: Vec<u8>,
    pub(crate) approved: Result<FileBinding, SaveError>,
    pub(crate) revision: Option<safe_save::FileRevision>,
}

/// How a format command changes the document besides its format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// Nothing else: an untitled document taking a code page (`NppCommands.cpp:3186-3198`).
    Quiet,
    /// The change is unsaved, as `setDirty(true)` makes it (`NppCommands.cpp:3087-3095`,
    /// `3236-3241`).
    Unsaved,
    /// Unsaved, and undo emptied (`SCI_EMPTYUNDOBUFFER`, `NppCommands.cpp:3245-3250`).
    UnsavedEmptyingUndo,
}

fn byte_newlines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b == b'\n').count()
}

fn eol_differs(
    snapshot: &BufferSnapshot,
    mode: Eol,
    exceptions: &[(usize, Eol)],
    eol: Eol,
) -> bool {
    if exceptions.is_empty() && mode == eol {
        return false;
    }
    let mut exceptions = exceptions.iter().peekable();
    let mut base = 0usize;
    for chunk in snapshot.as_rope().chunks() {
        for (rel, _) in chunk.match_indices('\n') {
            let offset = base + rel;
            let ending = match exceptions.next_if(|&&(at, _)| at == offset) {
                Some(&(_, ending)) => ending,
                None => mode,
            };
            if ending != eol {
                return true;
            }
        }
        base += chunk.len();
    }
    false
}

/// A character to replace with itself (the marker transaction) that no undo can hide: one of the
/// text the buffer was built from, or, while undo is empty, any.
fn marker_for(
    document: &Document,
    snapshot: &BufferSnapshot,
    history_empty: bool,
) -> Option<(usize, char)> {
    marker_for_base(document.base, snapshot, history_empty)
}

fn marker_for_base(
    base: Option<Anchor>,
    snapshot: &BufferSnapshot,
    history_empty: bool,
) -> Option<(usize, char)> {
    let mut offset_base = 0usize;
    for chunk in snapshot.as_rope().chunks() {
        for (rel, character) in chunk.char_indices() {
            if character != '\n' {
                let offset = offset_base + rel;
                if history_empty
                    || base.is_some_and(|base| {
                        snapshot.anchor_after(offset).timestamp() == base.timestamp()
                    })
                {
                    return Some((offset, character));
                }
            }
        }
        offset_base += chunk.len();
    }
    None
}

/// Runs the marker transaction: one undoable, dirtying edit that changes no character.
fn apply_marker(
    buffer: &Entity<Buffer>,
    (offset, character): (usize, char),
    cx: &mut App,
) -> Option<text::TransactionId> {
    buffer.update(cx, |buffer, cx| {
        let end = offset + character.len_utf8();
        buffer.finalize_last_transaction();
        buffer.start_transaction();
        buffer.edit([(offset..end, character.to_string())], None, cx);
        let id = buffer.end_transaction(cx);
        buffer.finalize_last_transaction();
        id
    })
}

/// Empties undo and redo (`SCI_EMPTYUNDOBUFFER`); the text and dirty state stay
/// (`forgetting_every_transaction_empties_undo`).
pub(crate) fn forget_history(buffer: &Entity<Buffer>, cx: &mut App) {
    buffer.update(cx, |buffer, _| {
        while let Some(id) = buffer
            .peek_undo_stack()
            .or_else(|| buffer.peek_redo_stack())
            .map(|entry| entry.transaction_id())
        {
            buffer.forget_transaction(id);
        }
    });
}

/// Undecodable bytes (ENC-EX-7) still show, read-only, as lossy text.
fn lossy_text(bytes: &[u8], error: &DecodeError) -> String {
    let text = match (doc::bom_mode(bytes), error) {
        (UniMode::Utf16Le | UniMode::Utf16Be, _) | (_, DecodeError::MalformedUtf16 { .. }) => {
            let big_endian = doc::bom_mode(bytes) == UniMode::Utf16Be;
            let body = match doc::bom_mode(bytes) {
                UniMode::Utf16Le | UniMode::Utf16Be => &bytes[2..],
                _ => bytes,
            };
            let units = body.chunks(2).map(|pair| match (pair, big_endian) {
                ([high, low], true) => u16::from_be_bytes([*high, *low]),
                ([low, high], false) => u16::from_le_bytes([*low, *high]),
                _ => 0xFFFD,
            });
            char::decode_utf16(units)
                .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect()
        }
        _ => String::from_utf8_lossy(bytes.strip_prefix(BOM).unwrap_or(bytes)).into_owned(),
    };
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Whether two bindings are one directory entry: the same folder, and the same final name and file
/// in it, or no file in it. Permissions are not identity.
fn same_entry(a: &FileBinding, b: &FileBinding) -> bool {
    match (a, b) {
        (
            FileBinding::File {
                folder: a_folder,
                file: a_file,
                name: a_name,
                ..
            },
            FileBinding::File {
                folder: b_folder,
                file: b_file,
                name: b_name,
                ..
            },
        ) => a_folder == b_folder && a_file == b_file && a_name == b_name,
        (FileBinding::Absent { folder: a, .. }, FileBinding::Absent { folder: b, .. }) => a == b,
        _ => false,
    }
}

/// Moves each queued plain Save at `path` based on the entry `replaced` onto `written`, the file
/// the document's own write put there (ADR 0018, Chaining). Explicit approvals stay frozen.
fn chain(queued: &mut [Queued], path: &Path, replaced: &FileBinding, written: &FileBinding) {
    for queued in queued {
        if !queued.pinned_base && queued.path == path && same_entry(&queued.base, replaced) {
            queued.base = written.clone();
        }
    }
}

/// Whether `read` was taken after the document's binding, which it may then replace.
fn newer(binding: Option<&Bound>, read: &Bound) -> bool {
    binding.is_none_or(|bound| bound.stamp < read.stamp)
}

/// Whether a write of `target` (spelled `path`) touches a claim on `claim`: the target is, or is a
/// folder holding, the file the claim's name resolves to now or the one it `remembered`, or it is
/// the claim's name as written.
fn touches(target: &FileId, path: &Path, claim: &Path, remembered: Option<&FileId>) -> bool {
    let covers = |file: &FileId| target.is(file) || target.holds(file);
    claim == path
        || FileId::of(claim).is_some_and(|now| covers(&now))
        || remembered.is_some_and(covers)
}

/// A document other than `buffer` whose file is `path`, compared as files, not spellings. A path
/// that cannot be resolved is everyone's.
fn open_elsewhere(state: &State, buffer: EntityId, path: &Path) -> Option<EntityId> {
    let target = FileId::of(path);
    state
        .documents
        .iter()
        .find(|&(&id, document)| {
            id != buffer
                && document.path.as_deref().is_some_and(|open| match &target {
                    Some(target) => touches(target, path, open, document.place.as_ref()),
                    None => true,
                })
        })
        .map(|(&id, _)| id)
}

/// Notepad++'s refusal to save a read-only document with unsaved edits (`fileSave`,
/// `NppIO.cpp:1775-1787`, `Buffer.h:238`): Edit › Read-Only, or a file Tessera may not write.
/// It names the file, or the tab of an untitled one, and has no final period, as Zed's prompt adds
/// one. A clean document is never refused: `fileSave` does nothing for it (`1775`).
pub fn read_only_refusal(editor: &Entity<Editor>, cx: &App) -> Option<String> {
    read_only_path(editor, cx).map(|path| Refusal::ReadOnlyFile(path).to_string())
}

/// The path, or the title while untitled, of `editor`'s document when `fileSave` refuses it as
/// read-only (`NppIO.cpp:1777-1787`).
fn read_only_path(editor: &Entity<Editor>, cx: &App) -> Option<PathBuf> {
    let multi = editor.read(cx).buffer().read(cx);
    let buffer = multi.as_singleton()?;
    let read = buffer.read(cx);
    if read.capability() == Capability::ReadWrite || !read.has_unsaved_edits() {
        return None;
    }
    Some(abs_path(&buffer, cx).unwrap_or_else(|| PathBuf::from(multi.title(cx).as_ref())))
}

/// `ReadOnlyFileCannotBeSaved` (`NppIO.cpp:1777-1786`) for the document at `path`.
fn read_only_message(path: &Path, cx: &App) -> (String, String) {
    crate::localization::message(
        cx,
        "ReadOnlyFileCannotBeSaved",
        "Save Failed - File is Read-Only",
        "\"$STR_REPLACE$\"\rThe file is read-only and cannot be saved.\rPlease remove read-only then save your file.",
        0,
        Some(&path.display().to_string()),
    )
}

/// The name a refusal gives a document: its path, or "new N" while it is untitled.
fn name(document: Option<&Document>, buffer: &Entity<Buffer>, cx: &App) -> PathBuf {
    document
        .and_then(|document| {
            document.path.clone().or_else(|| {
                document
                    .untitled
                    .map(|number| PathBuf::from(format!("new {number}")))
            })
        })
        .or_else(|| abs_path(buffer, cx))
        .unwrap_or_default()
}

fn abs_path(buffer: &Entity<Buffer>, cx: &App) -> Option<PathBuf> {
    let buffer = buffer.read(cx);
    Some(buffer.file()?.as_local()?.abs_path(cx))
}

/// The code pages in `EncodingMapper`'s table order (`EncodingMapper.cpp:23-73`), whose index
/// plus `IDM_FORMAT_ENCODE` is the Character sets command (`menuCmdID.h:428-477`); 0 marks the
/// table's rows without a code page.
const ENCODE_ORDER: [u32; 49] = [
    1250, 1251, 1252, 1253, 1254, 1255, 1256, 1257, 1258, 28591, 28592, 28593, 28594, 28595, 28596,
    28597, 28598, 28599, 0, 0, 28603, 28604, 28605, 0, 437, 720, 737, 775, 850, 852, 855, 857, 858,
    860, 861, 862, 863, 865, 866, 869, 950, 936, 932, 949, 51949, 874, 10007, 21866, 20866,
];

/// `IDM_FORMAT_ENCODE` (`menuCmdID.h:428`).
const IDM_FORMAT_ENCODE: u32 = 45020;

/// The status bar's encoding text, `Notepad_plus::setUniModeText` (`Notepad_plus.cpp:3273-3321`):
/// the mode's name without a code page, else the code page's Character sets menu label.
pub fn encoding_name(format: &Format) -> String {
    if let Some(page) = format.code_page {
        let command = ENCODE_ORDER
            .iter()
            .position(|&number| number == page.number())
            .and_then(|index| u32::try_from(index).ok())
            .map(|index| IDM_FORMAT_ENCODE + index);
        return npp_core::menu::commands()
            .into_iter()
            .find(|(_, _, id)| Some(id.value) == command)
            .map_or_else(
                || format!("code page {}", page.number()),
                |(_, label, _)| label.to_string(),
            );
    }
    match format.mode {
        UniMode::Utf8 => "UTF-8-BOM",
        UniMode::Utf16Be => "UTF-16 BE BOM",
        UniMode::Utf16Le => "UTF-16 LE BOM",
        UniMode::Utf16BeNoBom => "UTF-16 Big Endian",
        UniMode::Utf16LeNoBom => "UTF-16 Little Endian",
        UniMode::Utf8NoBom => "UTF-8",
        UniMode::Uni8Bit | UniMode::Uni7Bit => "ANSI",
    }
    .to_string()
}

/// `Notepad_plus::setDisplayFormat` (`Notepad_plus.cpp:3259-3270`).
pub fn eol_name(eol: Eol) -> &'static str {
    match eol {
        Eol::Windows => "Windows (CR LF)",
        Eol::Mac => "Macintosh (CR)",
        Eol::Unix => "Unix (LF)",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Status {
    read_only: Option<String>,
    encoding: Option<String>,
    eol: Option<&'static str>,
}

struct GlobalDocuments(Arc<Documents>);

impl Global for GlobalDocuments {}

/// ENC-LOAD-3: uchardet runs unless `<GUIConfig name="DetectEncoding">` is `no`
/// (`Parameters.cpp:6231-6235`), for opens and Find in Files alike.
pub(crate) fn detects_encoding(cx: &App) -> bool {
    cx.try_global::<crate::preferences::Preferences>()
        .and_then(|preferences| preferences.config.value("DetectEncoding", None))
        != Some("no")
}

/// Every buffer a project adds adopts its read, and keeps its snapshots while it lives.
pub fn init(documents: Arc<Documents>, cx: &mut App) {
    cx.set_global(GlobalDocuments(documents.clone()));
    external_change::init(cx);
    large_file::init(documents.clone(), cx);
    open_as::init(documents.clone(), cx);
    documents.lock().no_encoding_detection = !detects_encoding(cx);
    let watched = documents.clone();
    cx.observe_global::<crate::preferences::Preferences>(move |cx| {
        watched.lock().no_encoding_detection = !detects_encoding(cx);
    })
    .detach();
    let loads = documents.clone();
    cx.set_global(BufferLoads(Arc::new(move |path| {
        Box::new(loads.loading(path))
    })));
    let titles = documents.clone();
    cx.observe_new(move |editor: &mut Editor, _, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            return;
        };
        editor.set_text_direction(titles.direction(buffer.entity_id()), cx);
        if titles.lock().reinterpreting.contains(&buffer.entity_id()) {
            editor.set_read_only(true);
        }
        let Some(title) = titles.untitled_title(&buffer) else {
            return;
        };
        editor
            .buffer()
            .update(cx, |multi_buffer, cx| multi_buffer.set_title(title, cx));
        // A set title outranks the file name and cannot be cleared (`multi_buffer.rs:2199`,
        // `2257`), so Save As sets the file name in its place.
        cx.subscribe(&buffer, |editor, buffer, event: &BufferEvent, cx| {
            let BufferEvent::FileHandleChanged = event else {
                return;
            };
            let Some(name) = buffer
                .read(cx)
                .file()
                .map(|file| file.file_name(cx).to_string())
            else {
                return;
            };
            editor
                .buffer()
                .update(cx, |multi_buffer, cx| multi_buffer.set_title(name, cx));
        })
        .detach();
    })
    .detach();
    // *useContentAsTabName*: an edit of an untitled document's first line names its tabs.
    let named = documents.clone();
    cx.observe_new(move |editor: &mut Editor, _, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            return;
        };
        let documents = named.clone();
        cx.subscribe(&buffer, move |editor, buffer, event: &BufferEvent, cx| {
            if !matches!(event, BufferEvent::Edited { .. }) {
                return;
            }
            let wanted =
                cx.try_global::<crate::preferences::Preferences>()
                    .and_then(|preferences| {
                        preferences
                            .config
                            .value("NewDocDefaultSettings", Some("useContentAsTabName"))
                    })
                    == Some("yes");
            if !wanted || buffer.read(cx).file().is_some() {
                return;
            }
            let first: String = {
                let read = buffer.read(cx);
                let end = text::Point::new(0, read.line_len(0));
                read.text_for_range(text::Point::zero()..end).collect()
            };
            let name = npp_core::doc::content_tab_name(&first);
            let Some(name) = documents.name_from_content(buffer.entity_id(), &name) else {
                return;
            };
            editor.buffer().update(cx, |multi_buffer, cx| {
                if multi_buffer.title(cx) != name {
                    multi_buffer.set_title(name, cx);
                }
            });
        })
        .detach();
    })
    .detach();
    cx.observe_new(
        move |_: &mut BufferStore, _, cx: &mut Context<BufferStore>| {
            let documents = documents.clone();
            cx.subscribe_self(move |_, event: &BufferStoreEvent, cx| {
                let BufferStoreEvent::BufferAdded(buffer) = event else {
                    return;
                };
                documents.adopt(buffer, cx);
                documents.register_untitled(buffer, cx);
                let on_event = documents.clone();
                cx.subscribe(
                    buffer,
                    move |_, buffer, event: &BufferEvent, cx| match event {
                        BufferEvent::Edited { .. } => on_event.edited(&buffer, cx),
                        BufferEvent::Reloaded => on_event.reloaded(&buffer, cx),
                        BufferEvent::Saved => on_event.saved(&buffer, cx),
                        BufferEvent::FileHandleChanged => on_event.file_changed(&buffer, cx),
                        BufferEvent::ReloadNeeded => on_event.watched(&buffer),
                        _ => {}
                    },
                )
                .detach();
                let on_release = documents.clone();
                let id = buffer.entity_id();
                cx.observe_release(buffer, move |_, _, cx| on_release.released(id, cx))
                    .detach();
            })
            .detach();
        },
    )
    .detach();
}

/// Edit > EOL Conversion on `buffer`'s document.
pub fn convert_eol(buffer: &Entity<Buffer>, eol: Eol, cx: &mut App) {
    if let Some(documents) = cx.try_global::<GlobalDocuments>().map(|g| g.0.clone()) {
        documents.convert_eol(buffer, eol, cx);
    }
}

/// An Encoding menu command (ENC-MENU-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodingCommand {
    /// Encode in …: the same bytes read as that mode (`NppCommands.cpp:2995-3101`).
    EncodeIn(UniMode),
    /// Encoding > Character sets: the same bytes read in that code page
    /// (`NppCommands.cpp:3103-3201`).
    CharacterSet(CodePage),
    /// Convert to …: the same text, written in that mode (`NppCommands.cpp:3203-3430`).
    ConvertTo(UniMode),
    /// Convert to ANSI: the same text, written in the ANSI code page (ENC-SYS-1); nothing on a
    /// document that has a code page already (`NppCommands.cpp:3216-3231`).
    ConvertToAnsi(CodePage),
}

/// The code page of an Encoding > Character sets command: `IDM_FORMAT_ENCODE` plus its row in
/// `EncodingMapper`'s table (`NppCommands.cpp:3150-3153`).
pub fn character_set(value: u32) -> Option<CodePage> {
    let index = usize::try_from(value.checked_sub(IDM_FORMAT_ENCODE)?).ok()?;
    CodePage::new(*ENCODE_ORDER.get(index)?).ok()
}

type OpenedFiles = Vec<Option<anyhow::Result<Box<dyn ItemHandle>>>>;

pub(crate) fn open_file_paths(
    workspace: &mut Workspace,
    paths: Vec<PathBuf>,
    code_page: Option<CodePage>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> gpui::Task<OpenedFiles> {
    let options = workspace::OpenOptions {
        visible: Some(workspace::OpenVisible::None),
        ..Default::default()
    };
    match code_page {
        Some(code_page) => workspace.open_paths_using::<Editor>(
            paths,
            options,
            crate::fs::open_loader(code_page),
            window,
            cx,
        ),
        None => workspace.open_paths(paths, options, None, window, cx),
    }
}

/// The question Notepad++ asks before a reinterpretation drops unsaved work or undo
/// (`NppCommands.cpp:3043-3069`, `3161-3184`).
/// Why Encode in or a character set ended with the old encoding: text reached the document
/// while the file was read again, and the reload never replaces it (ADR 0016).
const TYPED_DURING_RELOAD: &str =
    "The document changed while it was read again, so its encoding was not changed";

const SAVE_FIRST: &str = "You should save the current modification.\nAll the saved modifications \
                          cannot be undone.\n\nContinue?";

/// Runs an Encoding menu command on `buffer`'s document.
pub fn run_encoding(
    workspace: &mut Workspace,
    buffer: Entity<Buffer>,
    command: EncodingCommand,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(documents) = cx.try_global::<GlobalDocuments>().map(|g| g.0.clone()) else {
        return;
    };
    // One encoding command at a time per document, as Notepad++'s run on its UI thread: a second
    // one would end the first's lock while its reload is pending (Codex review m1d, item 3).
    if documents
        .lock()
        .reinterpreting
        .contains(&buffer.entity_id())
    {
        return;
    }
    let Some((format, read_only)) = documents.current(&buffer, cx) else {
        return;
    };
    let (options, untitled_format) = match command {
        EncodingCommand::ConvertTo(mode) => {
            let Some(format) = format.filter(|_| !read_only) else {
                return;
            };
            match format.code_page {
                // `3236-3241`: dirty, code page cleared, undo kept.
                Some(_) => documents.set_format(&buffer, mode, None, Change::Unsaved, cx),
                // `3243-3250`: Encode in, then `SCI_EMPTYUNDOBUFFER`.
                None if format.mode != mode => {
                    documents.set_format(&buffer, mode, None, Change::UnsavedEmptyingUndo, cx)
                }
                None => {}
            }
            return;
        }
        EncodingCommand::ConvertToAnsi(page) => {
            if let Some(format) = format.filter(|_| !read_only)
                && format.code_page.is_none()
            {
                // `3226-3229` then `3421-3424`: converted, dirty, undo emptied.
                documents.set_format(
                    &buffer,
                    UniMode::Utf8NoBom,
                    Some(page),
                    Change::UnsavedEmptyingUndo,
                    cx,
                );
            }
            return;
        }
        // `3091-3098`: no code page, so the mode changes and nothing is read again.
        EncodingCommand::EncodeIn(mode)
            if let Some(format) = format.as_ref().filter(|format| format.code_page.is_none()) =>
        {
            if !read_only && format.mode != mode {
                documents.set_format(&buffer, mode, None, Change::Unsaved, cx);
            }
            return;
        }
        // `3076-3085`: the code page is cleared and the file read again with uchardet off.
        EncodingCommand::EncodeIn(mode) => (
            LoadOptions {
                autodetect: false,
                ..load_options(Encoding::Undecided)
            },
            (mode, None),
        ),
        // `3186-3198`; an untitled document has no file to read and keeps the code page.
        EncodingCommand::CharacterSet(page) => (
            LoadOptions {
                autodetect: false,
                ..load_options(Encoding::CodePage(page))
            },
            (UniMode::Utf8NoBom, Some(page)),
        ),
    };
    let project = workspace.project().clone();
    let untitled_item = if buffer.read(cx).file().is_none() {
        workspace.panes().iter().find_map(|pane| {
            let item = pane.read(cx).items().find(|item| {
                item.act_as::<Editor>(cx)
                    .is_some_and(|editor| shows(editor.read(cx), buffer.entity_id(), cx))
            })?;
            Some((pane.clone(), item.boxed_clone()))
        })
    } else {
        None
    };
    documents.lock().reinterpreting.insert(buffer.entity_id());
    // Notepad++ reads the file again on its UI thread (`NppCommands.cpp:3083-3085`, `3196-3198`),
    // so nothing typed can be lost to the reload; here every editor of the document refuses typing
    // until the command ends. The lock is the editor's own flag: a buffer capability changed
    // around a reload stays in the multibuffer's snapshot and keeps refusing edits afterwards.
    // This workspace's editors lock now, every other window's when the task starts.
    let in_workspace: Vec<Entity<Editor>> = workspace
        .items_of_type::<Editor>(cx)
        .filter(|editor| shows(editor.read(cx), buffer.entity_id(), cx))
        .collect();
    lock(&in_workspace, true, cx);
    window
        .spawn(cx, async move |cx| {
            // Unlocks every editor of the document, a split made meanwhile included, however
            // the task ends.
            let _unlock = Unlock(buffer.entity_id(), gpui::AsyncApp::clone(cx));
            cx.update(|_, cx| lock(&editors_of(buffer.entity_id(), cx), true, cx))?;
            async {
                // `SaveCurrentModifWarning` and `LoseUndoAbilityWarning`
                // (`NppCommands.cpp:3042-3070`).
                let ask = async |cx: &mut gpui::AsyncWindowContext, key: &str, title: &str| {
                    let answer = cx.update(|window, cx| {
                        let (title, text) =
                            crate::localization::message(cx, key, title, SAVE_FIRST, 0, None);
                        window.prompt(
                            PromptLevel::Warning,
                            &title,
                            Some(&text),
                            &["Yes", "No"],
                            cx,
                        )
                    })?;
                    anyhow::Ok(answer.await? == 0)
                };
                if cx.update(|_, cx| buffer.read(cx).has_unsaved_edits())? {
                    if !ask(cx, "SaveCurrentModifWarning", "Save Current Modification").await? {
                        return Ok(());
                    }
                    // `fileSave` refuses a read-only document, untitled or not (`NppIO.cpp:1777-1792`).
                    if let Some(refusal) = cx.update(|_, cx| documents.read_only(&buffer, cx))? {
                        return Err(anyhow::anyhow!("{refusal}"));
                    }
                    if cx.update(|_, cx| buffer.read(cx).file().is_some())? {
                        let Some(encoding) = confirm_lossy_save(&buffer, cx).await? else {
                            return Ok(());
                        };
                        if let Some(encoding) =
                            save_revision::handle_buffer(&project, &buffer, encoding, cx).await?
                        {
                            let save = cx.update(|_, cx| {
                                let guard = encoding.arm(cx)?;
                                let task = project.update(cx, |project, cx| {
                                    project.save_buffer(buffer.clone(), cx)
                                });
                                Some((task, guard))
                            })?;
                            let Some((save, _guard)) = save else {
                                return Ok(());
                            };
                            save.await?;
                        }
                    } else if let Some((pane, item)) = untitled_item {
                        // `fileSave` (`NppCommands.cpp:3169-3172`) is Save As for an untitled document;
                        // Zed refuses only Save, not Save As, on a read-only item (`pane.rs:2283-2286`).
                        workspace::Pane::save_item(
                            project.clone(),
                            pane,
                            item.as_ref(),
                            SaveIntent::SaveAs,
                            cx,
                        )
                        .await?;
                    }
                    // Typed while it saved: the command ends here, and the typing keeps its undo.
                    if cx.update(|_, cx| buffer.read(cx).has_unsaved_edits())? {
                        return Ok(());
                    }
                    cx.update(|_, cx| forget_history(&buffer, cx))?;
                }
                if cx.update(|_, cx| buffer.read(cx).peek_undo_stack().is_some())?
                    && !ask(cx, "LoseUndoAbilityWarning", "Lose Undo Ability Warning").await?
                {
                    return Ok(());
                }
                if cx.update(|_, cx| buffer.read(cx).file().is_none())? {
                    let (mode, code_page) = untitled_format;
                    cx.update(|_, cx| {
                        documents.set_format(&buffer, mode, code_page, Change::Quiet, cx)
                    })?;
                    return Ok(());
                }
                let id = buffer.entity_id();
                // One update checks the buffer clean and starts its reload, which takes the
                // version it may replace there and then (ADR 0016): nothing typed in between can
                // be read over. Reloading a dirty buffer would replace its edits (`3190`).
                let reload = cx.update(|_, cx| {
                    if buffer.read(cx).has_unsaved_edits()
                        || !documents.force_next_reload(id, Some(options))
                    {
                        return None;
                    }
                    Some(buffer.update(cx, |buffer, cx| buffer.reload(cx)))
                })?;
                let Some(reload) = reload else {
                    return Ok(());
                };
                let adopted = reload.await;
                documents.force_next_reload(id, None);
                // A reload abandoned for text typed while it read keeps that text and its undo.
                adopted.map_err(|_| anyhow::anyhow!(TYPED_DURING_RELOAD))?;
                // Undo would bring back the text as the old encoding read it.
                cx.update(|_, cx| forget_history(&buffer, cx))?;
                anyhow::Ok(())
            }
            .await
        })
        .detach_and_prompt_err("Failed to change the encoding", window, cx, |_, _, _| None);
}

/// The document side of a workspace: Save's MAC-SAVE-1 question, and the native path panels
/// with `use_system_path_prompts` off, so Save As can refuse a file another tab has open
/// (`NppIO.cpp:2048-2088`).
pub fn register(workspace: &mut Workspace) {
    // Ahead of Zed's own Save, with a fallback for items outside the document editor.
    workspace.register_action(ask_before_save);
    workspace.set_prompt_for_new_path(Box::new(|_, _, suggested, window, cx| {
        let (answer, answered) = futures::channel::oneshot::channel();
        cx.spawn_in(window, async move |workspace, cx| {
            let Ok(folder) = workspace.read_with(cx, crate::commands::file::starting_folder) else {
                return;
            };
            let chosen = plain_save_path(&folder, suggested.as_deref(), cx).await;
            if let Some(path) = &chosen {
                cx.update(|_, cx| crate::commands::file::remember_folder(path, cx))
                    .ok();
            }
            answer.send(chosen.map(|path| vec![path])).ok();
        })
        .detach();
        answered
    }));
    workspace.set_prompt_for_item_path(Box::new(|item, suggested, window, cx| {
        let buffer = item
            .act_as::<Editor>(cx)
            .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton());
        cx.spawn_in(window, async move |workspace, cx| {
            let folder = workspace
                .read_with(cx, crate::commands::file::starting_folder)
                .ok()?;
            item_save_path(buffer, &folder, suggested.as_deref(), cx).await
        })
    }));
    workspace.set_prompt_for_open_path(Box::new(|_, _, mode, _, cx| {
        let open_in_new_window = matches!(mode, workspace::OpenPathPromptMode::NewWindow);
        let options = gpui::PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: None,
        };
        let chosen = crate::commands::file::open_panel(options, cx);
        let (answer, answered) = futures::channel::oneshot::channel();
        cx.background_spawn(async move {
            answer
                .send(
                    chosen
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .flatten()
                        .map(|paths| workspace::OpenPathPromptResult {
                            paths,
                            open_in_new_window,
                        }),
                )
                .ok();
        })
        .detach();
        answered
    }));
}

pub(crate) async fn plain_save_path(
    folder: &Path,
    suggested_name: Option<&str>,
    cx: &mut gpui::AsyncWindowContext,
) -> Option<PathBuf> {
    let chosen = cx
        .update(|_, cx| cx.prompt_for_new_path(folder, suggested_name))
        .ok()?;
    chosen.await.ok()?.ok()?
}

async fn item_save_path(
    buffer: Option<Entity<Buffer>>,
    folder: &Path,
    suggested: Option<&str>,
    cx: &mut gpui::AsyncWindowContext,
) -> Option<ItemSavePath> {
    let binding = cx
        .update(|_, cx| {
            let buffer = buffer?;
            let documents = global(cx)?;
            let revision = documents.save_revision(&buffer, cx)?;
            Some((documents, buffer, revision))
        })
        .ok()?;
    let Some((documents, buffer, revision)) = binding else {
        let path = plain_save_path(folder, suggested, cx).await?;
        let remembered = path.clone();
        return Some(ItemSavePath {
            path,
            format_after_save: true,
            prepare: Box::new(move |cx| {
                crate::commands::file::remember_folder(&remembered, cx);
                true
            }),
        });
    };
    #[cfg(not(test))]
    let selected = {
        let can_convert_eol = cx
            .update(|_, cx| buffer.read(cx).capability() == Capability::ReadWrite)
            .ok()?;
        crate::commands::file::save_document_panel(
            folder,
            suggested,
            &revision.format,
            can_convert_eol,
        )?
    };
    #[cfg(test)]
    let selected = crate::commands::file::SavePanelSelection {
        path: plain_save_path(folder, suggested, cx).await?,
        encoding: None,
        eol: None,
    };
    // Bind in the panel's turn, before any subsequent warning or worktree lookup.
    let destination = Approved::at(&selected.path);
    if let Some(other) = documents.open_elsewhere(buffer.entity_id(), &selected.path) {
        warn_open_destination(other, cx).await;
        return None;
    }
    let mut format = revision.format.clone();
    if let Some((mode, code_page)) = selected.encoding {
        format.mode = mode;
        format.code_page = code_page;
    }
    let warn = cx
        .update(|_, cx| crate::tessera_defaults::WARN_ON_LOSSY_SAVE.get(cx))
        .ok()?;
    let mut allow_loss = false;
    if warn && let Some(message) = revision.lossy_message(&format) {
        match prompt_lossy_save(&message, cx).await.ok()?? {
            LossyChoice::SaveAnyway => allow_loss = true,
            LossyChoice::Utf8 => {
                format.mode = UniMode::Utf8NoBom;
                format.code_page = None;
            }
        }
    }
    let path = selected.path.clone();
    let encoding = (format.mode, format.code_page);
    Some(ItemSavePath {
        path,
        format_after_save: false,
        prepare: Box::new(move |cx| {
            if !documents.revision_is_current(&buffer, &revision, cx)
                || documents
                    .open_elsewhere(buffer.entity_id(), &selected.path)
                    .is_some()
            {
                return false;
            }
            if selected.eol.is_some() && buffer.read(cx).capability() != Capability::ReadWrite {
                return false;
            }
            let encoding_change = (encoding != (revision.format.mode, revision.format.code_page))
                // Convert to from a code page keeps undo (NppCommands.cpp:3236-3241).
                .then_some((encoding.0, encoding.1, revision.format.code_page.is_none()));
            let pending =
                (encoding_change.is_some() || selected.eol.is_some()).then_some(PendingFormat {
                    encoding: encoding_change,
                    eol: selected.eol,
                });
            crate::commands::file::remember_folder(&selected.path, cx);
            documents.lock().approved.insert(
                buffer.entity_id(),
                ApprovedSaveAs {
                    path: selected.path,
                    destination,
                    revision: Some(revision),
                    allow_loss,
                    pending,
                    create_only: false,
                },
            );
            true
        }),
    })
}

async fn warn_open_destination(other: EntityId, cx: &mut gpui::AsyncWindowContext) {
    // NppIO.cpp:2079-2087 names the open document and refuses the write.
    let prompt = cx.update(|window, cx| {
        let (_, text) = crate::localization::message(
            cx,
            "FileAlreadyOpenedInNpp",
            "",
            "The file is already opened in Notepad++.",
            0,
            None,
        );
        window.prompt(PromptLevel::Critical, &text, None, &["OK"], cx)
    });
    if let Ok(prompt) = prompt {
        prompt.await.ok();
    }
    let app: &mut gpui::AsyncApp = cx;
    app.update(|cx| show_document(other, cx));
}

/// Whether `editor` is a full editor of the document `buffer`.
fn shows(editor: &Editor, buffer: EntityId, cx: &App) -> bool {
    editor.mode().is_full()
        && editor
            .buffer()
            .read(cx)
            .as_singleton()
            .is_some_and(|shown| shown.entity_id() == buffer)
}

/// Every editor of the document `buffer`, in every window.
fn editors_of(buffer: EntityId, cx: &App) -> Vec<Entity<Editor>> {
    let mut editors = Vec::new();
    for handle in cx.windows() {
        let Some(multi) = handle
            .downcast::<workspace::MultiWorkspace>()
            .and_then(|handle| handle.read(cx).ok())
        else {
            continue;
        };
        for workspace in multi.workspaces() {
            editors.extend(
                workspace
                    .read(cx)
                    .items_of_type::<Editor>(cx)
                    .filter(|editor| shows(editor.read(cx), buffer, cx)),
            );
        }
    }
    editors
}

/// Closes every tab of the document `buffer`, in every window and pane, synchronously without
/// asking to save or reloading it: Move to Recycle Bin's `doClose` and deleted-file No
/// (`NppIO.cpp:2377-2378`, `Notepad_plus.cpp:2669-2678`; `Pane::remove_item`, never a reload).
pub(crate) fn close_everywhere(buffer: EntityId, cx: &mut App) {
    for handle in cx.windows() {
        let Some(handle) = handle.downcast::<workspace::MultiWorkspace>() else {
            continue;
        };
        let _ = handle.update(cx, |multi, window, cx| {
            let workspaces: Vec<_> = multi.workspaces().cloned().collect();
            for workspace in workspaces {
                let panes = workspace.read(cx).panes().to_vec();
                for pane in panes {
                    let items: Vec<_> = pane
                        .read(cx)
                        .items()
                        .filter(|item| {
                            item.act_as::<Editor>(cx)
                                .is_some_and(|editor| shows(editor.read(cx), buffer, cx))
                        })
                        .map(|item| item.item_id())
                        .collect();
                    for item in items {
                        pane.update(cx, |pane, cx| {
                            pane.remove_item(item, false, true, window, cx);
                        });
                    }
                }
            }
        });
    }
}

/// Locks or unlocks typing in `editors`. A local buffer is never a read-only replica, so an
/// editor whose capability is `ReadOnly` has its own flag set.
fn lock(editors: &[Entity<Editor>], locked: bool, cx: &mut App) {
    for editor in editors {
        let flagged = editor.read(cx).capability(cx) == Capability::ReadOnly;
        if flagged != locked {
            editor.update(cx, |editor, cx| {
                editor.set_read_only(locked);
                cx.notify();
            });
        }
    }
}

/// Unlocks every editor of a document when dropped, from a task of its own: the drop may come
/// while the app is borrowed (a cancelled task).
struct Unlock(EntityId, gpui::AsyncApp);

impl Drop for Unlock {
    fn drop(&mut self) {
        let buffer = self.0;
        self.1
            .spawn(async move |cx| {
                cx.update(|cx| {
                    if let Some(documents) = global(cx) {
                        documents.lock().reinterpreting.remove(&buffer);
                    }
                    lock(&editors_of(buffer, cx), false, cx)
                })
            })
            .detach();
    }
}

/// Brings forward the window and tab of a document, in whichever window has it
/// (`NppIO.cpp:2085`, `switchToFile`).
fn show_document(document: EntityId, cx: &mut App) {
    for handle in cx.windows() {
        let Some(handle) = handle.downcast::<workspace::MultiWorkspace>() else {
            continue;
        };
        let shown = handle.update(cx, |multi, window, cx| {
            let workspaces: Vec<_> = multi.workspaces().cloned().collect();
            for workspace in workspaces {
                let item = workspace
                    .read(cx)
                    .items_of_type::<Editor>(cx)
                    .find(|editor| {
                        let editor = editor.read(cx);
                        editor.mode().is_full()
                            && editor
                                .buffer()
                                .read(cx)
                                .as_singleton()
                                .is_some_and(|buffer| buffer.entity_id() == document)
                    });
                if let Some(item) = item {
                    multi.activate(workspace.clone(), None, window, cx);
                    workspace.update(cx, |workspace, cx| {
                        workspace.activate_item(&item, true, true, window, cx);
                    });
                    window.activate_window();
                    return true;
                }
            }
            false
        });
        if shown.unwrap_or(false) {
            return;
        }
    }
}

/// The registry every window shares: the one `init` installed.
pub(crate) fn global(cx: &App) -> Option<Arc<Documents>> {
    cx.try_global::<GlobalDocuments>()
        .map(|global| global.0.clone())
}

/// Save's own messages, registered ahead of Zed's Save, which runs when there is nothing to say: a
/// read-only document with unsaved edits is refused in Notepad++'s words (`NppIO.cpp:1777-1787`),
/// where Zed's Save skips it in silence. Keep the original pane and item through the warning.
fn ask_before_save(
    workspace: &mut Workspace,
    save: &workspace::Save,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(item) = workspace.active_item(cx) else {
        cx.propagate();
        return;
    };
    if item.act_as::<Editor>(cx).is_none() {
        cx.propagate();
        return;
    }
    let project = workspace.project().clone();
    let pane = workspace.active_pane().clone();
    let intent = save.save_intent.unwrap_or(SaveIntent::Save);
    window
        .spawn(cx, async move |cx| {
            save_document_with_intent(project, pane, item, intent, cx).await
        })
        .detach_and_prompt_err("Failed to save", window, cx, |_, _, _| None);
}

/// The File › Save path used by close and the Window dialog.
pub(crate) async fn save_document(
    project: Entity<project::Project>,
    pane: Entity<workspace::Pane>,
    item: Box<dyn ItemHandle>,
    cx: &mut gpui::AsyncWindowContext,
) -> anyhow::Result<()> {
    save_document_with_intent(project, pane, item, SaveIntent::Save, cx).await
}

pub(crate) async fn save_document_with_intent(
    project: Entity<project::Project>,
    pane: Entity<workspace::Pane>,
    item: Box<dyn ItemHandle>,
    intent: SaveIntent,
    cx: &mut gpui::AsyncWindowContext,
) -> anyhow::Result<()> {
    let (refusal, named_buffer) = cx.update(|_, cx| {
        let editor = item.act_as::<Editor>(cx);
        let refusal = (!matches!(intent, SaveIntent::SaveAs | SaveIntent::Skip))
            .then(|| {
                editor
                    .as_ref()
                    .and_then(|editor| read_only_path(editor, cx))
                    .map(|path| read_only_message(&path, cx))
            })
            .flatten();
        let buffer = editor.and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton());
        let named_buffer = buffer.filter(|buffer| {
            buffer.read(cx).file().is_some()
                && global(cx)
                    .is_some_and(|documents| documents.format(buffer.entity_id()).is_some())
        });
        (refusal, named_buffer)
    })?;
    if let Some((title, text)) = refusal {
        let answer = cx.update(|window, cx| {
            window.prompt(PromptLevel::Warning, &title, Some(&text), &["OK"], cx)
        })?;
        answer.await?;
        return Ok(());
    }
    let encoding = if !matches!(intent, SaveIntent::SaveAs | SaveIntent::Skip)
        && let Some(buffer) = &named_buffer
    {
        let Some(encoding) = confirm_lossy_save(buffer, cx).await? else {
            return Ok(());
        };
        encoding
    } else {
        NamedSaveEncoding::Current
    };
    let Some(encoding) =
        save_revision::handle(&project, &pane, item.as_ref(), intent, encoding, cx).await?
    else {
        return Ok(());
    };
    let Some(_pending_encoding) = cx.update(|_, cx| {
        pane.read(cx)
            .index_for_item(item.as_ref())
            .is_some()
            .then(|| encoding.arm(cx))
            .flatten()
    })?
    else {
        return Ok(());
    };
    let pane_intent = if intent == SaveIntent::SaveAll {
        SaveIntent::Save
    } else {
        intent
    };
    workspace::Pane::save_item_with_conflict_check(
        project,
        pane,
        item.as_ref(),
        pane_intent,
        named_buffer.is_none(),
        cx,
    )
    .await?;
    Ok(())
}

async fn prompt_lossy_save(
    message: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> anyhow::Result<Option<LossyChoice>> {
    let answer = cx.update(|window, cx| {
        window.prompt(
            PromptLevel::Warning,
            message,
            None,
            &["Cancel", "Save Anyway", "Save as UTF-8"],
            cx,
        )
    })?;
    Ok(match answer.await? {
        1 => Some(LossyChoice::SaveAnyway),
        2 => Some(LossyChoice::Utf8),
        _ => None,
    })
}

pub(super) struct PendingEncodingGuard {
    documents: Option<(Arc<Documents>, EntityId)>,
}

impl Drop for PendingEncodingGuard {
    fn drop(&mut self) {
        if let Some((documents, buffer)) = self.documents.take()
            && let Some(document) = documents.lock().documents.get_mut(&buffer)
        {
            document.pending_utf8 = None;
        }
    }
}

enum NamedSaveEncoding {
    Current,
    Confirmed {
        documents: Arc<Documents>,
        buffer: Entity<Buffer>,
        revision: SaveRevision,
        choice: LossyChoice,
    },
}

impl NamedSaveEncoding {
    fn arm(self, cx: &App) -> Option<PendingEncodingGuard> {
        match self {
            Self::Current => Some(PendingEncodingGuard { documents: None }),
            Self::Confirmed {
                documents,
                buffer,
                revision,
                choice,
            } => documents.arm_lossy(&buffer, revision, choice, cx),
        }
    }
}

async fn confirm_lossy_save(
    buffer: &Entity<Buffer>,
    cx: &mut gpui::AsyncWindowContext,
) -> anyhow::Result<Option<NamedSaveEncoding>> {
    let lossy = cx.update(|_, cx| {
        let documents = global(cx)?;
        let (message, revision) = documents.lossy(buffer, cx)?;
        Some((documents, message, revision))
    })?;
    let Some((documents, message, revision)) = lossy else {
        return Ok(Some(NamedSaveEncoding::Current));
    };
    Ok(prompt_lossy_save(&message, cx)
        .await?
        .map(|choice| NamedSaveEncoding::Confirmed {
            documents,
            buffer: buffer.clone(),
            revision,
            choice,
        }))
}

/// Run in the chooser's turn so an entry observed after the warning is never approved instead.
pub(crate) async fn save_copy_with_confirmation(
    buffer: &Entity<Buffer>,
    path: PathBuf,
    cx: &mut gpui::AsyncWindowContext,
) -> anyhow::Result<()> {
    let approved = FileBinding::destination(&path);
    let (documents, target_revision) = cx.update(|_, cx| {
        let revision = approved
            .as_ref()
            .ok()
            .and_then(|binding| panel_revision(binding, cx));
        (global(cx), revision)
    })?;
    let documents =
        documents.ok_or_else(|| anyhow::anyhow!("{}", Refusal::Unclaimed(path.clone())))?;
    if let Some(other) = documents.open_elsewhere(buffer.entity_id(), &path) {
        warn_open_destination(other, cx).await;
        return Ok(());
    }
    let (revision, warn) = cx
        .update(|_, cx| {
            if let Some(reason) = documents
                .lock()
                .documents
                .get(&buffer.entity_id())
                .and_then(|document| document.read_only.clone())
            {
                return Err(Refusal::ReadOnly(path.clone(), reason));
            }
            let revision = documents
                .save_revision(buffer, cx)
                .ok_or_else(|| Refusal::Unclaimed(path.clone()))?;
            Ok((
                revision,
                crate::tessera_defaults::WARN_ON_LOSSY_SAVE.get(cx),
            ))
        })?
        .map_err(|refusal| anyhow::anyhow!("{refusal}"))?;
    let mut format = revision.format.clone();
    if warn && let Some(message) = revision.lossy_message(&format) {
        match prompt_lossy_save(&message, cx).await? {
            None => return Ok(()),
            Some(LossyChoice::Utf8) => {
                format.mode = UniMode::Utf8NoBom;
                format.code_page = None;
            }
            Some(LossyChoice::SaveAnyway) => {}
        }
        if !cx.update(|_, cx| documents.revision_is_current(buffer, &revision, cx))? {
            return Ok(());
        }
    }
    let bytes = encode_for_save(&revision.snapshot.text(), &format, &path)
        .map_err(|refusal| anyhow::anyhow!("{refusal}"))?;
    let copy = Copy {
        buffer: buffer.entity_id(),
        bytes,
        approved,
        revision: target_revision,
    };
    cx.update(|_, cx| {
        crate::commands::file::remember_folder(&path, cx);
        crate::fs::save_prepared_copy(path, copy, cx)
    })?
    .await
}

/// The status bar's document items: the read-only reason, the encoding and the EOL, in
/// Notepad++'s order (EOL, then encoding).
pub fn add_status_item(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let item = cx.new(|_| DocumentStatus::default());
    workspace.status_bar().update(cx, |status_bar, cx| {
        status_bar.add_right_item(item, window, cx);
    });
}

#[derive(Default)]
pub struct DocumentStatus {
    buffer: Option<Entity<Buffer>>,
    _observe: Vec<Subscription>,
}

impl DocumentStatus {
    fn status(&self, cx: &App) -> Option<Status> {
        let buffer = self.buffer.as_ref()?;
        cx.try_global::<GlobalDocuments>()?
            .0
            .status(buffer.entity_id())
    }

    /// The texts shown, in order.
    pub fn labels(&self, cx: &App) -> Vec<String> {
        let Some(status) = self.status(cx) else {
            return Vec::new();
        };
        let mut labels = Vec::new();
        // MAC-CHROME-3: `Read-Only` when it applies: Edit › Read-Only, a file Tessera may not
        // write (`buffer_store.rs:702-707`), or ENC-EX-7, which also says why.
        let editable = self
            .buffer
            .as_ref()
            .is_some_and(|buffer| buffer.read(cx).capability() == Capability::ReadWrite);
        match status.read_only {
            Some(reason) => labels.push(format!("Read-Only: {reason}")),
            None if !editable => labels.push("Read-Only".to_string()),
            None => {}
        }
        labels.extend(status.eol.map(str::to_string));
        labels.extend(status.encoding);
        labels
    }
}

impl Render for DocumentStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex().gap_3().children(
            self.labels(cx)
                .into_iter()
                .map(|label| Label::new(label).size(LabelSize::Small)),
        )
    }
}

impl StatusItemView for DocumentStatus {
    fn set_active_pane_item(
        &mut self,
        active_pane_item: Option<&dyn ItemHandle>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._observe.clear();
        self.buffer = active_pane_item
            .and_then(|item| item.act_as::<Editor>(cx))
            .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton());
        if let Some(buffer) = &self.buffer {
            // A reload or a capability change re-reads the registry.
            self._observe
                .push(cx.subscribe(buffer, |_, _, _: &BufferEvent, cx| cx.notify()));
            self._observe
                .push(cx.observe(buffer, |_, _, cx| cx.notify()));
        }
        cx.notify();
    }

    fn hide_setting(&self, _: &App) -> Option<workspace::HideStatusItem> {
        // Notepad++'s status bar always shows these.
        None
    }
}

#[cfg(test)]
#[path = "interleave_tests.rs"]
mod interleave_tests;

#[cfg(test)]
#[path = "one_rule_checker.rs"]
mod one_rule_checker;

#[cfg(test)]
mod tests {
    use super::*;

    /// Finding 3 (Codex review of e49ba0b, P2): a Save As into folders not made yet makes them
    /// under the folder the panel saw, however Zed spells the path, and refuses a name someone
    /// else took, a link included.
    #[test]
    fn unmade_folders_are_made_new_under_the_approved_folder() {
        let folder = tempfile::tempdir().expect("folder");
        let real = folder.path().canonicalize().expect("canonical");
        // Another spelling of the folder: a link to it.
        let spelled = real.join("alias");
        std::os::unix::fs::symlink(&real, &spelled).expect("an alias");
        let unmade = Unmade::of(&spelled.join("new/deeper/q.txt")).expect("folders to make");
        let made = unmade
            .make(&real.join("new/deeper/q.txt"))
            .expect("made under the approved folder");
        let FileBinding::Absent {
            folder: Some(identity),
            ..
        } = made
        else {
            panic!("bound to no file in a folder: {made:?}");
        };
        let deeper = std::fs::metadata(real.join("new/deeper")).expect("made");
        assert_eq!(identity, NodeIdentity::of_metadata(&deeper));
        assert!(matches!(
            unmade.make(&real.join("new/deeper/q.txt")),
            Err(SaveError::FileChangedOnDisk { .. })
        ));
        let linked = Unmade::of(&real.join("link/q.txt")).expect("a folder to make");
        std::fs::create_dir(real.join("other")).expect("other");
        std::os::unix::fs::symlink("other", real.join("link")).expect("a link");
        assert!(matches!(
            linked.make(&real.join("link/q.txt")),
            Err(SaveError::FileChangedOnDisk { .. })
        ));
        assert_eq!(
            std::fs::read_dir(real.join("other"))
                .expect("other")
                .count(),
            0
        );
    }

    /// Codex review of 79041cd, P2: another program swaps a folder of its own in for one a Save As
    /// just made. The write is approved for the folder made, by the descriptor that made it, never
    /// for what the path names afterwards, so nothing lands in the substitute.
    #[test]
    fn unmade_folders_are_approved_by_what_made_them() {
        let folder = tempfile::tempdir().expect("folder");
        let real = folder.path().canonicalize().expect("canonical");
        let path = real.join("new/q.txt");
        let unmade = Unmade::of(&path).expect("a folder to make");
        AFTER_MAKE.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(|made: &Path| {
                std::fs::rename(made, made.with_extension("aside")).expect("moved aside");
                std::fs::create_dir(made).expect("a substitute");
            }))
        });
        let made = unmade.make(&path);
        AFTER_MAKE.with(|slot| slot.borrow_mut().take());
        if let Ok(made) = made {
            let written = safe_save::write_atomically(&path, b"x", &made);
            let substitute = std::fs::read_dir(real.join("new"))
                .expect("substitute")
                .count();
            assert_eq!(
                substitute, 0,
                "nothing lands in the substitute: {written:?}"
            );
        }
    }

    /// Finding 4 (Codex review of e49ba0b, P2): a read a load may still adopt is never evicted.
    /// Past the cap a new load's read is refused with a clear error; a search's read is not kept;
    /// an ended load frees its reads.
    #[test]
    fn reads_waiting_for_a_load_are_kept_and_capped() {
        let documents = Arc::new(Documents::default());
        let folder = std::env::temp_dir();
        let path = |i: usize| folder.join(format!("load-{i}.txt"));
        let loads: Vec<Loading> = (0..=PENDING_READS)
            .map(|i| documents.loading(&path(i)))
            .collect();
        for i in 0..PENDING_READS {
            documents
                .open(&path(i), b"text\n", FileBinding::Unknown)
                .expect("a read under the cap");
        }
        let searched = folder.join("searched.txt");
        documents
            .open(&searched, b"text\n", FileBinding::Unknown)
            .expect("a search read");
        assert_eq!(
            documents.lock().reads.len(),
            PENDING_READS,
            "the search read is not kept"
        );
        let refused = documents
            .open(&path(PENDING_READS), b"text\n", FileBinding::Unknown)
            .expect_err("a load's read past the cap");
        assert!(
            refused.to_string().contains("too many files at once"),
            "{refused}"
        );
        assert!(
            documents
                .lock()
                .reads
                .iter()
                .any(|read| read.path == path(0)),
            "the oldest waiting read is kept"
        );
        let mut loads = loads.into_iter();
        drop(loads.next());
        assert!(
            !documents
                .lock()
                .reads
                .iter()
                .any(|read| read.path == path(0)),
            "an ended load's read is dropped"
        );
        documents
            .open(&path(PENDING_READS), b"text\n", FileBinding::Unknown)
            .expect("room once a load ended");
    }

    #[test]
    fn every_code_page_names_its_character_sets_item() {
        let mut seen = Vec::new();
        for page in CodePage::all() {
            let format = Format {
                mode: UniMode::Utf8NoBom,
                code_page: Some(page),
                eol: None,
                exceptions: Vec::new(),
            };
            let name = encoding_name(&format);
            let item = npp_core::menu::commands()
                .into_iter()
                .find(|(path, label, _)| *label == name && path.contains(&"Character sets"));
            assert!(item.is_some(), "{} names {name:?}", page.number());
            seen.push(name);
        }
        assert_eq!(seen.len(), 46);
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 46, "each page has its own item");
        let cp = |number| Format {
            mode: UniMode::Utf8NoBom,
            code_page: Some(CodePage::new(number).expect("page")),
            eol: None,
            exceptions: Vec::new(),
        };
        assert_eq!(encoding_name(&cp(1252)), "Windows-1252");
    }

    #[test]
    fn unicode_modes_and_eols_have_notepad_plus_plus_names() {
        let mode = |mode| Format {
            mode,
            code_page: None,
            eol: None,
            exceptions: Vec::new(),
        };
        assert_eq!(encoding_name(&mode(UniMode::Utf8NoBom)), "UTF-8");
        assert_eq!(encoding_name(&mode(UniMode::Utf8)), "UTF-8-BOM");
        assert_eq!(encoding_name(&mode(UniMode::Utf16Le)), "UTF-16 LE BOM");
        assert_eq!(
            encoding_name(&mode(UniMode::Utf16LeNoBom)),
            "UTF-16 Little Endian"
        );
        assert_eq!(eol_name(Eol::Windows), "Windows (CR LF)");
        assert_eq!(eol_name(Eol::Unix), "Unix (LF)");
        assert_eq!(eol_name(Eol::Mac), "Macintosh (CR)");
    }

    use std::time::Duration;

    use gpui::{TestAppContext, WindowHandle};
    use project::Project;
    use workspace::{AppState, MultiWorkspace};

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!(
            "{}/../npp_core/tests/fixtures/e2/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    /// A window on Tessera's own file system (`TesseraFs` over `RealFs`) and its project.
    pub(super) async fn window(
        cx: &mut TestAppContext,
    ) -> (Arc<AppState>, WindowHandle<MultiWorkspace>, Entity<Project>) {
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state.clone(), cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let project = window
            .read_with(cx, |multi, cx| multi.workspace().read(cx).project().clone())
            .expect("window");
        (app_state, window, project)
    }

    pub(super) async fn open(
        project: &Entity<Project>,
        path: &Path,
        cx: &mut TestAppContext,
    ) -> Entity<Buffer> {
        project
            .update(cx, |project, cx| project.open_local_buffer(path, cx))
            .await
            .expect("opened")
    }

    async fn save(project: &Entity<Project>, buffer: &Entity<Buffer>, cx: &mut TestAppContext) {
        project
            .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
            .await
            .expect("saved");
    }

    fn edit(buffer: &Entity<Buffer>, at: usize, text: &str, cx: &mut TestAppContext) {
        buffer.update(cx, |buffer, cx| buffer.edit([(at..at, text)], None, cx));
    }

    fn remove(buffer: &Entity<Buffer>, at: usize, len: usize, cx: &mut TestAppContext) {
        buffer.update(cx, |buffer, cx| buffer.edit([(at..at + len, "")], None, cx));
    }

    /// The reload Zed starts when the file changed under a clean buffer (`buffer.rs:1809`,
    /// `project.rs:4130-4133`), and a count of the reloads that end.
    fn watcher_reload(buffer: &Entity<Buffer>, cx: &mut TestAppContext) -> Arc<Mutex<usize>> {
        let reloads = Arc::new(Mutex::new(0));
        let counted = reloads.clone();
        cx.update(|cx| {
            cx.subscribe(buffer, move |_, event: &BufferEvent, _| {
                if matches!(event, BufferEvent::Reloaded) {
                    *counted.lock().expect("count") += 1;
                }
            })
            .detach()
        });
        buffer.update(cx, |_, cx| cx.emit(BufferEvent::ReloadNeeded));
        reloads
    }

    pub(super) fn registry(cx: &mut TestAppContext) -> Arc<Documents> {
        cx.update(|cx| cx.global::<GlobalDocuments>().0.clone())
    }

    /// A temporary copy of `bytes` named `name`, in a canonical folder (macOS's `/var` is a link).
    fn copy(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().canonicalize().expect("canonical").join(name);
        std::fs::write(&path, bytes).expect("write");
        (folder, path)
    }

    #[track_caller]
    pub(super) fn run_until(
        cx: &mut TestAppContext,
        mut done: impl FnMut(&mut TestAppContext) -> bool,
    ) {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("condition never held");
    }

    /// Every E2 fixture opens through Zed's real loader and saves byte-exact, unedited and after an
    /// edit away from any break is reversed.
    #[gpui::test]
    async fn e2_fixtures_byte_exact_through_project(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        let folder = format!(
            "{}/../npp_core/tests/fixtures/e2",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut names: Vec<String> = std::fs::read_dir(&folder)
            .expect("the E2 fixtures")
            .map(|entry| {
                entry
                    .expect("a fixture")
                    .file_name()
                    .into_string()
                    .expect("name")
            })
            .collect();
        names.sort();
        assert_eq!(names.len(), 16);
        for name in &names {
            let bytes = fixture(name);
            let (_folder, path) = copy(name, &bytes);
            let buffer = open(&project, &path, cx).await;
            buffer.read_with(cx, |buffer, _| {
                assert!(!buffer.text().contains('\r'), "{name}");
                assert_eq!(buffer.capability(), Capability::ReadWrite, "{name}");
            });
            save(&project, &buffer, cx).await;
            assert_eq!(
                std::fs::read(&path).expect("read"),
                bytes,
                "{name} unedited"
            );
            edit(&buffer, 0, "X", cx);
            remove(&buffer, 0, 1, cx);
            save(&project, &buffer, cx).await;
            assert_eq!(std::fs::read(&path).expect("read"), bytes, "{name} after X");
        }
    }

    /// ENC-EOL-1: an edit keeps every other line's ending, and a new break takes the EOL mode.
    #[gpui::test]
    async fn mixed_file_keeps_untouched_endings_after_edit(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        let cases: [(&str, &[u8]); 2] = [
            // "a\nb\nc\n": CR LF first, so Windows, with LF after b.
            ("03-mixed-crlf-first.txt", b"aZ\r\nb\nd\r\nc\r\n"),
            // LF first, so Unix, with CR LF after b.
            ("04-mixed-lf-first.txt", b"aZ\nb\r\nd\nc\n"),
        ];
        for (name, expected) in cases {
            let (_folder, path) = copy(name, &fixture(name));
            let buffer = open(&project, &path, cx).await;
            edit(&buffer, 1, "Z", cx);
            edit(&buffer, 5, "d\n", cx);
            assert_eq!(buffer.read_with(cx, |b, _| b.text()), "aZ\nb\nd\nc\n");
            save(&project, &buffer, cx).await;
            assert_eq!(std::fs::read(&path).expect("read"), expected, "{name}");
            // Deleting the exception's break and undoing it brings its ending back.
            remove(&buffer, 4, 1, cx);
            buffer.update(cx, |buffer, cx| buffer.undo(cx));
            save(&project, &buffer, cx).await;
            assert_eq!(std::fs::read(&path).expect("read"), expected, "{name} undo");
        }
    }

    /// A save writes the text and format it took when it started (`buffer_store.rs:402-406`,
    /// ADR 0018), however far the buffer moves on before the bytes land.
    #[gpui::test]
    async fn save_racing_an_edit_writes_the_text_it_took(cx: &mut TestAppContext) {
        let (app_state, _window, project) = window(cx).await;
        let (_folder, path) = copy("mixed.txt", &fixture("03-mixed-crlf-first.txt"));
        let buffer = open(&project, &path, cx).await;
        edit(&buffer, 0, "X", cx);
        let saving = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        edit(&buffer, 0, "Y", cx);
        saving.await.expect("saved");
        assert_eq!(std::fs::read(&path).expect("read"), b"Xa\r\nb\nc\r\n");

        // More edits than a buffer's snapshots ever kept, while the write waits.
        let door = crate::fs::gate::hold(&path);
        let saving = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        run_until(cx, |_| door.reached() >= 1);
        for _ in 0..SNAPSHOTS {
            edit(&buffer, 0, "Z", cx);
        }
        door.open();
        saving.await.expect("saved");
        assert_eq!(std::fs::read(&path).expect("read"), b"YXa\r\nb\nc\r\n");
        assert!(
            buffer.read_with(cx, |b, _| b.is_dirty()),
            "the Zs are not on disk"
        );

        // A write through `Fs` to an open document's path would drop its format.
        let refused = app_state
            .fs
            .write(&path, &[BOM, b"other\n"].concat())
            .await
            .expect_err("refused");
        assert!(format!("{refused:#}").contains("mixed.txt"), "{refused:#}");
        // A second raw write is refused the same way.
        app_state
            .fs
            .write(&path, b"plain")
            .await
            .expect_err("refused");
        assert_eq!(std::fs::read(&path).expect("read"), b"YXa\r\nb\nc\r\n");
    }

    /// ENC-LOAD-3: with `DetectEncoding` `no`, uchardet does not run (`Buffer.cpp:2258-2262`):
    /// the Shift-JIS file that `yes` reads as 932 gets no code page.
    #[gpui::test]
    async fn detect_encoding_no_skips_uchardet(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            assert!(preferences.change("DetectEncoding", None, "no"));
        });
        let (_folder, path) = copy("sjis.txt", &fixture("12-shift-jis.txt"));
        let buffer = open(&project, &path, cx).await;
        let documents = registry(cx);
        let page = documents
            .format(buffer.entity_id())
            .and_then(|format| format.code_page);
        assert_ne!(page.map(CodePage::number), Some(932), "{page:?}");
    }

    /// ENC-RELOAD-1: a reload starts from the document's code page; it does not detect again.
    #[gpui::test]
    async fn reload_keeps_code_page(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        let (_folder, path) = copy("sjis.txt", &fixture("12-shift-jis.txt"));
        let buffer = open(&project, &path, cx).await;
        let documents = registry(cx);
        let id = buffer.entity_id();
        let code_page = |documents: &Documents| {
            documents
                .format(id)
                .and_then(|format| format.code_page)
                .map(CodePage::number)
        };
        assert_eq!(code_page(&documents), Some(932));
        // "é\n" in UTF-8, which a fresh load would detect; in 932 it is two half-width katakana.
        std::fs::write(&path, b"\xC3\xA9\n").expect("rewrite");
        let reload = buffer.update(cx, |buffer, cx| buffer.reload(cx));
        run_until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text() == "\u{FF83}\u{FF69}\n")
        });
        drop(reload);
        assert_eq!(code_page(&documents), Some(932));
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), b"\xC3\xA9\n");
    }

    /// LANG-HEAD-1: a new document's language is sniffed from the file's raw first block, before
    /// decoding (`Buffer.cpp:2239`, `:2275-2279`): a UTF-16 file's `<?xml` matches no prefix.
    #[gpui::test]
    async fn open_sniffs_the_raw_first_block(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        let documents = registry(cx);
        let utf16: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("<?xml?>\n".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        for (bytes, lang) in [
            (b"<?xml?>\n".to_vec(), LangType::Xml),
            (utf16, LangType::Text),
        ] {
            let (_folder, path) = copy("data.txt", &bytes);
            let buffer = open(&project, &path, cx).await;
            assert_eq!(documents.language(buffer.entity_id()), Some(lang));
        }
    }

    /// A reload keeps the document's language (`Buffer.cpp:1088-1141`: `reloadBuffer` hands
    /// the buffer's language to `loadFileData`, `:1097`, and never sets it). A new document is
    /// Normal Text, and a buffer that is no document has none.
    #[gpui::test]
    async fn reload_keeps_language(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        let (_folder, path) = copy("page.txt", b"first words\n");
        let buffer = open(&project, &path, cx).await;
        let documents = registry(cx);
        let id = buffer.entity_id();
        assert_eq!(documents.language(id), Some(LangType::Text));
        assert!(documents.set_language(id, LangType::Php, ""));
        std::fs::write(&path, b"plain\n").expect("rewrite");
        let reload = buffer.update(cx, |buffer, cx| buffer.reload(cx));
        run_until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text() == "plain\n")
        });
        drop(reload);
        assert_eq!(documents.language(id), Some(LangType::Php));
        assert_eq!(documents.picked(id), Some(false), "opened, not picked");
        assert!(documents.set_picked(id, true));
        std::fs::write(&path, b"again\n").expect("rewrite");
        let reload = buffer.update(cx, |buffer, cx| buffer.reload(cx));
        run_until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text() == "again\n")
        });
        drop(reload);
        assert_eq!(documents.picked(id), Some(true), "a reload keeps the pick");

        let untitled = project.update(cx, |project, cx| {
            project.create_local_buffer("", None, false, cx)
        });
        assert_eq!(
            documents.language(untitled.entity_id()),
            Some(LangType::Text)
        );
        let loose = cx.new(|cx| Buffer::local("x", cx));
        assert_eq!(documents.language(loose.entity_id()), None);
        assert!(!documents.set_language(loose.entity_id(), LangType::Php, ""));
    }

    /// Notepad++ never reloads its own save. When Zed does, the bytes Tessera wrote keep the format
    /// that wrote them: a file whose first break is now an exception keeps its EOL mode.
    #[gpui::test]
    async fn reload_of_its_own_save_keeps_the_format(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        let (_folder, path) = copy("mixed.txt", &fixture("03-mixed-crlf-first.txt"));
        let buffer = open(&project, &path, cx).await;
        remove(&buffer, 1, 1, cx);
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), b"ab\nc\r\n");
        let reloads = watcher_reload(&buffer, cx);
        run_until(cx, |_| *reloads.lock().expect("count") > 0);
        edit(&buffer, 0, "\n", cx);
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), b"\r\nab\nc\r\n");
    }

    /// R1 (`docs/formal/FINDINGS-save.md`, variant a): Zed starts the reload of Tessera's own
    /// save in a task (`project.rs`, `ReloadNeeded`), and `reload()` takes the version it guards
    /// only when that task runs. A key typed in between is kept: the buffer is dirty by then, so
    /// the reload is left to VIEW-EXT-1.
    #[gpui::test]
    async fn a_key_typed_before_the_watcher_reload_starts_is_kept(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        let (_folder, path) = copy("a.txt", b"one\n");
        let buffer = open(&project, &path, cx).await;
        edit(&buffer, 0, "x", cx);
        save(&project, &buffer, cx).await;
        let _reloads = watcher_reload(&buffer, cx);
        edit(&buffer, 0, "k", cx);
        run_until(cx, |cx| {
            !buffer.read_with(cx, |buffer, _| buffer.is_reloading())
        });
        cx.run_until_parked();
        buffer.read_with(cx, |buffer, _| {
            assert_eq!(buffer.text(), "kxone\n", "the key survives");
            assert!(buffer.has_unsaved_edits());
        });
        assert_eq!(std::fs::read(&path).expect("read"), b"xone\n");
    }

    /// A write through `Fs` is no document's save (ADR 0018): at a path no document has open it is
    /// written as it is, through the bound writer; at an open document's path it is refused and
    /// the file kept, never written raw over the document's format.
    #[gpui::test]
    async fn fs_writes_raw_only_where_no_document_is_open(cx: &mut TestAppContext) {
        let (app_state, _window, project) = window(cx).await;
        let (_folder, path) = copy("a.txt", b"theirs\r\n");
        let raw = [BOM, b"mine\n"].concat();
        app_state.fs.write(&path, &raw).await.expect("written");
        assert_eq!(std::fs::read(&path).expect("read"), raw);
        let _document = open(&project, &path, cx).await;
        let refused = app_state
            .fs
            .write(&path, b"plain")
            .await
            .expect_err("refused");
        assert!(
            format!("{refused:#}").contains("without its encoding"),
            "{refused:#}"
        );
        assert_eq!(std::fs::read(&path).expect("read"), raw);
    }

    /// Codex m1g P1: a raw `Fs` write that passed while no document had the file, then waited,
    /// is refused once a document opens it: ownership is checked again under the door's lock.
    #[gpui::test]
    async fn held_raw_write_is_refused_once_the_file_opens(cx: &mut TestAppContext) {
        let (app_state, _window, project) = window(cx).await;
        let (_folder, path) = copy("p.txt", b"theirs\r\n");
        let door = crate::fs::gate::hold_writes(&path);
        let fs = app_state.fs.clone();
        let target = path.clone();
        let raw = cx.background_spawn(async move { fs.write(&target, b"plain").await });
        run_until(cx, |_| door.reached() >= 1);
        let _document = open(&project, &path, cx).await;
        door.open();
        let refused = raw.await.expect_err("refused");
        assert!(
            format!("{refused:#}").contains("without its encoding"),
            "{refused:#}"
        );
        assert_eq!(std::fs::read(&path).expect("read"), b"theirs\r\n");
    }

    /// Codex m1g P2: `Fs::create_file` with `overwrite` empties a file, so on an open document's
    /// file it is refused; elsewhere it goes through safe_save, and the other options keep Zed's
    /// meaning (`fs/src/fs.rs:771-784`).
    #[gpui::test]
    async fn create_file_never_empties_an_open_document(cx: &mut TestAppContext) {
        let (app_state, _window, project) = window(cx).await;
        let (folder, path) = copy("p.txt", b"theirs\r\n");
        let _document = open(&project, &path, cx).await;
        let overwrite = fs::CreateOptions {
            overwrite: true,
            ignore_if_exists: false,
        };
        let refused = app_state
            .fs
            .create_file(&path, overwrite)
            .await
            .expect_err("refused");
        assert!(
            format!("{refused:#}").contains("without its encoding"),
            "{refused:#}"
        );
        assert_eq!(std::fs::read(&path).expect("read"), b"theirs\r\n");

        let other = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("other.txt");
        std::fs::write(&other, b"kept").expect("write");
        let keep = fs::CreateOptions {
            overwrite: false,
            ignore_if_exists: true,
        };
        app_state
            .fs
            .create_file(&other, keep)
            .await
            .expect("ignored");
        assert_eq!(std::fs::read(&other).expect("read"), b"kept");
        let fresh = fs::CreateOptions {
            overwrite: false,
            ignore_if_exists: false,
        };
        app_state
            .fs
            .create_file(&other, fresh)
            .await
            .expect_err("it exists");
        app_state
            .fs
            .create_file(&other, overwrite)
            .await
            .expect("emptied");
        assert_eq!(std::fs::read(&other).expect("read"), b"");
        let new = other.with_file_name("new.txt");
        app_state
            .fs
            .create_file(&new, fresh)
            .await
            .expect("created");
        assert_eq!(std::fs::read(&new).expect("read"), b"");
    }

    /// Codex m1h P1: an archive unpacks while its reader waits on input, so no check made before
    /// it holds for its entries. Only Zed's extension and dev-container downloads unpack archives
    /// (`since_v0_1_0.rs:574`, `since_v0_8_0.rs:1134`, `oci.rs:138`), and Tessera stays off the
    /// network, so every unpack is refused, even into an empty folder.
    #[gpui::test]
    async fn archives_are_never_unpacked(cx: &mut TestAppContext) {
        let (app_state, _window, _project) = window(cx).await;
        let folder = tempfile::tempdir().expect("temporary folder");
        let content: &[u8] = &[0; 1024];
        let refused = app_state
            .fs
            .extract_tar_file(
                folder.path(),
                async_tar::Archive::new(std::pin::pin!(content)),
            )
            .await
            .expect_err("refused");
        assert!(format!("{refused:#}").contains("archives"), "{refused:#}");
        assert_eq!(std::fs::read_dir(folder.path()).expect("list").count(), 0);
    }

    /// Codex m1h P1: a hard link is the open file under another name. A copy onto it would
    /// truncate the open document's inode, so it is refused; files compare by inode, not path.
    #[gpui::test]
    async fn copy_onto_a_hard_link_of_an_open_file_is_refused(cx: &mut TestAppContext) {
        let (app_state, _window, project) = window(cx).await;
        let (folder, path) = copy("p.txt", b"theirs\r\n");
        let _document = open(&project, &path, cx).await;
        let dir = folder.path().canonicalize().expect("canonical");
        let link = dir.join("h.txt");
        std::fs::hard_link(&path, &link).expect("hard link");
        let other = dir.join("other.txt");
        std::fs::write(&other, b"o").expect("write");
        let refused = app_state
            .fs
            .copy_file(
                &other,
                &link,
                fs::CopyOptions {
                    overwrite: true,
                    ignore_if_exists: false,
                },
            )
            .await
            .expect_err("refused");
        assert!(format!("{refused:#}").contains("p.txt"), "{refused:#}");
        cx.run_until_parked();
        assert_eq!(std::fs::read(&path).expect("read"), b"theirs\r\n");
    }

    /// Codex m1h P2: `Foo.txt` is open and deleted on disk. On a volume that ignores case,
    /// `foo.txt` is its name too, so a raw write there is refused.
    #[gpui::test]
    async fn raw_write_to_another_case_of_a_deleted_open_file_is_refused(cx: &mut TestAppContext) {
        let (app_state, _window, project) = window(cx).await;
        let (folder, path) = copy("Foo.txt", b"foo\n");
        let dir = folder.path().canonicalize().expect("canonical");
        if std::fs::metadata(dir.join("FOO.TXT")).is_err() {
            eprintln!("this volume tells case apart: nothing to alias");
            return;
        }
        let _document = open(&project, &path, cx).await;
        std::fs::remove_file(&path).expect("deleted on disk");
        let alias = dir.join("foo.txt");
        let refused = app_state
            .fs
            .atomic_write(alias.clone(), "raw".into())
            .await
            .expect_err("refused");
        assert!(
            format!("{refused:#}").contains("without its encoding"),
            "{refused:#}"
        );
        assert!(std::fs::metadata(&alias).is_err(), "nothing was written");
    }

    /// Every other `Fs` call that writes, moves or removes files leaves an open document's file
    /// as it is: content goes through the door (refused there), and a rename, removal or trash
    /// that would touch it, or a folder holding it, is refused. Other files behave as in Zed.
    #[gpui::test]
    async fn fs_calls_never_touch_an_open_document(cx: &mut TestAppContext) {
        let (app_state, _window, project) = window(cx).await;
        let (folder, path) = copy("p.txt", b"theirs\r\n");
        let _document = open(&project, &path, cx).await;
        let dir = folder.path().canonicalize().expect("canonical");
        let fs = app_state.fs.clone();
        let kept = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            assert_eq!(std::fs::read(&path).expect("read"), b"theirs\r\n");
        };
        let in_use = |result: anyhow::Result<()>| {
            let refused = result.expect_err("refused");
            assert!(format!("{refused:#}").contains("p.txt"), "{refused:#}");
        };

        let content: &[u8] = b"plain";
        in_use(fs.create_file_with(&path, std::pin::pin!(content)).await);
        kept(cx);
        let other = dir.join("other.txt");
        std::fs::write(&other, b"o").expect("write");
        let move_over = fs::RenameOptions {
            overwrite: true,
            ..Default::default()
        };
        in_use(fs.rename(&other, &path, move_over).await);
        kept(cx);
        in_use(fs.rename(&path, &dir.join("moved.txt"), move_over).await);
        kept(cx);
        in_use(
            fs.copy_file(
                &other,
                &path,
                fs::CopyOptions {
                    overwrite: true,
                    ignore_if_exists: false,
                },
            )
            .await,
        );
        kept(cx);
        in_use(fs.atomic_write(path.clone(), "plain".into()).await);
        kept(cx);
        in_use(fs.remove_file(&path, Default::default()).await);
        kept(cx);
        let tree = fs::RemoveOptions {
            recursive: true,
            ignore_if_not_exists: false,
        };
        in_use(fs.remove_dir(&dir, tree).await);
        kept(cx);
        in_use(fs.trash(&path, Default::default()).await.map(|_| ()));
        kept(cx);
        in_use(
            fs.rename(&dir, &dir.with_extension("moved"), move_over)
                .await,
        );
        kept(cx);
        in_use(fs.trash(&dir, tree).await.map(|_| ()));
        kept(cx);
        // The shared raw boundary also protects a folder holding an open document.
        in_use(fs.create_dir(&dir).await);
        kept(cx);

        // Files no document has open still behave as in Zed.
        let content: &[u8] = b"made";
        let made = dir.join("made.txt");
        fs.create_file_with(&made, std::pin::pin!(content))
            .await
            .expect("created");
        assert_eq!(std::fs::read(&made).expect("read"), b"made");
        fs.rename(&made, &dir.join("renamed.txt"), Default::default())
            .await
            .expect("renamed");
        assert_eq!(
            std::fs::read(dir.join("renamed.txt")).expect("read"),
            b"made"
        );
        fs.remove_file(&dir.join("renamed.txt"), Default::default())
            .await
            .expect("removed");
        assert!(!dir.join("renamed.txt").exists());
    }

    /// A raw `Fs` write is refused on an open document's file under any spelling, compared as
    /// safe_save resolves it: a link to the file, or, once the file is gone, a link to its folder
    /// plus its name.
    #[gpui::test]
    async fn fs_write_through_a_link_to_an_open_file_is_refused(cx: &mut TestAppContext) {
        let (app_state, _window, project) = window(cx).await;
        let (folder, path) = copy("p.txt", b"theirs\r\n");
        let _document = open(&project, &path, cx).await;
        let links = tempfile::tempdir().expect("temporary folder");
        let to_file = links.path().join("to-p.txt");
        std::os::unix::fs::symlink(&path, &to_file).expect("symlink");
        let refused = app_state
            .fs
            .write(&to_file, b"plain")
            .await
            .expect_err("refused");
        assert!(
            format!("{refused:#}").contains("without its encoding"),
            "{refused:#}"
        );
        assert_eq!(std::fs::read(&path).expect("read"), b"theirs\r\n");

        // The file deleted under its open tab: the folder's link and the name still name it.
        std::fs::remove_file(&path).expect("remove");
        let to_folder = links.path().join("to-folder");
        std::os::unix::fs::symlink(folder.path(), &to_folder).expect("symlink");
        let refused = app_state
            .fs
            .write(&to_folder.join("p.txt"), b"plain")
            .await
            .expect_err("refused");
        assert!(
            format!("{refused:#}").contains("without its encoding"),
            "{refused:#}"
        );
        assert!(!path.exists(), "nothing was written");
    }

    /// A path through a symlinked folder (as Finder can hand one) opens, edits and saves in its
    /// format: the read door and the buffer's file name the same path.
    #[gpui::test]
    async fn symlinked_path_saves_in_its_format(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        let (folder, real) = copy("crlf.txt", &fixture("02-crlf.txt"));
        let link = folder.path().join("link");
        std::os::unix::fs::symlink(real.parent().expect("folder"), &link).expect("symlink");
        let buffer = open(&project, &link.join("crlf.txt"), cx).await;
        edit(&buffer, 0, "X", cx);
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&real).expect("read"), b"Xa\r\nb\r\n");
    }

    /// Plan, red-team 2: seeded random inserts, deletes and saves on a mixed file match a pure
    /// model of Notepad++'s per-line endings.
    #[gpui::test]
    async fn random_edits_and_saves_match_a_model(cx: &mut TestAppContext) {
        #[derive(Clone, Copy, PartialEq)]
        enum Unit {
            Char(u8),
            Break(&'static [u8]),
        }
        let (_, _window, project) = window(cx).await;
        for seed in 1..=2u64 {
            let bytes = fixture("03-mixed-crlf-first.txt");
            let (_folder, path) = copy("mixed.txt", &bytes);
            let buffer = open(&project, &path, cx).await;
            // a CR LF b LF c CR LF; the EOL mode is Windows.
            let mut model = vec![
                Unit::Char(b'a'),
                Unit::Break(b"\r\n"),
                Unit::Char(b'b'),
                Unit::Break(b"\n"),
                Unit::Char(b'c'),
                Unit::Break(b"\r\n"),
            ];
            let mut state = seed;
            let mut next = move |bound: usize| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                usize::try_from(state >> 33).expect("fits") % bound.max(1)
            };
            for step in 0..80 {
                let text = buffer.read_with(cx, |buffer, _| buffer.text());
                assert_eq!(text.len(), model.len(), "seed {seed} step {step}: {text:?}");
                match next(4) {
                    0 | 1 => {
                        let at = next(model.len() + 1);
                        let (unit, text) = if next(3) == 0 {
                            (Unit::Break(b"\r\n"), "\n")
                        } else {
                            (Unit::Char(b'x'), "x")
                        };
                        model.insert(at, unit);
                        edit(&buffer, at, text, cx);
                    }
                    2 if !model.is_empty() => {
                        let at = next(model.len());
                        let len = 1 + next(2.min(model.len() - at));
                        model.drain(at..at + len);
                        remove(&buffer, at, len, cx);
                    }
                    _ => {
                        save(&project, &buffer, cx).await;
                        let expected: Vec<u8> = model
                            .iter()
                            .flat_map(|unit| match unit {
                                Unit::Char(byte) => vec![*byte],
                                Unit::Break(ending) => ending.to_vec(),
                            })
                            .collect();
                        assert_eq!(
                            std::fs::read(&path).expect("read"),
                            expected,
                            "seed {seed} step {step}"
                        );
                        // Zed sometimes reloads a file after Tessera's own save, and its reload
                        // applies the text it read over edits made while the read ran
                        // (`buffer.rs:1694-1745` compares versions only around the diff): let it
                        // settle before typing on.
                        for _ in 0..3 {
                            cx.run_until_parked();
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        cx.run_until_parked();
                    }
                }
            }
        }
    }

    /// `load_bytes` decodes only a path a live document claims (plan, "Read doors").
    #[gpui::test]
    async fn image_bytes_are_not_transcoded(cx: &mut TestAppContext) {
        let (app_state, _window, project) = window(cx).await;
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\xE9".to_vec();
        let (_images, image) = copy("i.png", &png);
        assert_eq!(app_state.fs.load_bytes(&image).await.expect("read"), png);

        let (_folder, path) = copy("crlf.txt", &fixture("02-crlf.txt"));
        let buffer = open(&project, &path, cx).await;
        assert_eq!(
            app_state.fs.load_bytes(&path).await.expect("read"),
            [BOM, b"a\nb\n"].concat(),
            "a claimed path is decoded"
        );
        let id = buffer.entity_id();
        drop(buffer);
        let documents = registry(cx);
        run_until(cx, |_| !registry_has(&documents, id));
        assert_eq!(
            app_state.fs.load_bytes(&path).await.expect("read"),
            fixture("02-crlf.txt"),
            "raw again once the document is gone"
        );
    }

    fn registry_has(documents: &Documents, id: EntityId) -> bool {
        documents.lock().documents.contains_key(&id)
    }

    /// Zed expands LF to CR LF on save when `.editorconfig` asks for it; the bytes stay the
    /// document's.
    #[gpui::test]
    async fn editorconfig_crlf_changes_no_byte(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        let (_folder, path) = copy("lf.txt", &fixture("01-lf.txt"));
        let buffer = open(&project, &path, cx).await;
        // What `.editorconfig`'s `end_of_line = crlf` does on save (`lsp_store.rs:1795-1816`).
        buffer.update(cx, |buffer, cx| {
            buffer.set_line_ending(text::LineEnding::Windows, cx)
        });
        edit(&buffer, 0, "X", cx);
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), b"Xa\nb\n");
    }

    /// v2-16 Control & Case A: neither a normal file without trailing newline nor a modeline
    /// (`-*- require-final-newline: t -*-` or `# vim: set eol:`) adds a trailing newline on save.
    #[gpui::test]
    async fn modeline_does_not_add_final_newline_on_save(cx: &mut TestAppContext) {
        let cases: &[(&str, &[u8], &[u8])] = &[
            ("control.txt", b"abc", b"Xabc"),
            (
                "emacs.txt",
                b"-*- require-final-newline: t -*-\nabc",
                b"X-*- require-final-newline: t -*-\nabc",
            ),
            ("vim.txt", b"# vim: set eol:\nabc", b"X# vim: set eol:\nabc"),
        ];
        for (name, initial, expected) in cases {
            let (_folder, path) = copy(name, initial);
            let (window, _workspace, buffer) = window_with(path.clone(), cx).await;
            edit(&buffer, 0, "X", cx);
            cx.dispatch_action(window.into(), workspace::Save { save_intent: None });
            run_until(cx, |cx| !buffer.read_with(cx, |b, _| b.is_dirty()));
            assert_eq!(
                std::fs::read(&path).expect("read"),
                *expected,
                "{name}: saved bytes changed beyond edit"
            );
        }
    }

    /// v2-16 Case B: an `.editorconfig` in a visible worktree changes no saved byte (no final
    /// newline, no trimming); only its indentation applies, as `honorEditorConfigIndent` needs,
    /// with the width clamped to 256 (audit 0.6.0 ticket 04).
    #[gpui::test]
    async fn editorconfig_does_not_add_final_newline_on_save(cx: &mut TestAppContext) {
        let (_app_state, window, project) = window(cx).await;
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let dir = tempfile::tempdir().expect("temporary folder");
        let root = dir.path().canonicalize().expect("canonical");
        std::fs::write(
            root.join(".editorconfig"),
            b"[*]\ninsert_final_newline = true\ntrim_trailing_whitespace = true\n\
              indent_size = 100000\n",
        )
        .expect("write .editorconfig");
        let file = root.join("a.txt");
        std::fs::write(&file, b"abc  ").expect("write a.txt");

        project
            .update(cx, |project, cx| {
                project.find_or_create_worktree(&root, true, cx)
            })
            .await
            .expect("worktree");
        cx.run_until_parked();

        let open = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_paths(
                        vec![file.clone()],
                        workspace::OpenOptions {
                            visible: Some(workspace::OpenVisible::None),
                            ..Default::default()
                        },
                        None,
                        window,
                        cx,
                    )
                })
            })
            .expect("window");
        open.await;
        let mut editor = None;
        run_until(cx, |cx| {
            editor =
                workspace.read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx));
            editor.is_some()
        });
        let buffer = editor
            .expect("editor")
            .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
            .expect("singleton buffer");

        edit(&buffer, 0, "X", cx);
        cx.dispatch_action(window.into(), workspace::Save { save_intent: None });
        run_until(cx, |cx| !buffer.read_with(cx, |b, _| b.is_dirty()));
        assert_eq!(std::fs::read(&file).expect("read"), b"Xabc  ");
        let tab_size = buffer.read_with(cx, |b, cx| b.snapshot().settings_at(0, cx).tab_size.get());
        assert_eq!(tab_size, 256, ".editorconfig indentation applies, clamped");
    }

    /// ENC-EX-7: bytes Rust text cannot hold, or a decode that would not write them back, open
    /// read-only with the reason in the status bar, and their save is refused.
    #[gpui::test]
    async fn lossy_and_undecodable_files_open_read_only(cx: &mut TestAppContext) {
        let (_, _window, project) = window(cx).await;
        let cases: [(&str, &[u8], &str); 2] = [
            // gb18030 detected as 936, whose table cannot hold these trails.
            (
                "lossy.txt",
                &[0x8A, 0x33, 0xC9, 0x38],
                "would change its bytes",
            ),
            (
                "bad-bom.txt",
                b"\xEF\xBB\xBFa\xFF\n",
                "invalid UTF-8 at byte 4",
            ),
        ];
        for (name, bytes, reason) in cases {
            let (_folder, path) = copy(name, bytes);
            let buffer = open(&project, &path, cx).await;
            assert_eq!(
                buffer.read_with(cx, |b, _| b.capability()),
                Capability::Read,
                "{name}"
            );
            let status = registry(cx).status(buffer.entity_id()).expect("a document");
            assert!(
                status
                    .read_only
                    .as_deref()
                    .is_some_and(|r| r.contains(reason)),
                "{name}: {status:?}"
            );
            // Made editable anyway, edited and saved: still refused.
            buffer.update(cx, |buffer, cx| {
                buffer.set_capability(Capability::ReadWrite, cx);
                buffer.edit([(0..0, "X")], None, cx);
            });
            let refused = project
                .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
                .await
                .expect_err("refused");
            assert!(format!("{refused:#}").contains("read-only"), "{refused:#}");
            assert_eq!(std::fs::read(&path).expect("read"), bytes, "{name}");
        }
    }

    /// A window with `path` open in its one editor, and that editor's buffer.
    pub(super) async fn window_with(
        path: PathBuf,
        cx: &mut TestAppContext,
    ) -> (
        WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Buffer>,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        window_in(app_state, path, cx).await
    }

    /// A new window of the app `app_state` belongs to, showing `path` in its own project.
    pub(super) async fn window_in(
        app_state: Arc<AppState>,
        path: PathBuf,
        cx: &mut TestAppContext,
    ) -> (
        WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Buffer>,
    ) {
        cx.update(|cx| crate::open_in_new_window(vec![path], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut editor = None;
        run_until(cx, |cx| {
            editor =
                workspace.read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx));
            editor.is_some()
        });
        let buffer = editor
            .expect("an editor")
            .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
            .expect("one buffer");
        (window, workspace, buffer)
    }

    /// Sends the Notepad++ menu command `name` as the menu bar does.
    pub(super) fn menu(
        name: &str,
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        cx: &mut TestAppContext,
    ) {
        let (_, _, id) = npp_core::menu::commands()
            .into_iter()
            .find(|(_, _, id)| id.name == name)
            .expect("a menu command");
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    crate::menus::run(workspace, id, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    pub(super) fn eol_label(
        buffer: &Entity<Buffer>,
        cx: &mut TestAppContext,
    ) -> Option<&'static str> {
        registry(cx)
            .status(buffer.entity_id())
            .and_then(|status| status.eol)
    }

    /// Edit > EOL Conversion > Macintosh (CR) converts every break, as an unsaved edit
    /// (`NppCommands.cpp:2974-2992`: `setEolFormat`, then `SCI_CONVERTEOLS`).
    #[gpui::test]
    async fn to_mac_saves_cr_and_dirties(cx: &mut TestAppContext) {
        let (_folder, path) = copy("mixed.txt", &fixture("03-mixed-crlf-first.txt"));
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        menu("IDM_FORMAT_TOMAC", window, &workspace, cx);
        buffer.read_with(cx, |buffer, _| {
            assert!(buffer.is_dirty(), "the conversion is an unsaved edit");
            assert_eq!(buffer.text(), "a\nb\nc\n");
        });
        assert_eq!(eol_label(&buffer, cx), Some("Macintosh (CR)"));
        assert_eq!(
            std::fs::read(&path).expect("read"),
            fixture("03-mixed-crlf-first.txt")
        );
        // A break typed afterwards takes the new EOL too.
        edit(&buffer, 1, "\n", cx);
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), b"a\r\rb\rc\r");
    }

    /// Zed may reload the bytes Tessera just wrote (a late watcher event). Notepad++ never reloads
    /// its own save, so the document keeps everything: undoing a saved conversion still brings
    /// back the old endings and mode, and a mixed file's exception survives (ENC-EX-8).
    #[gpui::test]
    async fn reloading_own_save_keeps_the_document(cx: &mut TestAppContext) {
        let original = fixture("04-mixed-lf-first.txt");
        let (_folder, path) = copy("mixed.txt", &original);
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        menu("IDM_FORMAT_TOMAC", window, &workspace, cx);
        save(&project, &buffer, cx).await;
        let reloads = watcher_reload(&buffer, cx);
        run_until(cx, |_| *reloads.lock().expect("count") > 0);
        cx.run_until_parked();
        assert_eq!(eol_label(&buffer, cx), Some("Macintosh (CR)"));
        buffer.update(cx, |buffer, cx| buffer.undo(cx));
        cx.run_until_parked();
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), original);
    }

    /// Undo takes the conversion back: the endings, the EOL mode and the clean state; redo brings
    /// it back.
    #[gpui::test]
    async fn undo_restores_ending_and_clean(cx: &mut TestAppContext) {
        let original = fixture("04-mixed-lf-first.txt");
        let (_folder, path) = copy("mixed.txt", &original);
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        menu("IDM_FORMAT_TODOS", window, &workspace, cx);
        assert_eq!(eol_label(&buffer, cx), Some("Windows (CR LF)"));
        buffer.update(cx, |buffer, cx| buffer.undo(cx));
        buffer.read_with(cx, |buffer, _| assert!(!buffer.is_dirty(), "undo cleans"));
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), original);
        buffer.update(cx, |buffer, cx| buffer.redo(cx));
        buffer.read_with(cx, |buffer, _| assert!(buffer.is_dirty(), "redo dirties"));
        assert_eq!(eol_label(&buffer, cx), Some("Windows (CR LF)"));
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), b"a\r\nb\r\nc\r\n");
        // Converting to what every break already is changes nothing and dirties nothing.
        menu("IDM_FORMAT_TODOS", window, &workspace, cx);
        buffer.read_with(cx, |buffer, _| assert!(!buffer.is_dirty()));
    }

    pub(super) fn encoding_label(
        buffer: &Entity<Buffer>,
        cx: &mut TestAppContext,
    ) -> Option<String> {
        registry(cx)
            .status(buffer.entity_id())
            .and_then(|status| status.encoding)
    }

    /// Convert to keeps the text and changes the format, as an unsaved change with undo emptied
    /// (`NppCommands.cpp:3243-3250`); from a code page undo stays (`3236-3241`).
    #[gpui::test]
    async fn convert_dirties_and_empties_undo(cx: &mut TestAppContext) {
        let (_folder, path) = copy("utf8.txt", "héllo\n".as_bytes());
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        edit(&buffer, 0, "x", cx);
        menu("IDM_FORMAT_CONV2_UTF_16LE", window, &workspace, cx);
        buffer.update(cx, |buffer, cx| {
            assert!(buffer.is_dirty());
            assert_eq!(buffer.text(), "xhéllo\n");
            assert_eq!(buffer.undo(cx), None, "undo is empty");
        });
        assert_eq!(
            encoding_label(&buffer, cx).as_deref(),
            Some("UTF-16 LE BOM")
        );
        save(&project, &buffer, cx).await;
        let mut expected = vec![0xFF, 0xFE];
        expected.extend("xhéllo\n".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(std::fs::read(&path).expect("read"), expected);

        let (_folder, path) = copy("ansi.txt", b"caf\xe9\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        edit(&buffer, 0, "x", cx);
        menu("IDM_FORMAT_CONV2_AS_UTF_8", window, &workspace, cx);
        assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("UTF-8"));
        buffer.update(cx, |buffer, cx| {
            assert!(buffer.undo(cx).is_some(), "undo stays after a code page");
            assert_eq!(buffer.text(), "café\n");
            assert!(buffer.is_dirty(), "the conversion stays unsaved");
        });
    }

    /// ENC-SYS-1 (CFG-DEV): ANSI is this Mac's Windows code page. Convert to ANSI writes the text
    /// in it, an unsaved change with undo emptied, and does nothing on a document that has a code
    /// page (`NppCommands.cpp:3216-3231`); Encode in ANSI reads the file's bytes again in it.
    #[gpui::test]
    async fn ansi_is_this_macs_code_page(cx: &mut TestAppContext) {
        let page = ansi_code_page();
        let label = encoding_name(&Format {
            mode: UniMode::Utf8NoBom,
            code_page: Some(page),
            eol: None,
            exceptions: Vec::new(),
        });
        let (_folder, path) = copy("utf8.txt", "héllo\n".as_bytes());
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        edit(&buffer, 0, "x", cx);
        menu("IDM_FORMAT_CONV2_ANSI", window, &workspace, cx);
        buffer.update(cx, |buffer, cx| {
            assert!(buffer.is_dirty());
            assert_eq!(buffer.text(), "xhéllo\n");
            assert_eq!(buffer.undo(cx), None, "undo is empty");
        });
        assert_eq!(encoding_label(&buffer, cx), Some(label.clone()));
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), page.encode("xhéllo\n"));
        menu("IDM_FORMAT_CONV2_ANSI", window, &workspace, cx);
        assert!(
            !buffer.read_with(cx, |buffer, _| buffer.is_dirty()),
            "a code page already: nothing"
        );

        let bytes = "é\n".as_bytes();
        let (_folder, path) = copy("utf8.txt", bytes);
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("UTF-8"));
        menu("IDM_FORMAT_ANSI", window, &workspace, cx);
        let expected = page.decode(bytes);
        run_until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text() == expected)
        });
        cx.run_until_parked();
        assert_eq!(encoding_label(&buffer, cx), Some(label));
        assert!(!buffer.read_with(cx, |buffer, _| buffer.is_dirty()));
    }

    /// Encode in without a code page changes the mode outside undo: undoing earlier typing keeps
    /// it, and an undone EOL conversion stays undone through a later Convert to.
    #[gpui::test]
    async fn encode_in_keeps_undo_of_earlier_edits(cx: &mut TestAppContext) {
        let (_folder, path) = copy("plain.txt", b"a\nb\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        edit(&buffer, 0, "x", cx);
        menu("IDM_FORMAT_UTF_8", window, &workspace, cx);
        assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("UTF-8-BOM"));
        buffer.update(cx, |buffer, cx| {
            buffer.undo(cx);
            assert_eq!(buffer.text(), "a\nb\n");
            assert!(buffer.is_dirty(), "the mode change stays unsaved");
        });
        assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("UTF-8-BOM"));
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), b"\xEF\xBB\xBFa\nb\n");

        menu("IDM_FORMAT_TOMAC", window, &workspace, cx);
        buffer.update(cx, |buffer, cx| buffer.undo(cx));
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));
        menu("IDM_FORMAT_CONV2_UTF_16BE", window, &workspace, cx);
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));
        save(&project, &buffer, cx).await;
        let mut expected = vec![0xFE, 0xFF];
        expected.extend("a\nb\n".encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(std::fs::read(&path).expect("read"), expected);
    }

    #[gpui::test]
    async fn explicit_open_keeps_its_own_encoding_and_reuses_a_dirty_tab(cx: &mut TestAppContext) {
        let (_folder, ascii) = copy("ascii.txt", b"ascii\n");
        let cyrillic = ascii.with_file_name("cyrillic.txt");
        std::fs::write(&cyrillic, b"\xC0\xC1\xC2\n").expect("write fixture");
        let app_state = crate::tests::real_app_state(cx);
        let mut windows = Vec::new();
        for _ in 0..2 {
            cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state.clone(), cx))
                .await
                .expect("window");
            let window = cx
                .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
                .expect("workspace window");
            let workspace = window
                .read_with(cx, |multi, _| multi.workspace().clone())
                .expect("workspace");
            windows.push((window, workspace));
        }
        let [(selected_window, selected), (automatic_window, automatic)] = windows.as_slice()
        else {
            panic!("two separate workspaces");
        };
        let code_page = CodePage::new(1251).expect("Windows-1251 table");
        let explicit = selected_window
            .update(cx, |_, window, cx| {
                selected.update(cx, |workspace, cx| {
                    open_file_paths(
                        workspace,
                        vec![cyrillic.clone(), ascii.clone()],
                        Some(code_page),
                        window,
                        cx,
                    )
                })
            })
            .expect("window");
        let undecided = automatic_window
            .update(cx, |_, window, cx| {
                automatic.update(cx, |workspace, cx| {
                    open_file_paths(workspace, vec![ascii.clone()], None, window, cx)
                })
            })
            .expect("window");
        let (explicit, undecided) = futures::join!(explicit, undecided);
        let buffer = |item: &Option<anyhow::Result<Box<dyn ItemHandle>>>,
                      cx: &mut TestAppContext| {
            let editor = item
                .as_ref()
                .expect("file")
                .as_ref()
                .expect("opened")
                .downcast::<Editor>()
                .expect("text editor");
            buffer_of(&editor, cx)
        };
        let selected_cyrillic = buffer(&explicit[0], cx);
        let selected_ascii = buffer(&explicit[1], cx);
        let undecided_ascii = buffer(&undecided[0], cx);
        assert_eq!(
            selected_cyrillic.read_with(cx, |buffer, _| buffer.text()),
            "АБВ\n",
            "the first selected path decodes without detection"
        );
        assert_eq!(
            selected_ascii.read_with(cx, |buffer, _| buffer.text()),
            "ascii\n",
            "the second selection keeps its place"
        );
        assert_eq!(
            encoding_label(&selected_ascii, cx).as_deref(),
            Some("Windows-1251"),
            "the explicit load owns its format even when text is identical"
        );
        assert_eq!(
            encoding_label(&undecided_ascii, cx).as_deref(),
            Some("UTF-8"),
            "the other workspace's automatic load remains automatic"
        );
        edit(&selected_ascii, 0, "dirty ", cx);
        let repeated = selected_window
            .update(cx, |_, window, cx| {
                selected.update(cx, |workspace, cx| {
                    open_file_paths(
                        workspace,
                        vec![ascii.clone()],
                        Some(CodePage::new(1252).expect("Windows-1252 table")),
                        window,
                        cx,
                    )
                })
            })
            .expect("window")
            .await;
        assert_eq!(
            buffer(&repeated[0], cx),
            selected_ascii,
            "the open buffer is reused"
        );
        assert_eq!(
            selected_ascii.read_with(cx, |buffer, _| buffer.text()),
            "dirty ascii\n",
            "an existing edit survives opening"
        );
        assert_eq!(
            encoding_label(&selected_ascii, cx).as_deref(),
            Some("Windows-1251"),
            "an existing encoding survives opening"
        );
        assert_eq!(
            std::fs::read(&ascii).expect("read fixture"),
            b"ascii\n",
            "opening and editing never write the file"
        );
    }

    /// Encoding > Character sets reads the same bytes again in that code page, uchardet off, and
    /// empties undo (`NppCommands.cpp:3186-3198`); a conversion afterwards still dirties.
    #[gpui::test]
    async fn character_set_reloads_with_code_page(cx: &mut TestAppContext) {
        let original = b"\xC0\xC1\xC2\n";
        let (_folder, path) = copy("cyrillic.txt", original);
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("Windows-1252"));
        menu("IDM_FORMAT_WIN_1251", window, &workspace, cx);
        run_until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text() == "АБВ\n")
        });
        assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("Windows-1251"));
        buffer.update(cx, |buffer, cx| {
            assert!(!buffer.is_dirty());
            assert_eq!(
                buffer.undo(cx),
                None,
                "undo cannot bring back the old reading"
            );
        });
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), original);
        // Zed reloads the file it just saved; let that reload finish before changing the text.
        for _ in 0..3 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(100));
        }

        menu("IDM_FORMAT_CONV2_UTF_8", window, &workspace, cx);
        buffer.read_with(cx, |buffer, _| assert!(buffer.is_dirty()));
        save(&project, &buffer, cx).await;
        assert_eq!(
            std::fs::read(&path).expect("read"),
            "\u{FEFF}АБВ\n".as_bytes()
        );
    }

    /// MAC-SAVE-1: Save asks before writing characters the code page cannot hold. Cancel and a
    /// stale answer leave the file untouched. A fresh answer writes ENC-CP-1's bytes to the
    /// document named by the warning even if another tab is now active.
    #[gpui::test]
    async fn lossy_save_warns(cx: &mut TestAppContext) {
        let original = b"caf\xE9\n";
        let (_folder, path) = copy("ansi.txt", original);
        let sibling_path = path.with_file_name("sibling.txt");
        std::fs::write(&sibling_path, b"sibling\n").expect("write");
        let (window, workspace) = window_on(vec![path.clone(), sibling_path.clone()], cx).await;
        let ansi_tab = tab_named("ansi.txt", &workspace, cx);
        let sibling_tab = tab_named("sibling.txt", &workspace, cx);
        let buffer = buffer_of(&editor_at(ansi_tab, &workspace, cx), cx);
        let sibling = buffer_of(&editor_at(sibling_tab, &workspace, cx), cx);
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        edit(&buffer, 0, "\u{100}", cx);
        edit(&sibling, 0, "edited ", cx);
        cx.dispatch_action(window.into(), workspace::ActivateItem(ansi_tab));
        assert_eq!(buffer_of(&active_editor(&workspace, cx), cx), buffer);
        let save_action = || workspace::Save { save_intent: None };
        cx.dispatch_action(window.into(), save_action());
        cx.run_until_parked();
        let (message, _) = cx.pending_prompt().expect("a question");
        assert!(
            message.contains("Windows-1252") && message.contains("line 1"),
            "{message}"
        );
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(std::fs::read(&path).expect("read"), original);
        buffer.read_with(cx, |buffer, _| assert!(buffer.is_dirty()));

        cx.dispatch_action(window.into(), save_action());
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        edit(&buffer, 0, "\u{101}", cx);
        cx.simulate_prompt_answer("Save Anyway");
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(&path).expect("read"),
            original,
            "the earlier answer cannot approve the edited text"
        );
        buffer.read_with(cx, |buffer, _| assert!(buffer.is_dirty()));

        cx.dispatch_action(window.into(), save_action());
        cx.run_until_parked();
        assert!(
            cx.has_pending_prompt(),
            "the edited text needs a fresh answer"
        );
        cx.dispatch_action(window.into(), workspace::ActivateItem(sibling_tab));
        assert_eq!(buffer_of(&active_editor(&workspace, cx), cx), sibling);
        cx.simulate_prompt_answer("Save Anyway");
        run_until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| !buffer.is_dirty())
                || sibling.read_with(cx, |buffer, _| !buffer.is_dirty())
        });
        assert_eq!(
            std::fs::read(&sibling_path).expect("read"),
            b"sibling\n",
            "the answer cannot save the newly active document"
        );
        sibling.read_with(cx, |buffer, _| assert!(buffer.is_dirty()));
        // `WideCharToMultiByte` with flags 0 writes U+0101 and U+0100 as a and A
        // (`tools/codepages/sources/WindowsBestFit/bestfit1252.txt:496-497`).
        let expected: &[u8] = b"aAcaf\xE9\n";
        assert_eq!(std::fs::read(&path).expect("read"), expected);

        edit(&buffer, 0, "\u{101}", cx);
        let refused = project
            .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
            .await;
        assert!(refused.is_err(), "an unconfirmed lossy save is refused");
        assert_eq!(std::fs::read(&path).expect("read"), expected);

        // Both warnings can apply to one save. Cancel at the second must also leave
        // the pending UTF-8 conversion unperformed.
        cx.dispatch_action(window.into(), workspace::ActivateItem(ansi_tab));
        cx.run_until_parked();
        let original_encoding = encoding_label(&buffer, cx);
        let unsaved = buffer.read_with(cx, |buffer, _| buffer.text());
        let external = b"externally edited\n";
        std::fs::write(&path, external).expect("write from another editor");
        cx.dispatch_action(window.into(), save_action());
        run_until(cx, |cx| cx.has_pending_prompt());
        cx.simulate_prompt_answer("Save as UTF-8");
        run_until(cx, |cx| cx.has_pending_prompt());
        let (message, _) = cx.pending_prompt().expect("the overwrite warning");
        assert!(message.contains("changed on disk"), "{message}");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(
            encoding_label(&buffer, cx),
            original_encoding,
            "canceling the overwrite also cancels the conversion"
        );
        buffer.read_with(cx, |buffer, _| {
            assert_eq!(buffer.text(), unsaved);
            assert!(buffer.is_dirty(), "the unsaved edit is retained");
        });
        assert_eq!(std::fs::read(&path).expect("read"), external);
    }

    #[gpui::test]
    async fn panel_approval_does_not_cover_later_destination_edits(cx: &mut TestAppContext) {
        let original = b"caf\xE9\r\nsecond\n";
        let (_folder, path) = copy("ansi.txt", original);
        let (window, workspace) = window_on(vec![path.clone()], cx).await;
        let buffer = buffer_of(&active_editor(&workspace, cx), cx);
        edit(&buffer, 0, "\u{100}", cx);
        for (command, name) in [
            ("IDM_FILE_SAVEAS", "save-as.txt"),
            ("IDM_FILE_SAVECOPYAS", "save-copy.txt"),
        ] {
            let destination = path.with_file_name(name);
            std::fs::write(&destination, b"the approved destination\n").expect("fixture");
            let before = std::fs::metadata(&destination)
                .expect("destination metadata")
                .modified()
                .expect("destination modification time");
            menu(command, window, &workspace, cx);
            let selected = destination.clone();
            cx.simulate_new_path_selection(move |_| Some(selected));
            run_until(cx, |cx| cx.has_pending_prompt());
            let (warning, _) = cx.pending_prompt().expect("a lossy warning");
            assert!(warning.contains("Windows-1252"), "{warning}");

            let later = b"the other editor's newer text\n";
            std::fs::write(&destination, later).expect("an ordinary in-place edit");
            std::fs::File::open(&destination)
                .expect("open destination")
                .set_modified(before + Duration::from_secs(2))
                .expect("distinct modification time");
            cx.simulate_prompt_answer("Save Anyway");
            run_until(cx, |cx| {
                cx.has_pending_prompt()
                    || std::fs::read(&destination).expect("read destination") != later
            });
            assert_eq!(
                std::fs::read(&destination).expect("read destination"),
                later,
                "{command}"
            );
            assert_eq!(cx.update(|cx| abs_path(&buffer, cx)), Some(path.clone()));
            assert_eq!(std::fs::read(&path).expect("read original"), original);
            cx.simulate_prompt_answer("OK");
            cx.run_until_parked();
        }
    }

    #[gpui::test]
    async fn save_as_lossy_choice_stays_with_its_revision(cx: &mut TestAppContext) {
        let original = b"caf\xE9\r\nsecond\n";
        let (_folder, path) = copy("ansi.txt", original);
        let (window, workspace) = window_on(vec![path.clone()], cx).await;
        let buffer = buffer_of(&active_editor(&workspace, cx), cx);
        edit(&buffer, 0, "\u{100}", cx);
        let target = path.with_file_name("renamed.txt");
        let choose_target = |target: &Path, cx: &mut TestAppContext| {
            cx.dispatch_action(window.into(), workspace::SaveAs);
            cx.run_until_parked();
            let chosen = target.to_path_buf();
            cx.simulate_new_path_selection(move |_| Some(chosen));
            cx.run_until_parked();
            let (message, _) = cx.pending_prompt().expect("a lossy Save As question");
            assert!(message.contains("Windows-1252"), "{message}");
        };

        choose_target(&target, cx);
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!target.exists(), "Cancel leaves the destination untouched");
        assert_eq!(cx.update(|cx| abs_path(&buffer, cx)), Some(path.clone()));

        choose_target(&target, cx);
        edit(&buffer, 0, "\u{101}", cx);
        cx.simulate_prompt_answer("Save as UTF-8");
        cx.run_until_parked();
        assert!(!target.exists(), "a stale answer cannot authorize writing");
        assert!(
            registry(cx)
                .format(buffer.entity_id())
                .expect("the original document format")
                .code_page
                .is_some()
        );

        let legacy = target.with_file_name("legacy.txt");
        choose_target(&legacy, cx);
        cx.simulate_prompt_answer("Save Anyway");
        let documents = registry(cx);
        run_until(cx, |cx| {
            cx.update(|cx| {
                abs_path(&buffer, cx) == Some(legacy.clone()) && !buffer.read(cx).is_dirty()
            })
        });
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt(), "one confirmation per Save As");
        assert_eq!(
            documents
                .1
                .landed
                .lock()
                .expect("write log")
                .iter()
                .filter(|write| write.path == legacy)
                .count(),
            1,
            "the panel authorizes one publication"
        );
        assert_eq!(
            std::fs::read(&legacy).expect("legacy Save As"),
            b"aAcaf\xE9\r\nsecond\n"
        );

        choose_target(&target, cx);
        cx.simulate_prompt_answer("Save as UTF-8");
        run_until(cx, |cx| {
            cx.update(|cx| abs_path(&buffer, cx)) == Some(target.clone())
        });
        assert_eq!(std::fs::read(&path).expect("original"), original);
        assert_eq!(
            std::fs::read(&target).expect("UTF-8 Save As"),
            "\u{101}\u{100}café\r\nsecond\n".as_bytes(),
            "changing the encoding leaves mixed line endings alone"
        );
    }

    /// A window opened on `paths` (none: one untitled document), its workspace once every path
    /// shows as an item.
    async fn window_on(
        paths: Vec<PathBuf>,
        cx: &mut TestAppContext,
    ) -> (WindowHandle<MultiWorkspace>, Entity<Workspace>) {
        let items = paths.len().max(1);
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| crate::open_in_new_window(paths, app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        run_until(cx, |cx| {
            workspace.read_with(cx, |workspace, cx| workspace.items(cx).count() == items)
        });
        (window, workspace)
    }

    /// The editor of the active pane's item `index`.
    fn editor_at(
        index: usize,
        workspace: &Entity<Workspace>,
        cx: &mut TestAppContext,
    ) -> Entity<Editor> {
        workspace
            .read_with(cx, |workspace, cx| {
                workspace
                    .active_pane()
                    .read(cx)
                    .items()
                    .nth(index)?
                    .act_as::<Editor>(cx)
            })
            .expect("an editor")
    }

    /// The index in the active pane of the tab showing `name`.
    fn tab_named(name: &str, workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> usize {
        let tabs = workspace.read_with(cx, |workspace, cx| {
            workspace.active_pane().read(cx).items_len()
        });
        (0..tabs)
            .find(|&index| {
                let buffer = buffer_of(&editor_at(index, workspace, cx), cx);
                buffer.read_with(cx, |buffer, cx| {
                    buffer.file().is_some_and(|file| file.file_name(cx) == name)
                })
            })
            .expect("a tab with that name")
    }

    fn active_editor(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> Entity<Editor> {
        workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an editor")
    }

    fn buffer_of(editor: &Entity<Editor>, cx: &mut TestAppContext) -> Entity<Buffer> {
        editor
            .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
            .expect("one buffer")
    }

    fn tab_text(editor: &Entity<Editor>, cx: &mut TestAppContext) -> String {
        use workspace::item::Item as _;
        editor.read_with(cx, |editor, cx| editor.tab_content_text(0, cx).to_string())
    }

    fn new_file(
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        cx: &mut TestAppContext,
    ) {
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &workspace::NewFile, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn choose_save_as(
        index: usize,
        path: Option<PathBuf>,
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        cx: &mut TestAppContext,
    ) -> gpui::Task<anyhow::Result<()>> {
        let save = window
            .update(cx, |_, window, cx| {
                let pane = workspace.read(cx).active_pane().clone();
                pane.update(cx, |pane, cx| {
                    pane.activate_item(index, true, true, window, cx)
                });
                workspace.update(cx, |workspace, cx| {
                    workspace.save_active_item(SaveIntent::SaveAs, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        assert!(cx.did_prompt_for_new_path(), "Save As shows the panel");
        cx.simulate_new_path_selection(move |_| path);
        save
    }

    /// Activates item `index` and answers Save As's panel with `path`.
    async fn save_as(
        index: usize,
        path: &Path,
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        cx: &mut TestAppContext,
    ) {
        choose_save_as(index, Some(path.to_path_buf()), window, workspace, cx)
            .await
            .expect("Save As");
        assert!(path.exists(), "Save As published its file");
    }

    /// Save As writes each document in its own format, even two with the same text: the path is
    /// claimed for the document whose Save As chose it, which keeps it afterwards.
    #[gpui::test]
    async fn save_as_keeps_format_between_identical_twins(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend("twin\n".encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(dir.join("a.txt"), &utf16).expect("write");
        std::fs::write(dir.join("b.txt"), "twin\n").expect("write");
        let (window, workspace) = window_on(vec![dir.join("a.txt"), dir.join("b.txt")], cx).await;
        let a = tab_named("a.txt", &workspace, cx);
        let b = tab_named("b.txt", &workspace, cx);
        save_as(b, &dir.join("b2.txt"), window, &workspace, cx).await;
        save_as(a, &dir.join("a2.txt"), window, &workspace, cx).await;
        assert_eq!(std::fs::read(dir.join("a2.txt")).expect("read"), utf16);
        assert_eq!(std::fs::read(dir.join("b2.txt")).expect("read"), b"twin\n");

        let twin = buffer_of(&editor_at(a, &workspace, cx), cx);
        edit(&twin, 0, "a ", cx);
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        save(&project, &twin, cx).await;
        let mut expected = vec![0xFF, 0xFE];
        expected.extend("a twin\n".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(std::fs::read(dir.join("a2.txt")).expect("read"), expected);
        assert_eq!(std::fs::read(dir.join("a.txt")).expect("read"), utf16);
    }

    /// A Save As the writer refuses changes nothing: Zed keeps the old file (`buffer_store.rs:419`,
    /// `442-453`), so the document keeps its path and Save still writes there.
    #[gpui::test]
    async fn failed_save_as_keeps_the_old_path(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let locked = dir.join("locked");
        std::fs::create_dir(&locked).expect("folder");
        std::fs::write(dir.join("a.txt"), "a\n").expect("write");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).expect("chmod");
        let (window, workspace) = window_on(vec![dir.join("a.txt")], cx).await;
        let buffer = buffer_of(&active_editor(&workspace, cx), cx);
        edit(&buffer, 0, "x", cx);
        cx.dispatch_action(window.into(), workspace::SaveAs);
        cx.run_until_parked();
        let chosen = locked.join("a.txt");
        cx.simulate_new_path_selection(move |_| Some(chosen));
        for _ in 0..5 {
            cx.run_until_parked();
            if cx.has_pending_prompt() {
                cx.simulate_prompt_answer("OK");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        assert!(!locked.join("a.txt").exists());
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(dir.join("a.txt")).expect("read"), b"xa\n");
    }

    /// The tab that has the file may be in another window: Notepad++ switches to it
    /// (`NppIO.cpp:2079-2087`), so that window comes forward with the tab shown.
    #[gpui::test]
    async fn save_as_onto_a_file_open_in_another_window_shows_it(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        std::fs::write(dir.join("p.txt"), "p\n").expect("write");
        std::fs::write(dir.join("q.txt"), "q\n").expect("write");
        std::fs::write(dir.join("a.txt"), "a\n").expect("write");
        let app_state = crate::tests::real_app_state(cx);
        let mut windows = Vec::new();
        for paths in [
            vec![dir.join("p.txt"), dir.join("q.txt")],
            vec![dir.join("a.txt")],
        ] {
            let items = paths.len();
            cx.update(|cx| crate::open_in_new_window(paths, app_state.clone(), cx))
                .await
                .expect("window");
            let window = cx
                .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
                .expect("a workspace window");
            let workspace = window
                .read_with(cx, |multi, _| multi.workspace().clone())
                .expect("window");
            run_until(cx, |cx| {
                workspace.read_with(cx, |workspace, cx| workspace.items(cx).count() == items)
            });
            windows.push((window, workspace));
        }
        let (owner_window, owner) = windows[0].clone();
        let (saving_window, _) = windows[1].clone();
        // The owner window shows q.txt, not p.txt.
        let q = tab_named("q.txt", &owner, cx);
        owner_window
            .update(cx, |_, window, cx| {
                let pane = owner.read(cx).active_pane().clone();
                pane.update(cx, |pane, cx| pane.activate_item(q, true, true, window, cx));
            })
            .expect("window");
        saving_window
            .update(cx, |_, window, _| window.activate_window())
            .expect("window");
        cx.dispatch_action(saving_window.into(), workspace::SaveAs);
        cx.run_until_parked();
        let chosen = dir.join("p.txt");
        cx.simulate_new_path_selection(move |_| Some(chosen));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "Save As says the file is open");
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        let active = cx.update(|cx| cx.active_window());
        assert_eq!(
            active,
            Some(owner_window.into()),
            "the owner's window comes forward"
        );
        let shown = buffer_of(&active_editor(&owner, cx), cx);
        let name = shown.read_with(cx, |buffer, cx| {
            buffer.file().map(|file| file.file_name(cx).to_string())
        });
        assert_eq!(name.as_deref(), Some("p.txt"));
        assert_eq!(std::fs::read(dir.join("p.txt")).expect("read"), b"p\n");
    }

    /// A Save As ends with the file adopted, after a reload of the document it saves (which
    /// re-detects the encoding, `buffer.rs:1747`): the document takes the new path, in its format.
    #[gpui::test]
    async fn save_as_after_reload_ends_with_the_file(cx: &mut TestAppContext) {
        let (_folder, path) = copy("lf.txt", b"a\nb\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let documents = registry(cx);
        project
            .update(cx, |project, cx| {
                project.reload_buffers(HashSet::from_iter([buffer.clone()]), true, cx)
            })
            .await
            .expect("reloaded");
        cx.run_until_parked();
        edit(&buffer, 0, "x", cx);
        let saved = path.with_file_name("saved.txt");
        save_as(0, &saved, window, &workspace, cx).await;
        assert_eq!(std::fs::read(&saved).expect("read"), b"xa\nb\n");
        let document = documents.lock().documents[&buffer.entity_id()].path.clone();
        assert_eq!(document, Some(saved));
    }

    /// A Save As that ends without writing leaves nothing behind: cancelled in the panel or
    /// refused by the writer, another document's Save As onto the same file then succeeds.
    #[gpui::test]
    async fn ended_save_as_releases_its_path(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let locked = dir.join("locked");
        std::fs::create_dir(&locked).expect("folder");
        std::fs::write(dir.join("a.txt"), "a\n").expect("write");
        std::fs::write(dir.join("b.txt"), "b\n").expect("write");
        let (window, workspace) = window_on(vec![dir.join("a.txt"), dir.join("b.txt")], cx).await;
        let a = tab_named("a.txt", &workspace, cx);
        let b = tab_named("b.txt", &workspace, cx);
        let target = locked.join("x.txt");
        choose_save_as(a, None, window, &workspace, cx)
            .await
            .expect("Cancel completes without a write");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).expect("chmod");
        let failed = choose_save_as(a, Some(target.clone()), window, &workspace, cx).await;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        failed.expect_err("Save As to the locked folder must fail");
        assert!(!target.exists(), "the refused Save As wrote nothing");
        save_as(b, &target, window, &workspace, cx).await;
        assert_eq!(std::fs::read(&target).expect("read"), b"b\n");
    }

    /// A file Rust text cannot hold opens read-only, and a character set reads it again in that
    /// code page (ENC-EX-7; `NppCommands.cpp:3192-3198`): ASCII past the first block, then a byte
    /// that is not UTF-8, is Windows-1252 text.
    #[gpui::test]
    async fn character_set_recovers_an_undecodable_file(cx: &mut TestAppContext) {
        let mut bytes = vec![b'a'; npp_core::codepage::BLOCK_SIZE];
        bytes.extend_from_slice(b"caf\xE9\n");
        let (_folder, path) = copy("late.txt", &bytes);
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        assert_eq!(
            buffer.read_with(cx, |b, _| b.capability()),
            Capability::Read
        );
        assert!(
            registry(cx)
                .status(buffer.entity_id())
                .expect("a document")
                .read_only
                .is_some()
        );
        menu("IDM_FORMAT_WIN_1252", window, &workspace, cx);
        run_until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text().ends_with("café\n"))
        });
        cx.run_until_parked();
        let status = registry(cx).status(buffer.entity_id()).expect("a document");
        assert_eq!(status.read_only, None);
        assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("Windows-1252"));
        let editor = active_editor(&workspace, cx);
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| editor.insert("x", window, cx))
            })
            .expect("window");
        assert!(
            buffer.read_with(cx, |buffer, _| buffer.is_dirty()),
            "editable again"
        );
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        save(&project, &buffer, cx).await;
        // Written back in Windows-1252, the typed character wherever the caret was.
        let mut disk = std::fs::read(&path).expect("read");
        let typed = disk
            .iter()
            .position(|&byte| byte == b'x')
            .expect("the typed x");
        disk.remove(typed);
        assert!(disk == bytes, "the file's own bytes, plus the x");
    }

    /// Save As onto a file another tab has open is refused and shows that tab
    /// (`NppIO.cpp:2048-2088`): one path, one document. Zed would close the other tab unasked,
    /// dirty or not, in the same pane, and leave both claiming the path across panes
    /// (`pane.rs:2507-2510`).
    #[gpui::test]
    async fn save_as_onto_an_open_file_is_refused(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend("a\n".encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(dir.join("a.txt"), &utf16).expect("write");
        std::fs::write(dir.join("b.txt"), "b\n").expect("write");
        let (window, workspace) = window_on(vec![dir.join("a.txt"), dir.join("b.txt")], cx).await;
        let a = tab_named("a.txt", &workspace, cx);
        let b = tab_named("b.txt", &workspace, cx);
        let dirty = buffer_of(&editor_at(a, &workspace, cx), cx);
        edit(&dirty, 0, "x", cx);
        window
            .update(cx, |_, window, cx| {
                let pane = workspace.read(cx).active_pane().clone();
                pane.update(cx, |pane, cx| pane.activate_item(b, true, true, window, cx));
            })
            .expect("window");
        cx.dispatch_action(window.into(), workspace::SaveAs);
        cx.run_until_parked();
        let chosen = dir.join("a.txt");
        cx.simulate_new_path_selection(move |_| Some(chosen));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "Save As says the file is open");
        cx.simulate_prompt_answer("OK");
        for _ in 0..3 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(std::fs::read(dir.join("a.txt")).expect("read"), utf16);
        assert_eq!(std::fs::read(dir.join("b.txt")).expect("read"), b"b\n");
        let active = buffer_of(&active_editor(&workspace, cx), cx);
        assert_eq!(active, dirty, "the open tab is shown");
        assert!(
            dirty.read_with(cx, |buffer, _| buffer.is_dirty()),
            "its edit is kept"
        );
    }

    /// An untitled document is "new N", the lowest free number (`Buffer.cpp:1747`), in the New
    /// Document format; after Save As its tab shows the file name and its number is free again.
    #[gpui::test]
    async fn tab_shows_file_name_after_save_as(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let saved = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("saved.txt");
        let (window, workspace) = window_on(Vec::new(), cx).await;
        let first = editor_at(0, &workspace, cx);
        assert_eq!(tab_text(&first, cx), "new 1");
        // A single-line field (a search query, Go to Line) is not a document and takes no number.
        let _field = window
            .update(cx, |_, window, cx| {
                cx.new(|cx| Editor::single_line(window, cx))
            })
            .expect("window");
        cx.run_until_parked();
        let buffer = buffer_of(&first, cx);
        assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("UTF-8"));
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));
        new_file(window, &workspace, cx);
        assert_eq!(tab_text(&active_editor(&workspace, cx), cx), "new 2");

        edit(&buffer, 0, "text\n", cx);
        save_as(0, &saved, window, &workspace, cx).await;
        assert_eq!(std::fs::read(&saved).expect("read"), b"text\n");
        assert_eq!(tab_text(&first, cx), "saved.txt");
        let title = first.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).title(cx).to_string()
        });
        assert_eq!(title, "saved.txt");

        new_file(window, &workspace, cx);
        assert_eq!(tab_text(&active_editor(&workspace, cx), cx), "new 1");
    }

    /// CFG-APPLY-1: a new document takes `config.xml`'s `NewDocDefaultSettings` EOL and
    /// encoding (`Buffer.cpp:107-114`); the first, made before the change, keeps the defaults.
    #[gpui::test]
    async fn new_documents_take_the_preferred_format(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let real = folder.path().canonicalize().expect("canonical");
        let (window, workspace) = window_on(Vec::new(), cx).await;
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            assert!(preferences.change("NewDocDefaultSettings", Some("format"), "0"));
            assert!(preferences.change("NewDocDefaultSettings", Some("encoding"), "1"));
        });
        cx.dispatch_action(window.into(), workspace::NewFile);
        run_until(cx, |cx| {
            workspace.read_with(cx, |workspace, cx| workspace.items(cx).count() == 2)
        });
        let first = buffer_of(&editor_at(0, &workspace, cx), cx);
        let second = buffer_of(&editor_at(1, &workspace, cx), cx);
        edit(&first, 0, "a\nb", cx);
        edit(&second, 0, "a\nb", cx);
        save_as(0, &real.join("first.txt"), window, &workspace, cx).await;
        save_as(1, &real.join("second.txt"), window, &workspace, cx).await;
        assert_eq!(
            std::fs::read(real.join("first.txt")).expect("read"),
            b"a\nb"
        );
        assert_eq!(
            std::fs::read(real.join("second.txt")).expect("read"),
            b"\xEF\xBB\xBFa\r\nb"
        );
    }

    /// CFG-APPLY-1: a new document takes `NewDocDefaultSettings`' `lang`, `udl` and `codepage`
    /// (`Buffer.cpp:111-113`, `:1812-1849`): a language by its `LangType` index, a named
    /// user-defined language, Normal Text for an unnamed one, and ANSI in the code page.
    #[gpui::test]
    async fn new_documents_take_the_preferred_language_and_code_page(cx: &mut TestAppContext) {
        let (window, workspace) = window_on(Vec::new(), cx).await;
        let documents = registry(cx);
        let set = |attr: &str, raw: &str, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let preferences = cx.global_mut::<crate::preferences::Preferences>();
                assert!(preferences.change("NewDocDefaultSettings", Some(attr), raw));
            })
        };
        let python = LangType::ALL
            .iter()
            .position(|lang| *lang == LangType::Python)
            .expect("python");
        let user = LangType::ALL
            .iter()
            .position(|lang| *lang == LangType::User)
            .expect("user");
        let newest = |count: usize, cx: &mut TestAppContext| {
            cx.dispatch_action(window.into(), workspace::NewFile);
            run_until(cx, |cx| {
                workspace.read_with(cx, |workspace, cx| workspace.items(cx).count() == count)
            });
            buffer_of(&editor_at(count - 1, &workspace, cx), cx).entity_id()
        };
        set("lang", &python.to_string(), cx);
        set("codepage", "1251", cx);
        let id = newest(2, cx);
        assert_eq!(documents.language(id), Some(LangType::Python));
        let format = documents.format(id).expect("a format");
        assert_eq!(format.code_page.map(CodePage::number), Some(1251));
        assert_eq!(format.mode, UniMode::Utf8NoBom);
        set("lang", &user.to_string(), cx);
        set("codepage", "-1", cx);
        let id = newest(3, cx);
        assert_eq!(
            documents.language(id),
            Some(LangType::Text),
            "no name, Normal Text"
        );
        assert_eq!(documents.format(id).expect("a format").code_page, None);
        set("udl", "Gone Language", cx);
        let id = newest(4, cx);
        assert_eq!(
            documents.language(id),
            Some(LangType::Text),
            "a user language no longer installed, Normal Text"
        );
        set("udl", "Markdown (preinstalled)", cx);
        let id = newest(5, cx);
        assert_eq!(documents.language(id), Some(LangType::User));
        assert_eq!(
            documents.user_name(id).as_deref(),
            Some("Markdown (preinstalled)")
        );
    }

    /// Encoding > Character sets on an untitled document keeps the code page: there is no file to
    /// read again (`NppCommands.cpp:3186-3198`), and Save As writes in it.
    #[gpui::test]
    async fn character_set_on_untitled_keeps_code_page(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let saved = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("cyrillic.txt");
        let (window, workspace) = window_on(Vec::new(), cx).await;
        let buffer = buffer_of(&editor_at(0, &workspace, cx), cx);
        menu("IDM_FORMAT_WIN_1251", window, &workspace, cx);
        assert_eq!(encoding_label(&buffer, cx).as_deref(), Some("Windows-1251"));
        buffer.read_with(cx, |buffer, _| assert!(!buffer.is_dirty()));
        edit(&buffer, 0, "АБВ\n", cx);
        save_as(0, &saved, window, &workspace, cx).await;
        assert_eq!(std::fs::read(&saved).expect("read"), b"\xC0\xC1\xC2\n");
    }

    /// Zed takes the text and version it saves when Save starts (`buffer_store.rs:402-406`) and
    /// marks that version saved after the write (`453`); Tessera takes the format in that same
    /// turn (ADR 0018). A conversion between the two is not on disk, so the buffer stays unsaved
    /// until an Undo takes the conversion back, even when it replaced every character the file
    /// was read with.
    #[gpui::test]
    async fn save_racing_a_conversion_keeps_clean_true(cx: &mut TestAppContext) {
        let (_folder, path) = copy("lf.txt", b"a\n");
        let (_window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let door = crate::fs::gate::hold(&path);
        let saving = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        run_until(cx, |_| door.reached() >= 1);
        cx.update(|cx| crate::documents::convert_eol(&buffer, Eol::Mac, cx));
        door.open();
        saving.await.expect("saved");
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(&path).expect("read"),
            b"a\n",
            "the format the save took"
        );
        assert!(
            buffer.read_with(cx, |b, _| b.is_dirty()),
            "CR is not on disk"
        );
        buffer.update(cx, |buffer, cx| buffer.undo(cx));
        cx.run_until_parked();
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));
        assert!(!buffer.read_with(cx, |b, _| b.is_dirty()), "LF is on disk");
    }

    /// The watcher's reload of Tessera's own save can read the file after an Undo past it. Zed
    /// sees the same text and marks the buffer clean (`buffer.rs:1756`); the bytes are still the
    /// CR ones, so the buffer stays unsaved.
    #[gpui::test]
    async fn own_reload_after_undo_keeps_unsaved(cx: &mut TestAppContext) {
        let (_folder, path) = copy("lf.txt", b"a\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        menu("IDM_FORMAT_TOMAC", window, &workspace, cx);
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), b"a\r");
        let door = crate::fs::gate::hold(&path);
        let reloads = watcher_reload(&buffer, cx);
        run_until(cx, |_| door.reached() >= 1);
        buffer.update(cx, |buffer, cx| buffer.undo(cx));
        door.open();
        run_until(cx, |_| *reloads.lock().expect("count") > 0);
        cx.run_until_parked();
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));
        assert!(
            buffer.read_with(cx, |b, _| b.is_dirty()),
            "LF is not on disk"
        );
    }

    /// File > Reload, or a close's Discard (`pane.rs:2433-2447`), reads encoding and EOL from disk
    /// (`Buffer.cpp:1094-1137`): an unsaved conversion is dropped even when the bytes are the ones
    /// Tessera last wrote.
    #[gpui::test]
    async fn explicit_reload_takes_the_format_from_disk(cx: &mut TestAppContext) {
        let (_folder, path) = copy("lf.txt", b"a\nb\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        save(&project, &buffer, cx).await;
        menu("IDM_FORMAT_TOMAC", window, &workspace, cx);
        assert!(buffer.read_with(cx, |b, _| b.is_dirty()));
        project
            .update(cx, |project, cx| {
                project.reload_buffers(HashSet::from_iter([buffer.clone()]), true, cx)
            })
            .await
            .expect("reloaded");
        cx.run_until_parked();
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));
        assert!(!buffer.read_with(cx, |b, _| b.is_dirty()));
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), b"a\nb\n");
    }

    /// Two saves queued around a conversion, each in the format it took: the buffer is clean
    /// exactly when its format is the one written last.
    #[gpui::test]
    async fn queued_saves_around_a_conversion_end_true(cx: &mut TestAppContext) {
        let (_folder, path) = copy("lf.txt", b"a\nb\n");
        let (_window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let first_door = crate::fs::gate::hold(&path);
        let first = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        run_until(cx, |_| first_door.reached() >= 1);
        cx.update(|cx| crate::documents::convert_eol(&buffer, Eol::Mac, cx));
        let second_door = crate::fs::gate::hold(&path);
        let second = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        run_until(cx, |_| second_door.reached() >= 1);
        first_door.open();
        first.await.expect("the first save");
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(&path).expect("read"),
            b"a\nb\n",
            "LF, as the first took"
        );
        assert!(
            buffer.read_with(cx, |b, _| b.is_dirty()),
            "CR is not on disk yet"
        );
        second_door.open();
        second.await.expect("the second save");
        cx.run_until_parked();
        let disk = std::fs::read(&path).expect("read");
        assert_eq!(disk, b"a\rb\r");
        assert!(!buffer.read_with(cx, |b, _| b.is_dirty()), "CR is on disk");
        buffer.update(cx, |buffer, cx| buffer.undo(cx));
        cx.run_until_parked();
        assert!(
            buffer.read_with(cx, |b, _| b.is_dirty()),
            "LF is not on disk"
        );
    }

    /// Notepad++ reads the file again on its UI thread (`NppCommands.cpp:3083-3085`, `3196-3198`),
    /// so nothing is typed during the reload; here typing waits for the command to end. What
    /// reaches the buffer anyway is kept (`text_typed_during_reinterpretation_is_kept`).
    #[gpui::test]
    async fn typing_during_reinterpretation_is_refused_not_lost(cx: &mut TestAppContext) {
        let (_folder, path) = copy("cyrillic.txt", b"\xC0\xC1\xC2\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let editor = active_editor(&workspace, cx);
        let type_x = |editor: &Entity<Editor>, cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| editor.insert("x", window, cx))
                })
                .expect("window");
        };
        let door = crate::fs::gate::hold(&path);
        menu("IDM_FORMAT_WIN_1251", window, &workspace, cx);
        run_until(cx, |_| door.reached() >= 1);
        // The reload is held at the door: a keystroke now is refused, not queued.
        type_x(&editor, cx);
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "ÀÁÂ\n");
        // A split made now clones the locked editor (`editor/src/items.rs:880-889`).
        cx.dispatch_action(window.into(), workspace::pane::SplitRight::default());
        cx.run_until_parked();
        let split = active_editor(&workspace, cx);
        assert_ne!(split, editor, "the split is a new editor");
        type_x(&split, cx);
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "ÀÁÂ\n");
        door.open();
        run_until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text() == "АБВ\n")
        });
        cx.run_until_parked();
        assert!(!buffer.read_with(cx, |b, _| b.is_dirty()));
        type_x(&split, cx);
        type_x(&editor, cx);
        let text = buffer.read_with(cx, |buffer, _| buffer.text());
        assert_eq!(
            text.matches('x').count(),
            2,
            "both editors type again: {text:?}"
        );
        assert_eq!(text.replace('x', ""), "АБВ\n");
    }

    /// The status bar's labels for the window's active document.
    fn status_labels(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) -> Vec<String> {
        window
            .read_with(cx, |multi, cx| {
                let status = multi
                    .workspace()
                    .read(cx)
                    .status_bar()
                    .read(cx)
                    .item_of_type::<DocumentStatus>()
                    .expect("Tessera's status item");
                status.read(cx).labels(cx)
            })
            .expect("window")
    }

    /// Edit › Read-Only (`NppCommands.cpp:2282-2287`, `Buffer::setUserReadOnly`) blocks typing
    /// and every edit command, EOL conversion included (`2984`), and leaves the unsaved edit and
    /// its undo as they were; toggled back, both work again.
    #[gpui::test]
    async fn toggle_blocks_edits_and_restores(cx: &mut TestAppContext) {
        let (_folder, path) = copy("a.txt", b"a\nb\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let editor = active_editor(&workspace, cx);
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    window.focus(&gpui::Focusable::focus_handle(editor, cx), cx);
                    editor.insert("x", window, cx);
                })
            })
            .expect("window");
        let state = |cx: &mut TestAppContext| {
            buffer.read_with(cx, |buffer, _| {
                (
                    buffer.text(),
                    buffer.is_dirty(),
                    buffer.peek_undo_stack().map(|entry| entry.transaction_id()),
                )
            })
        };
        let before = state(cx);
        assert!(before.1, "the edit is unsaved");
        cx.dispatch_action(window.into(), workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
        assert!(status_labels(window, cx).contains(&"Read-Only".to_string()));
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| editor.insert("y", window, cx))
            })
            .expect("window");
        let commands: Vec<Box<dyn gpui::Action>> = vec![
            Box::new(editor::actions::Backspace),
            Box::new(editor::actions::Delete),
            Box::new(editor::actions::Newline),
            Box::new(editor::actions::DeleteLine),
            Box::new(editor::actions::DuplicateLineDown),
            Box::new(editor::actions::MoveLineDown),
            Box::new(editor::actions::Cut),
            Box::new(editor::actions::Paste),
            Box::new(editor::actions::Undo),
            Box::new(editor::actions::Redo),
            Box::new(editor::actions::ConvertToUpperCase),
        ];
        for command in commands {
            let name = command.name();
            window
                .update(cx, |_, window, cx| window.dispatch_action(command, cx))
                .expect("window");
            cx.run_until_parked();
            assert_eq!(state(cx), before, "{name} changed a read-only document");
        }
        menu("IDM_FORMAT_TOMAC", window, &workspace, cx);
        assert_eq!(
            state(cx),
            before,
            "EOL conversion changed a read-only document"
        );
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));

        cx.dispatch_action(window.into(), workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
        assert!(!status_labels(window, cx).contains(&"Read-Only".to_string()));
        cx.dispatch_action(window.into(), editor::actions::Undo);
        cx.run_until_parked();
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "a\nb\n");
        assert!(
            !buffer.read_with(cx, |b, _| b.is_dirty()),
            "undo cleans again"
        );
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| editor.insert("z", window, cx))
            })
            .expect("window");
        assert!(buffer.read_with(cx, |b, _| b.text()).contains('z'));
        assert_eq!(std::fs::read(&path).expect("read"), b"a\nb\n");
    }

    /// Opens `names` (each holding `a\n`), types `x` into each, and sets the first read-only with
    /// Edit › Read-Only, leaving it the active tab.
    async fn edited_then_read_only(
        names: &[&str],
        cx: &mut TestAppContext,
    ) -> (
        tempfile::TempDir,
        Vec<PathBuf>,
        WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Buffer>,
    ) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let paths: Vec<PathBuf> = names.iter().map(|name| dir.join(name)).collect();
        for path in &paths {
            std::fs::write(path, "a\n").expect("write");
        }
        let (window, workspace) = window_on(paths.clone(), cx).await;
        for index in 0..names.len() {
            let buffer = buffer_of(&editor_at(index, &workspace, cx), cx);
            edit(&buffer, 0, "x", cx);
        }
        let index = tab_named(names[0], &workspace, cx);
        window
            .update(cx, |_, window, cx| {
                let pane = workspace.read(cx).active_pane().clone();
                pane.update(cx, |pane, cx| {
                    pane.activate_item(index, true, true, window, cx)
                });
            })
            .expect("window");
        cx.run_until_parked();
        let buffer = buffer_of(&active_editor(&workspace, cx), cx);
        cx.dispatch_action(window.into(), workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
        assert_eq!(
            buffer.read_with(cx, |b, _| b.capability()),
            Capability::Read
        );
        assert!(
            buffer.read_with(cx, |b, _| b.is_dirty()),
            "the edit is still unsaved"
        );
        (folder, paths, window, workspace, buffer)
    }

    /// Waits for a prompt, checks that its text contains `contains`, answers `button`, and returns
    /// the text.
    fn answer(cx: &mut TestAppContext, contains: &str, button: &str) -> String {
        run_until(cx, |cx| cx.has_pending_prompt());
        let (message, detail) = cx.pending_prompt().expect("a prompt");
        let text = format!("{message}\n{detail}");
        assert!(text.contains(contains), "{text}");
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
        text
    }

    /// The edit is still there, unsaved, and the file still holds what it held.
    fn kept(buffer: &Entity<Buffer>, path: &Path, cx: &mut TestAppContext) {
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "xa\n");
        assert!(buffer.read_with(cx, |b, _| b.is_dirty()), "still unsaved");
        assert_eq!(std::fs::read(path).expect("read"), b"a\n");
    }

    /// Quit asks about an edit made before Edit › Read-Only as about any other (`fileCloseAll`,
    /// `NppIO.cpp:1228-1266`), and Cancel keeps it. Yes runs `fileSave`, which refuses it in
    /// ENC-RO-1's words (`:1777-1787`) with no Save As panel, and the quit stops (`:1277-1278`):
    /// `b.txt`, asked about after it, is not saved.
    #[gpui::test]
    async fn quit_asks_about_a_read_only_edit(cx: &mut TestAppContext) {
        let (folder, mut paths, window, workspace, buffer) =
            edited_then_read_only(&["a.txt"], cx).await;
        // `b.txt` opens after `a.txt`, so its tab, and the quit's question, come after it: files
        // opened together take their tabs in the order their loads finish.
        let later = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("b.txt");
        std::fs::write(&later, "a\n").expect("write");
        let open = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_paths(
                        vec![later.clone()],
                        workspace::OpenOptions {
                            visible: Some(workspace::OpenVisible::None),
                            ..Default::default()
                        },
                        None,
                        window,
                        cx,
                    )
                })
            })
            .expect("window");
        open.await;
        run_until(cx, |cx| {
            workspace.read_with(cx, |workspace, cx| workspace.items(cx).count() == 2)
        });
        assert_eq!(tab_named("a.txt", &workspace, cx), 0);
        assert_eq!(tab_named("b.txt", &workspace, cx), 1);
        edit(&buffer_of(&editor_at(1, &workspace, cx), cx), 0, "x", cx);
        paths.push(later);
        let question = format!("Save file \"{}\" ?", paths[0].display());
        cx.update(|cx| crate::menus::quit(&crate::menus::Quit, cx));
        answer(cx, &question, "Cancel");
        assert!(!cx.has_pending_prompt(), "Cancel asks no more");
        kept(&buffer, &paths[0], cx);

        cx.update(|cx| crate::menus::quit(&crate::menus::Quit, cx));
        answer(cx, &question, "Yes");
        answer(cx, "Save Failed - File is Read-Only", "OK");
        assert!(!cx.did_prompt_for_new_path(), "no Save As panel");
        assert!(!cx.has_pending_prompt(), "the quit stopped");
        assert_eq!(
            std::fs::read(&paths[1]).expect("read"),
            b"a\n",
            "the quit stopped"
        );
        kept(&buffer, &paths[0], cx);
    }

    /// The close button, through the native window-close hook (`main::close_windows`), as the
    /// platform calls it. On the last window it is Quit (VIEW-WIN-1).
    fn press_close_button(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) {
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_close();
        visual.run_until_parked();
    }

    /// The last window's close button asks the same way (`NppBigSwitch.cpp:2964`): Cancel, or Yes
    /// refused in ENC-RO-1's words, keeps the window and the edit.
    #[gpui::test]
    async fn window_close_asks_about_a_read_only_edit(cx: &mut TestAppContext) {
        let (_folder, paths, window, _workspace, buffer) =
            edited_then_read_only(&["a.txt"], cx).await;
        let close = |cx: &mut TestAppContext| press_close_button(window, cx);
        let question = format!("Save file \"{}\" ?", paths[0].display());
        close(cx);
        answer(cx, &question, "Cancel");
        assert_eq!(cx.update(|cx| cx.windows().len()), 1, "the window stays");
        kept(&buffer, &paths[0], cx);

        close(cx);
        answer(cx, &question, "Yes");
        answer(cx, "Save Failed - File is Read-Only", "OK");
        assert!(!cx.did_prompt_for_new_path(), "no Save As panel");
        assert_eq!(cx.update(|cx| cx.windows().len()), 1, "the window stays");
        kept(&buffer, &paths[0], cx);
    }

    /// File › Close asks about a read-only document's edit as about any other (`fileClose`,
    /// `NppIO.cpp:1155-1172`): Cancel keeps it; Yes runs `fileSave`, which refuses it in
    /// ENC-RO-1's words (`:1777-1787`), so the close stops (`:1165-1166`) with no Save As panel;
    /// No closes the tab and leaves the file as it was.
    #[gpui::test]
    async fn closing_a_read_only_tab_asks(cx: &mut TestAppContext) {
        let (_folder, paths, window, workspace, buffer) =
            edited_then_read_only(&["a.txt"], cx).await;
        let open = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .items(cx)
                    .filter(|item| item.project_path(cx).is_some())
                    .count()
            })
        };
        let question = format!("Save file \"{}\" ?", paths[0].display());
        menu("IDM_FILE_CLOSE", window, &workspace, cx);
        answer(cx, &question, "Cancel");
        assert_eq!(open(cx), 1, "the tab stays");
        kept(&buffer, &paths[0], cx);

        menu("IDM_FILE_CLOSE", window, &workspace, cx);
        answer(cx, &question, "Yes");
        answer(cx, "Save Failed - File is Read-Only", "OK");
        assert!(!cx.did_prompt_for_new_path(), "no Save As panel");
        assert!(!cx.has_pending_prompt(), "the close stopped");
        assert_eq!(open(cx), 1, "the tab stays");
        kept(&buffer, &paths[0], cx);

        menu("IDM_FILE_CLOSE", window, &workspace, cx);
        answer(cx, &question, "No");
        run_until(cx, |cx| open(cx) == 0);
        assert_eq!(std::fs::read(&paths[0]).expect("read"), b"a\n");
    }

    /// Save on a read-only document with an unsaved edit says so in Notepad++'s words
    /// (`NppIO.cpp:1777-1787`, `english.xml:1639`) and writes nothing.
    #[gpui::test]
    async fn save_on_a_read_only_edit_says_why(cx: &mut TestAppContext) {
        let (_folder, paths, window, _workspace, buffer) =
            edited_then_read_only(&["a.txt"], cx).await;
        cx.dispatch_action(window.into(), workspace::Save { save_intent: None });
        // English is the message box's own default (`NppIO.cpp:1782`), not english.xml's
        // "Save failed" (L10N-MSG-1).
        let text = answer(cx, "Save Failed - File is Read-Only", "OK");
        assert!(
            text.contains("a.txt")
                && text.contains("The file is read-only and cannot be saved.")
                && text.contains("Please remove read-only then save your file."),
            "{text}"
        );
        kept(&buffer, &paths[0], cx);
    }

    /// Save All saves every other document and refuses the read-only one, as `fileSaveAll` runs
    /// `fileSave` on every tab (`NppIO.cpp:1972-1988`).
    #[gpui::test]
    async fn save_all_saves_past_a_read_only_edit(cx: &mut TestAppContext) {
        let (_folder, paths, window, _workspace, buffer) =
            edited_then_read_only(&["a.txt", "b.txt"], cx).await;
        window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    crate::menus::save_all(workspace, &crate::menus::SaveAllDocuments, window, cx)
                });
            })
            .expect("window");
        answer(cx, "save all modified documents", "Yes");
        let refused = answer(cx, "read-only and cannot be saved", "OK");
        assert!(
            refused.contains("a.txt") && !refused.contains("b.txt"),
            "{refused}"
        );
        assert_eq!(std::fs::read(&paths[1]).expect("read"), b"xa\n");
        kept(&buffer, &paths[0], cx);
    }

    /// A file made unwritable after it opened is refused too: Notepad++ rereads the attribute
    /// (`Buffer.cpp:530-536`) and `fileSave` refuses it (`NppIO.cpp:1777`).
    #[gpui::test]
    async fn save_refuses_a_file_made_unwritable(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt;
        let (_folder, path) = copy("a.txt", b"a\n");
        let (window, _workspace, buffer) = window_with(path.clone(), cx).await;
        edit(&buffer, 0, "x", cx);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("chmod");
        cx.dispatch_action(window.into(), workspace::Save { save_intent: None });
        let text = answer(cx, "read-only and cannot be saved", "OK");
        assert!(
            text.contains("a.txt") && text.contains("Please remove read-only then save your file"),
            "{text}"
        );
        let bytes = std::fs::read(&path).expect("read");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        kept(&buffer, &path, cx);
        assert_eq!(bytes, b"a\n");
    }

    /// The Encoding menu's "Save Current Modification" saves through `fileSave`
    /// (`NppCommands.cpp:3169-3172`), which refuses a read-only document (`NppIO.cpp:1777-1787`):
    /// nothing is written and nothing is read again.
    #[gpui::test]
    async fn character_set_does_not_save_a_read_only_edit(cx: &mut TestAppContext) {
        let (_folder, paths, window, workspace, buffer) =
            edited_then_read_only(&["a.txt"], cx).await;
        menu("IDM_FORMAT_WIN_1251", window, &workspace, cx);
        answer(cx, "Save Current Modification", "Yes");
        let refused = answer(cx, "read-only and cannot be saved", "OK");
        assert!(refused.contains("a.txt"), "{refused}");
        kept(&buffer, &paths[0], cx);
    }

    /// The same on an untitled document: `fileSave` refuses read-only before its untitled branch
    /// would ask for a file (`NppIO.cpp:1777-1792`), so no Save As panel opens.
    #[gpui::test]
    async fn character_set_does_not_save_an_untitled_read_only_edit(cx: &mut TestAppContext) {
        let (window, workspace) = window_on(Vec::new(), cx).await;
        let editor = active_editor(&workspace, cx);
        let buffer = buffer_of(&editor, cx);
        edit(&buffer, 0, "x", cx);
        cx.dispatch_action(window.into(), workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
        assert_eq!(
            buffer.read_with(cx, |b, _| b.capability()),
            Capability::Read
        );
        menu("IDM_FORMAT_WIN_1251", window, &workspace, cx);
        answer(cx, "Save Current Modification", "Yes");
        let refused = answer(cx, "read-only and cannot be saved", "OK");
        assert!(refused.contains("new 1"), "{refused}");
        assert!(!cx.did_prompt_for_new_path(), "no Save As panel");
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "x");
        assert!(buffer.read_with(cx, |b, _| b.is_dirty()));
    }

    /// Yes at a window close that is not the last refuses a read-only edit as `fileSave` does
    /// (`NppIO.cpp:1777-1787`), with no Save As panel, and the window stays with the edit
    /// (`:1277-1278`). With another window open, the native hook closes only this one
    /// (VIEW-WIN-1).
    #[gpui::test]
    async fn window_close_refuses_to_save_a_read_only_edit(cx: &mut TestAppContext) {
        let (_folder, paths, window, _workspace, buffer) =
            edited_then_read_only(&["a.txt"], cx).await;
        let app_state = cx.update(|cx| workspace::AppState::global(cx));
        cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
            .await
            .expect("another window");
        cx.run_until_parked();
        press_close_button(window, cx);
        answer(
            cx,
            &format!("Save file \"{}\" ?", paths[0].display()),
            "Yes",
        );
        answer(cx, "Save Failed - File is Read-Only", "OK");
        assert!(!cx.did_prompt_for_new_path(), "no Save As panel");
        assert!(!cx.has_pending_prompt(), "the close stopped");
        assert_eq!(cx.update(|cx| cx.windows().len()), 2, "the window stays");
        kept(&buffer, &paths[0], cx);
    }

    /// A window's close button answered No goes through, so the window count the close test
    /// checks would change had the close not stopped. With another window open, the native
    /// hook closes only this one (VIEW-WIN-1).
    #[gpui::test]
    async fn window_close_with_dont_save_closes(cx: &mut TestAppContext) {
        let (_folder, paths, window, _workspace, _buffer) =
            edited_then_read_only(&["a.txt"], cx).await;
        let app_state = cx.update(|cx| workspace::AppState::global(cx));
        cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
            .await
            .expect("another window");
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.windows().len()), 2);
        press_close_button(window, cx);
        answer(cx, "Save file", "No");
        run_until(cx, |cx| cx.update(|cx| cx.windows().len() == 1));
        assert!(
            window.update(cx, |_, _, _| ()).is_err(),
            "this window closed"
        );
        assert_eq!(std::fs::read(&paths[0]).expect("read"), b"a\n");
    }

    /// A file Tessera cannot write back as it read it opens read-only and the status bar says so:
    /// one it has no permission to write (Zed's `is_writable`, `buffer_store.rs:702-707`; Notepad++'s
    /// file attribute, `Buffer.cpp:519`, `533-536`), and ENC-EX-7's, with the reason.
    #[gpui::test]
    async fn unwritable_file_opens_read_only(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let locked = dir.join("locked.txt");
        std::fs::write(&locked, "a\n").expect("write");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o444)).expect("chmod");
        std::fs::write(dir.join("bad.txt"), b"\xEF\xBB\xBFa\xFF\n").expect("write");
        let (window, workspace) = window_on(vec![dir.join("bad.txt"), locked.clone()], cx).await;
        let show = |name: &str, cx: &mut TestAppContext| {
            let index = tab_named(name, &workspace, cx);
            window
                .update(cx, |_, window, cx| {
                    let pane = workspace.read(cx).active_pane().clone();
                    pane.update(cx, |pane, cx| {
                        pane.activate_item(index, true, true, window, cx)
                    });
                })
                .expect("window");
            cx.run_until_parked();
        };
        show("locked.txt", cx);
        let buffer = buffer_of(&active_editor(&workspace, cx), cx);
        assert_eq!(
            buffer
                .read_with(cx, |b, cx| b.file().map(|f| f.file_name(cx).to_string()))
                .as_deref(),
            Some("locked.txt")
        );
        assert_eq!(
            buffer.read_with(cx, |b, _| b.capability()),
            Capability::Read
        );
        run_until(cx, |cx| !status_labels(window, cx).is_empty());
        assert_eq!(
            status_labels(window, cx).first().map(String::as_str),
            Some("Read-Only")
        );
        show("bad.txt", cx);
        let first = status_labels(window, cx)
            .first()
            .cloned()
            .unwrap_or_default();
        assert!(
            first.starts_with("Read-Only: ") && first.contains("invalid UTF-8"),
            "{first}"
        );
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    }

    /// An editor opened while a character set reads the file again starts locked too: the
    /// command keeps the buffer, so closing the tab and opening the file again shows it in a new
    /// editor (Codex review of 7190fd0).
    #[gpui::test]
    async fn editor_opened_during_reinterpretation_starts_locked(cx: &mut TestAppContext) {
        let (_folder, path) = copy("cyrillic.txt", b"\xC0\xC1\xC2\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let door = crate::fs::gate::hold(&path);
        menu("IDM_FORMAT_WIN_1251", window, &workspace, cx);
        run_until(cx, |_| door.reached() >= 1);
        window
            .update(cx, |_, window, cx| {
                let pane = workspace.read(cx).active_pane().clone();
                pane.update(cx, |pane, cx| {
                    pane.close_active_item(&Default::default(), window, cx)
                        .detach()
                });
            })
            .expect("window");
        cx.run_until_parked();
        let opening = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(path.clone(), Default::default(), window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        opening.await.expect("opened");
        let fresh = active_editor(&workspace, cx);
        assert_eq!(
            buffer_of(&fresh, cx),
            buffer,
            "the command's buffer is shown again"
        );
        window
            .update(cx, |_, window, cx| {
                fresh.update(cx, |editor, cx| editor.insert("x", window, cx))
            })
            .expect("window");
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "ÀÁÂ\n");
        door.open();
        run_until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text() == "АБВ\n")
        });
    }

    /// Whatever reaches the buffer while the file is read again (an editor the lock missed, a
    /// plugin) is kept with its undo, and the encoding stays: the reload is abandoned (ADR 0016).
    #[gpui::test]
    async fn text_typed_during_reinterpretation_is_kept(cx: &mut TestAppContext) {
        let (_folder, path) = copy("cyrillic.txt", b"\xC0\xC1\xC2\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let before = encoding_label(&buffer, cx);
        let door = crate::fs::gate::hold(&path);
        menu("IDM_FORMAT_WIN_1251", window, &workspace, cx);
        run_until(cx, |_| door.reached() >= 1);
        edit(&buffer, 0, "x", cx);
        door.open();
        for _ in 0..5 {
            cx.run_until_parked();
            if cx.has_pending_prompt() {
                cx.simulate_prompt_answer("OK");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "xÀÁÂ\n");
        assert!(buffer.read_with(cx, |b, _| b.is_dirty()));
        assert!(buffer.read_with(cx, |b, _| b.peek_undo_stack().is_some()));
        assert_eq!(encoding_label(&buffer, cx), before);
    }

    /// A watcher reload whose read failed leaves no mark: a conversion made afterwards is dropped
    /// by File > Reload as any unsaved change is (`Buffer.cpp:1094-1137`; Codex review of f37bb7d).
    #[gpui::test]
    async fn unfinished_watcher_reload_never_keeps_a_later_conversion(cx: &mut TestAppContext) {
        let (_folder, path) = copy("lf.txt", b"a\nb\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        save(&project, &buffer, cx).await;
        // The watcher's reload finds no file and fails before reading it.
        std::fs::remove_file(&path).expect("remove");
        let reloads = watcher_reload(&buffer, cx);
        for _ in 0..3 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(*reloads.lock().expect("count"), 0, "the reload failed");
        std::fs::write(&path, b"a\nb\n").expect("write");
        menu("IDM_FORMAT_TOMAC", window, &workspace, cx);
        project
            .update(cx, |project, cx| {
                project.reload_buffers(HashSet::from_iter([buffer.clone()]), true, cx)
            })
            .await
            .expect("reloaded");
        cx.run_until_parked();
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));
        assert!(!buffer.read_with(cx, |b, _| b.is_dirty()));
    }

    /// A reload Zed abandons for an edit made while it read leaves the buffer as it was, so the
    /// document keeps its format and conversions too: Redo after it brings the conversion back
    /// (M2 plan, "Review of ticket 1": `abandoned_reload_keeps_the_old_binding`).
    #[gpui::test]
    async fn abandoned_reload_keeps_the_document(cx: &mut TestAppContext) {
        let (_folder, path) = copy("lf.txt", b"a\nb\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        menu("IDM_FORMAT_TOMAC", window, &workspace, cx);
        let door = crate::fs::gate::hold(&path);
        let reload = project.update(cx, |project, cx| {
            project.reload_buffers(HashSet::from_iter([buffer.clone()]), true, cx)
        });
        run_until(cx, |_| door.reached() >= 1);
        buffer.update(cx, |buffer, cx| buffer.undo(cx));
        door.open();
        reload.await.ok();
        cx.run_until_parked();
        assert_eq!(eol_label(&buffer, cx), Some("Unix (LF)"));
        buffer.update(cx, |buffer, cx| buffer.redo(cx));
        cx.run_until_parked();
        assert_eq!(eol_label(&buffer, cx), Some("Macintosh (CR)"));
    }

    /// Notepad++ runs one encoding command at a time (its UI thread): a second one while the
    /// first reads again is not taken, so the first's lock is never ended early (Codex review
    /// m1d, item 3).
    #[gpui::test]
    async fn second_encoding_command_waits_for_the_first(cx: &mut TestAppContext) {
        let (_folder, path) = copy("cyrillic.txt", b"\xC0\xC1\xC2\n");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        let door = crate::fs::gate::hold(&path);
        menu("IDM_FORMAT_WIN_1251", window, &workspace, cx);
        run_until(cx, |_| door.reached() >= 1);
        menu("IDM_FORMAT_WIN_1250", window, &workspace, cx);
        for _ in 0..3 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(door.reached(), 1, "the second command read nothing");
        let editor = active_editor(&workspace, cx);
        let type_x = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| editor.insert("x", window, cx))
                })
                .expect("window")
        };
        type_x(cx);
        assert_eq!(
            buffer.read_with(cx, |b, _| b.text()),
            "ÀÁÂ\n",
            "still locked"
        );
        door.open();
        run_until(cx, |cx| {
            buffer.read_with(cx, |buffer, _| buffer.text() == "АБВ\n")
        });
    }

    /// The status bar shows the active document's EOL and Notepad++ encoding name.
    #[gpui::test]
    async fn status_bar_shows_eol_and_encoding(cx: &mut TestAppContext) {
        let (_folder, path) = copy("cp1252.txt", &fixture("07-cp1252.txt"));
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| crate::open_in_new_window(vec![path], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let labels = |cx: &mut TestAppContext| {
            window
                .read_with(cx, |multi, cx| {
                    let status = multi
                        .workspace()
                        .read(cx)
                        .status_bar()
                        .read(cx)
                        .item_of_type::<DocumentStatus>()
                        .expect("Tessera's status item");
                    status.read(cx).labels(cx)
                })
                .expect("window")
        };
        run_until(cx, |cx| !labels(cx).is_empty());
        assert_eq!(labels(cx), ["Windows (CR LF)", "Windows-1252"]);
    }

    /// A file outside Tessera's data and temporary folders, where Zed's raw mutations are
    /// refused (ADR 0018): a copy or a trash that reached `Fs` would fail here.
    fn user_file(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir_in(std::env::current_dir().expect("cwd")).expect("folder");
        let path = folder.path().canonicalize().expect("canonical").join(name);
        std::fs::write(&path, bytes).expect("write");
        (folder, path)
    }

    fn title(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> String {
        workspace.read_with(cx, |workspace, cx| {
            let editor = workspace.active_item_as::<Editor>(cx).expect("an editor");
            editor.read(cx).buffer().read(cx).title(cx).to_string()
        })
    }

    /// Save a Copy As writes the bytes Save writes, through the door, and the document keeps its
    /// path, file, unsaved edits, format and title (`Buffer.cpp:1706-1710`).
    #[gpui::test]
    async fn save_a_copy_writes_what_save_writes_and_leaves_the_document(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;

        let bytes = fixture("10-utf16le-bom.txt");
        let (_folder, path) = user_file("a.txt", &bytes);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let (_window, workspace, buffer) = window_with(path.clone(), cx).await;
        let documents = registry(cx);
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let first = path.with_file_name("copy.txt");
        cx.update(|cx| crate::fs::save_copy(&buffer, &first, cx))
            .await
            .expect("copied");
        assert_eq!(std::fs::read(&first).expect("read"), bytes, "byte-exact");
        edit(&buffer, 0, "X", cx);
        let format = documents.format(buffer.entity_id());
        let second = path.with_file_name("second.txt");
        cx.update(|cx| crate::fs::save_copy(&buffer, &second, cx))
            .await
            .expect("copied");
        cx.run_until_parked();
        assert!(
            buffer.read_with(cx, |buffer, _| buffer.is_dirty()),
            "still unsaved"
        );
        assert_eq!(cx.update(|cx| abs_path(&buffer, cx)), Some(path.clone()));
        assert_eq!(documents.format(buffer.entity_id()), format);
        assert_eq!(title(&workspace, cx), "a.txt");
        assert_eq!(
            std::fs::read(&path).expect("read"),
            bytes,
            "source untouched"
        );
        assert_eq!(
            documents.claimant(&second, None),
            None,
            "a copy claims nothing"
        );
        save(&project, &buffer, cx).await;
        assert_eq!(
            std::fs::read(&path).expect("read"),
            std::fs::read(&second).expect("read"),
            "the copy holds what Save writes"
        );
        assert!(!buffer.read_with(cx, |buffer, _| buffer.is_dirty()));

        std::fs::remove_file(&path).expect("fixture deleted in another app");
        cx.update(external_change::check_all);
        run_until(cx, |cx| cx.has_pending_prompt());
        cx.simulate_prompt_answer("Yes");
        run_until(cx, |_| {
            matches!(
                documents.binding_of(buffer.entity_id()),
                Some(FileBinding::Absent { .. })
            )
        });
        let sibling = path.with_file_name("sibling.txt");
        cx.update(|cx| crate::fs::save_copy(&buffer, &sibling, cx))
            .await
            .expect("a copy to a fresh sibling");
        assert_eq!(
            std::fs::metadata(&sibling)
                .expect("new copy metadata")
                .permissions()
                .mode()
                & 0o100,
            0
        );
        assert!(
            !path.exists(),
            "the sibling is not the acknowledged destination"
        );
        cx.update(|cx| crate::fs::save_copy(&buffer, &path, cx))
            .await
            .expect("a copy back to the acknowledged destination");
        assert_eq!(
            std::fs::metadata(&path)
                .expect("recreated file metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        edit(&buffer, 0, "Y", cx);
        save(&project, &buffer, cx).await;
    }

    /// A copy onto a file another document has open is refused, as Save As is
    /// (`NppIO.cpp:2048-2055`); the file stays as it was.
    #[gpui::test]
    async fn save_a_copy_onto_another_documents_file_is_refused(cx: &mut TestAppContext) {
        let (_folder, a) = user_file("a.txt", b"a\n");
        let b = a.with_file_name("b.txt");
        std::fs::write(&b, b"b\n").expect("seed");
        let (_window, workspace, buffer) = window_with(a.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let _other = open(&project, &b, cx).await;
        let error = cx
            .update(|cx| crate::fs::save_copy(&buffer, &b, cx))
            .await
            .expect_err("refused")
            .to_string();
        assert!(error.contains(&b.display().to_string()), "{error}");
        assert!(error.contains("already open"), "{error}");
        assert_eq!(std::fs::read(&b).expect("read"), b"b\n");
    }

    /// A link to another document's file at the destination is that document's file: the copy
    /// is refused and the file stays as it was (`NppIO.cpp:2048-2055`).
    #[gpui::test]
    async fn save_a_copy_through_a_link_to_another_documents_file_is_refused(
        cx: &mut TestAppContext,
    ) {
        let (_folder, a) = user_file("a.txt", b"a\n");
        let b = a.with_file_name("b.txt");
        std::fs::write(&b, b"b\n").expect("seed");
        let link = a.with_file_name("link.txt");
        std::os::unix::fs::symlink(&b, &link).expect("link");
        let (_window, workspace, buffer) = window_with(a.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let _other = open(&project, &b, cx).await;
        cx.update(|cx| crate::fs::save_copy(&buffer, &link, cx))
            .await
            .expect_err("refused");
        assert_eq!(std::fs::read(&b).expect("read"), b"b\n");
    }

    /// Another program puts a link to another document's file at the destination after the copy
    /// checked its claims: the copy writes only to the file it checked, so it is refused, and the
    /// other document's file stays byte for byte as it was.
    #[gpui::test]
    async fn save_a_copy_never_writes_a_file_linked_in_after_its_check(cx: &mut TestAppContext) {
        let (_folder, a) = user_file("a.txt", b"a\n");
        let b = a.with_file_name("b.txt");
        std::fs::write(&b, b"b\n").expect("seed");
        let destination = a.with_file_name("copy.txt");
        let (_window, workspace, buffer) = window_with(a.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let _other = open(&project, &b, cx).await;
        let door = crate::fs::gate::hold_checked(&destination);
        let copying = cx.update(|cx| crate::fs::save_copy(&buffer, &destination, cx));
        run_until(cx, |_| door.reached() >= 1);
        std::os::unix::fs::symlink(&b, &destination).expect("a link appears");
        door.open();
        copying.await.expect_err("refused");
        assert_eq!(std::fs::read(&b).expect("read"), b"b\n");
    }

    /// Codex review of 79041cd, P1: the copy's destination is what its panel returned, frozen in
    /// that turn. A file another program puts where there was none, or swaps in for the file the
    /// user agreed to replace, before the background write takes the door, is never overwritten.
    #[gpui::test]
    async fn save_a_copy_writes_only_what_its_panel_approved(cx: &mut TestAppContext) {
        let (_folder, a) = user_file("a.txt", b"a\n");
        let (_window, _workspace, buffer) = window_with(a.clone(), cx).await;
        let swap_in = |at: &Path, bytes: &[u8]| {
            let staged = at.with_extension("incoming");
            std::fs::write(&staged, bytes).expect("write");
            std::fs::rename(&staged, at).expect("swapped in");
        };
        // No file at the panel: one that appears before the write stays.
        let fresh = a.with_file_name("fresh.txt");
        let door = crate::fs::gate::hold_writes(&fresh);
        let copying = cx.update(|cx| crate::fs::save_copy(&buffer, &fresh, cx));
        run_until(cx, |_| door.reached() >= 1);
        swap_in(&fresh, b"theirs\n");
        door.open();
        copying.await.expect_err("refused");
        assert_eq!(std::fs::read(&fresh).expect("read"), b"theirs\n");
        // The file the user agreed to replace: another file swapped in for it stays.
        let replaced = a.with_file_name("replaced.txt");
        std::fs::write(&replaced, b"approved\n").expect("seed");
        let door = crate::fs::gate::hold_writes(&replaced);
        let copying = cx.update(|cx| crate::fs::save_copy(&buffer, &replaced, cx));
        run_until(cx, |_| door.reached() >= 1);
        swap_in(&replaced, b"theirs\n");
        door.open();
        copying.await.expect_err("refused");
        assert_eq!(std::fs::read(&replaced).expect("read"), b"theirs\n");
        // Unchanged since its panel, the copy goes through.
        cx.update(|cx| crate::fs::save_copy(&buffer, &replaced, cx))
            .await
            .expect("copied");
        assert_eq!(std::fs::read(&replaced).expect("read"), b"a\n");
    }

    /// Final review, finding 2: Rename moves the file only into the folder its panel picked,
    /// bound in that turn. A folder, or a link to one, put at the picked folder's path before the
    /// move takes the door is never entered: the move is refused and the file stays.
    #[gpui::test]
    async fn rename_moves_only_into_the_folder_its_panel_picked(cx: &mut TestAppContext) {
        let (_folder, a) = user_file("a.txt", b"a\n");
        let sub = a.with_file_name("sub");
        let elsewhere = a.with_file_name("elsewhere");
        let picked = a.with_file_name("picked");
        std::fs::create_dir(&sub).expect("mkdir");
        std::fs::create_dir(&elsewhere).expect("mkdir");
        let to = sub.join("b.txt");
        let (_window, workspace, buffer) = window_with(a.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let swaps: [&dyn Fn(); 2] = [
            &|| std::fs::create_dir(&sub).expect("their folder"),
            &|| std::os::unix::fs::symlink(&elsewhere, &sub).expect("their link"),
        ];
        for swap in swaps {
            let door = crate::fs::gate::hold_checked(&a);
            let renaming = cx.update(|cx| crate::fs::rename(&buffer, &project, &to, cx));
            run_until(cx, |_| door.reached() >= 1);
            std::fs::rename(&sub, &picked).expect("the picked folder moves away");
            swap();
            door.open();
            renaming.await.expect_err("refused");
            assert_eq!(std::fs::read(&a).expect("kept"), b"a\n");
            assert!(!to.exists(), "nothing entered what was swapped in");
            assert!(!elsewhere.join("b.txt").exists());
            assert!(!picked.join("b.txt").exists());
            // Put back as it was for the next swap.
            if sub.is_symlink() {
                std::fs::remove_file(&sub).expect("unlink");
            } else {
                std::fs::remove_dir(&sub).expect("rmdir");
            }
            std::fs::rename(&picked, &sub).expect("put back");
        }
        // Unchanged since its panel, the move goes through.
        cx.update(|cx| crate::fs::rename(&buffer, &project, &to, cx))
            .await
            .expect("renamed");
        assert_eq!(std::fs::read(&to).expect("moved"), b"a\n");
        assert!(!a.exists());
    }

    /// Following another editor's rename changes the entry, while its in-place edit still
    /// requires approval because the buffer never read those bytes (MAC-SAVE-2).
    #[gpui::test]
    async fn following_a_rename_keeps_the_last_read_revision(cx: &mut TestAppContext) {
        let (_folder, path) = user_file("a.txt", b"opened\n");
        let moved = path.with_file_name("renamed.txt");
        let (_window, workspace, buffer) = window_with(path.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let documents = registry(cx);
        let opened = documents
            .binding_of(buffer.entity_id())
            .expect("load binding");
        let later = std::fs::metadata(&path)
            .expect("loaded file")
            .modified()
            .expect("original time")
            + std::time::Duration::from_secs(60);
        edit(&buffer, 0, "mine ", cx);
        std::fs::write(&path, b"theirs\n").expect("another editor's write");
        std::fs::File::options()
            .write(true)
            .open(&path)
            .expect("fixture handle")
            .set_modified(later)
            .expect("new revision");
        std::fs::rename(&path, &moved).expect("renamed externally");
        let observed = FileBinding::destination(&moved).expect("file at its new name");
        assert_ne!(
            opened.revision(),
            observed.revision(),
            "different revisions"
        );

        // Deliver the path change Zed would report for the same file.
        let (worktree, path) = project
            .update(cx, |project, cx| {
                project.find_or_create_worktree(&moved, false, cx)
            })
            .await
            .expect("renamed file's worktree");
        buffer.update(cx, |buffer, cx| {
            let old = project::File::from_dyn(buffer.file()).expect("file handle");
            let file = Arc::new(project::File {
                worktree,
                path,
                entry_id: None,
                ..old.clone()
            });
            buffer.file_updated(file, cx);
        });
        cx.update(|cx| documents.file_changed(&buffer, cx));
        let followed = documents
            .binding_of(buffer.entity_id())
            .expect("followed binding");
        assert!(
            same_entry(&followed, &observed),
            "the binding follows its name"
        );
        assert_eq!(
            followed.revision(),
            opened.revision(),
            "the rename cannot approve bytes never read"
        );

        let save = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        let error = save.await.expect_err("unapproved revision").to_string();
        assert!(error.contains("modified on disk"), "{error}");
        assert_eq!(std::fs::read(&moved).expect("external file"), b"theirs\n");
        assert_eq!(
            buffer.read_with(cx, |buffer, _| buffer.text()),
            "mine opened\n"
        );
        assert!(buffer.read_with(cx, |buffer, _| buffer.has_unsaved_edits()));
    }

    /// A copy onto the document's own file through another name (a link to it) replaces the file
    /// the document is bound to, so the document is bound to the file written: its next Save goes
    /// through (`NppIO.cpp:2053` lets a copy go onto the current file).
    #[gpui::test]
    async fn save_a_copy_onto_its_own_file_through_a_link_keeps_save_working(
        cx: &mut TestAppContext,
    ) {
        let (_folder, a) = user_file("a.txt", b"a\n");
        let alias = a.with_file_name("alias.txt");
        std::os::unix::fs::symlink(&a, &alias).expect("link");
        let (_window, workspace, buffer) = window_with(a.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        edit(&buffer, 0, "x", cx);
        cx.update(|cx| crate::fs::save_copy(&buffer, &alias, cx))
            .await
            .expect("copied onto its own file");
        assert_eq!(std::fs::read(&a).expect("read"), b"xa\n");
        edit(&buffer, 0, "y", cx);
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&a).expect("read"), b"yxa\n");
        assert!(
            std::fs::symlink_metadata(&alias)
                .expect("link")
                .file_type()
                .is_symlink(),
            "the link stays a link"
        );
    }

    /// Codex on d82a7e1, P1: another program points the destination link at the document's own
    /// file just while the copy checks its claims, then back at another document's file. The
    /// claims are checked against the file the copy bound, never a path looked up again, so the
    /// other document's file stays byte for byte as it was.
    #[gpui::test]
    async fn save_a_copy_never_takes_its_own_files_exemption_from_a_flipped_link(
        cx: &mut TestAppContext,
    ) {
        let (_folder, a) = user_file("a.txt", b"a\n");
        let b = a.with_file_name("b.txt");
        std::fs::write(&b, b"b\n").expect("seed");
        let alias = a.with_file_name("alias.txt");
        std::os::unix::fs::symlink(&b, &alias).expect("link");
        let (_window, workspace, buffer) = window_with(a.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let _other = open(&project, &b, cx).await;
        let point = |target: &Path| {
            let staged = alias.with_file_name("alias.next");
            std::os::unix::fs::symlink(target, &staged).expect("a new link");
            std::fs::rename(&staged, &alias).expect("swapped in");
        };
        let bound = crate::fs::gate::hold_bound(&alias);
        let checked = crate::fs::gate::hold_checked(&alias);
        let done = Arc::new(AtomicBool::new(false));
        let copying = {
            let copy = cx.update(|cx| crate::fs::save_copy(&buffer, &alias, cx));
            let done = done.clone();
            cx.spawn(async move |_| {
                let result = copy.await;
                done.store(true, Ordering::SeqCst);
                result
            })
        };
        run_until(cx, |_| bound.reached() >= 1);
        point(&a);
        bound.open();
        run_until(cx, |_| {
            checked.reached() >= 1 || done.load(Ordering::SeqCst)
        });
        point(&b);
        checked.open();
        copying.await.expect_err("refused");
        assert_eq!(std::fs::read(&b).expect("read"), b"b\n");
    }

    /// Codex on d82a7e1, P2: a copy through a link to the document's own file, a Save, and a
    /// second copy through the same link: both copies go through, and so does the Save.
    #[gpui::test]
    async fn save_a_copy_through_a_link_twice_with_a_save_between(cx: &mut TestAppContext) {
        let (_folder, a) = user_file("a.txt", b"a\n");
        let alias = a.with_file_name("alias.txt");
        std::os::unix::fs::symlink(&a, &alias).expect("link");
        let (_window, workspace, buffer) = window_with(a.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        edit(&buffer, 0, "x", cx);
        cx.update(|cx| crate::fs::save_copy(&buffer, &alias, cx))
            .await
            .expect("the first copy");
        edit(&buffer, 0, "y", cx);
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&a).expect("read"), b"yxa\n");
        edit(&buffer, 0, "z", cx);
        cx.update(|cx| crate::fs::save_copy(&buffer, &alias, cx))
            .await
            .expect("the second copy");
        assert_eq!(std::fs::read(&a).expect("read"), b"zyxa\n");
        edit(&buffer, 0, "w", cx);
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&a).expect("read"), b"wzyxa\n");
    }

    /// Codex on 97c9b96, P1: two windows on one path, the second opened after another program
    /// replaced the file. Each document keeps the binding of its own read: the second window's
    /// read never rebinds the first, so a copy from the first through a link to the replacement,
    /// the second document's file, is refused and that file stays byte for byte as it was.
    #[gpui::test]
    async fn save_a_copy_never_takes_another_windows_read_as_its_own(cx: &mut TestAppContext) {
        let (_folder, a) = user_file("a.txt", b"a\n");
        let app_state = crate::tests::real_app_state(cx);
        let (_first_window, _first_workspace, first) =
            window_in(app_state.clone(), a.clone(), cx).await;
        // Unsaved, so Zed's watcher does not read the replacement into it.
        edit(&first, 0, "x", cx);
        let incoming = a.with_file_name("incoming");
        std::fs::write(&incoming, b"theirs\n").expect("write");
        std::fs::rename(&incoming, &a).expect("replace");
        let (_second_window, _second_workspace, second) = window_in(app_state, a.clone(), cx).await;
        assert_ne!(first.entity_id(), second.entity_id(), "two documents");
        let alias = a.with_file_name("alias.txt");
        std::os::unix::fs::symlink(&a, &alias).expect("link");
        cx.update(|cx| crate::fs::save_copy(&first, &alias, cx))
            .await
            .expect_err("refused");
        assert_eq!(std::fs::read(&a).expect("read"), b"theirs\n");
    }

    /// Move to Recycle Bin trashes the file, closes the document's tabs and drops its claim,
    /// where Zed's raw trash of the same path is refused (ADR 0018).
    #[gpui::test]
    async fn trash_moves_the_file_closes_its_tabs_and_releases_the_claim(cx: &mut TestAppContext) {
        let (_folder, path) = user_file("a.txt", b"a\n");
        let (_window, workspace, buffer) = window_with(path.clone(), cx).await;
        // Dropped before the folder, so the file is back from the Trash even if this test fails.
        let restorer = crate::fs::TrashRestorer::new(cx);
        let documents = registry(cx);
        let fs = workspace.read_with(cx, |workspace, cx| {
            workspace.project().read(cx).fs().clone()
        });
        fs.trash(&path, Default::default())
            .await
            .expect_err("a raw trash is refused");
        assert!(documents.claimant(&path, None).is_some());
        cx.update(|cx| crate::fs::trash(&buffer, cx))
            .await
            .expect("trashed");
        let gone = !path.exists();
        assert_eq!(restorer.restore(), std::slice::from_ref(&path));
        assert!(gone, "the file left its folder");
        assert!(path.exists(), "and came back from the Trash");
        // The last tab's place goes to a new untitled document (VIEW-CLOSE-1 rule 6).
        run_until(cx, |cx| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .items(cx)
                    .all(|item| item.project_path(cx).is_none())
            })
        });
        assert_eq!(
            documents.claimant(&path, None),
            None,
            "the claim is released"
        );
    }

    /// A file replaced outside Tessera since its read is not the document's file: trashing it is
    /// refused and the document stays open.
    #[gpui::test]
    async fn trash_is_refused_for_a_file_replaced_outside_tessera(cx: &mut TestAppContext) {
        let (_folder, path) = user_file("a.txt", b"a\n");
        let (_window, _workspace, buffer) = window_with(path.clone(), cx).await;
        let documents = registry(cx);
        // Unsaved, so Zed's watcher does not read the replacement into it.
        edit(&buffer, 0, "x", cx);
        let incoming = path.with_file_name("incoming");
        std::fs::write(&incoming, b"theirs").expect("write");
        std::fs::rename(&incoming, &path).expect("replace");
        let error = cx
            .update(|cx| crate::fs::trash(&buffer, cx))
            .await
            .expect_err("refused")
            .to_string();
        assert!(error.contains("changed on disk"), "{error}");
        assert!(error.contains("a.txt"), "{error}");
        assert_eq!(std::fs::read(&path).expect("read"), b"theirs");
        assert!(documents.claimant(&path, None).is_some(), "still open");
    }

    /// Another program renames the document's file away and puts its own at the name after the
    /// trash checked the file: the file that reaches the Trash is checked once it is moved, so the
    /// other program's file never goes there, and both files stay where they are.
    #[gpui::test]
    async fn trash_never_sends_a_file_swapped_in_after_its_check(cx: &mut TestAppContext) {
        let (folder, path) = user_file("a.txt", b"a\n");
        let (_window, _workspace, buffer) = window_with(path.clone(), cx).await;
        let restorer = crate::fs::TrashRestorer::new(cx);
        let documents = registry(cx);
        let door = crate::fs::gate::hold_checked(&path);
        let trashing = cx.update(|cx| crate::fs::trash(&buffer, cx));
        run_until(cx, |_| door.reached() >= 1);
        let moved = path.with_file_name("moved.txt");
        std::fs::rename(&path, &moved).expect("move away");
        std::fs::write(&path, b"theirs").expect("replace");
        door.open();
        let result = trashing.await;
        let restored = restorer.restore();
        assert_eq!(restored, Vec::<PathBuf>::new(), "nothing reached the Trash");
        let error = result.expect_err("refused").to_string();
        assert!(error.contains("changed on disk"), "{error}");
        assert_eq!(std::fs::read(&path).expect("read"), b"theirs");
        assert_eq!(std::fs::read(&moved).expect("read"), b"a\n");
        let mut names: Vec<_> = std::fs::read_dir(folder.path())
            .expect("list")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["a.txt", "moved.txt"], "nothing left beside them");
        assert!(documents.claimant(&path, None).is_some(), "still open");
    }

    /// Codex on d82a7e1, P2: a document opened through a relative link in its target's folder
    /// trashes the link, and the target stays.
    #[gpui::test]
    async fn trash_takes_a_relative_link_in_the_same_folder(cx: &mut TestAppContext) {
        let (folder, real) = user_file("real.txt", b"a\n");
        let link = real.with_file_name("link.txt");
        std::os::unix::fs::symlink("real.txt", &link).expect("link");
        let (_window, _workspace, buffer) = window_with(link.clone(), cx).await;
        let restorer = crate::fs::TrashRestorer::new(cx);
        cx.update(|cx| crate::fs::trash(&buffer, cx))
            .await
            .expect("trashed");
        let names: Vec<_> = std::fs::read_dir(folder.path())
            .expect("list")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(restorer.restore(), std::slice::from_ref(&link));
        assert_eq!(names, ["real.txt"], "the link went, its target stayed");
        assert_eq!(std::fs::read(&real).expect("read"), b"a\n");
    }

    /// Guard: a test's Move to Recycle Bin never reaches the user's own Trash (`~/.Trash`); every
    /// [`crate::fs::TrashRestorer`] fails its test on the same check.
    #[gpui::test]
    async fn a_test_trash_never_reaches_the_users_trash(cx: &mut TestAppContext) {
        let (_folder, path) = user_file("guard.txt", b"a\n");
        let (_window, _workspace, buffer) = window_with(path.clone(), cx).await;
        let restorer = crate::fs::TrashRestorer::new(cx);
        cx.update(|cx| crate::fs::trash(&buffer, cx))
            .await
            .expect("trashed");
        let at = restorer.trashed_at();
        let reached: Vec<_> = at
            .iter()
            .filter(|at| crate::fs::in_the_users_trash(at))
            .cloned()
            .collect();
        assert_eq!(restorer.restore(), std::slice::from_ref(&path));
        assert_eq!(at.len(), 1, "{at:?}");
        assert_eq!(reached, Vec::<PathBuf>::new(), "reached the user's Trash");
        assert!(at[0].starts_with(crate::fs::test_trash()), "{at:?}");
    }

    /// Another claim on the file (a second window loading it) refuses the trash.
    #[gpui::test]
    async fn trash_is_refused_while_another_claims_the_file(cx: &mut TestAppContext) {
        let (_folder, path) = user_file("a.txt", b"a\n");
        let (_window, _workspace, buffer) = window_with(path.clone(), cx).await;
        let documents = registry(cx);
        let _loading = documents.loading(&path);
        let error = cx
            .update(|cx| crate::fs::trash(&buffer, cx))
            .await
            .expect_err("refused")
            .to_string();
        assert!(error.contains("also open"), "{error}");
        assert_eq!(std::fs::read(&path).expect("read"), b"a\n");
    }

    #[gpui::test]
    async fn twin_window_reload_prefers_forced_and_isolates_armed_vs_watched(
        cx: &mut TestAppContext,
    ) {
        let (_folder, path) = user_file("twin.txt", b"initial\n");
        let app_state = crate::tests::real_app_state(cx);
        let (_w1, _ws1, b1) = window_in(app_state.clone(), path.clone(), cx).await;
        let (_w2, _ws2, b2) = window_in(app_state, path.clone(), cx).await;
        let documents = registry(cx);
        let id1 = b1.entity_id();
        let id2 = b2.entity_id();
        let (_, binding) = safe_save::read_bound(&path).expect("binding");

        // 1. Forced encoding reload vs unarmed watched twin: test BOTH worker completion orders
        // (watcher worker finishing BEFORE forced worker, AND forced finishing before watcher).
        let cp1252 = CodePage::new(1252).expect("1252");
        let forced = LoadOptions {
            autodetect: false,
            ..load_options(Encoding::CodePage(cp1252))
        };
        for (forced_id, watched_buf) in [(id1, &b2), (id2, &b1)] {
            // Order A: watcher initiates first, forced initiates second; watcher finishes FIRST.
            documents.watched(watched_buf);
            let watched_claim = documents.claim_reload(&path);
            assert!(documents.force_next_reload(forced_id, Some(forced)));
            let forced_claim = documents.claim_reload(&path);
            assert!(
                documents
                    .reload(
                        &path,
                        b"external\n".to_vec(),
                        binding.clone(),
                        watched_claim
                    )
                    .is_err(),
                "watcher finishing first must be refused and must not steal twin's forced options"
            );
            let (decoded, _) = documents
                .reload(&path, b"caf\xe9\n".to_vec(), binding.clone(), forced_claim)
                .expect("forced reload finishing second must still succeed with its own claim");
            assert_eq!(
                std::str::from_utf8(&decoded[BOM.len()..]).expect("utf8"),
                "café\n"
            );

            // Order B: watcher initiates first, forced initiates second; forced finishes FIRST.
            documents.watched(watched_buf);
            let watched_claim = documents.claim_reload_for(watched_buf.entity_id(), &path);
            assert!(documents.force_next_reload(forced_id, Some(forced)));
            let forced_claim = documents.claim_reload_for(forced_id, &path);
            let (decoded, _) = documents
                .reload(&path, b"caf\xe9\n".to_vec(), binding.clone(), forced_claim)
                .expect("forced reload finishing first must succeed");
            assert_eq!(
                std::str::from_utf8(&decoded[BOM.len()..]).expect("utf8"),
                "café\n"
            );
            assert!(
                documents
                    .reload(
                        &path,
                        b"external\n".to_vec(),
                        binding.clone(),
                        watched_claim
                    )
                    .is_err(),
                "watcher finishing second must still be refused"
            );

            // Order C (out-of-enqueue-order): forced initiates FIRST, watched claims FIRST.
            assert!(documents.force_next_reload(forced_id, Some(forced)));
            documents.watched(watched_buf);
            let watched_claim = documents.claim_reload_for(watched_buf.entity_id(), &path);
            let forced_claim = documents.claim_reload_for(forced_id, &path);
            assert!(
                documents
                    .reload(
                        &path,
                        b"external\n".to_vec(),
                        binding.clone(),
                        watched_claim
                    )
                    .is_err(),
                "out-of-order watched claim must never steal twin's Forced authorization"
            );
            let (decoded, _) = documents
                .reload(&path, b"caf\xe9\n".to_vec(), binding.clone(), forced_claim)
                .expect("forced twin keeps its own encoding after out-of-order watched claim");
            assert_eq!(
                std::str::from_utf8(&decoded[BOM.len()..]).expect("utf8"),
                "café\n"
            );
        }

        // 2. Armed twin vs unarmed watched twin: both completion orders stay isolated.
        for (armed_id, watched_buf) in [(id1, &b2), (id2, &b1)] {
            documents.watched(watched_buf);
            let watched_claim = documents.claim_reload(&path);
            documents.arm_reload(armed_id);
            let armed_claim = documents.claim_reload(&path);
            // Armed finishes first, watched finishes second.
            assert!(
                documents
                    .reload(
                        &path,
                        b"external-1\n".to_vec(),
                        binding.clone(),
                        armed_claim
                    )
                    .is_ok(),
                "armed twin's user-approved reload must succeed"
            );
            assert!(
                documents
                    .reload(
                        &path,
                        b"external-1\n".to_vec(),
                        binding.clone(),
                        watched_claim
                    )
                    .is_err(),
                "watched twin's watcher reload must be refused even after armed twin completes"
            );
            cx.update(|cx| documents.reloaded(if armed_id == id1 { &b1 } else { &b2 }, cx));
        }
    }

    fn wait_until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("condition never held");
    }

    #[gpui::test]
    async fn save_as_succeeds_on_dirty_read_only_document(cx: &mut TestAppContext) {
        let (_folder, path) = user_file("ro.txt", b"original\n");
        let dest = path.with_file_name("ro-copy.txt");
        let (window, workspace, buffer) = window_with(path.clone(), cx).await;
        buffer.update(cx, |buf, cx| {
            buf.edit([(0..0, "edited ")], None, cx);
            buf.set_capability(Capability::Read, cx);
        });
        cx.run_until_parked();

        // Plain Save on a dirty read-only document is refused.
        cx.dispatch_action(window.into(), workspace::Save { save_intent: None });
        wait_until(cx, |cx| cx.has_pending_prompt());
        let (title, _) = cx.pending_prompt().expect("read-only refusal");
        assert!(title.contains("Read-Only"), "{title}");
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();

        // SaveIntent::SaveAs on the same dirty read-only document MUST proceed to the save path panel.
        cx.dispatch_action(
            window.into(),
            workspace::Save {
                save_intent: Some(SaveIntent::SaveAs),
            },
        );
        wait_until(cx, |cx| cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection({
            let dest = dest.clone();
            move |_| Some(dest.clone())
        });
        wait_until(cx, |_| {
            std::fs::read(&dest).as_deref().ok() == Some(&b"edited original\n"[..])
        });
        assert!(
            !cx.has_pending_prompt(),
            "SaveAs on dirty read-only document must not show Read-Only refusal"
        );
        let _ = workspace;
    }

    #[gpui::test]
    async fn skipped_watcher_reload_does_not_override_later_forced_encoding(
        cx: &mut TestAppContext,
    ) {
        let (_folder, path) = user_file("watched-skip.txt", b"caf\xe9\n");
        let (_window, _workspace, buffer) = window_with(path.clone(), cx).await;
        let documents = registry(cx);
        let id = buffer.entity_id();
        let (_, binding) = safe_save::read_bound(&path).expect("binding");

        // Watcher fires, then the user edits before `project.rs`'s reload task runs so the
        // watcher reload is skipped. Without retiring the stale `Watched` trigger, a later
        // encoding change (`force_next_reload`) would consume `Watched` ahead of `Forced`.
        documents.watched(&buffer);
        buffer.update(cx, |buf, cx| {
            buf.edit([(0..0, "x")], None, cx);
        });
        cx.run_until_parked();

        let cp1252 = CodePage::new(1252).expect("1252");
        let forced = LoadOptions {
            autodetect: false,
            ..load_options(Encoding::CodePage(cp1252))
        };
        assert!(documents.force_next_reload(id, Some(forced)));
        let claim = documents.claim_reload_for(id, &path);
        let (decoded, _) = documents
            .reload(&path, b"caf\xe9\n".to_vec(), binding, claim)
            .expect("forced encoding reload must not be hijacked by a skipped watcher claim");
        assert_eq!(
            std::str::from_utf8(&decoded[BOM.len()..]).expect("utf8"),
            "café\n"
        );
    }

    #[gpui::test]
    async fn open_path_prompt_preserves_new_window_mode(cx: &mut TestAppContext) {
        let (_folder, path) = user_file("open-mode.txt", b"hello\n");
        let (app_state, multi_window, project) = window(cx).await;
        let workspace = multi_window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("workspace");
        let fs = app_state.fs.clone();

        for (mode, expect_new_window) in [
            (workspace::OpenPathPromptMode::CurrentWindow, false),
            (workspace::OpenPathPromptMode::NewWindow, true),
        ] {
            let chosen = path.clone();
            let rx = multi_window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.prompt_for_open_path(
                            gpui::PathPromptOptions {
                                files: true,
                                directories: false,
                                multiple: false,
                                prompt: None,
                            },
                            project::DirectoryLister::Local(project.clone(), fs.clone()),
                            mode,
                            window,
                            cx,
                        )
                    })
                })
                .expect("prompt");
            cx.run_until_parked();
            cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
            let result = rx.await.expect("channel").expect("selected");
            assert_eq!(result.paths, vec![path.clone()]);
            assert_eq!(
                result.open_in_new_window, expect_new_window,
                "prompt mode must preserve open_in_new_window"
            );
        }
    }
}
