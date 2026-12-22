//! `upstream/` holds the part of Notepad++ v8.9.9's Lexilla 5.5.5 that builds the lexers Notepad++
//! creates. The omission list and lexer bounds corrections are recorded in
//! `docs/spec/portability-ledger.csv`. It also holds the Scintilla headers Lexilla includes (`ILexer.h`,
//! `Sci_Position.h`, `Scintilla.h`), the two Scintilla containers `src/document.cxx` keeps the text and
//! lines in (`SplitVector.h`, `Partitioning.h`) and its licence, and upstream's `lexilla/test/examples` for
//! those lexers. `compat/windows.h` is the
//! archived shim (tag v0.5.0's `archive/swift/Sources/NppEngine/compat`). Every file is listed in `SHA256SUMS`
//! (made by `shasum -a 256`) and nothing else is there.

use std::collections::BTreeMap;
use std::path::Path;

use sha2::{Digest as _, Sha256};

fn walk(crate_dir: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
    for entry in std::fs::read_dir(dir).expect("vendored directory") {
        let path = entry.expect("vendored entry").path();
        if path.is_dir() {
            walk(crate_dir, &path, out);
        } else {
            let name = path
                .strip_prefix(crate_dir)
                .expect("inside the crate")
                .to_string_lossy()
                .into_owned();
            let bytes = std::fs::read(&path).expect("vendored file");
            out.insert(name, hex::encode(Sha256::digest(&bytes)));
        }
    }
}

#[test]
fn vendored_sources_match_sha256sums() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let list = std::fs::read_to_string(crate_dir.join("SHA256SUMS")).expect("SHA256SUMS");
    let expected: BTreeMap<String, String> = list
        .lines()
        .map(|line| {
            let (hash, name) = line.split_once("  ").expect("`<hash>  <name>` line");
            (name.to_owned(), hash.to_owned())
        })
        .collect();

    let mut actual = BTreeMap::new();
    walk(crate_dir, &crate_dir.join("upstream"), &mut actual);
    walk(crate_dir, &crate_dir.join("compat"), &mut actual);
    assert_eq!(actual, expected);
}
