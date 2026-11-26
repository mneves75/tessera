# Lexilla: LexAccessor never indexes past its buffer

Status: open
Type: security fix
Owner: executor

`crates/lexilla/upstream/lexilla/lexlib/LexAccessor.h` `operator[]` refills its buffer and then
reads `buf[position - startPos]`. `Fill` clamps the window to the document, so for a position at
or past the document's end the index can pass the buffer. Lexers are meant to use `SafeGetCharAt`
there, but one lexer (NSIS, fixed in 0cd89f90) did not.

Decision: in the refill branch, return `'\0'` (what `SafeGetCharAt` returns by default) when
`position < 0 || position >= lenDoc`, before `Fill`. Vendored-file rules apply (CRLF file: edit it
byte-safely; `Tessera:` comment; ledger row; `SHA256SUMS`). Test in
`crates/lexilla/tests/` if a lexer path can reach it deterministically; otherwise the
native-sanitizer run and the existing tests are the proof, said in the ticket.
