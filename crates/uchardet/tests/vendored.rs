//! `upstream/` is Notepad++'s `PowerEditor/src/uchardet` at v8.9.9 with the `nsSMState` correction
//! recorded in docs/spec/portability-ledger.csv: every file is listed in `SHA256SUMS` and nothing
//! else is there.

use std::collections::BTreeMap;
use std::path::Path;

use sha2::{Digest as _, Sha256};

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
    for entry in std::fs::read_dir(crate_dir.join("upstream")).expect("upstream/") {
        let path = entry.expect("upstream/ entry").path();
        let name = path
            .file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned();
        let bytes = std::fs::read(&path).expect("vendored file");
        actual.insert(name, hex::encode(Sha256::digest(&bytes)));
    }
    assert_eq!(actual, expected);
}
