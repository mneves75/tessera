//! Notepad++'s identity of each open document (docs/specs/m1-encodings/plan.md, Spine): its
//! UniMode, code page, EOL mode and the breaks whose ending differs from it, kept per buffer
//! while Zed's rope holds UTF-8 text with LF breaks only.
//!
//! `TesseraFs` calls the doors below. A read decodes with `npp_core::doc::load` and hands Zed the
//! text behind a UTF-8 BOM, which skips Zed's own detection and keeps the buffer's `has_bom`
//! set, so every save of that buffer comes back BOM-tagged through `Fs::write`. The buffer adopts
//! the decoded format when Zed adds or reloads it with exactly the decoded text. A save finds its
//! format by matching its text to one of the buffer's recent snapshots; a save that matches none,
//! or that reaches a path no buffer claims, is refused, never guessed.

use std::{
    collections::{HashMap, VecDeque},
    hash::{Hash as _, Hasher as _},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use editor::Editor;
use gpui::{App, Context, Entity, EntityId, Global, Subscription, Window};
use language::{Buffer, BufferEvent, Capability};
use npp_core::{
    codepage::CodePage,
    doc::{self, DecodeError, Encoding, Eol, Format, LoadOptions, UniMode},
};
use project::buffer_store::{BufferStore, BufferStoreEvent};
use rope::Rope;
use text::{Anchor, BufferSnapshot, ToOffset as _};
use ui::prelude::*;
use workspace::{StatusItemView, Workspace, item::ItemHandle};

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// `defaultCodepage()` until M7 reads it from config.xml: 1252, never this Mac's locale
/// (ENC-SYS-1, `Parameters.h:1706-1715`).
const DEFAULT_CODE_PAGE: u32 = 1252;

/// How many of a buffer's latest texts a save may match (plan, "CR-only, lone CR, mixed").
const SNAPSHOTS: usize = 8;

/// Decoded reads waiting for a buffer to adopt them. Project search reads through `open_sync`
/// too and never makes a buffer, so the oldest are dropped past this many.
const PENDING_READS: usize = 64;

/// ENC-LOAD-1 with Preferences > MISC > Autodetect character encoding on, as Notepad++ ships.
fn load_options(encoding: Encoding) -> LoadOptions {
    LoadOptions {
        encoding,
        autodetect: true,
        default_code_page: CodePage::new(DEFAULT_CODE_PAGE).expect("1252 has a table"),
    }
}

/// What a read door decoded for a path, until a buffer with that text adopts it.
struct Read {
    path: PathBuf,
    text: TextId,
    /// The format that writes the text back, or None when Rust text cannot hold the bytes.
    format: Option<Format>,
    /// Why the document opens read-only (ENC-EX-7), if it does.
    read_only: Option<String>,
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
    path: PathBuf,
    /// The mode, code page and EOL mode; `exceptions` is left empty here.
    format: Option<Format>,
    /// The breaks that differ from the EOL mode, each anchored to its `\n`, so edits elsewhere move
    /// them, deleting the break drops it and undoing the deletion brings it back.
    exceptions: Vec<(Anchor, Eol)>,
    read_only: Option<String>,
    /// The buffer's latest texts, newest last.
    snapshots: VecDeque<BufferSnapshot>,
    /// The bytes Tessera last wrote for it and the format, exceptions placed, that wrote them.
    written: Option<(TextId, Format)>,
    /// An anchor in the text the buffer was first built from: no undo can remove that text, so a
    /// conversion marker placed on it never overlaps an undoable edit (plan, ticket 1 results).
    base: Option<Anchor>,
    /// Edit > EOL Conversion, oldest first.
    conversions: Vec<Conversion>,
}

/// One EOL conversion: every break takes `eol` (`NppCommands.cpp:2974-2992`, `SCI_CONVERTEOLS`).
struct Conversion {
    eol: Eol,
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
    /// The format that writes `snapshot`'s text, with its exceptions where they are now.
    fn format_at(&self, snapshot: &BufferSnapshot) -> Option<Format> {
        let mut format = self.format.clone()?;
        // Undo is last in, first out, so the newest conversion that applies decides; after it no
        // break differs from its EOL.
        if let Some(conversion) = self
            .conversions
            .iter()
            .rev()
            .find(|conversion| conversion.applies(snapshot))
        {
            format.eol = Some(conversion.eol);
            return Some(format);
        }
        let mut exceptions: Vec<(usize, Eol)> = self
            .exceptions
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
    /// A BOM-tagged save reached a path no open document claims (Save As of an opened file
    /// until ticket 6).
    Unclaimed(PathBuf),
    /// The text matches none of the document's recent snapshots.
    Unmatched(PathBuf),
    /// The document opened read-only (ENC-EX-7).
    ReadOnly(PathBuf, String),
    /// A save without the tag reached a document's path, so its format would be lost.
    Untagged(PathBuf),
    /// The text cannot be written in the document's format.
    Unencodable(PathBuf, String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Unclaimed(path) => write!(
                f,
                "“{}” is not a document Tessera opened, so its encoding is unknown. It was not saved",
                path.display()
            ),
            Refusal::Unmatched(path) => write!(
                f,
                "“{}” changed while it was being saved. It was not saved",
                path.display()
            ),
            Refusal::ReadOnly(path, reason) => write!(
                f,
                "“{}” is open read-only: {reason}. It was not saved",
                path.display()
            ),
            Refusal::Untagged(path) => write!(
                f,
                "“{}” would have been saved without its encoding and line endings. It was not saved",
                path.display()
            ),
            Refusal::Unencodable(path, reason) => write!(
                f,
                "“{}” cannot be written in its encoding ({reason}). It was not saved",
                path.display()
            ),
        }
    }
}

#[derive(Default)]
struct State {
    reads: VecDeque<Read>,
    documents: HashMap<EntityId, Document>,
}

/// The registry, shared by `TesseraFs` (its doors run on background threads) and the app.
#[derive(Default)]
pub struct Documents(Mutex<State>);

impl Documents {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Every update leaves the maps whole; a panic elsewhere does not poison them.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `open_sync`: every text read decodes (plan, "Read doors").
    pub fn open(&self, path: &Path, bytes: &[u8]) -> Vec<u8> {
        self.decode(path, bytes, Encoding::Undecided, None)
    }

    /// `load_bytes`: a path an open document claims is decoded from that document's code page
    /// (ENC-RELOAD-1); any other path (an image) gets its bytes as they are.
    ///
    /// Zed reloads a file after some of Tessera's own saves (a watcher event that arrives after a
    /// later save). Notepad++ never reloads its own save, so bytes that are exactly what Tessera
    /// last wrote keep the format that wrote them instead of being detected again (an EOL mode
    /// re-read from a file whose first break is an exception would change).
    pub fn reload(&self, path: &Path, bytes: Vec<u8>) -> Vec<u8> {
        let claimed = self
            .lock()
            .documents
            .values()
            .find(|document| document.path == path)
            .map(|document| {
                let kept = document
                    .written
                    .as_ref()
                    .filter(|(written, _)| *written == TextId::of_bytes(&bytes))
                    .map(|(_, format)| format.clone());
                let code_page = document.format.as_ref().and_then(|format| format.code_page);
                (code_page, kept)
            });
        match claimed {
            None => bytes,
            Some((code_page, kept)) => self.decode(
                path,
                &bytes,
                code_page.map_or(Encoding::Undecided, Encoding::CodePage),
                kept,
            ),
        }
    }

    fn decode(
        &self,
        path: &Path,
        bytes: &[u8],
        encoding: Encoding,
        kept: Option<Format>,
    ) -> Vec<u8> {
        let loaded = doc::load(bytes, &load_options(encoding));
        let (text, format, read_only) = match loaded {
            Ok(loaded)
                if kept.as_ref().is_some_and(|kept| {
                    doc::encode(&loaded.text, kept).is_ok_and(|written| written == bytes)
                }) =>
            {
                (loaded.text, kept, None)
            }
            Ok(loaded) if loaded.lossless => (loaded.text, Some(loaded.format), None),
            Ok(loaded) => {
                let reason = format!(
                    "saving it as {} would change its bytes",
                    encoding_name(&loaded.format)
                );
                (loaded.text, Some(loaded.format), Some(reason))
            }
            Err(error) => (lossy_text(bytes, &error), None, Some(error.to_string())),
        };
        let mut state = self.lock();
        state.reads.retain(|read| read.path != path);
        if state.reads.len() >= PENDING_READS {
            state.reads.pop_front();
        }
        state.reads.push_back(Read {
            path: path.to_path_buf(),
            text: TextId::of(&text),
            format,
            read_only,
        });
        drop(state);
        [BOM, text.as_bytes()].concat()
    }

    /// The bytes a save writes to `path`. A BOM-tagged save is a document's: its text is matched
    /// to a snapshot and written in that document's format. An untagged one is written as it is,
    /// unless a document claims the path.
    pub fn outgoing(&self, path: &Path, bytes: Vec<u8>) -> Result<Vec<u8>, Refusal> {
        let mut state = self.lock();
        let mut claims = state
            .documents
            .values_mut()
            .filter(|document| document.path == path)
            .peekable();
        let Some(tagged) = bytes.strip_prefix(BOM) else {
            return match claims.peek() {
                Some(_) => Err(Refusal::Untagged(path.to_path_buf())),
                None => Ok(bytes),
            };
        };
        if claims.peek().is_none() {
            return Err(Refusal::Unclaimed(path.to_path_buf()));
        }
        // Zed expands each LF to CR LF when its line ending is Windows (`.editorconfig`,
        // `worktree.rs:1878`); the rope itself never holds a CR.
        let text = String::from_utf8_lossy(tagged).replace("\r\n", "\n");
        for document in claims {
            let Some(snapshot) = document
                .snapshots
                .iter()
                .rev()
                .find(|snapshot| rope_equals(snapshot.as_rope(), &text))
            else {
                continue;
            };
            if let Some(reason) = &document.read_only {
                return Err(Refusal::ReadOnly(path.to_path_buf(), reason.clone()));
            }
            let format = document
                .format_at(snapshot)
                .ok_or_else(|| Refusal::Unmatched(path.to_path_buf()))?;
            let encoded = doc::encode(&text, &format)
                .map_err(|error| Refusal::Unencodable(path.to_path_buf(), error.to_string()))?;
            document.written = Some((TextId::of_bytes(&encoded), format));
            return Ok(encoded);
        }
        Err(Refusal::Unmatched(path.to_path_buf()))
    }

    /// The buffer takes the format its path's last read decoded, if its text is that read's text
    /// (plan, "Adoption"); otherwise it keeps what it had.
    fn adopt(&self, buffer: &Entity<Buffer>, cx: &mut App) {
        let Some(path) = abs_path(buffer, cx) else {
            return;
        };
        let snapshot = buffer.read(cx).text_snapshot();
        let mut state = self.lock();
        let Some(at) = state.reads.iter().position(|read| read.path == path) else {
            return;
        };
        let read = state.reads.remove(at).expect("position is in range");
        if read.text != TextId::of_chunks(snapshot.as_rope().chunks()) {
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
        let base = match previous {
            Some(document) => document.base,
            None => (!snapshot.is_empty()).then(|| snapshot.anchor_after(0)),
        };
        let read_only = read.read_only;
        let capability = match (&read_only, was_read_only) {
            (Some(_), _) => Some(Capability::Read),
            (None, true) => Some(Capability::ReadWrite),
            (None, false) => None,
        };
        state.documents.insert(
            buffer.entity_id(),
            Document {
                path,
                format,
                exceptions,
                read_only,
                snapshots: VecDeque::from([snapshot]),
                written,
                base,
                conversions: Vec::new(),
            },
        );
        drop(state);
        if let Some(capability) = capability {
            buffer.update(cx, |buffer, cx| buffer.set_capability(capability, cx));
        }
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

    fn released(&self, buffer: EntityId) {
        self.lock().documents.remove(&buffer);
    }

    /// The status bar's view of a buffer: the read-only reason, the encoding name and the EOL.
    fn status(&self, buffer: EntityId) -> Option<Status> {
        let state = self.lock();
        let document = state.documents.get(&buffer)?;
        let format = document
            .snapshots
            .back()
            .and_then(|snapshot| document.format_at(snapshot));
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
        let snapshot = buffer.read(cx).text_snapshot();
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
        let text = snapshot.text();
        let mut exceptions = current.exceptions.iter().peekable();
        let differs = text.match_indices('\n').any(|(offset, _)| {
            let ending = match exceptions.next_if(|&&(at, _)| at == offset) {
                Some(&(_, ending)) => ending,
                None => mode,
            };
            ending != eol
        });
        if !differs {
            if current.eol != Some(eol) {
                document.conversions.push(Conversion {
                    eol,
                    replaced: None,
                });
            }
            drop(state);
            buffer.update(cx, |_, cx| cx.notify());
            return;
        }
        // The marker: a character of the text the buffer was built from, replaced with itself.
        let marker = document.base.and_then(|base| {
            text.char_indices()
                .filter(|&(_, character)| character != '\n')
                .find(|&(offset, _)| snapshot.anchor_after(offset).timestamp() == base.timestamp())
        });
        let Some((offset, character)) = marker else {
            // Nothing left of the loaded text: the conversion applies at once, outside undo.
            document.conversions.push(Conversion {
                eol,
                replaced: None,
            });
            drop(state);
            buffer.update(cx, |_, cx| cx.notify());
            return;
        };
        document.conversions.push(Conversion {
            eol,
            replaced: Some(snapshot.anchor_after(offset)),
        });
        drop(state);
        buffer.update(cx, |buffer, cx| {
            let end = offset + character.len_utf8();
            buffer.finalize_last_transaction();
            buffer.start_transaction();
            buffer.edit([(offset..end, character.to_string())], None, cx);
            buffer.end_transaction(cx);
            buffer.finalize_last_transaction();
        });
    }

    #[cfg(test)]
    pub(crate) fn format(&self, buffer: EntityId) -> Option<Format> {
        let state = self.lock();
        let document = state.documents.get(&buffer)?;
        document.format_at(document.snapshots.back()?)
    }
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

fn rope_equals(rope: &Rope, text: &str) -> bool {
    if rope.len() != text.len() {
        return false;
    }
    let mut rest = text.as_bytes();
    for chunk in rope.chunks() {
        let Some(tail) = rest.strip_prefix(chunk.as_bytes()) else {
            return false;
        };
        rest = tail;
    }
    rest.is_empty()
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

/// Every buffer a project adds adopts its read, and keeps its snapshots while it lives.
pub fn init(documents: Arc<Documents>, cx: &mut App) {
    cx.set_global(GlobalDocuments(documents.clone()));
    cx.observe_new(
        move |_: &mut BufferStore, _, cx: &mut Context<BufferStore>| {
            let documents = documents.clone();
            cx.subscribe_self(move |_, event: &BufferStoreEvent, cx| {
                let BufferStoreEvent::BufferAdded(buffer) = event else {
                    return;
                };
                documents.adopt(buffer, cx);
                let on_event = documents.clone();
                cx.subscribe(
                    buffer,
                    move |_, buffer, event: &BufferEvent, cx| match event {
                        BufferEvent::Edited { .. } => on_event.edited(&buffer, cx),
                        BufferEvent::Reloaded => on_event.adopt(&buffer, cx),
                        _ => {}
                    },
                )
                .detach();
                let on_release = documents.clone();
                let id = buffer.entity_id();
                cx.observe_release(buffer, move |_, _, _| on_release.released(id))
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
        if let Some(reason) = status.read_only {
            labels.push(format!("Read-only: {reason}"));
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
mod tests {
    use super::*;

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
    async fn window(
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

    async fn open(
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

    fn registry(cx: &mut TestAppContext) -> Arc<Documents> {
        cx.update(|cx| cx.global::<GlobalDocuments>().0.clone())
    }

    /// A temporary copy of `bytes` named `name`, in a canonical folder (macOS's `/var` is a link).
    fn copy(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().canonicalize().expect("canonical").join(name);
        std::fs::write(&path, bytes).expect("write");
        (folder, path)
    }

    fn run_until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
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

    /// A save writes the text it took, in that text's format, while the buffer moves on; a text no
    /// recent snapshot holds is refused, never guessed.
    #[gpui::test]
    async fn save_racing_an_edit_matches_or_refuses(cx: &mut TestAppContext) {
        let (app_state, _window, project) = window(cx).await;
        let (_folder, path) = copy("mixed.txt", &fixture("03-mixed-crlf-first.txt"));
        let buffer = open(&project, &path, cx).await;
        edit(&buffer, 0, "X", cx);
        let saving = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        edit(&buffer, 0, "Y", cx);
        saving.await.expect("the save matched its own snapshot");
        assert_eq!(std::fs::read(&path).expect("read"), b"Xa\r\nb\nc\r\n");

        // More edits than the snapshots kept: the save's text has left them.
        let saving = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        for _ in 0..SNAPSHOTS {
            edit(&buffer, 0, "Z", cx);
        }
        let refused = saving.await.expect_err("refused");
        assert!(
            format!("{refused:#}").contains("changed while it was being saved"),
            "{refused:#}"
        );
        assert_eq!(std::fs::read(&path).expect("read"), b"Xa\r\nb\nc\r\n");

        // A tagged write whose text the document never held.
        let refused = app_state
            .fs
            .write(&path, &[BOM, b"other\n"].concat())
            .await
            .expect_err("refused");
        assert!(format!("{refused:#}").contains("mixed.txt"), "{refused:#}");
        // An untagged write over a document's path would drop its format.
        app_state
            .fs
            .write(&path, b"plain")
            .await
            .expect_err("refused");
        assert_eq!(std::fs::read(&path).expect("read"), b"Xa\r\nb\nc\r\n");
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
        let reload = buffer.update(cx, |buffer, cx| buffer.reload(cx));
        let reloads = Arc::new(Mutex::new(0));
        let counted = reloads.clone();
        cx.update(|cx| {
            cx.subscribe(&buffer, move |_, event: &BufferEvent, _| {
                if matches!(event, BufferEvent::Reloaded) {
                    *counted.lock().expect("count") += 1;
                }
            })
            .detach()
        });
        run_until(cx, |_| *reloads.lock().expect("count") > 0);
        drop(reload);
        edit(&buffer, 0, "\n", cx);
        save(&project, &buffer, cx).await;
        assert_eq!(std::fs::read(&path).expect("read"), b"\r\nab\nc\r\n");
    }

    /// A BOM-tagged write is a document's save; at a path no document claims (Save As of an opened
    /// file, until ticket 6) its format is unknown, so it is refused and the file kept.
    #[gpui::test]
    async fn unclaimed_tagged_write_is_refused(cx: &mut TestAppContext) {
        let (app_state, _window, _project) = window(cx).await;
        let (_folder, path) = copy("a.txt", b"theirs\r\n");
        let refused = app_state
            .fs
            .write(&path, &[BOM, b"mine\n"].concat())
            .await
            .expect_err("refused");
        assert!(
            format!("{refused:#}").contains("is not a document Tessera opened"),
            "{refused:#}"
        );
        assert_eq!(std::fs::read(&path).expect("read"), b"theirs\r\n");
        // Untagged bytes at a path no document claims are written as they are.
        app_state.fs.write(&path, b"plain").await.expect("written");
        assert_eq!(std::fs::read(&path).expect("read"), b"plain");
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
    async fn window_with(
        path: PathBuf,
        cx: &mut TestAppContext,
    ) -> (
        WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Buffer>,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| crate::open_in_new_window(vec![path], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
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
    fn menu(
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

    fn eol_label(buffer: &Entity<Buffer>, cx: &mut TestAppContext) -> Option<&'static str> {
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
}
