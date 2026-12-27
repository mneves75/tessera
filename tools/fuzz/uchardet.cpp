// libFuzzer harness for crates/uchardet (upstream/uchardet.h), fed as src/lib.rs's detect feeds
// it (Buffer.cpp:1937-1940): one handle_data call over the whole input, data_end, the charset.
#include <cstddef>
#include <cstdint>

#include "uchardet.h"

extern "C" int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {
	uchardet_t detector = uchardet_new();
	uchardet_handle_data(detector, reinterpret_cast<const char *>(data), size);
	uchardet_data_end(detector);
	volatile const char *charset = uchardet_get_charset(detector);
	(void)charset;
	uchardet_delete(detector);
	return 0;
}
