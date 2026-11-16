// Tessera's C ABI over Lexilla: one lexer bound to one document. Not vendored; everything it calls
// is (upstream/lexilla, upstream/scintilla/include). No C++ exception crosses into Rust: every
// entry point that can throw runs inside Guard, which records what() and returns 1.

#include <cstddef>
#include <cstring>

#include <algorithm>
#include <exception>
#include <iterator>
#include <string>
#include <string_view>
#include <vector>

#include "ILexer.h"
#include "Scintilla.h"
#include "LexerModule.h"

#include "TestDocument.h"

using Lexilla::LexerModule;

// The lexers Notepad++ v8.9.9 creates: the `_lexerID` column of
// ScintillaEditView::_langNameInfoArray (PowerEditor/src/ScintillaComponent/ScintillaEditView.cpp:
// 99-204), the only table its CreateLexer calls read (ScintillaEditView.cpp:2336-2337,
// Buffer.cpp:2123-2124). build.rs compiles only their source files; Lexilla's own catalogue
// (src/Lexilla.cxx) is not vendored.
extern const LexerModule lmAU3;
extern const LexerModule lmAVS;
extern const LexerModule lmAda;
extern const LexerModule lmAsm;
extern const LexerModule lmAsn1;
extern const LexerModule lmBaan;
extern const LexerModule lmBash;
extern const LexerModule lmBatch;
extern const LexerModule lmBlitzBasic;
extern const LexerModule lmCOBOL;
extern const LexerModule lmCPP;
extern const LexerModule lmCaml;
extern const LexerModule lmCmake;
extern const LexerModule lmCoffeeScript;
extern const LexerModule lmCsound;
extern const LexerModule lmCss;
extern const LexerModule lmD;
extern const LexerModule lmDiff;
extern const LexerModule lmESCRIPT;
extern const LexerModule lmErlang;
extern const LexerModule lmErrorList;
extern const LexerModule lmEscSeq;
extern const LexerModule lmF77;
extern const LexerModule lmForth;
extern const LexerModule lmFortran;
extern const LexerModule lmFreeBasic;
extern const LexerModule lmGDScript;
extern const LexerModule lmGui4Cli;
extern const LexerModule lmHTML;
extern const LexerModule lmHaskell;
extern const LexerModule lmHollywood;
extern const LexerModule lmIHex;
extern const LexerModule lmInno;
extern const LexerModule lmJSON;
extern const LexerModule lmKix;
extern const LexerModule lmLISP;
extern const LexerModule lmLatex;
extern const LexerModule lmLua;
extern const LexerModule lmMMIXAL;
extern const LexerModule lmMSSQL;
extern const LexerModule lmMake;
extern const LexerModule lmMatlab;
extern const LexerModule lmNimrod;
extern const LexerModule lmNncrontab;
extern const LexerModule lmNsis;
extern const LexerModule lmNull;
extern const LexerModule lmOScript;
extern const LexerModule lmObjC;
extern const LexerModule lmPHPSCRIPT;
extern const LexerModule lmPS;
extern const LexerModule lmPascal;
extern const LexerModule lmPerl;
extern const LexerModule lmPowerShell;
extern const LexerModule lmProps;
extern const LexerModule lmPureBasic;
extern const LexerModule lmPython;
extern const LexerModule lmR;
extern const LexerModule lmREBOL;
extern const LexerModule lmRaku;
extern const LexerModule lmRegistry;
extern const LexerModule lmRuby;
extern const LexerModule lmRust;
extern const LexerModule lmSAS;
extern const LexerModule lmSQL;
extern const LexerModule lmSTTXT;
extern const LexerModule lmSearchResult;
extern const LexerModule lmSmalltalk;
extern const LexerModule lmSpice;
extern const LexerModule lmSrec;
extern const LexerModule lmTCL;
extern const LexerModule lmTEHex;
extern const LexerModule lmTOML;
extern const LexerModule lmTeX;
extern const LexerModule lmTxt2tags;
extern const LexerModule lmUserDefine;
extern const LexerModule lmVB;
extern const LexerModule lmVHDL;
extern const LexerModule lmVerilog;
extern const LexerModule lmVisualProlog;
extern const LexerModule lmXML;
extern const LexerModule lmYAML;

