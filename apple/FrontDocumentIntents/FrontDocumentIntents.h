#include <stddef.h>
#include <stdint.h>

// Tessera takes a copy of the UTF-8 input before the call returns.
uint32_t tessera_submit_front_document_intent(uint64_t ticket, uint32_t action,
    const uint8_t *bytes, size_t count);
