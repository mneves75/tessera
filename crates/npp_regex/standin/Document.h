// Stand-in for Scintilla's Document.h (Notepad++ v8.9.9, scintilla/src/Document.h): only what
// BoostRegExSearch.cxx, UTF8DocumentIterator.cxx and AnsiDocumentIterator.h call, over one UTF-8
// byte string. Declarations keep Scintilla's names and signatures; the bodies are in
// bridge/npp_regex.cpp, each citing the Scintilla function it transliterates (ADR 0013).
#pragma once

#include <algorithm>
#include <memory>
#include <string>
#include <string_view>
#include <vector>

#include "Debugging.h"
#include "SplitVector.h"

namespace Scintilla::Internal {

class Document;

// Document.h:694-733, the fields the wrapper reads (modificationType, position, length).
class DocModification {
public:
	Scintilla::ModificationFlags modificationType;
	Sci::Position position;
	Sci::Position length;

	explicit DocModification(Scintilla::ModificationFlags modificationType_, Sci::Position position_ = 0,
		Sci::Position length_ = 0) noexcept :
		modificationType(modificationType_), position(position_), length(length_) {}
};

// Document.h:739-750, unchanged: BoostRegexSearch::Match overrides every member.
class DocWatcher {
public:
	virtual ~DocWatcher() = default;

	virtual void NotifyModifyAttempt(Document *doc, void *userData) = 0;
	virtual void NotifySavePoint(Document *doc, void *userData, bool atSavePoint) = 0;
	virtual void NotifyModified(Document *doc, DocModification mh, void *userData) = 0;
	virtual void NotifyDeleted(Document *doc, void *userData) noexcept = 0;
	virtual void NotifyStyleNeeded(Document *doc, void *userData, Sci::Position endPos) = 0;
	virtual void NotifyErrorOccurred(Document *doc, void *userData, Scintilla::Status status) = 0;
	virtual void NotifyGroupCompleted(Document *doc, void *userData) noexcept = 0;
};

// Document.h:139-151, unchanged: BoostRegExSearch.cxx implements it and defines the factory
// under SCI_OWNREGEX.
class RegexSearchBase {
public:
	virtual ~RegexSearchBase() = default;

	virtual Sci::Position FindText(Document *doc, Sci::Position minPos, Sci::Position maxPos, const char *s,
                        bool caseSensitive, bool word, bool wordStart, Scintilla::FindOption flags, Sci::Position *length) = 0;

	///@return String with the substitutions, must remain valid until the next call or destruction
	virtual const char *SubstituteByPosition(Document *doc, const char *text, Sci::Position *length) = 0;
};

extern RegexSearchBase *CreateRegexSearch(CharClassify *charClassTable);

// A UTF-8 document (code page SC_CP_UTF8, ADR 0006): its bytes, its watchers and its regex
// searcher, which Scintilla's Document owns the same way (Document.h, `regex`). The bytes are in
// Scintilla's gap buffer, as CellBuffer keeps them (CellBuffer.h:102, `SplitVector<char>
// substance`), so an edit next to the last one moves no text.
class Document {
public:
	explicit Document(std::string text);
	~Document();
	Document(const Document &) = delete;
	Document &operator=(const Document &) = delete;

	// Document.h:535 and CellBuffer::CharAt (CellBuffer.cxx:345, SplitVector.h:103-116): 0 outside
	// the text, which the wrapper and the iterators rely on.
	char CharAt(Sci::Position position) const noexcept;
	Sci::Position Length() const noexcept { return substance.Length(); }
	int CodePage() const noexcept { return 65001; }
	Sci::Position MovePositionOutsideChar(Sci::Position pos, Sci::Position moveDir, bool checkLineEnd) const noexcept;
	Sci::Position NextPosition(Sci::Position pos, int moveDir) const noexcept;

	bool AddWatcher(DocWatcher *watcher, void *userData);
	bool RemoveWatcher(DocWatcher *watcher, void *userData) noexcept;

	// Document::FindText's regex branch (Document.cxx:2352-2364) and SubstituteByPosition
	// (Document.cxx:2569-2574).
	Sci::Position FindText(Sci::Position minPos, Sci::Position maxPos, const char *search,
		Scintilla::FindOption flags, Sci::Position *length);
	const char *SubstituteByPosition(const char *text, Sci::Position *length);

	// Editor::ReplaceTarget's two steps (DeleteChars then InsertString), each notifying the
	// watchers as Document::DeleteChars (Document.cxx:1473-1514) and Document::InsertString
	// (Document.cxx:1519-1574) do. `source` is ModificationFlags::User, Undo or Redo.
	void Replace(Sci::Position position, Sci::Position deleteLength, std::string_view insertion,
		Scintilla::ModificationFlags source);

	// CellBuffer::BufferPointer (CellBuffer.cxx:391-393): the text in one piece, moving the gap
	// to the end.
	const char *BufferPointer() { return substance.BufferPointer(); }
	// CellBuffer::GapPosition (CellBuffer.cxx:399-401) and the text on each side of the gap
	// (SplitVector::RangePointer over a range that does not cross the gap moves nothing).
	Sci::Position GapPosition() const noexcept { return substance.GapPosition(); }
	const char *RangePointer(Sci::Position position, Sci::Position rangeLength) noexcept {
		return substance.RangePointer(position, rangeLength);
	}

	// Whether the regex engine's last match was made on the text as it is now. Boost's
	// match_results keeps iterators at byte positions of the text it matched; after an edit they
	// point into other characters, and UTF8DocumentIterator decodes from there (a trail byte read
	// as a lead indexes past m_firstByteMask, UTF8DocumentIterator.cxx:92, :130-140, :178). Only
	// FindText's regex branch records a match, when the engine returns one; the empty-search
	// return (Document.cxx:2355) never does.
	bool RegexMatchIsCurrent() const noexcept { return hasRegexMatch && regexMatchGeneration == editGeneration; }

	// Leaks the regex searcher and forgets its match; the next FindText makes a fresh one. For a
	// searcher whose SubstituteByPosition threw after `delete[] _substituted`
	// (BoostRegExSearch.cxx:467-470): its pointer dangles, so destroying it or substituting again
	// would free that buffer twice. Its Match stays a registered watcher, alive, never freed.
	void AbandonRegex() noexcept {
		(void)regex.release();
		hasRegexMatch = false;
	}

private:
	bool InGoodUTF8(Sci::Position pos, Sci::Position &start, Sci::Position &end) const noexcept;
	unsigned char UCharAt(Sci::Position position) const noexcept { return static_cast<unsigned char>(CharAt(position)); }
	void NotifyModified(DocModification mh);

	struct WatcherWithUserData {
		DocWatcher *watcher = nullptr;
		void *userData = nullptr;
		WatcherWithUserData(DocWatcher *watcher_, void *userData_) noexcept :
			watcher(watcher_), userData(userData_) {
		}
		bool operator==(const WatcherWithUserData &other) const noexcept {
			return (watcher == other.watcher) && (userData == other.userData);
		}
	};

	SplitVector<char> substance;
	std::vector<WatcherWithUserData> watchers;
	std::unique_ptr<RegexSearchBase> regex;
	unsigned long long editGeneration = 0;
	unsigned long long regexMatchGeneration = 0;
	bool hasRegexMatch = false;
};

}
