// The C bridge between Rust and Notepad++'s Boost regex wrapper (ADR 0013).
//
// Two halves:
// - the stand-in Document's bodies (standin/Document.h). The positioning functions are Scintilla
//   v5 code from Notepad++ v8.9.9's scintilla/src/Document.cxx, transliterated for a UTF-8-only
//   document over Scintilla's gap buffer (the DBCS and 8-bit branches are dropped: CodePage() is always
//   SC_CP_UTF8). Each body cites its source.
// - the extern "C" entry points. Every one is noexcept and catches every C++ exception: the
//   wrapper's FindText catches its own, but SubstituteByPosition, construction and editing do not.
//   An exception while the gap buffer changes (npp_regex_replace, npp_regex_text) aborts the
//   process instead: SplitVector::ReAllocate raises gapLength before reserve can throw
//   (SplitVector.h:90-101), so the Document would trust gap room it does not have, and the next
//   insert would write out of bounds. No caller may keep a Document in that state.
//
// Notepad++'s files are compiled unchanged; this file and standin/ are Tessera's.

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <memory>
#include <new>
#include <string>
#include <string_view>
#include <vector>

#include "Position.h"
#include "ScintillaTypes.h"
#include "CharClassify.h"
#include "Document.h"
#include "UniConversion.h"
#include "BoostRegexSearch.h"

using namespace Scintilla;
using namespace Scintilla::Internal;

namespace {
using CharBytes = std::array<unsigned char, UTF8MaxBytes>;

// Tessera: the width of the character UTF8Classify measured, 0 for an invalid sequence.
// UTF8Classify also flags U+FFFE, U+FFFF, U+FDD0..FDEF and each plane's last two code points as
// invalid, with their full width (UniConversion.cxx:372-393); Scintilla then steps over them a
// byte at a time. Tessera's text is always valid UTF-8 (a &str), so they are whole characters
// here: read as isolated bytes, a step landed on a trail byte and UTF8DocumentIterator's
// readCharacter indexed m_firstByteMask past its end (UTF8DocumentIterator.cxx:126-178).
int CharacterWidth(int utf8status) noexcept {
	const int width = utf8status & UTF8MaskWidth;
	return (utf8status & UTF8MaskInvalid) && width < 3 ? 0 : width;
}
}

