# Run: a URL target is never a document-folder path

Status: open
Type: security fix
Owner: executor

`npp_core::run::launch` returns `Launch::Open` for both a URL and an existing document, and
`crates/tessera/src/commands/run.rs` `run_line` then joins every `Open` target onto the active
document's folder and opens that path when it exists. A shipped Run command such as
`https://www.php.net/$(CURRENT_WORD)` therefore opens a file, folder, `.app` or symlink planted
in the document's folder at `https:/www.php.net/<word>`. `System::open` also re-decides file
versus URL with `Path::new(target).exists()` against the process's working folder.

Decision: classify once. Add `Launch::Url(String)` in `crates/npp_core/src/run.rs` for the URL
branch; `Launch::Open` means an existing document only. `run_line` opens a `Url` as a URL with no
folder lookup, and passes the document path for `Open`. `Host::open` takes the kind (file or
URL) from the caller; delete the `exists()` probe. Update ADR 0019 and the Run chapter in
`docs/spec/` in one sentence each. Existing `launch` tests change to the new variant; add a
`run_line` test that a URL target with a matching planted path in the document folder opens the
URL (the fake `Host` already records opens).
