// libFuzzer harness for crates/npp_regex's C ABI (bridge/npp_regex.cpp), with src/lib.rs's checks:
// the pattern and format have no NUL, the pattern is not empty, both positions are inside the
// text, and a format with a \x{...} escape is refused before C++ sees it. Input: two flag bytes,
// a pattern length byte, the pattern, a format length byte, the format, then the text.
#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <string>
#include <utility>

struct Handle;
extern "C" {
Handle *npp_regex_new(const char *bytes, size_t len) noexcept;
void npp_regex_free(Handle *handle) noexcept;
ptrdiff_t npp_regex_find(Handle *handle, const char *pattern, ptrdiff_t minPos, ptrdiff_t maxPos, int flags,
	ptrdiff_t *length) noexcept;
bool npp_regex_format(Handle *handle, const char *format, const char **out, size_t *outLength) noexcept;
}

namespace {
// The bytes as UTF-8 by Rust's str rules (no overlong forms, surrogates or values past 10FFFF),
// each byte that starts no valid sequence replaced by '?': src/lib.rs takes only &str, and the
// crate documents invalid UTF-8 as outside the wrapper's contract (lib.rs:11-13).
std::string utf8(const uint8_t *bytes, size_t size) {
	std::string out;
	out.reserve(size);
	for (size_t i = 0; i < size;) {
		const uint8_t lead = bytes[i];
		const size_t length = lead < 0x80 ? 1
			: lead >= 0xC2 && lead <= 0xDF ? 2
			: lead >= 0xE0 && lead <= 0xEF ? 3
			: lead >= 0xF0 && lead <= 0xF4 ? 4
			: 0;
		bool valid = length != 0 && i + length <= size;
		if (valid && length > 1) {
			const uint8_t low = lead == 0xE0 ? 0xA0 : lead == 0xF0 ? 0x90 : 0x80;
			const uint8_t high = lead == 0xED ? 0x9F : lead == 0xF4 ? 0x8F : 0xBF;
			valid = bytes[i + 1] >= low && bytes[i + 1] <= high;
			for (size_t k = 2; valid && k < length; k++)
				valid = (bytes[i + k] & 0xC0) == 0x80;
		}
		if (valid) {
			out.append(reinterpret_cast<const char *>(bytes + i), length);
			i += length;
		} else {
			out.push_back('?');
			i++;
		}
	}
	return out;
}

bool take(const uint8_t *&data, size_t &size, std::string &out) {
	if (size < 1)
		return false;
	const size_t length = std::min<size_t>(data[0], size - 1);
	out = utf8(data + 1, length);
	out.erase(std::remove(out.begin(), out.end(), '\0'), out.end());
	data += 1 + length;
	size -= 1 + length;
	return true;
}
} // namespace

extern "C" int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {
	if (size < 2)
		return 0;
	// The words FindFlags::bits can produce: REGEXP | POSIX always, the optional bits from the first
	// byte, and at most one EMPTYMATCH mode (NOTAFTERMATCH or ALL) from the second.
	const uint8_t bits = data[0];
	uint32_t flags = 0x0020'0000 | 0x0040'0000;
	for (const auto &[on, bit] : {std::pair<bool, uint32_t>{(bits & 1) != 0, 0x4}, {(bits & 2) != 0, 0x2},
			 {(bits & 4) != 0, 0x1000'0000}, {(bits & 8) != 0, 0x8000'0000}, {(bits & 16) != 0, 0x0800'0000}})
		if (on)
			flags |= bit;
	if (data[1] % 3 == 1)
		flags |= 0x2000'0000;
	else if (data[1] % 3 == 2)
		flags |= 0x4000'0000;
	data += 2;
	size -= 2;
	std::string pattern, format;
	if (!take(data, size, pattern) || !take(data, size, format) || pattern.empty())
		return 0;
	if (format.find("\\x{") != std::string::npos)
		format.clear();
	const std::string text = utf8(data, size);
	Handle *doc = npp_regex_new(text.data(), text.size());
	if (!doc)
		return 0;
	// Forward and backward over the whole text, and over its middle third: find checks only that
	// both positions are at most the length, so they may fall inside a character.
	const ptrdiff_t length = static_cast<ptrdiff_t>(text.size());
	for (const auto &[from, to] : {std::pair<ptrdiff_t, ptrdiff_t>{0, length}, {length, 0},
			 {length / 3, 2 * length / 3}, {2 * length / 3, length / 3}}) {
		ptrdiff_t matched = static_cast<ptrdiff_t>(pattern.size());
		const ptrdiff_t at = npp_regex_find(doc, pattern.c_str(), from, to, static_cast<int>(flags), &matched);
		if (at >= 0 && !format.empty()) {
			const char *out = nullptr;
			size_t outLength = 0;
			npp_regex_format(doc, format.c_str(), &out, &outLength);
		}
	}
	npp_regex_free(doc);
	return 0;
}
