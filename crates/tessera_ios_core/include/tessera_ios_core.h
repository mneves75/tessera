#ifndef TESSERA_IOS_CORE_H
#define TESSERA_IOS_CORE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Opaque `safe_save::FileBinding` captured on read or write so subsequent saves verify file identity.
typedef struct TesseraBoundFile TesseraBoundFile;

/// Frees a NUL-terminated UTF-8 JSON string returned by any `tessera_ios_*_json` function.
void tessera_ios_string_free(char *ptr);

/// Frees a byte buffer returned by `tessera_ios_encode`.
void tessera_ios_bytes_free(uint8_t *ptr, size_t len);

/// Frees an opaque `TesseraBoundFile` returned by `tessera_ios_read_bound_json` or `tessera_ios_write_bound_json`.
void tessera_ios_binding_free(TesseraBoundFile *binding);

/// Decodes raw document bytes via `npp_core::doc::load` (detecting BOM/encoding/EOL/exceptions).
/// Returns JSON `{ "ok": true, "text": ..., "encoding": ..., "eol": ..., "exceptions": [[off, eol], ...], "lossless": ... }`
/// or `{ "ok": false, "error": ... }`. Caller must free with `tessera_ios_string_free`.
char *tessera_ios_decode_json(const uint8_t *bytes, size_t len);

/// Reads a bound file at `path_bytes` through `safe_save::read_bound` and decodes it via `npp_core::doc::load`.
/// On success sets `*out_binding` to a newly allocated `TesseraBoundFile *` (caller frees with
/// `tessera_ios_binding_free`). Returns the same JSON shape as `tessera_ios_decode_json`.
char *tessera_ios_read_bound_json(
    const uint8_t *path_bytes,
    size_t path_len,
    TesseraBoundFile **out_binding
);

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

/// Encodes and writes UTF-8 LF text atomically through `safe_save` (`write_atomically_checking_revision`
/// when `*binding_inout != NULL`, updating `*binding_inout` in place; or `FileBinding::destination` +
/// `write_atomically` for a new file when `*binding_inout == NULL`, storing the new binding on success).
/// When `allow_lossy` is false, refuses to write characters unrepresentable in `encoding` and returns
/// `{ "ok": false, "lossyEncoding": true, "directoryNotWritable": false, "error": ... }` before touching disk.
/// When the parent directory refuses creating a staging dir, returns `{ "ok": false, "lossyEncoding": false, "directoryNotWritable": true, "error": ... }`.
/// Caller must free with `tessera_ios_string_free`.
char *tessera_ios_write_bound_json(
    const uint8_t *path_bytes,
    size_t path_len,
    TesseraBoundFile **binding_inout,
    const uint8_t *text_bytes,
    size_t text_len,
    const char *encoding,
    const char *eol,
    const char *exceptions_json,
    bool allow_lossy
);

/// Verifies `path_bytes` is not a symlink and still matches optional `binding` (folder, file inode, name, revision).
/// Returns JSON `{ "ok": true }` or `{ "ok": false, "error": ... }`. Caller must free with `tessera_ios_string_free`.
char *tessera_ios_verify_bound_json(
    const uint8_t *path_bytes,
    size_t path_len,
    const TesseraBoundFile *binding
);

/// Captures the current `safe_save::FileBinding` for `path_bytes` without modifying disk.
/// When `require_file` is true, fails unless `path_bytes` exists as a regular non-symlink file.
/// Returns JSON `{ "ok": true }` or `{ "ok": false, "error": ... }`. Caller must free string and `*out_binding`.
char *tessera_ios_capture_binding_json(
    const uint8_t *path_bytes,
    size_t path_len,
    bool require_file,
    TesseraBoundFile **out_binding
);

