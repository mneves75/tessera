// What a lexer sees of a Scintilla document, as Notepad++ v8.9.9's Scintilla gives it: the text
// and its styles (CellBuffer), line starts kept the way CellBuffer and LineVector keep them (LF, CR
// and CR LF end a line; Unicode line ends are off, as Notepad++ never enables them), the
// per-line states and fold levels that move with their lines (PerLine.cxx), and the end-styled
// mark (Document). Ported from scintilla/src at v8.9.9, each part citing its source, over
// Scintilla's own SplitVector and Partitioning (vendored in upstream/scintilla/src), so an edit
// costs what it costs in Scintilla rather than a move of the whole text.
// Code page 65001 only; no undo, watchers, decorations or line character index.

#ifndef TESSERA_DOCUMENT_H
#define TESSERA_DOCUMENT_H

#include <cassert>
#include <cstddef>

#include <algorithm>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "ILexer.h"

// Debugging.h's assertion, which the vendored headers call; NDEBUG compiles it out as upstream's
// release builds do.
#ifndef PLATFORM_ASSERT
#define PLATFORM_ASSERT(c) assert(c)
#endif

#include "SplitVector.h"
#include "Partitioning.h"

namespace Tessera {

class Document : public Scintilla::IDocument {
	// CellBuffer::substance and CellBuffer::style (CellBuffer.h:102-103).
	Scintilla::Internal::SplitVector<char> text;
	Scintilla::Internal::SplitVector<char> styles;
	// LineVector::starts (CellBuffer.cxx:159): one partition per line.
	Scintilla::Internal::Partitioning<Sci_Position> starts{256};
	// LineState::lineStates and LineLevels::levels. Reading a line state grows lineStates
	// (LineState::GetLineState, PerLine.cxx:329-334), so they are mutable.
	mutable std::vector<int> lineStates;
	std::vector<int> levels;
	Sci_Position endStyled = 0;

	unsigned char UCharAt(Sci_Position position) const noexcept;
	bool InGoodUTF8(Sci_Position pos, Sci_Position &start, Sci_Position &end) const noexcept;
	Sci_Position NextPosition(Sci_Position pos, int moveDir) const noexcept;

	// LineVector over starts, calling the per-line data as Document's PerLine handlers do.
	void InsertText(Sci_Position line, Sci_Position delta) noexcept;
	void InsertLine(Sci_Position line, Sci_Position position, bool lineStart);
	void InsertLines(Sci_Position line, const Sci_Position *positions, size_t lines, bool lineStart);
	void SetLineStart(Sci_Position line, Sci_Position position) noexcept;
	void RemoveLine(Sci_Position line);
	void PerLineInsertLines(Sci_Position line, Sci_Position lines);
	void PerLineRemoveLine(Sci_Position line);

	void BasicInsertString(Sci_Position position, const char *s, Sci_Position insertLength);
	void BasicDeleteChars(Sci_Position position, Sci_Position deleteLength);

public:
	Document() = default;
	Document(const Document &) = delete;
	Document &operator=(const Document &) = delete;
	virtual ~Document() = default;

	// Document::InsertString and Document::DeleteChars: the edit, then ModifiedAt. The caller
	// keeps position (and position + length) within 0..=Length().
	void InsertString(Sci_Position position, std::string_view s);
	void DeleteChars(Sci_Position position, Sci_Position length);
	// Document::ModifiedAt (Document.cxx:1446-1449).
	void ModifiedAt(Sci_Position position) noexcept;
	Sci_Position EndStyled() const noexcept;
	// Document::LinesTotal: one more than the number of line ends.
	Sci_Position LinesTotal() const noexcept;

	int SCI_METHOD Version() const override;
	void SCI_METHOD SetErrorStatus(int status) override;
	Sci_Position SCI_METHOD Length() const override;
	void SCI_METHOD GetCharRange(char *buffer, Sci_Position position, Sci_Position lengthRetrieve) const override;
	char SCI_METHOD StyleAt(Sci_Position position) const override;
	Sci_Position SCI_METHOD LineFromPosition(Sci_Position position) const override;
	Sci_Position SCI_METHOD LineStart(Sci_Position line) const override;
	int SCI_METHOD GetLevel(Sci_Position line) const override;
	int SCI_METHOD SetLevel(Sci_Position line, int level) override;
	int SCI_METHOD GetLineState(Sci_Position line) const override;
	int SCI_METHOD SetLineState(Sci_Position line, int state) override;
	void SCI_METHOD StartStyling(Sci_Position position) override;
	bool SCI_METHOD SetStyleFor(Sci_Position length, char style) override;
	bool SCI_METHOD SetStyles(Sci_Position length, const char *styles) override;
	void SCI_METHOD DecorationSetCurrentIndicator(int indicator) override;
	void SCI_METHOD DecorationFillRange(Sci_Position position, int value, Sci_Position fillLength) override;
	void SCI_METHOD ChangeLexerState(Sci_Position start, Sci_Position end) override;
	int SCI_METHOD CodePage() const override;
	bool SCI_METHOD IsDBCSLeadByte(char ch) const override;
	const char *SCI_METHOD BufferPointer() override;
	int SCI_METHOD GetLineIndentation(Sci_Position line) override;
	Sci_Position SCI_METHOD LineEnd(Sci_Position line) const override;
	Sci_Position SCI_METHOD GetRelativePosition(Sci_Position positionStart, Sci_Position characterOffset) const override;
	int SCI_METHOD GetCharacterAndWidth(Sci_Position position, Sci_Position *pWidth) const override;
};

}

#endif
