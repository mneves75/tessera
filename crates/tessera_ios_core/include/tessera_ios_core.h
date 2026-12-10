#ifndef TESSERA_IOS_CORE_H
#define TESSERA_IOS_CORE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Frees a NUL-terminated UTF-8 JSON string returned by any `tessera_ios_*_json` function.
void tessera_ios_string_free(char *ptr);

/// Frees a byte buffer returned by `tessera_ios_encode`.
void tessera_ios_bytes_free(uint8_t *ptr, size_t len);

/// Decodes raw document bytes via `npp_core::doc::load` (detecting BOM/encoding/EOL/exceptions).
/// Returns JSON `{ "ok": true, "text": ..., "encoding": ..., "eol": ..., "exceptions": [[off, eol], ...], "lossless": ... }`
/// or `{ "ok": false, "error": ... }`. Caller must free with `tessera_ios_string_free`.
char *tessera_ios_decode_json(const uint8_t *bytes, size_t len);

/// Encodes length-delimited UTF-8 LF text according to `encoding`, `eol`, and optional JSON `exceptions_json`
/// (`NULL` or `[[offset, "LF"|"CRLF"|"CR"], ...]`). Preserves embedded U+0000 bytes cleanly.
/// Returns newly allocated bytes and sets `*out_len`, or NULL on error.
/// Caller must free with `tessera_ios_bytes_free(ptr, out_len)`.
uint8_t *tessera_ios_encode(
    const uint8_t *text_bytes,
    size_t text_len,
    const char *encoding,
    const char *eol,
    const char *exceptions_json,
    size_t *out_len
);

/// Searches length-delimited UTF-8 `text_bytes` with Notepad++'s Boost regex engine (`npp_regex`).
/// Returns JSON `{ "ok": true, "matches": [...], "truncated": bool }`
/// or `{ "ok": false, "error": ... }`. Caller must free with `tessera_ios_string_free`.
char *tessera_ios_regex_search_json(
    const uint8_t *text_bytes,
    size_t text_len,
    const uint8_t *pattern_bytes,
    size_t pattern_len,
    bool match_case,
    bool dot_matches_newline
);

/// Replaces Boost regex matches of `pattern_bytes` in `text_bytes` using `replacement_bytes`.
/// Returns JSON `{ "ok": true, "text": ..., "count": N, "truncated": bool }` or `{ "ok": false, "error": ... }`.
/// Caller must free with `tessera_ios_string_free`.
char *tessera_ios_regex_replace_json(
    const uint8_t *text_bytes,
    size_t text_len,
    const uint8_t *pattern_bytes,
    size_t pattern_len,
    const uint8_t *replacement_bytes,
    size_t replacement_len,
    bool match_case,
    bool dot_matches_newline
);

/// Applies a Notepad++-compatible line transformation (`sort_asc`, `sort_desc`, `sort_ci_asc`,
/// `trim_trailing`, `dedup_consecutive`, `remove_empty`) on length-delimited UTF-8 bytes.
/// Returns JSON `{ "ok": true, "text": ... }` or `{ "ok": false, "error": ... }`.
char *tessera_ios_transform_lines_json(
    const uint8_t *text_bytes,
    size_t text_len,
    const char *op
);

/// Computes text statistics `{ "lines": N, "words": N, "chars": N, "bytes": N }` on UTF-8 bytes.
/// Caller must free with `tessera_ios_string_free`.
char *tessera_ios_text_stats_json(const uint8_t *text_bytes, size_t text_len);

#ifdef __cplusplus
}
#endif

#endif /* TESSERA_IOS_CORE_H */