/// Reconciles mixed-EOL `exceptions_json` after an ordinary edit from `old_text_bytes` to `new_text_bytes`
/// so untouched line breaks keep their original EOL exceptions while breaks overwritten by the edit drop.
/// Returns JSON `{ "ok": true, "exceptions": [[off, eol], ...] }` or `{ "ok": false, "error": ... }`.
char *tessera_ios_reconcile_exceptions_json(
    const uint8_t *old_text_bytes,
    size_t old_text_len,
    const uint8_t *new_text_bytes,
    size_t new_text_len,
    const char *exceptions_json
);

/// Searches length-delimited UTF-8 `text_bytes` using Notepad++'s EOL-aware view (`npp_core::doc::view`)
/// and Boost regex engine (`npp_regex`), mapping matched byte spans back to LF UTF-16 offsets.
/// Returns JSON `{ "ok": true, "matches": [...], "truncated": bool }`
/// or `{ "ok": false, "error": ... }`. Caller must free with `tessera_ios_string_free`.
char *tessera_ios_regex_search_json(
    const uint8_t *text_bytes,
    size_t text_len,
    const uint8_t *pattern_bytes,
    size_t pattern_len,
    const char *eol,
    const char *exceptions_json,
    bool match_case,
    bool dot_matches_newline
);

/// Replaces Boost regex matches of `pattern_bytes` in `text_bytes` over `npp_core::doc::view`,
/// keeping untouched mixed line endings and mapping replacement CRLF/CR breaks into LF + `exceptions`.
/// Returns JSON `{ "ok": true, "text": ..., "exceptions": [[off, eol], ...], "count": N, "truncated": bool }`
/// or `{ "ok": false, "error": ... }`. Caller must free with `tessera_ios_string_free`.
char *tessera_ios_regex_replace_json(
    const uint8_t *text_bytes,
    size_t text_len,
    const uint8_t *pattern_bytes,
    size_t pattern_len,
    const uint8_t *replacement_bytes,
    size_t replacement_len,
    const char *encoding,
    const char *eol,
    const char *exceptions_json,
    bool match_case,
    bool dot_matches_newline
);

/// Applies a Notepad++-compatible line transformation (`sort_asc`, `sort_desc`, `sort_ci_asc`,
/// `trim_trailing`, `dedup_consecutive`, `remove_empty`) on length-delimited UTF-8 bytes while
/// preserving unaffected mixed EOL exceptions (`encoding`, `eol`, `exceptions_json`).
/// Returns JSON `{ "ok": true, "text": ..., "exceptions": [[off, eol], ...] }` or `{ "ok": false, "error": ... }`.
char *tessera_ios_transform_lines_json(
    const uint8_t *text_bytes,
    size_t text_len,
    const char *op,
    const char *encoding,
    const char *eol,
    const char *exceptions_json
);

/// Reconciles an incremental byte-range edit returning `{ "ok": true, "widen_before": N, "widen_after": N, "text": normalized_replacement, "exceptions": [[off, eol], ...] }`.
char *tessera_ios_reconcile_range_edit_json(
    size_t byte_start,
    size_t byte_end,
    const uint8_t *replacement_bytes,
    size_t replacement_len,
    const char *eol,
    const char *exceptions_json,
    bool preserve_breaks,
    bool has_break_before,
    bool has_break_after
);

/// Reconciles ascending disjoint LF byte-range edits simultaneously over `npp_core::doc::view` bytes.
/// Returns JSON `{ "ok": true, "segments": [...], "exceptions": [[off, eol], ...] }` or `{ "ok": false, "error": ... }`.
char *tessera_ios_reconcile_multi_range_edit_json(
    const uint8_t *text_bytes,
    size_t text_len,
    const char *eol,
    const char *exceptions_json,
    const char *edits_json
);

/// Computes text statistics `{ "lines": N, "words": N, "chars": N, "bytes": N }` on UTF-8 bytes.
/// Caller must free with `tessera_ios_string_free`.
char *tessera_ios_text_stats_json(const uint8_t *text_bytes, size_t text_len);

#ifdef __cplusplus
}
#endif

#endif /* TESSERA_IOS_CORE_H */
