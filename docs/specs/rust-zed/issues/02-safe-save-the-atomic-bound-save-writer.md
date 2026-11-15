# T2 — `safe_save`: the atomic, bound save writer

Status: resolved
Type: task
Owner: worker: Opus 5.5, medium

Owns `crates/safe_save/`. Port of the archived `DocumentIO.writeAtomically` and `FileBinding`
(`archive/swift/Sources/EditorKit/DocumentIO.swift`) and its tests
(`archive/swift/Tests/EditorKitTests/SaveBindingTests.swift`, the save cases of
`EncodingTests.swift`), to ENC-SAVE-1 and hardening K1–K10.
Check: `cargo test -p safe_save` and `cargo clippy -p safe_save --all-targets -- -D warnings`,
each ported test naming the K item or ENC-SAVE-1 step it proves.

## Answer

Done in fb9c1cc and cc06a39, merged in 7fdb414; reviewed by the main session.