namespace {

const LexerModule *const catalogue[] = {
	&lmAU3,
	&lmAVS,
	&lmAda,
	&lmAsm,
	&lmAsn1,
	&lmBaan,
	&lmBash,
	&lmBatch,
	&lmBlitzBasic,
	&lmCOBOL,
	&lmCPP,
	&lmCaml,
	&lmCmake,
	&lmCoffeeScript,
	&lmCsound,
	&lmCss,
	&lmD,
	&lmDiff,
	&lmESCRIPT,
	&lmErlang,
	&lmErrorList,
	&lmEscSeq,
	&lmF77,
	&lmForth,
	&lmFortran,
	&lmFreeBasic,
	&lmGDScript,
	&lmGui4Cli,
	&lmHTML,
	&lmHaskell,
	&lmHollywood,
	&lmIHex,
	&lmInno,
	&lmJSON,
	&lmKix,
	&lmLISP,
	&lmLatex,
	&lmLua,
	&lmMMIXAL,
	&lmMSSQL,
	&lmMake,
	&lmMatlab,
	&lmNimrod,
	&lmNncrontab,
	&lmNsis,
	&lmNull,
	&lmOScript,
	&lmObjC,
	&lmPHPSCRIPT,
	&lmPS,
	&lmPascal,
	&lmPerl,
	&lmPowerShell,
	&lmProps,
	&lmPureBasic,
	&lmPython,
	&lmR,
	&lmREBOL,
	&lmRaku,
	&lmRegistry,
	&lmRuby,
	&lmRust,
	&lmSAS,
	&lmSQL,
	&lmSTTXT,
	&lmSearchResult,
	&lmSmalltalk,
	&lmSpice,
	&lmSrec,
	&lmTCL,
	&lmTEHex,
	&lmTOML,
	&lmTeX,
	&lmTxt2tags,
	&lmUserDefine,
	&lmVB,
	&lmVHDL,
	&lmVerilog,
	&lmVisualProlog,
	&lmXML,
	&lmYAML,
};

constexpr int catalogueCount = static_cast<int>(std::size(catalogue));

thread_local std::string lastError;

template <typename F>
int Guard(F f) noexcept {
	try {
		f();
		return 0;
	} catch (const std::exception &e) {
		lastError = e.what();
	} catch (...) {
		lastError = "non-standard C++ exception";
	}
	return 1;
}

// Upstream's TestDocument plus what an editor needs: an end-styled mark kept the way Scintilla
// keeps it, and edits that keep the styles, line states and fold levels around them.
class EditableDocument : public TestDocument {
	Sci_Position styledTo = 0;

public:
	Sci_Position EndStyled() const noexcept {
		return styledTo;
	}

	// Lexers read and write the line after the last one (folders look one line ahead). Scintilla
	// answers those calls (PerLine.cxx:256-273, 319-334); TestDocument's `.at()` throws instead.
	// Inside TestDocument's storage the call goes to it unchanged; outside, Scintilla's answer:
	// SC_FOLDLEVELBASE or 0 read, the write ignored.
	int SCI_METHOD GetLevel(Sci_Position line) const override {
		if (line < 0 || line > MaxLine()) {
			return SC_FOLDLEVELBASE;
		}
		return TestDocument::GetLevel(line);
	}

	int SCI_METHOD SetLevel(Sci_Position line, int level) override {
		if (line < 0 || line > MaxLine() + 1) {
			return level;
		}
		return TestDocument::SetLevel(line, level);
	}

	int SCI_METHOD GetLineState(Sci_Position line) const override {
		if (line < 0 || line > MaxLine() + 1) {
			return 0;
		}
		return TestDocument::GetLineState(line);
	}

	int SCI_METHOD SetLineState(Sci_Position line, int state) override {
		if (line < 0 || line > MaxLine() + 1) {
			return state;
		}
		return TestDocument::SetLineState(line, state);
	}

	// A UTF-8 lead byte whose sequence runs past the end of the text: TestDocument reads the
	// missing trail bytes with `.at()` and throws ("TODO: invalid UTF-8"). Scintilla reads them as
	// 0, finds the sequence invalid and reports the lead byte alone as 0xDC80 + lead
	// (Document::GetCharacterAndWidth, Document.cxx:1085-1118).
	int SCI_METHOD GetCharacterAndWidth(Sci_Position position, Sci_Position *pWidth) const override {
		if (position >= 0 && position < Length()) {
			char ch = 0;
			GetCharRange(&ch, position, 1);
			const unsigned char lead = static_cast<unsigned char>(ch);
			// TestDocument's UTF8BytesOfLead table.
			const Sci_Position width = (lead >= 0xF0 && lead <= 0xF4) ? 4 : (lead >= 0xE0 && lead <= 0xEF) ? 3 : (lead >= 0xC2 && lead <= 0xDF) ? 2 : 1;
			if (position + width > Length()) {
				if (pWidth) {
					*pWidth = 1;
				}
				return 0xDC80 + lead;
			}
		}
		return TestDocument::GetCharacterAndWidth(position, pWidth);
	}

	// A property or word list change asks for restyling from here (ILexer5::PropertySet).
	void Invalidate(Sci_Position position) noexcept {
		styledTo = std::min(styledTo, position);
	}

