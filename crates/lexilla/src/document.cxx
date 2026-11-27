// Tessera's IDocument (document.h). Sources are scintilla/src at Notepad++ v8.9.9: CellBuffer.cxx,
// PerLine.cxx, Document.cxx, UniConversion.cxx. The Unicode line-end and line character index
// branches are left out: Notepad++ never sets SCI_SETLINEENDTYPESALLOWED.

#include <cstddef>
#include <cstring>

#include <algorithm>
#include <array>
#include <string>
#include <string_view>
#include <vector>

#include "ILexer.h"
#include "Scintilla.h"

#include "document.h"

namespace Tessera {

namespace {

// UniConversion.cxx:310-327.
constexpr unsigned char UTF8BytesOfLead[256] = {
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 00 - 0F
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 10 - 1F
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 20 - 2F
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 30 - 3F
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 40 - 4F
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 50 - 5F
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 60 - 6F
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 70 - 7F
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 80 - 8F
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 90 - 9F
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // A0 - AF
1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // B0 - BF
1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, // C0 - CF
2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, // D0 - DF
3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, // E0 - EF
4, 4, 4, 4, 4, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // F0 - FF
};

constexpr int UTF8MaskWidth = 0x7;
constexpr int UTF8MaskInvalid = 0x8;
constexpr Sci_Position UTF8MaxBytes = 4;
// Document.cxx:183 (tabInChars starts at standardTabSize).
constexpr int standardTabSize = 8;
// CellBuffer::BasicInsertString's block of new line starts (CellBuffer.cxx:883).
constexpr size_t PositionBlockSize = 128;

using CharBytes = std::array<unsigned char, UTF8MaxBytes>;

constexpr bool UTF8IsAscii(unsigned char ch) noexcept {
	return ch < 0x80;
}

constexpr bool UTF8IsTrailByte(unsigned char ch) noexcept {
	return (ch >= 0x80) && (ch < 0xc0);
}

// UniConversion.cxx:339-410.
int UTF8Classify(const unsigned char *us, size_t len) noexcept {
	if (us[0] < 0x80) {
		return 1;
	}
	const size_t byteCount = UTF8BytesOfLead[us[0]];
	if (byteCount == 1 || byteCount > len) {
		return UTF8MaskInvalid | 1;
	}
	if (!UTF8IsTrailByte(us[1])) {
		return UTF8MaskInvalid | 1;
	}
	switch (byteCount) {
	case 2:
		return 2;
	case 3:
		if (UTF8IsTrailByte(us[2])) {
			if ((*us == 0xe0) && ((us[1] & 0xe0) == 0x80)) {
				return UTF8MaskInvalid | 1;
			}
			if ((*us == 0xed) && ((us[1] & 0xe0) == 0xa0)) {
				return UTF8MaskInvalid | 1;
			}
			if ((*us == 0xef) && (us[1] == 0xbf) && (us[2] == 0xbe)) {
				return UTF8MaskInvalid | 3;
			}
			if ((*us == 0xef) && (us[1] == 0xbf) && (us[2] == 0xbf)) {
				return UTF8MaskInvalid | 3;
			}
			if ((*us == 0xef) && (us[1] == 0xb7) && (((us[2] & 0xf0) == 0x90) || ((us[2] & 0xf0) == 0xa0))) {
				return UTF8MaskInvalid | 3;
			}
			return 3;
		}
		break;
	default:
		if (UTF8IsTrailByte(us[2]) && UTF8IsTrailByte(us[3])) {
			if (((us[1] & 0xf) == 0xf) && (us[2] == 0xbf) && ((us[3] == 0xbe) || (us[3] == 0xbf))) {
				return UTF8MaskInvalid | 4;
			}
			if (*us == 0xf4) {
				if (us[1] > 0x8f) {
					return UTF8MaskInvalid | 1;
				}
			} else if ((*us == 0xf0) && ((us[1] & 0xf0) == 0x80)) {
				return UTF8MaskInvalid | 1;
			}
			return 4;
		}
		break;
	}
	return UTF8MaskInvalid | 1;
}

// UniConversion.h:44-55.
int UnicodeFromUTF8(const unsigned char *us) noexcept {
	switch (UTF8BytesOfLead[us[0]]) {
	case 1:
		return us[0];
	case 2:
		return ((us[0] & 0x1F) << 6) + (us[1] & 0x3F);
	case 3:
		return ((us[0] & 0xF) << 12) + ((us[1] & 0x3F) << 6) + (us[2] & 0x3F);
	default:
		return ((us[0] & 0x7) << 18) + ((us[1] & 0x3F) << 12) + ((us[2] & 0x3F) << 6) + (us[3] & 0x3F);
	}
}

}

// SplitVector::ValueAt: 0 outside the text.
unsigned char Document::UCharAt(Sci_Position position) const noexcept {
	if (position < 0 || position >= Length()) {
		return 0;
	}
	return static_cast<unsigned char>(text[position]);
}

// Document.cxx:802-826.
bool Document::InGoodUTF8(Sci_Position pos, Sci_Position &start, Sci_Position &end) const noexcept {
	Sci_Position trail = pos;
	while ((trail > 0) && (pos - trail < UTF8MaxBytes) && UTF8IsTrailByte(UCharAt(trail - 1)))
		trail--;
	start = (trail > 0) ? trail - 1 : trail;
	const unsigned char leadByte = UCharAt(start);
	const int widthCharBytes = UTF8BytesOfLead[leadByte];
	if (widthCharBytes == 1) {
		return false;
	}
	const int trailBytes = widthCharBytes - 1;
	const Sci_Position len = pos - start;
	if (len > trailBytes)
		return false;
	CharBytes charBytes{leadByte};
	for (Sci_Position b = 1; b < widthCharBytes && ((start + b) < Length()); b++)
		charBytes[b] = UCharAt(start + b);
	const int utf8status = UTF8Classify(charBytes.data(), widthCharBytes);
	if (utf8status & UTF8MaskInvalid)
		return false;
	end = start + widthCharBytes;
	return true;
}

// Document::NextPosition (Document.cxx:893-932), code page 65001.
Sci_Position Document::NextPosition(Sci_Position pos, int moveDir) const noexcept {
	const int increment = (moveDir > 0) ? 1 : -1;
	if (pos + increment <= 0)
		return 0;
	const Sci_Position length = Length();
	if (pos + increment >= length)
		return length;
	if (increment == 1) {
		const unsigned char leadByte = UCharAt(pos);
		if (UTF8IsAscii(leadByte)) {
			pos++;
		} else {
			const int widthCharBytes = UTF8BytesOfLead[leadByte];
			CharBytes charBytes{leadByte};
			for (int b = 1; b < widthCharBytes; b++)
				charBytes[b] = UCharAt(pos + b);
			const int utf8status = UTF8Classify(charBytes.data(), widthCharBytes);
			if (utf8status & UTF8MaskInvalid)
				pos++;
			else
				pos += utf8status & UTF8MaskWidth;
		}
	} else {
		pos--;
		const unsigned char ch = UCharAt(pos);
		if (UTF8IsTrailByte(ch)) {
			Sci_Position startUTF = pos;
			Sci_Position endUTF = pos;
			if (InGoodUTF8(pos, startUTF, endUTF)) {
				pos = startUTF;
			}
		}
	}
	return pos;
}

// LineVector::InsertText over Partitioning::InsertText: the lines after `line` move by delta.
void Document::InsertText(Sci_Position line, Sci_Position delta) noexcept {
	for (size_t i = static_cast<size_t>(line) + 1; i < starts.size(); i++) {
		starts[i] += delta;
	}
}

// LineVector::InsertLine (CellBuffer.cxx:197-213): a line inserted at a line start gives its
// per-line data to the line before (line--).
void Document::InsertLine(Sci_Position line, Sci_Position position, bool lineStart) {
	starts.insert(starts.begin() + line, position);
	if ((line > 0) && lineStart)
		line--;
	PerLineInsertLines(line, 1);
}

// LineVector::InsertLines (CellBuffer.cxx:214-234).
void Document::InsertLines(Sci_Position line, const Sci_Position *positions, size_t lines, bool lineStart) {
	starts.insert(starts.begin() + line, positions, positions + lines);
	if ((line > 0) && lineStart)
		line--;
	PerLineInsertLines(line, static_cast<Sci_Position>(lines));
}

// LineVector::SetLineStart over Partitioning::SetPartitionStartPosition.
void Document::SetLineStart(Sci_Position line, Sci_Position position) noexcept {
	if (line >= 0 && static_cast<size_t>(line) < starts.size()) {
		starts[line] = position;
	}
}

// LineVector::RemoveLine (CellBuffer.cxx:238-249).
void Document::RemoveLine(Sci_Position line) {
	starts.erase(starts.begin() + line);
	PerLineRemoveLine(line);
}

// LineState::InsertLines (PerLine.cxx:305-311) and LineLevels::InsertLines (PerLine.cxx:228-233):
// the new lines copy the data of the line they are inserted at, once any exists.
void Document::PerLineInsertLines(Sci_Position line, Sci_Position lines) {
	const size_t at = static_cast<size_t>(line);
	const size_t count = static_cast<size_t>(lines);
	if (!lineStates.empty()) {
		if (lineStates.size() < at) {
			lineStates.resize(at, 0);
		}
		const int val = (at < lineStates.size()) ? lineStates[at] : 0;
		lineStates.insert(lineStates.begin() + line, count, val);
	}
	if (!levels.empty()) {
		const int level = (at < levels.size()) ? levels[at] : SC_FOLDLEVELBASE;
		levels.insert(levels.begin() + std::min(at, levels.size()), count, level);
	}
}

// LineState::RemoveLine (PerLine.cxx:313-317) and LineLevels::RemoveLine (PerLine.cxx:235-246):
// the removed line's header flag merges into the line before, and the last line loses it.
void Document::PerLineRemoveLine(Sci_Position line) {
	const size_t at = static_cast<size_t>(line);
	if (lineStates.size() > at) {
		lineStates.erase(lineStates.begin() + line);
	}
	if (!levels.empty() && at < levels.size()) {
		const int firstHeader = levels[at] & SC_FOLDLEVELHEADERFLAG;
		levels.erase(levels.begin() + line);
		if (line > 0) {
			if (at == levels.size() - 1)
				levels[at - 1] &= ~SC_FOLDLEVELHEADERFLAG;
			else
				levels[at - 1] |= firstHeader;
		}
	}
}

// CellBuffer::BasicInsertString (CellBuffer.cxx:836-1017) without Unicode line ends or the
// line character index.
void Document::BasicInsertString(Sci_Position position, const char *s, Sci_Position insertLength) {
	if (insertLength == 0)
		return;

	const unsigned char chAfter = UCharAt(position);
	const Sci_Position linePosition = LineFromPosition(position);
	Sci_Position lineInsert = linePosition + 1;

	text.insert(static_cast<size_t>(position), s, static_cast<size_t>(insertLength));
	styles.insert(static_cast<size_t>(position), static_cast<size_t>(insertLength), '\0');

	const bool atLineStart = LineStart(lineInsert - 1) == position;
	// Point all the lines after the insertion point further along in the buffer
	InsertText(lineInsert - 1, insertLength);
	unsigned char chPrev = UCharAt(position - 1);
	if (chPrev == '\r' && chAfter == '\n') {
		// Splitting up a crlf pair at position
		InsertLine(lineInsert, position, false);
		lineInsert++;
	}

	Sci_Position positions[PositionBlockSize]{};
	size_t nPositions = 0;

	const char *const end = s + insertLength - 1;
	const char *ptr = s;
	unsigned char ch = 0;

	if (chPrev == '\r' && *ptr == '\n') {
		++ptr;
		// Patch up what was end of line
		SetLineStart(lineInsert - 1, (position + ptr - s));
	}

	if (ptr < end) {
		do {
			// skip to line end
			ch = *ptr++;
			while (ch != '\r' && ch != '\n' && ptr < end) {
				chPrev = ch;
				ch = *ptr++;
			}
			if (ch == '\r' || ch == '\n') {
				if (ch == '\r' && *ptr == '\n') {
					++ptr;
				}
				positions[nPositions++] = position + ptr - s;
				if (nPositions == PositionBlockSize) {
					InsertLines(lineInsert, positions, nPositions, atLineStart);
					lineInsert += nPositions;
					nPositions = 0;
				}
			}
			chPrev = ch;
		} while (ptr < end);
	}

	if (nPositions != 0) {
		InsertLines(lineInsert, positions, nPositions, atLineStart);
		lineInsert += nPositions;
	}

	ch = *end;
	if (ptr == end) {
		++ptr;
		if (ch == '\r' || ch == '\n') {
			InsertLine(lineInsert, (position + ptr - s), atLineStart);
			lineInsert++;
		}
	}

	// Joining two lines where last insertion is cr and following substance starts with lf
	if (chAfter == '\n' && ch == '\r') {
		// End of line already in buffer so drop the newly created one
		RemoveLine(lineInsert - 1);
	}
}

// CellBuffer::BasicDeleteChars (CellBuffer.cxx:1019-1110) without Unicode line ends or the line
// character index. Line starts are fixed up before the text goes, reading the text being removed.
void Document::BasicDeleteChars(Sci_Position position, Sci_Position deleteLength) {
	if (deleteLength == 0)
		return;

	if ((position == 0) && (deleteLength == Length())) {
		// LineVector::Init (CellBuffer.cxx:183-190): lines and their data start over.
		starts.assign(1, 0);
		lineStates.clear();
		levels.clear();
	} else {
		const Sci_Position linePosition = LineFromPosition(position);
		Sci_Position lineRemove = linePosition + 1;

		InsertText(lineRemove - 1, -deleteLength);
		const unsigned char chPrev = UCharAt(position - 1);
		const unsigned char chBefore = chPrev;
		unsigned char chNext = UCharAt(position);

		bool ignoreNL = false;
		if (chPrev == '\r' && chNext == '\n') {
			// Move back one
			SetLineStart(lineRemove, position);
			lineRemove++;
			ignoreNL = true; // First \n is not real deletion
		}

		unsigned char ch = chNext;
		for (Sci_Position i = 0; i < deleteLength; i++) {
			chNext = UCharAt(position + i + 1);
			if (ch == '\r') {
				if (chNext != '\n') {
					RemoveLine(lineRemove);
				}
			} else if (ch == '\n') {
				if (ignoreNL) {
					ignoreNL = false; // Further \n are real deletions
				} else {
					RemoveLine(lineRemove);
				}
			}
			ch = chNext;
		}
		// May have to fix up end if last deletion causes cr to be next to lf
		// or removes one of a crlf pair
		const unsigned char chAfter = UCharAt(position + deleteLength);
		if (chBefore == '\r' && chAfter == '\n') {
			// Using lineRemove-1 as cr ended line before start of deletion
			RemoveLine(lineRemove - 1);
			SetLineStart(lineRemove - 1, position + 1);
		}
	}
	text.erase(static_cast<size_t>(position), static_cast<size_t>(deleteLength));
	styles.erase(static_cast<size_t>(position), static_cast<size_t>(deleteLength));
}

// Document::InsertString (Document.cxx:1519-1574): the insertion, then ModifiedAt(position).
void Document::InsertString(Sci_Position position, std::string_view s) {
	if (s.empty())
		return;
	BasicInsertString(position, s.data(), static_cast<Sci_Position>(s.size()));
	ModifiedAt(position);
}

// Document::DeleteChars (Document.cxx:1473-1517): a deletion that leaves its position at the end
// of the text restyles from the character before it.
void Document::DeleteChars(Sci_Position pos, Sci_Position len) {
	if (pos < 0 || len <= 0 || (pos + len) > Length())
		return;
	BasicDeleteChars(pos, len);
	if ((pos < Length()) || (pos == 0))
		ModifiedAt(pos);
	else
		ModifiedAt(NextPosition(pos, -1));
}

void Document::ModifiedAt(Sci_Position position) noexcept {
	if (endStyled > position)
		endStyled = position;
}

Sci_Position Document::EndStyled() const noexcept {
	return endStyled;
}

Sci_Position Document::LinesTotal() const noexcept {
	return static_cast<Sci_Position>(starts.size());
}

int SCI_METHOD Document::Version() const {
	return Scintilla::dvRelease4;
}

// Document::SetErrorStatus tells the watchers, which this document has none of; no lexer at
// v8.9.9 calls it.
void SCI_METHOD Document::SetErrorStatus(int) {
}

Sci_Position SCI_METHOD Document::Length() const {
	return static_cast<Sci_Position>(text.size());
}

// CellBuffer::GetCharRange (CellBuffer.cxx:353-366): an out-of-range request copies nothing.
void SCI_METHOD Document::GetCharRange(char *buffer, Sci_Position position, Sci_Position lengthRetrieve) const {
	if (lengthRetrieve <= 0)
		return;
	if (position < 0)
		return;
	if ((position + lengthRetrieve) > Length())
		return;
	std::memcpy(buffer, text.data() + position, static_cast<size_t>(lengthRetrieve));
}

// CellBuffer::StyleAt (CellBuffer.cxx:368-370): 0 outside the text.
char SCI_METHOD Document::StyleAt(Sci_Position position) const {
	if (position < 0 || position >= Length()) {
		return 0;
	}
	return styles[position];
}

// Partitioning::PartitionFromPosition: the last line at or past the end, line 0 before the start.
Sci_Position SCI_METHOD Document::LineFromPosition(Sci_Position position) const {
	if (starts.size() <= 1 || position < 0)
		return 0;
	if (position >= Length())
		return LinesTotal() - 1;
	const auto it = std::upper_bound(starts.begin(), starts.end(), position);
	return static_cast<Sci_Position>(it - starts.begin()) - 1;
}

// CellBuffer::LineStart (CellBuffer.cxx:621-627).
Sci_Position SCI_METHOD Document::LineStart(Sci_Position line) const {
	if (line < 0)
		return 0;
	if (line >= LinesTotal())
		return Length();
	return starts[line];
}

// LineLevels::GetLevel (PerLine.cxx:269-274).
int SCI_METHOD Document::GetLevel(Sci_Position line) const {
	if ((line >= 0) && (static_cast<size_t>(line) < levels.size())) {
		return levels[line];
	}
	return SC_FOLDLEVELBASE;
}

// Document::SetLevel over LineLevels::SetLevel (Document.cxx:614-624, PerLine.cxx:255-267):
// the previous level; the first level set sizes the levels to the lines plus one.
int SCI_METHOD Document::SetLevel(Sci_Position line, int level) {
	int prev = level;
	const Sci_Position lines = LinesTotal();
	if ((line >= 0) && (line < lines)) {
		if (levels.empty()) {
			levels.assign(static_cast<size_t>(lines) + 1, SC_FOLDLEVELBASE);
		}
		prev = levels[line];
		levels[line] = level;
	}
	return prev;
}

// LineState::GetLineState (PerLine.cxx:329-334).
int SCI_METHOD Document::GetLineState(Sci_Position line) const {
	if (line < 0)
		return 0;
	if (lineStates.size() < static_cast<size_t>(line) + 1) {
		lineStates.resize(static_cast<size_t>(line) + 1, 0);
	}
	return lineStates[line];
}

// Document::SetLineState over LineState::SetLineState (Document.cxx:2709-2717,
// PerLine.cxx:319-327): the previous state.
int SCI_METHOD Document::SetLineState(Sci_Position line, int state) {
	int stateOld = state;
	const Sci_Position lines = LinesTotal();
	if ((line >= 0) && (line < lines)) {
		if (lineStates.size() < static_cast<size_t>(lines) + 1) {
			lineStates.resize(static_cast<size_t>(lines) + 1, 0);
		}
		stateOld = lineStates[line];
		lineStates[line] = state;
	}
	return stateOld;
}

void SCI_METHOD Document::StartStyling(Sci_Position position) {
	endStyled = position;
}

// Document::SetStyleFor and SetStyles over CellBuffer (Document.cxx:2620-2650): styles outside
// the text are dropped (SplitVector::SetValueAt) and the mark moves by the full length.
bool SCI_METHOD Document::SetStyleFor(Sci_Position length, char style) {
	for (Sci_Position i = 0; i < length; i++) {
		const Sci_Position position = endStyled + i;
		if (position >= 0 && position < Length()) {
			styles[position] = style;
		}
	}
	endStyled += length;
	return true;
}

bool SCI_METHOD Document::SetStyles(Sci_Position length, const char *stylesIn) {
	for (Sci_Position i = 0; i < length; i++) {
		const Sci_Position position = endStyled + i;
		if (position >= 0 && position < Length()) {
			styles[position] = stylesIn[i];
		}
	}
	endStyled += length;
	return true;
}

void SCI_METHOD Document::DecorationSetCurrentIndicator(int) {
}

void SCI_METHOD Document::DecorationFillRange(Sci_Position, int, Sci_Position) {
}

void SCI_METHOD Document::ChangeLexerState(Sci_Position, Sci_Position) {
}

int SCI_METHOD Document::CodePage() const {
	return SC_CP_UTF8;
}

bool SCI_METHOD Document::IsDBCSLeadByte(char) const {
	return false;
}

const char *SCI_METHOD Document::BufferPointer() {
	return text.c_str();
}

// Document::GetLineIndentation (Document.cxx:1788-1803).
int SCI_METHOD Document::GetLineIndentation(Sci_Position line) {
	int indent = 0;
	if ((line >= 0) && (line < LinesTotal())) {
		const Sci_Position lineStart = LineStart(line);
		const Sci_Position length = Length();
		for (Sci_Position i = lineStart; i < length; i++) {
			const char ch = text[i];
			if (ch == ' ')
				indent++;
			else if (ch == '\t')
				indent = ((indent / standardTabSize) + 1) * standardTabSize;
			else
				return indent;
		}
	}
	return indent;
}

// CellBuffer::LineEnd (CellBuffer.cxx:629-656).
Sci_Position SCI_METHOD Document::LineEnd(Sci_Position line) const {
	if (line < 0) {
		return -1;
	}
	if (line >= LinesTotal() - 1) {
		return Length();
	}
	Sci_Position position = LineStart(line + 1);
	position--; // Back over CR or LF
	// When line terminator is CR+LF, may need to go back one more
	if ((position > LineStart(line)) && (UCharAt(position - 1) == '\r')) {
		position--;
	}
	return position;
}

// Document::GetRelativePosition (Document.cxx:1045-1063), code page 65001.
Sci_Position SCI_METHOD Document::GetRelativePosition(Sci_Position positionStart, Sci_Position characterOffset) const {
	Sci_Position pos = positionStart;
	const int increment = (characterOffset > 0) ? 1 : -1;
	while (characterOffset != 0) {
		const Sci_Position posNext = NextPosition(pos, increment);
		if (posNext == pos)
			return -1;
		pos = posNext;
		characterOffset -= increment;
	}
	return pos;
}

// Document::GetCharacterAndWidth (Document.cxx:1085-1118), code page 65001: an invalid sequence
// is its lead byte alone, reported as 0xDC80 + lead.
int SCI_METHOD Document::GetCharacterAndWidth(Sci_Position position, Sci_Position *pWidth) const {
	int bytesInCharacter = 1;
	const unsigned char leadByte = UCharAt(position);
	int character = leadByte;
	if (!UTF8IsAscii(leadByte)) {
		const int widthCharBytes = UTF8BytesOfLead[leadByte];
		CharBytes charBytes{leadByte};
		for (int b = 1; b < widthCharBytes; b++)
			charBytes[b] = UCharAt(position + b);
		const int utf8status = UTF8Classify(charBytes.data(), widthCharBytes);
		if (utf8status & UTF8MaskInvalid) {
			constexpr int singletonInvalidStart = 0xDC80;
			character = singletonInvalidStart + leadByte;
		} else {
			bytesInCharacter = utf8status & UTF8MaskWidth;
			character = UnicodeFromUTF8(charBytes.data());
		}
	}
	if (pWidth) {
		*pWidth = bytesInCharacter;
	}
	return character;
}

}
