# AI proposals show hidden characters

Status: open
Type: security fix
Owner: executor

`crates/tessera/src/ai_panel.rs` shows a model's proposed edit (old and new text) as plain
text, so bidi overrides, zero-width characters and other format characters the model chose are
invisible and Apply writes text other than what the user read. Apply and Reject are also bound
to a list index, so a click after the list changes can act on a different proposal.

Decision: display old and new text with every Unicode format or invisible character (general
category Cf, the bidi controls U+202A-202E and U+2066-2069, U+200B-200F, U+2028/2029,
U+FEFF, variation selectors are allowed to stay) replaced by a visible `<U+XXXX>` token, and add
the line "This proposal contains hidden characters, shown as <U+XXXX>." when any were replaced.
The text applied is unchanged (the real proposal), and only display changes. Give each proposal a
stable id assigned when it arrives; Apply and Reject carry the id and do nothing when no proposal
has it. Tests: the display helper (it scans characters by category, so measure it with cccc) and
one Apply-after-removal test if the panel has a test harness.