	// Scintilla's Document::StartStyling and SetStyleFor/SetStyles move endStyled the same way.
	void SCI_METHOD StartStyling(Sci_Position position) override {
		TestDocument::StartStyling(position);
		styledTo = position;
	}

	bool SCI_METHOD SetStyleFor(Sci_Position length, char style) override {
		const bool result = TestDocument::SetStyleFor(length, style);
		styledTo += length;
		return result;
	}

	bool SCI_METHOD SetStyles(Sci_Position length, const char *styles) override {
		const bool result = TestDocument::SetStyles(length, styles);
		styledTo += length;
		return result;
	}

	// Replaces [position, position + deleteLength) by insertion. TestDocument::Set keeps every
	// prefix (styles, line states, levels); the tail after the edit is put back shifted, as
	// Scintilla's CellBuffer and PerLine shift it. Document::ModifiedAt (Document.cxx:1446) then
	// pulls the end-styled mark back to the edit.
	void Edit(Sci_Position position, Sci_Position deleteLength, std::string_view insertion) {
		const Sci_Position oldLength = Length();
		const Sci_Position deleteEnd = position + deleteLength;
		const Sci_Position lastLineOld = LineFromPosition(deleteEnd);
		const Sci_Position maxLineOld = MaxLine();

		std::string tailStyles;
		tailStyles.reserve(oldLength - deleteEnd);
		for (Sci_Position p = deleteEnd; p < oldLength; p++) {
			tailStyles.push_back(StyleAt(p));
		}
		std::vector<int> tailStates;
		std::vector<int> tailLevels;
		for (Sci_Position line = lastLineOld + 1; line <= maxLineOld; line++) {
			tailStates.push_back(GetLineState(line));
			tailLevels.push_back(GetLevel(line));
		}

		const char *old = BufferPointer();
		std::string text;
		text.reserve(oldLength - deleteLength + insertion.size());
		text.append(old, position);
		text.append(insertion);
		text.append(old + deleteEnd, oldLength - deleteEnd);
		Set(text);

		const Sci_Position insertEnd = position + static_cast<Sci_Position>(insertion.size());
		TestDocument::StartStyling(insertEnd);
		TestDocument::SetStyles(static_cast<Sci_Position>(tailStyles.size()), tailStyles.data());
		const Sci_Position lastLineNew = LineFromPosition(insertEnd);
		for (size_t i = 0; i < tailStates.size(); i++) {
			SetLineState(lastLineNew + 1 + static_cast<Sci_Position>(i), tailStates[i]);
			SetLevel(lastLineNew + 1 + static_cast<Sci_Position>(i), tailLevels[i]);
		}
		// An edit is Scintilla's delete then insert. A delete that leaves its position at the end
		// of the text moves the mark one character further back (Document::DeleteChars,
		// Document.cxx:1501-1504), so the last character's token is restyled; the bytes before
		// the position are the same in the text after the delete and after the insert.
		Sci_Position mark = position;
		if (deleteLength > 0 && position == oldLength - deleteLength && position > 0) {
			mark = GetRelativePosition(position, -1);
		}
		styledTo = std::min(styledTo, mark);
	}
};

}

struct TesseraLexilla {
	EditableDocument doc;
	Scintilla::ILexer5 *lexer = nullptr;
};

