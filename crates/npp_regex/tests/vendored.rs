//! `upstream/` is a subset of Notepad++ v8.9.9's tree, byte for byte: `boostregex/` (the wrapper
//! and the Boost.Regex headers it compiles), `scintilla/src/UniConversion.*`, `Position.h`,
//! `Debugging.h`, `SplitVector.h`, `scintilla/include/ScintillaTypes.h`, `BoostRegexSearch.h` and Scintilla's
//! `License.txt`. Every file is listed in `SHA256SUMS` (made by `shasum -a 256` over the archived
//! build's copy) and nothing else is there.

use std::collections::BTreeMap;
use std::path::Path;

use sha2::{Digest as _, Sha256};

#[test]
fn upstream_matches_sha256sums() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let list = std::fs::read_to_string(crate_dir.join("SHA256SUMS")).expect("SHA256SUMS");
    let expected: BTreeMap<String, String> = list
        .lines()
        .map(|line| {
            let (hash, name) = line.split_once("  ").expect("`<hash>  <name>` line");
            (name.to_owned(), hash.to_owned())
        })
        .collect();

    let upstream = crate_dir.join("upstream");
    let mut actual = BTreeMap::new();
    let mut pending = vec![upstream.clone()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).expect("upstream/ folder") {
            let path = entry.expect("upstream/ entry").path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let name = path
                .strip_prefix(&upstream)
                .expect("inside upstream/")
                .to_string_lossy()
                .into_owned();
            let bytes = std::fs::read(&path).expect("vendored file");
            actual.insert(name, hex::encode(Sha256::digest(&bytes)));
        }
    }
    assert_eq!(actual, expected);
}