namespace Scintilla::Internal {

Document::Document(std::string text_) {
	substance.InsertFromArray(0, text_.data(), 0, static_cast<Sci::Position>(text_.size()));
}

// Document.cxx:204-208.
Document::~Document() {
	for (const WatcherWithUserData &watcher : watchers) {
		watcher.watcher->NotifyDeleted(this, watcher.userData);
	}
}

char Document::CharAt(Sci::Position position) const noexcept {
	// CellBuffer::CharAt (CellBuffer.cxx:345-347): SplitVector::ValueAt, 0 outside the text.
	return substance.ValueAt(position);
}

// Document.cxx:802-826, with CharacterWidth for the invalid test.
bool Document::InGoodUTF8(Sci::Position pos, Sci::Position &start, Sci::Position &end) const noexcept {
	Sci::Position trail = pos;
	while ((trail>0) && (pos-trail < UTF8MaxBytes) && UTF8IsTrailByte(UCharAt(trail-1)))
		trail--;
	start = (trail > 0) ? trail-1 : trail;

	const unsigned char leadByte = UCharAt(start);
	const int widthCharBytes = UTF8BytesOfLead[leadByte];
	if (widthCharBytes == 1) {
		return false;
	}
	const int trailBytes = widthCharBytes - 1;
	const Sci::Position len = pos - start;
	if (len > trailBytes)
		// pos too far from lead
		return false;
	CharBytes charBytes { leadByte };
	for (Sci::Position b=1; b<widthCharBytes && ((start+b) < Length()); b++)
		charBytes[b] = CharAt(start+b);
	const int utf8status = UTF8Classify(charBytes.data(), widthCharBytes);
	if (CharacterWidth(utf8status) == 0)
		return false;
	end = start + widthCharBytes;
	return true;
}

// Document.cxx:833-889, the UTF-8 branch. IsCrLf is Document.cxx:760-766.
Sci::Position Document::MovePositionOutsideChar(Sci::Position pos, Sci::Position moveDir, bool checkLineEnd) const noexcept {
	if (pos <= 0)
		return 0;
	if (pos >= Length())
		return Length();

	if (checkLineEnd && pos - 1 < Length() - 1 && CharAt(pos - 1) == '\r' && CharAt(pos) == '\n') {
		if (moveDir > 0)
			return pos + 1;
		return pos - 1;
	}

	const unsigned char ch = UCharAt(pos);
	// If ch is not a trail byte then pos is valid intercharacter position
	if (UTF8IsTrailByte(ch)) {
		Sci::Position startUTF = pos;
		Sci::Position endUTF = pos;
		if (InGoodUTF8(pos, startUTF, endUTF)) {
			// ch is a trail byte within a UTF-8 character
			if (moveDir > 0)
				pos = endUTF;
			else
				pos = startUTF;
		}
		// Else invalid UTF-8 so return position of isolated trail byte
	}
	return pos;
}

// Document.cxx:893-930, the UTF-8 branch, with CharacterWidth for the invalid test.
Sci::Position Document::NextPosition(Sci::Position pos, int moveDir) const noexcept {
	const int increment = (moveDir > 0) ? 1 : -1;
	if (pos + increment <= 0)
		return 0;
	const Sci::Position length = Length();
	if (pos + increment >= length)
		return length;

	if (increment == 1) {
		// Simple forward movement case so can avoid some checks
		const unsigned char leadByte = UCharAt(pos);
		if (UTF8IsAscii(leadByte)) {
			// Single byte character or invalid
			pos++;
		} else {
			const int widthCharBytes = UTF8BytesOfLead[leadByte];
			CharBytes charBytes { leadByte };
			for (int b=1; b<widthCharBytes; b++)
				charBytes[b] = CharAt(pos+b);
			const int width = CharacterWidth(UTF8Classify(charBytes.data(), widthCharBytes));
			pos += width == 0 ? 1 : width;
		}
	} else {
		// Examine byte before position
		pos--;
		const unsigned char ch = UCharAt(pos);
		// If ch is not a trail byte then pos is valid intercharacter position
		if (UTF8IsTrailByte(ch)) {
			// If ch is a trail byte in a valid UTF-8 character then return start of character
			Sci::Position startUTF = pos;
			Sci::Position endUTF = pos;
			if (InGoodUTF8(pos, startUTF, endUTF)) {
				pos = startUTF;
			}
			// Else invalid UTF-8 so return position of isolated trail byte
		}
	}
	return pos;
}

// Document.cxx:2869-2877.
bool Document::AddWatcher(DocWatcher *watcher, void *userData) {
	const WatcherWithUserData wwud(watcher, userData);
	const std::vector<WatcherWithUserData>::iterator it =
		std::find(watchers.begin(), watchers.end(), wwud);
	if (it != watchers.end())
		return false;
	watchers.push_back(wwud);
	return true;
}

// Document.cxx:2879-2894.
bool Document::RemoveWatcher(DocWatcher *watcher, void *userData) noexcept {
	try {
		const std::vector<WatcherWithUserData>::iterator it =
			std::find(watchers.begin(), watchers.end(), WatcherWithUserData(watcher, userData));
		if (it != watchers.end()) {
			watchers.erase(it);
			return true;
		}
	} catch (...) {
		// Ignore any exception
	}
	return false;
}

// Document.cxx:2913-2922, without decorations (indicators belong to Tessera's view).
void Document::NotifyModified(DocModification mh) {
	for (const WatcherWithUserData &watcher : watchers) {
		watcher.watcher->NotifyModified(this, mh, watcher.userData);
	}
}

// Document.cxx:2352-2364: an empty search string returns minPos before the engine runs; a
// regex search goes to the RegexSearchBase made once by CreateRegexSearch.
Sci::Position Document::FindText(Sci::Position minPos, Sci::Position maxPos, const char *search,
	FindOption flags, Sci::Position *length) {
	if (*length <= 0)
		return minPos;
	const bool caseSensitive = FlagSet(flags, FindOption::MatchCase);
	const bool word = FlagSet(flags, FindOption::WholeWord);
	const bool wordStart = FlagSet(flags, FindOption::WordStart);
	if (!regex)
		regex = std::unique_ptr<RegexSearchBase>(CreateRegexSearch(nullptr));
	const Sci::Position position =
		regex->FindText(this, minPos, maxPos, search, caseSensitive, word, wordStart, flags, length);
	if (position >= 0) {
		hasRegexMatch = true;
		regexMatchGeneration = editGeneration;
	}
	return position;
}

// Document.cxx:2569-2574.
const char *Document::SubstituteByPosition(const char *text_, Sci::Position *length) {
	if (regex) {
		return regex->SubstituteByPosition(this, text_, length);
	}
	return nullptr;
}

// Editor::ReplaceTarget: DeleteChars over the target, then InsertString at its start. The
// notifications are DeleteChars' (Document.cxx:1491-1511) and InsertString's
// (Document.cxx:1548-1570); InsertCheck is left out because no container answers it here.
void Document::Replace(Sci::Position position, Sci::Position deleteLength, std::string_view insertion,
	ModificationFlags source) {
	++editGeneration;
	if (deleteLength > 0) {
		NotifyModified(DocModification(ModificationFlags::BeforeDelete | source, position, deleteLength));
		substance.DeleteRange(position, deleteLength);
		NotifyModified(DocModification(ModificationFlags::DeleteText | source, position, deleteLength));
	}
	if (!insertion.empty()) {
		const auto insertLength = static_cast<Sci::Position>(insertion.size());
		NotifyModified(DocModification(ModificationFlags::BeforeInsert | source, position, insertLength));
		substance.InsertFromArray(position, insertion.data(), 0, insertLength);
		NotifyModified(DocModification(ModificationFlags::InsertText | source, position, insertLength));
	}
}

}