extern "C" {

const char *tl_last_error() noexcept {
	return lastError.c_str();
}

int tl_lexer_count() noexcept {
	return catalogueCount;
}

// The name of catalogue entry index (0 <= index < tl_lexer_count()), NUL-terminated, static.
const char *tl_lexer_name(int index) noexcept {
	return catalogue[index]->languageName;
}

// 0 and *out set, 1 on an exception, 2 when Lexilla has no lexer of that name.
int tl_new(const char *lexerName, const char *text, size_t length, TesseraLexilla **out) noexcept {
	*out = nullptr;
	bool unknown = false;
	const int status = Guard([&] {
		const LexerModule *const *module = std::find_if(std::begin(catalogue), std::end(catalogue),
			[&](const LexerModule *m) { return std::strcmp(m->languageName, lexerName) == 0; });
		if (module == std::end(catalogue)) {
			unknown = true;
			return;
		}
		Scintilla::ILexer5 *lexer = (*module)->Create();
		TesseraLexilla *handle = nullptr;
		try {
			handle = new TesseraLexilla();
			handle->lexer = lexer;
			// A word list nothing was ever set on has no word array (WordList::words is null),
			// and setting it to "" keeps it that way (WordList::Set returns early when the
			// length is unchanged, WordList.cxx:125-135). LexObjC's folder reads such a list
			// through WordAt, a null dereference (matchKeyword, LexObjC.cxx:391-401, list 3).
			// Notepad++ never meets it because langs.xml always fills those lists; here every
			// list gets an empty, allocated array, which every lexer reads as an unset list.
			for (int list = 0; list <= KEYWORDSET_MAX; list++) {
				lexer->WordListSet(list, "\x01");
				lexer->WordListSet(list, "");
			}
			handle->doc.Set(std::string_view(text, length));
		} catch (...) {
			lexer->Release();
			if (handle) {
				handle->lexer = nullptr;
				delete handle;
			}
			throw;
		}
		*out = handle;
	});
	if (status == 0 && unknown) {
		return 2;
	}
	return status;
}

void tl_free(TesseraLexilla *handle) noexcept {
	Guard([&] {
		handle->lexer->Release();
		delete handle;
	});
}

int tl_property_set(TesseraLexilla *handle, const char *key, const char *value, Sci_Position *invalid) noexcept {
	return Guard([&] { *invalid = handle->lexer->PropertySet(key, value); });
}

int tl_word_list_set(TesseraLexilla *handle, int list, const char *words, Sci_Position *invalid) noexcept {
	return Guard([&] { *invalid = handle->lexer->WordListSet(list, words); });
}

// Copies the lexer's substyle bases (one style byte each) into bases, at most capacity of them.
int tl_sub_style_bases(TesseraLexilla *handle, unsigned char *bases, size_t capacity, size_t *count) noexcept {
	return Guard([&] {
		const char *all = handle->lexer->GetSubStyleBases();
		const size_t n = all ? std::min(std::strlen(all), capacity) : 0;
		std::memcpy(bases, all, n);
		*count = n;
	});
}

int tl_allocate_sub_styles(TesseraLexilla *handle, int base, int count, int *first) noexcept {
	return Guard([&] { *first = handle->lexer->AllocateSubStyles(base, count); });
}

int tl_set_identifiers(TesseraLexilla *handle, int style, const char *identifiers) noexcept {
	return Guard([&] { handle->lexer->SetIdentifiers(style, identifiers); });
}

int tl_free_sub_styles(TesseraLexilla *handle) noexcept {
	return Guard([&] { handle->lexer->FreeSubStyles(); });
}

// LexInterface::Colourise (Document.cxx:75-101): the style before start is the initial style,
// then Lex and Fold over the same range. 0 <= start <= end <= length is the caller's check.
int tl_colourise(TesseraLexilla *handle, Sci_Position start, Sci_Position end) noexcept {
	return Guard([&] {
		const Sci_Position length = end - start;
		int styleStart = 0;
		if (start > 0) {
			styleStart = handle->doc.StyleAt(start - 1);
		}
		if (length > 0) {
			handle->lexer->Lex(start, length, styleStart, &handle->doc);
			handle->lexer->Fold(start, length, styleStart, &handle->doc);
		}
	});
}

int tl_edit(TesseraLexilla *handle, Sci_Position position, Sci_Position deleteLength, const char *insertion, size_t insertionLength) noexcept {
	return Guard([&] { handle->doc.Edit(position, deleteLength, std::string_view(insertion, insertionLength)); });
}

void tl_invalidate(TesseraLexilla *handle, Sci_Position position) noexcept {
	handle->doc.Invalidate(position);
}

Sci_Position tl_end_styled(const TesseraLexilla *handle) noexcept {
	return handle->doc.EndStyled();
}

Sci_Position tl_length(const TesseraLexilla *handle) noexcept {
	return handle->doc.Length();
}

const char *tl_text(TesseraLexilla *handle) noexcept {
	return handle->doc.BufferPointer();
}

Sci_Position tl_max_line(const TesseraLexilla *handle) noexcept {
	return handle->doc.MaxLine();
}

int tl_styles(const TesseraLexilla *handle, Sci_Position start, Sci_Position length, unsigned char *out) noexcept {
	return Guard([&] {
		for (Sci_Position i = 0; i < length; i++) {
			out[i] = static_cast<unsigned char>(handle->doc.StyleAt(start + i));
		}
	});
}

int tl_line_start(const TesseraLexilla *handle, Sci_Position line, Sci_Position *start) noexcept {
	return Guard([&] { *start = handle->doc.LineStart(line); });
}

int tl_line_from_position(const TesseraLexilla *handle, Sci_Position position, Sci_Position *line) noexcept {
	return Guard([&] { *line = handle->doc.LineFromPosition(position); });
}

int tl_fold_level(const TesseraLexilla *handle, Sci_Position line, int *level) noexcept {
	return Guard([&] { *level = handle->doc.GetLevel(line); });
}

int tl_line_state(const TesseraLexilla *handle, Sci_Position line, int *state) noexcept {
	return Guard([&] { *state = handle->doc.GetLineState(line); });
}

}
