#ifndef TESSERA_IOS_CORE_H
#define TESSERA_IOS_CORE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Frees a NUL-terminated UTF-8 string returned by any `tessera_ios_*_json` function.
void tessera_ios_string_free(char *ptr);

/// Frees a byte buffer returned by `tessera_ios_encode`.
void tessera_ios_bytes_free(uint8_t *ptr, size_t len);

/// Decodes raw document bytes via `npp_core::doc::load` (detecting BOM/encoding/EOL).
/// Returns JSON `{ "ok": true, "text": ..., "encoding": ..., "eol": ..., "lossless": ... }`
/// or `{ "ok": false, "error": ... }`. Caller must free with `tessera_ios_string_free`.
char *tessera_ios_decode_json(const uint8_t *bytes, size_t len);

/// Encodes LF text according to `encoding` ("UTF-8", "UTF-8 BOM", "UTF-16 LE", "UTF-16 BE",
/// "UTF-16 LE No BOM", "UTF-16 BE No BOM", "cp1252", etc.) and `eol` ("LF", "CRLF", "CR").
/// Returns newly allocated bytes and sets `*out_len`, or NULL on error.
/// Caller must free with `tessera_ios_bytes_free(ptr, out_len)`.
uint8_t *tessera_ios_encode(
    const char *text,
    const char *encoding,
    const char *eol,
    size_t *out_len
);

/// Searches `text` with Notepad++'s Boost regex engine (`npp_regex`).
/// Returns JSON `{ "ok": true, "matches": [{"utf16Start": N, "utf16End": N, "byteStart": N, "byteEnd": N}, ...] }`
/// or `{ "ok": false, "error": ... }`. Caller must free with `tessera_ios_string_free`.
char *tessera_ios_regex_search_json(
    const char *text,
    const char *pattern,
    bool match_case,
    bool dot_matches_newline
);

/// Replaces all Boost regex matches of `pattern` in `text` using `replacement` (supports `\1`, `$1`, etc.).
/// Returns JSON `{ "ok": true, "text": ..., "count": N }` or `{ "ok": false, "error": ... }`.
/// Caller must free with `tessera_ios_string_free`.
char *tessera_ios_regex_replace_json(
    const char *text,
    const char *pattern,
    const char *replacement,
    bool match_case,
    bool dot_matches_newline
);

/// Applies a Notepad++-compatible line transformation (`sort_asc`, `sort_desc`, `sort_ci_asc`,
/// `trim_trailing`, `dedup_consecutive`, `remove_empty`).
/// Returns JSON `{ "ok": true, "text": ... }` or `{ "ok": false, "error": ... }`.
char *tessera_ios_transform_lines_json(const char *text, const char *op);

/// Computes text statistics `{ "lines": N, "words": N, "chars": N, "bytes": N }`.
/// Caller must free with `tessera_ios_string_free`.
char *tessera_ios_text_stats_json(const char *text);

#ifdef __cplusplus
}
#endif

#endif /* TESSERA_IOS_CORE_H */