namespace {

struct Handle {
	explicit Handle(std::string text) : doc(std::move(text)) {}
	Document doc;
	std::string message;
	std::string output;
	// Whether SubstituteByPosition has returned a buffer, see npp_regex_format.
	bool substituted = false;
};

// After a formatting exception, a searcher that had returned a buffer holds a dangling pointer
// to it (BoostRegExSearch.cxx:467-470): it is abandoned, and the call reports the error.
void abandonIfFreed(Handle *handle, bool hadBuffer) noexcept {
	if (hadBuffer) {
		handle->doc.AbandonRegex();
		handle->substituted = false;
	}
}

void keepMessage(Handle *handle, const char *what) noexcept {
	try {
		handle->message = what;
	} catch (...) {
		handle->message.clear();
	}
}

}

extern "C" {

// The status codes npp_regex_find returns besides a position (>= 0) and -1 (no match): -2 and -3
// are the wrapper's (BoostRegExSearch.cxx:345-362); -4 is an exception that left the wrapper.
constexpr ptrdiff_t bridgeException = -4;

Handle *npp_regex_new(const char *bytes, size_t len) noexcept {
	try {
		return new Handle(std::string(bytes, len));
	} catch (...) {
		return nullptr;
	}
}

void npp_regex_free(Handle *handle) noexcept {
	delete handle;
}

// The text in one piece (moves the gap to the end; may allocate one byte of room).
// Aborts if that room cannot be allocated (see the top of this file).
const char *npp_regex_text(Handle *handle, size_t *len) noexcept {
	try {
		const char *data = handle->doc.BufferPointer();
		*len = static_cast<size_t>(handle->doc.Length());
		return data;
	} catch (...) {
		std::abort();
	}
}

// The text before the gap and after it, moving nothing. Either may be empty (then its pointer is
// null or dangling and must not be read).
void npp_regex_parts(Handle *handle, const char **before, size_t *beforeLen, const char **after,
	size_t *afterLen) noexcept {
	Document &doc = handle->doc;
	const Sci::Position gap = doc.GapPosition();
	const Sci::Position length = doc.Length();
	*beforeLen = static_cast<size_t>(gap);
	*afterLen = static_cast<size_t>(length - gap);
	*before = doc.RangePointer(0, gap);
	*after = doc.RangePointer(gap, length - gap);
}

const char *npp_regex_message(const Handle *handle, size_t *len) noexcept {
	*len = handle->message.size();
	return handle->message.data();
}

// source: 0 user edit, 1 undo, 2 redo. Aborts if the edit cannot allocate (see the top of this
// file).
void npp_regex_replace(Handle *handle, ptrdiff_t position, ptrdiff_t deleteLength, const char *insertion,
	size_t insertionLength, int source) noexcept {
	const ModificationFlags flags = source == 1 ? ModificationFlags::Undo
		: source == 2 ? ModificationFlags::Redo
		: ModificationFlags::User;
	try {
		handle->doc.Replace(position, deleteLength, std::string_view(insertion, insertionLength), flags);
	} catch (...) {
		std::abort();
	}
}

// SCI_SEARCHINTARGET over [minPos, maxPos] (minPos > maxPos searches backward) with
// SCI_SETSEARCHFLAGS `flags`. `*length` carries the pattern length in and the match length out.
ptrdiff_t npp_regex_find(Handle *handle, const char *pattern, ptrdiff_t minPos, ptrdiff_t maxPos, int flags,
	ptrdiff_t *length) noexcept {
	try {
		// g_exceptionMessage (BoostRegExSearch.cxx:274, cleared by every FindText, :284) is
		// thread_local in the vendored copy, so the message read here is this find's.
		const ptrdiff_t position = handle->doc.FindText(minPos, maxPos, pattern, static_cast<FindOption>(flags), length);
		if (position < -1)
			keepMessage(handle, g_exceptionMessage.c_str());
		return position;
	} catch (const std::exception &ex) {
		keepMessage(handle, ex.what());
	} catch (...) {
		keepMessage(handle, "Unexpected exception while searching");
	}
	return bridgeException;
}

// SCI_REPLACETARGETRE's substitution step: Boost format_all over the last match. Returns false
// with the exception's text in the message when Boost throws. Refused before Boost runs unless the
// engine's last match was made on the current text (Document::RegexMatchIsCurrent).
//
// SubstituteByPosition deletes its previous buffer before formatting and assigns the new one
// after (BoostRegExSearch.cxx:466-471), so an exception after an earlier success leaves a freed
// pointer that the next call or the destructor frees again. Only an allocation failure can throw
// then (an unmatched match_results is refused above, and src/lib.rs refuses the wide \x{...} escapes before they get here), and that aborts, as a
// failed Rust allocation does.
bool npp_regex_format(Handle *handle, const char *format, const char **out, size_t *outLength) noexcept {
	if (!handle->doc.RegexMatchIsCurrent()) {
		keepMessage(handle, "No regex match on the text as it is now");
		return false;
	}
	const bool hadBuffer = handle->substituted;
	try {
		Sci::Position length = 0;
		const char *substituted = handle->doc.SubstituteByPosition(format, &length);
		if (substituted == nullptr) {
			keepMessage(handle, "No search has run on this document");
			return false;
		}
		handle->substituted = true;
		handle->output.assign(substituted, static_cast<size_t>(length));
		*out = handle->output.data();
		*outLength = handle->output.size();
		return true;
	} catch (const std::bad_alloc &) {
		// Out of memory with the wrapper's buffer already freed (see AbandonRegex): stop.
		if (hadBuffer)
			std::abort();
		keepMessage(handle, "Out of memory while formatting");
	} catch (const std::exception &ex) {
		abandonIfFreed(handle, hadBuffer);
		keepMessage(handle, ex.what());
	} catch (...) {
		abandonIfFreed(handle, hadBuffer);
		keepMessage(handle, "Unexpected exception while formatting");
	}
	return false;
}

// Bounded variant of npp_regex_format (returns 1 = ok, -2 = maxBytes exceeded, -1 = other failure).
int npp_regex_format_bounded(
	Handle *handle,
	const char *format,
	size_t maxBytes,
	const char **out,
	size_t *outLength
) noexcept {
	if (!handle->doc.RegexMatchIsCurrent()) {
		keepMessage(handle, "No regex match on the text as it is now");
		return -1;
	}
	struct ScopeGuard {
		ScopeGuard(size_t limit) noexcept {
			g_limitSubstitutionBytes = true;
			g_maxSubstitutionBytes = limit;
			g_substitutionLimitHit = false;
		}
		~ScopeGuard() noexcept {
			g_limitSubstitutionBytes = false;
			g_maxSubstitutionBytes = 0;
		}
	} guard(maxBytes);

	const bool hadBuffer = handle->substituted;
	try {
		Sci::Position length = 0;
		const char *substituted = handle->doc.SubstituteByPosition(format, &length);
		if (substituted == nullptr) {
			keepMessage(handle, "No search has run on this document");
			return -1;
		}
		handle->substituted = true;
		handle->output.assign(substituted, static_cast<size_t>(length));
		*out = handle->output.data();
		*outLength = handle->output.size();
		return 1;
	} catch (const std::bad_alloc &) {
		if (hadBuffer)
			std::abort();
		keepMessage(handle, "Out of memory while formatting");
		return -1;
	} catch (const std::exception &ex) {
		if (g_substitutionLimitHit) {
			// BoostRegExSearch::SubstituteByPosition nulled _substituted before formatting.
			g_substitutionLimitHit = false;
			handle->substituted = false;
			keepMessage(handle, ex.what());
			return -2;
		}
		abandonIfFreed(handle, hadBuffer);
		keepMessage(handle, ex.what());
		return -1;
	} catch (...) {
		abandonIfFreed(handle, hadBuffer);
		keepMessage(handle, "Unexpected exception while formatting");
		return -1;
	}
}

}
