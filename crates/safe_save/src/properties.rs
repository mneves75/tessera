//! Property tests (proptest) for the save writer: whatever step fails, and with whatever errno,
//! the path holds the old bytes or the new ones whole, and the save leaves nothing behind.

use super::*;
use proptest::prelude::*;
use std::fs;

/// The steps a save of an existing file or a new one passes, in order (`Step`'s documentation).
const STEPS: [Step; 9] = [
    Step::Resolved,
    Step::Volume,
    Step::StagingCreated,
    Step::StagedFileCreated,
    Step::Syncing,
    Step::Staged,
    Step::Group,
    Step::Swap,
    Step::Written,
];

fn tessera_entries(directory: &Path) -> Vec<String> {
    fs::read_dir(directory)
        .expect("the folder lists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with(".tessera-"))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// ENC-SAVE-1 atomicity (hardening K1-K10): a save that fails at any step before the file is
    /// in place leaves the old bytes (or no file, for a new one) at the path; a save that fails
    /// once it is in place, or succeeds, leaves the new bytes; either way no staging entry is
    /// left in the folder. Guards `swap_staged` (cog 37) on the plain save path, not the backup
    /// or Trash paths. Generalizes the staging fixes e9df7a89 (a private staging folder, removed
    /// after the save) and 33c3a1ca (a folder that refuses the staging entry), over every step
    /// seam and errno rather than one.
    #[test]
    fn a_failed_save_leaves_the_old_bytes_or_the_new_ones_and_no_staging(
        old in prop::collection::vec(any::<u8>(), 0..512),
        new in prop::collection::vec(any::<u8>(), 0..512),
        exists: bool,
        fail_at in prop::option::of(prop::sample::select(STEPS.to_vec())),
        errno in prop::sample::select(vec![libc::EIO, libc::ENOSPC, libc::EACCES, libc::ENOTSUP]),
    ) {
        let directory = tempfile::Builder::new().prefix("TesseraProps-").tempdir().expect("temp");
        let path = directory.path().join("doc.bin");
        let binding = if exists {
            fs::write(&path, &old).expect("the original is written");
            read_bound(&path).expect("the original loads").1
        } else {
            FileBinding::destination(&path).expect("a new file's binding")
        };
        let mut hook = |step: Step| match fail_at {
            Some(at) if at == step => Err(errno),
            _ => Ok(()),
        };
        let result = write_atomically_with(
            &path,
            &new,
            &binding,
            &mut Seams { step: Some(&mut hook), ..Seams::default() },
        );
        let now = fs::read(&path).ok();
        if result.is_ok() || fail_at == Some(Step::Written) {
            prop_assert_eq!(now.as_deref(), Some(&new[..]), "{:?}", result);
        } else {
            prop_assert_eq!(now, exists.then_some(old), "{:?}", result);
        }
        // Between `mkdirat` and the checks that prove the directory is the save's own, nothing
        // removes it by name: it may be a racer's (K7.1 F2). A failure there leaves it, empty.
        if fail_at != Some(Step::StagingCreated) {
            prop_assert_eq!(tessera_entries(directory.path()), Vec::<String>::new(), "{:?}", result);
        }
    }
}
