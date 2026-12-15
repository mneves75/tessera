// libFuzzer harness for crates/lexilla's C ABI (src/bridge.cxx), driven as src/lib.rs drives it:
// the first byte picks a lexer, the second sets options, keyword lists come from the first line
// when asked, and the rest is the document. Lexing starts and stops only at line starts or the end,
// and edits stay in bounds, because src/lib.rs refuses everything else before calling C++.
#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <string>

using Sci_Position = std::ptrdiff_t;
struct TesseraLexilla;
extern "C" {
int tl_lexer_count() noexcept;
const char *tl_lexer_name(int index) noexcept;
int tl_new(const char *lexerName, const char *text, size_t length, TesseraLexilla **out) noexcept;
void tl_free(TesseraLexilla *handle) noexcept;
int tl_property_set(TesseraLexilla *handle, const char *key, const char *value, Sci_Position *invalid) noexcept;
int tl_word_list_set(TesseraLexilla *handle, int list, const char *words, Sci_Position *invalid) noexcept;
int tl_colourise(TesseraLexilla *handle, Sci_Position start, Sci_Position end) noexcept;
int tl_edit(TesseraLexilla *handle, Sci_Position position, Sci_Position deleteLength, const char *insertion,
	size_t insertionLength) noexcept;
Sci_Position tl_length(const TesseraLexilla *handle) noexcept;
int tl_line_start(const TesseraLexilla *handle, Sci_Position line, Sci_Position *start) noexcept;
int tl_line_from_position(const TesseraLexilla *handle, Sci_Position position, Sci_Position *line) noexcept;
}

namespace {
// Restyles from the start of the line holding `position` to the end, as Document::style_to does.
void restyle(TesseraLexilla *doc, Sci_Position position) {
	Sci_Position line = 0, start = 0;
	if (tl_line_from_position(doc, position, &line) == 0 && tl_line_start(doc, line, &start) == 0)
		tl_colourise(doc, start, tl_length(doc));
}
} // namespace

extern "C" int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {
	if (size < 4)
		return 0;
	const int count = tl_lexer_count();
	const char *name = tl_lexer_name(data[0] % count);
	const uint8_t options = data[1];
	const uint8_t editAt = data[2];
	const uint8_t editLength = data[3];
	data += 4;
	size -= 4;
	std::string keywords;
	if (options & 1) {
		const void *newline = std::memchr(data, '\n', size);
		const size_t length = newline ? static_cast<const uint8_t *>(newline) - data : size;
		keywords.assign(reinterpret_cast<const char *>(data), length);
		keywords.erase(std::remove(keywords.begin(), keywords.end(), '\0'), keywords.end());
		data += length;
		size -= length;
	}
	TesseraLexilla *doc = nullptr;
	if (tl_new(name, reinterpret_cast<const char *>(data), size, &doc) != 0)
		return 0;
	Sci_Position invalid = 0;
	tl_property_set(doc, "fold", (options & 2) ? "1" : "0", &invalid);
	tl_property_set(doc, "fold.compact", (options & 4) ? "1" : "0", &invalid);
	if (!keywords.empty())
		for (int list = 0; list < 9; list++)
			tl_word_list_set(doc, list, keywords.c_str(), &invalid);
	const Sci_Position length = tl_length(doc);
	tl_colourise(doc, 0, length);
	if (options & 8) {
		// One edit: delete up to 255 bytes at a position scaled into the text, insert the first ones.
		const Sci_Position at = length ? (static_cast<Sci_Position>(editAt) * length) / 255 : 0;
		const Sci_Position deleted = std::min<Sci_Position>(editLength, length - at);
		const size_t inserted = std::min<size_t>(size, editLength / 2);
		if (tl_edit(doc, at, deleted, reinterpret_cast<const char *>(data), inserted) == 0)
			restyle(doc, at > 0 ? at - 1 : 0);
	}
	tl_free(doc);
	return 0;
}
