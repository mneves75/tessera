//! Property tests (proptest) for the save writer: whatever step fails, and with whatever errno,
//! the path holds the old bytes or the new ones whole, and the save leaves nothing behind.

use super::*;
use proptest::prelude::*;
use std::fs;

/// The steps a save of an existing file or a new one passes, in order (`Step`'s documentation).
const STEPS: [Step; 12] = [
    Step::Resolved,
    Step::Volume,
    Step::StagingCreated,
    Step::StagedFileCreated,
    Step::Syncing,
    Step::Staged,
    Step::Group,
    Step::MetadataSyncing,
    Step::Swap,
    Step::FolderSyncing,
    Step::StagingSyncing,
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

    /// ENC-SAVE-1 atomicity (hardening K1-K10): the chosen seam fires, and an errno there fails
    /// the save, bar the ENOTSUP fallbacks and Written, which comes once the new bytes are
    /// published and so fails nothing (finding S1). A failed save leaves the old bytes (or no
    /// file, for a new one) at the path; a save that succeeds leaves the new bytes; no staging
    /// entry is left in the folder, except the empty, unverified staging directory of a failure
    /// at StagingCreated. Guards `swap_staged` (cog 37) on the plain save path, not the backup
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
        let mut fired = false;
        let mut hook = |step: Step| match fail_at {
            Some(at) if at == step => {
                fired = true;
                Err(errno)
            }
            _ => Ok(()),
        };
        let result = write_atomically_with(
            &path,
            &new,
            &binding,
            &mut Seams { step: Some(&mut hook), ..Seams::default() },
        );
        let now = fs::read(&path).ok();
        // Every save passes each listed step; Group only when the staged file's group differs
        // from the original's, which a fresh temporary folder never makes it.
        if fail_at.is_some_and(|at| at != Step::Group) {
            prop_assert!(fired, "the {:?} seam never fired: {:?}", fail_at, result);
        }
        // ENOTSUP at Volume is a volume that ignores ownership, at Swap a volume without the
        // atomic swap, at Group a group the volume will not take: each has its own way through.
        // After publication nothing fails the save; a folder sync that fails is reported in it.
        let unsynced = matches!(fail_at, Some(Step::FolderSyncing | Step::StagingSyncing));
        let tolerated = unsynced
            || fail_at == Some(Step::Written)
            || errno == libc::ENOTSUP
                && matches!(fail_at, Some(Step::Volume | Step::Swap | Step::Group));
        if !fired || tolerated {
            prop_assert!(result.is_ok(), "{:?} fired={}", result, fired);
            prop_assert_eq!(now.as_deref(), Some(&new[..]));
            let reported = result.as_ref().is_ok_and(|saved| saved.unsynced.is_some());
            prop_assert_eq!(reported, fired && unsynced, "{:?}", result);
        } else {
            prop_assert!(result.is_err(), "{:?}", result);
            prop_assert_eq!(now, exists.then_some(old), "{:?}", result);
        }
        let left = tessera_entries(directory.path());
        if fired && fail_at == Some(Step::StagingCreated) {
            // Between `mkdirat` and the checks that prove the directory is the save's own, nothing
            // removes it by name: it may be a racer's (K7.1 F2). A failure there leaves it, empty.
            prop_assert!(left.len() <= 1, "{:?}", left);
            for name in &left {
                let entry = directory.path().join(name);
                prop_assert!(fs::symlink_metadata(&entry).expect("the entry").is_dir(), "{}", name);
                prop_assert_eq!(fs::read_dir(&entry).expect("it lists").count(), 0, "{}", name);
            }
        } else {
            prop_assert_eq!(left, Vec::<String>::new(), "{:?}", result);
        }
    }
}
