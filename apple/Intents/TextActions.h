// MAC-INT-1: the Swift extension's private interface to the Rust text engines.
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// The caller owns the UTF-8 bytes for the duration of the action. Empty inputs may use NULL.
typedef struct {
    const uint8_t *bytes;
    size_t count;
} TesseraTextInput;

// Success is 0. Rust owns the output until tessera_free_text_result returns it to Rust.
typedef struct {
    uint8_t *bytes;
    size_t count;
    uint32_t status;
} TesseraTextResult;

typedef struct {
    uint32_t mode; // 0: Normal, 1: Extended, 2: Regex
    bool match_case;
    bool whole_word;
    bool dot_matches_newline;
} TesseraReplaceOptions;

TesseraTextResult tessera_sort_lines(TesseraTextInput input, bool descending, bool match_case);
TesseraTextResult tessera_replace_all_in_text(TesseraTextInput input, TesseraTextInput query,
    TesseraTextInput replacement, TesseraReplaceOptions options);
void tessera_free_text_result(TesseraTextResult result);
