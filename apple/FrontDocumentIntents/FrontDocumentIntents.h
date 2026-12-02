#include <stddef.h>
#include <stdint.h>

// Tessera takes a copy of the UTF-8 input before the call returns.
// Actions:
//   0: Get entire document
//   1: Set entire document
//   2: Get selection
//   3: Get selection or entire document
//   4: Set selection
//   5: Set selection range (bytes = "<start>:<length>")
uint32_t tessera_submit_front_document_intent(uint64_t ticket, uint32_t action,
    const uint8_t *bytes, size_t count);
