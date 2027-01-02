//! The archived writer's tests (tag v0.5.0's `Tests/EditorKitTests/SaveBindingTests.swift` and the
//! writer cases of `EncodingTests.swift`), ported to the Rust writer.
//!
//! Every case uses real files in a temporary folder: identities are device and inode as `stat`
//! reports them, and that cannot be faked without the file system. Another program is played
//! through the writer's one seam, a hook called at each named step, never by timing (hardening K7).
//! The archived buffer-level assertions (dirty flag, file status, prompts) belong to the app crate;
//! here a "buffer" is the bytes plus the binding `read_bound` returned.

use super::*;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::CString;
#[cfg(target_os = "macos")]
use std::ffi::{c_char, c_void};
use std::fs;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::time::{Duration, SystemTime};

// MARK: - Helpers

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn acl_get_link_np(path: *const c_char, kind: c_int) -> sys::Acl;
    fn acl_get_entry(acl: sys::Acl, entry_id: c_int, entry: *mut *mut c_void) -> c_int;
    fn acl_from_text(text: *const c_char) -> sys::Acl;
    fn acl_set_file(path: *const c_char, kind: c_int, acl: sys::Acl) -> c_int;
}

type Hook<'a> = dyn FnMut(Step) -> Result<(), c_int> + 'a;

fn temp() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("TesseraTests-")
        .tempdir()
        .expect("a temporary folder")
}

fn write(directory: &Path, name: &str, text: &str) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, text).expect("the fixture is written");
    path
}

fn read(path: &Path) -> String {
    String::from_utf8(fs::read(path).expect("the file reads")).expect("UTF-8")
}

fn entries(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("the folder lists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// The entries a save created in `directory`, named by Tessera's prefix.
fn own_entries(directory: &Path) -> Vec<String> {
    entries(directory)
        .into_iter()
        .filter(|name| name.starts_with(".tessera-"))
        .collect()
}

fn load(path: &Path) -> FileBinding {
    read_bound(path).expect("the file loads").1
}

fn save(path: &Path, text: &str, binding: &FileBinding) -> Result<FileBinding, SaveError> {
    write_atomically(path, text.as_bytes(), binding).map(|saved| saved.binding)
}

fn save_hooked(
    path: &Path,
    text: &str,
    binding: &FileBinding,
    hook: &mut Hook<'_>,
) -> Result<FileBinding, SaveError> {
    save_reporting(path, text, binding, hook).map(|saved| saved.binding)
}

fn save_reporting(
    path: &Path,
    text: &str,
    binding: &FileBinding,
    hook: &mut Hook<'_>,
) -> Result<Saved, SaveError> {
    write_atomically_with(
        path,
        text.as_bytes(),
        binding,
        &mut Seams {
            step: Some(hook),
            ..Seams::default()
        },
    )
}

fn changed(path: &Path) -> SaveError {
    SaveError::FileChangedOnDisk {
        path: path.to_path_buf(),
    }
}

fn rename(from: &Path, to: &Path) {
    fs::rename(from, to).expect("rename");
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).expect("stat").mode() & 0o7777
}

fn c(path: &Path) -> CString {
    sys::c_path(path).expect("a C path")
}

/// The realpath of `path`, as the writer names kept files.
fn real_path(path: &Path) -> PathBuf {
    real(path).expect("realpath")
}

/// Sets the extended attribute `name` on `path`, a link followed; the errno when refused.
fn set_xattr(path: &Path, name: &CStr, value: &[u8]) -> Result<(), c_int> {
    let path = c(path);
    // SAFETY: the path and name are NUL-terminated and `value` is readable for its length.
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    // SAFETY: as above.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    if result == 0 { Ok(()) } else { Err(errno()) }
}

/// The extended attribute `name` of `path`, a link followed, up to 4 KiB; the errno when it has
/// none (ENOATTR on macOS, ENODATA on Linux).
fn get_xattr(path: &Path, name: &CStr) -> Result<Vec<u8>, c_int> {
    let path = c(path);
    let mut value = vec![0u8; 4096];
    // SAFETY: the path and name are NUL-terminated and `value` is writable for its length.
    #[cfg(target_os = "macos")]
    let size = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    // SAFETY: as above.
    #[cfg(target_os = "linux")]
    let size = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
        )
    };
    value.truncate(usize::try_from(size).map_err(|_| errno())?);
    Ok(value)
}

/// A group of this user's that is not `folder`'s, which a new file there would take instead.
fn another_group(folder: &Path) -> gid_t {
    let folder_group = fs::metadata(folder).expect("stat").gid();
    let mut groups = [0 as gid_t; 64];
    // SAFETY: `groups` is writable for the 64 entries `getgroups` is told.
    let count = unsafe { libc::getgroups(64, groups.as_mut_ptr()) };
    groups[..usize::try_from(count).unwrap_or(0)]
        .iter()
        .copied()
        .find(|group| *group != folder_group)
        .expect("this user belongs to a group other than the folder's")
}

fn chgrp(path: &Path, group: gid_t) {
    std::os::unix::fs::chown(path, None, Some(group)).expect("chgrp");
}

/// The number of entries in an item's extended ACL; macOS reports an item with none as ENOENT.
#[cfg(target_os = "macos")]
fn acl_entry_count(path: &Path) -> usize {
    let path = c(path);
    // SAFETY: `path` is NUL-terminated; the result is an owned ACL or NULL.
    let acl = unsafe { acl_get_link_np(path.as_ptr(), sys::ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        assert_eq!(errno(), libc::ENOENT, "acl_get_link_np");
        return 0;
    }
    let mut entry: *mut c_void = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: `acl` is valid; ACL_FIRST_ENTRY is 0 and ACL_NEXT_ENTRY is -1 (sys/acl.h:119-120).
    let mut result = unsafe { acl_get_entry(acl, 0, &mut entry) };
    while result == 0 {
        count += 1;
        // SAFETY: as above.
        result = unsafe { acl_get_entry(acl, -1, &mut entry) };
    }
    // SAFETY: `acl` was allocated by `acl_get_link_np` and is freed once.
    unsafe { sys::acl_free(acl) };
    count
}

/// Adds an ACL entry with `chmod +a`, the way a user or an administrator would.
#[cfg(target_os = "macos")]
fn add_acl(entry: &str, path: &Path) {
    let status = std::process::Command::new("/bin/chmod")
        .arg("+a")
        .arg(entry)
        .arg(path)
        .status()
        .expect("chmod runs");
    assert!(status.success(), "chmod +a {entry}");
}

/// Gives `folder` an ACL entry granting read that every item created in it inherits.
#[cfg(target_os = "macos")]
fn give_inherited_read(folder: &Path) {
    add_acl(
        "everyone allow read,list,search,readattr,readextattr,file_inherit,directory_inherit",
        folder,
    );
}

/// Gives `file` an ACL entry granting read.
#[cfg(target_os = "macos")]
fn give_read(file: &Path) {
    add_acl("everyone allow read", file);
}

/// Gives `path` an ACL denying the built-in `nobody` user reading; false where the volume has no
/// ACLs (ENOTSUP), which skips the test as the archive did.
#[cfg(target_os = "macos")]
fn deny_nobody_reading(path: &Path) -> bool {
    let text = c"!#acl 1\nuser:FFFFEEEE-DDDD-CCCC-BBBB-AAAAFFFFFFFE:nobody:-2:deny:read\n";
    // SAFETY: `text` is NUL-terminated; the result is an owned ACL or NULL.
    let acl = unsafe { acl_from_text(text.as_ptr()) };
    assert!(!acl.is_null(), "acl_from_text");
    let path = c(path);
    // SAFETY: `path` is NUL-terminated and `acl` valid.
    let result = unsafe { acl_set_file(path.as_ptr(), sys::ACL_TYPE_EXTENDED, acl) };
    let code = errno();
    // SAFETY: `acl` was allocated by `acl_from_text` and is freed once.
    unsafe { sys::acl_free(acl) };
    if result != 0 {
        assert_eq!(code, libc::ENOTSUP, "acl_set_file: {}", strerror(code));
        eprintln!("Skipped: the volume has no ACLs (ENOTSUP)");
        return false;
    }
    true
}

/// POSIX ACLs as Linux stores them in `system.posix_acl_access` and `system.posix_acl_default`
/// (`include/uapi/linux/posix_acl_xattr.h`): a version 2 header, then `tag, perm, id` entries in
/// tag order, all little-endian. The test's stand-in for macOS's "everyone" or deny entry is a
/// named entry for `nobody`: a user the mode alone would not single out.
#[cfg(target_os = "linux")]
mod posix_acl {
    use super::*;

    pub(super) const ACCESS: &CStr = c"system.posix_acl_access";
    pub(super) const DEFAULT: &CStr = c"system.posix_acl_default";
    const USER_OBJ: u16 = 0x01;
    const USER: u16 = 0x02;
    const GROUP_OBJ: u16 = 0x04;
    const GROUP: u16 = 0x08;
    const MASK: u16 = 0x10;
    const OTHER: u16 = 0x20;
    const NOBODY: u32 = 65534;
    const UNDEFINED_ID: u32 = u32::MAX;
    pub(super) const R: u16 = 4;
    const RX: u16 = 5;
    const RW: u16 = 6;
    const RWX: u16 = 7;

    fn encoded(entries: &[(u16, u16, u32)]) -> Vec<u8> {
        let mut bytes = 2u32.to_le_bytes().to_vec();
        for (tag, perm, id) in entries {
            bytes.extend(tag.to_le_bytes());
            bytes.extend(perm.to_le_bytes());
            bytes.extend(id.to_le_bytes());
        }
        bytes
    }

    /// Owner `owner`, `nobody` `named`, group, mask and others `rest`.
    fn with_nobody(owner: u16, named: u16, rest: u16) -> Vec<u8> {
        encoded(&[
            (USER_OBJ, owner, UNDEFINED_ID),
            (USER, named, NOBODY),
            (GROUP_OBJ, rest, UNDEFINED_ID),
            (MASK, rest, UNDEFINED_ID),
            (OTHER, rest, UNDEFINED_ID),
        ])
    }

    /// The named (user and group) entries in the ACL `name` of `path`, as `(tag, perm, id)`; none
    /// when it has none.
    pub(super) fn named(path: &Path, name: &CStr) -> Vec<(u16, u16, u32)> {
        let value = match get_xattr(path, name) {
            Err(libc::ENODATA) => return Vec::new(),
            value => value.unwrap_or_else(|code| panic!("getxattr: {}", strerror(code))),
        };
        let (entries, _) = value[4..].as_chunks::<8>();
        entries
            .iter()
            .map(|entry| {
                (
                    u16::from_le_bytes([entry[0], entry[1]]),
                    u16::from_le_bytes([entry[2], entry[3]]),
                    u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]),
                )
            })
            .filter(|(tag, _, _)| matches!(*tag, USER | GROUP))
            .collect()
    }

    /// The `nobody` entry granting `perm`.
    pub(super) fn nobody(perm: u16) -> (u16, u16, u32) {
        (USER, perm, NOBODY)
    }

    /// `nobody` may read, but the mask grants nothing beyond the owner.
    pub(super) fn masked_read() -> Vec<u8> {
        with_nobody(RW, R, 0)
    }

    /// `nobody` may read through the mask, and the owning group may not: mode 0640.
    pub(super) fn group_kept_out() -> Vec<u8> {
        encoded(&[
            (USER_OBJ, RW, UNDEFINED_ID),
            (USER, R, NOBODY),
            (GROUP_OBJ, 0, UNDEFINED_ID),
            (MASK, R, UNDEFINED_ID),
            (OTHER, 0, UNDEFINED_ID),
        ])
    }

    pub(super) fn inherited_read() -> Vec<u8> {
        with_nobody(RWX, RX, RX)
    }

    pub(super) fn read() -> Vec<u8> {
        with_nobody(RW, R, R)
    }

    pub(super) fn nobody_denied() -> Vec<u8> {
        with_nobody(RW, 0, R)
    }
}

/// The named entries in an item's ACLs, its access ACL and a folder's default one.
#[cfg(target_os = "linux")]
fn acl_entry_count(path: &Path) -> usize {
    posix_acl::named(path, posix_acl::ACCESS).len()
        + posix_acl::named(path, posix_acl::DEFAULT).len()
}

/// Gives `folder` a default ACL granting `nobody` read, which every item created in it inherits.
#[cfg(target_os = "linux")]
fn give_inherited_read(folder: &Path) {
    set_xattr(folder, posix_acl::DEFAULT, &posix_acl::inherited_read()).expect("a default ACL");
}

/// Gives `file` an ACL granting `nobody` read.
#[cfg(target_os = "linux")]
fn give_read(file: &Path) {
    set_xattr(file, posix_acl::ACCESS, &posix_acl::read()).expect("an access ACL");
}

/// Gives `path` an ACL whose `nobody` entry grants nothing, though others may read; false where
/// the volume has no ACLs (ENOTSUP), which skips the test as the archive did.
#[cfg(target_os = "linux")]
fn deny_nobody_reading(path: &Path) -> bool {
    match set_xattr(path, posix_acl::ACCESS, &posix_acl::nobody_denied()) {
        Ok(()) => true,
        Err(libc::ENOTSUP) => {
            eprintln!("Skipped: the volume has no ACLs (ENOTSUP)");
            false
        }
        Err(code) => panic!("setxattr: {}", strerror(code)),
    }
}

/// Makes a folder writable again before its `TempDir` removes it, even when a test fails.
struct Writable(PathBuf);

impl Drop for Writable {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

// MARK: - K1: a symbolic link swapped in after the file was opened

/// K1: another principal replaces the entry with a link to a file this user can write.
#[test]
fn k1_a_symlink_swapped_in_after_opening_is_not_written_through() {
    let directory = temp();
    let shared = directory.path().join("shared");
    let other = directory.path().join("private");
    fs::create_dir(&shared).expect("mkdir");
    fs::create_dir(&other).expect("mkdir");
    let document = write(&shared, "doc.txt", "opened\n");
    let unrelated = write(&other, "secret.txt", "private\n");
    let binding = load(&document);

    fs::remove_file(&document).expect("rm");
    symlink(&unrelated, &document).expect("ln -s");

    assert_eq!(
        save(&document, "opened + edit\n", &binding),
        Err(changed(&document))
    );
    assert_eq!(read(&unrelated), "private\n");
}

/// K1: a link to a missing target creates nothing there.
#[test]
fn k1_a_symlink_swapped_to_a_missing_target_creates_nothing() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let planted = directory.path().join("planted.txt");
    let binding = load(&document);

    fs::remove_file(&document).expect("rm");
    symlink(&planted, &document).expect("ln -s");

    assert_eq!(save(&document, "edit\n", &binding), Err(changed(&document)));
    assert!(!planted.exists());
}

/// K1 / VIEW-EXT-1: after a kept deletion, a link planted where the file was is a file back.
#[test]
fn k1_a_symlink_planted_after_a_kept_deletion_is_not_written_through() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let unrelated = write(directory.path(), "secret.txt", "private\n");
    let binding = load(&document);
    fs::remove_file(&document).expect("rm");
    let deleted = binding.after_deletion();
    symlink(&unrelated, &document).expect("ln -s");

    assert_eq!(
        save(&document, "opened\n", &deleted),
        Err(changed(&document))
    );
    assert_eq!(read(&unrelated), "private\n");
}

/// VIEW-EXT-1 ("where a deletion was recorded, the name is not followed"): a link to a sibling is
/// planted before resolution and the sibling removed after it. Followed, the name would be the
/// sibling's, free by then, and the save would create the file there; taken as written, the link is
/// the change and the sibling's name stays free.
#[test]
fn k1_a_kept_deletion_does_not_follow_a_link_planted_at_its_name() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let sibling = write(directory.path(), "sibling.txt", "sibling\n");
    let binding = load(&document);
    fs::remove_file(&document).expect("rm");

    let result = save_hooked(
        &document,
        "mine\n",
        &binding.after_deletion(),
        &mut |step| {
            match step {
                Step::Resolving => symlink(&sibling, &document).expect("ln -s"),
                Step::Resolved => fs::remove_file(&sibling).expect("rm"),
                _ => {}
            }
            Ok(())
        },
    );

    assert_eq!(result, Err(changed(&document)));
    assert!(!sibling.exists());
    assert_eq!(entries(directory.path()), ["doc.txt"]);
}

/// K1 / VIEW-EXT-1: after a kept deletion, a *dangling* link is the change; its target is never
/// created.
#[test]
fn k1_a_dangling_symlink_planted_after_a_kept_deletion_creates_nothing() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let planted = directory.path().join("planted.txt");
    let binding = load(&document);
    fs::remove_file(&document).expect("rm");
    let deleted = binding.after_deletion();
    symlink(&planted, &document).expect("ln -s");

    assert_eq!(
        save(&document, "opened\n", &deleted),
        Err(changed(&document))
    );
    assert!(!planted.exists());
}

// MARK: - K1: a change while the bytes are staged

/// K1 / K7 step 5: a file renamed over the path while the bytes are staged is swapped back.
#[test]
fn k1_a_replacement_while_the_bytes_are_staged_is_not_written_over() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "one\n");
    let binding = load(&document);

    let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
        if step == Step::Staged {
            let fresh = write(directory.path(), "doc.txt.new", "theirs\n");
            rename(&fresh, &document);
        }
        Ok(())
    });

    assert_eq!(result, Err(changed(&document)));
    assert_eq!(read(&document), "theirs\n");
    assert_eq!(entries(directory.path()), ["doc.txt"]);
}

/// K1 / K7 step 6: a file created while a kept deletion is staged is not replaced (`RENAME_EXCL`).
#[test]
fn k1_a_file_created_while_a_kept_deletion_is_staged_is_not_written_over() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "one\n");
    let binding = load(&document);
    fs::remove_file(&document).expect("rm");

    let result = save_hooked(&document, "one\n", &binding.after_deletion(), &mut |step| {
        if step == Step::Staged {
            write(directory.path(), "doc.txt", "theirs\n");
        }
        Ok(())
    });

    assert_eq!(result, Err(changed(&document)));
    assert_eq!(read(&document), "theirs\n");
}

// MARK: - What must keep working

/// ENC-SAVE-1 step 1: a link there at open still reaches its target, save after save (the first
/// save replaced the target's inode, and the new one was returned).
#[test]
fn enc_save_1_a_symlink_there_at_open_still_reaches_its_target() {
    let directory = temp();
    let target = write(directory.path(), "target.txt", "old\n");
    let link = directory.path().join("link.txt");
    symlink(&target, &link).expect("ln -s");

    let first = save(&link, "first\n", &load(&link)).expect("first save");
    save(&link, "second\n", &first).expect("second save");

    assert_eq!(read(&target), "second\n");
    assert_eq!(fs::read_link(&link).expect("readlink"), target);
}

/// K1: an ordinary file saves again and again with the binding each save returns.
#[test]
fn k1_an_ordinary_file_saves_again_and_again() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "one\n");
    let mut binding = load(&document);
    for text in ["two\n", "three\n", "four\n"] {
        binding = save(&document, text, &binding).expect("save");
        assert_eq!(read(&document), text);
    }
}

/// VIEW-EXT-1: a kept deletion is recreated by Save.
#[test]
fn k9_a_kept_deleted_file_is_recreated_by_save() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "one\n");
    let binding = load(&document);
    fs::remove_file(&document).expect("rm");

    save(&document, "one\n", &binding.after_deletion()).expect("save");

    assert_eq!(read(&document), "one\n");
}

/// K7 step 8: Save As onto another path writes there, and the returned binding is the next Save's.
#[test]
fn k7_8_save_as_onto_another_path_never_asks() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "one\n");
    let elsewhere = directory.path().join("elsewhere.txt");
    let _ = load(&document);
    fs::remove_file(&document).expect("rm");
    write(directory.path(), "doc.txt", "replaced\n");

    let destination = FileBinding::destination(&elsewhere).expect("destination");
    let saved = save(&elsewhere, "mine\n", &destination).expect("save as");

    assert_eq!(read(&elsewhere), "mine\n");
    assert_eq!(read(&document), "replaced\n");
    save(&elsewhere, "mine again\n", &saved).expect("save");
    assert_eq!(read(&elsewhere), "mine again\n");
}

/// MAC-SAVE-2 / K1: an editor-style atomic replacement (a new inode) is a change at Save; the
/// binding does not move, so the next Save refuses too, until the file is read again.
#[test]
fn k1_an_atomic_replacement_is_an_external_change_at_save() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "one\n");
    let binding = load(&document);

    let fresh = write(directory.path(), "doc.txt.new", "theirs\n");
    rename(&fresh, &document);

    assert_eq!(save(&document, "mine\n", &binding), Err(changed(&document)));
    assert_eq!(read(&document), "theirs\n");
    assert_eq!(save(&document, "mine\n", &binding), Err(changed(&document)));
    assert_eq!(read(&document), "theirs\n");

    let (bytes, reloaded) = read_bound(&document).expect("reload");
    assert_eq!(bytes, b"theirs\n");
    save(&document, "after reload\n", &reloaded).expect("save after reload");
    assert_eq!(read(&document), "after reload\n");
}

// MARK: - K7: a writer that cannot be raced

/// K7 finding 1: the target is swapped for a link to another file before the save resolves the
/// path, then restored before the write. The other file is never written.
#[test]
fn k7_f1_a_target_swapped_then_restored_before_the_write_is_never_written() {
    let directory = temp();
    let shared = directory.path().join("shared");
    let other = directory.path().join("private");
    fs::create_dir(&shared).expect("mkdir");
    fs::create_dir(&other).expect("mkdir");
    let document = write(&shared, "doc.txt", "opened\n");
    let unrelated = write(&other, "secret.txt", "private\n");
    let aside = shared.join("doc.aside");
    let binding = load(&document);

    let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
        match step {
            Step::Resolving => {
                rename(&document, &aside);
                symlink(&unrelated, &document).expect("ln -s");
            }
            Step::Staged => {
                fs::remove_file(&document).expect("rm");
                rename(&aside, &document);
            }
            _ => {}
        }
        Ok(())
    });

    assert_eq!(result, Err(changed(&document)));
    assert_eq!(read(&unrelated), "private\n");
}

/// K7 finding 2: whoever controls the folder renames the save's own entry aside and puts one of
/// their own, with other bytes, at its name. The bytes that become the file are the document's.
#[test]
fn k7_f2_the_staged_bytes_cannot_be_substituted_by_name() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let binding = load(&document);
    let mut substituted = Vec::new();

    save_hooked(&document, "mine\n", &binding, &mut |step| {
        if step != Step::Staged {
            return Ok(());
        }
        for name in own_entries(directory.path()) {
            let entry = directory.path().join(&name);
            let moved = directory.path().join(format!("{name}.moved"));
            let is_directory = fs::symlink_metadata(&entry).expect("lstat").is_dir();
            rename(&entry, &moved);
            if is_directory {
                fs::create_dir(&entry).expect("mkdir");
                for child in entries(&moved) {
                    write(&entry, &child, "substituted\n");
                }
            } else {
                write(directory.path(), &name, "substituted\n");
            }
            substituted.push(name);
        }
        Ok(())
    })
    .expect("save");

    assert_eq!(substituted.len(), 1);
    assert_eq!(read(&document), "mine\n");
}

/// K7 finding 3 (and K2, K10): the folder's ACL hands every new item a read entry. When the bytes
/// are durable, the save's only entry in the folder is a directory of this user's, 0700, with an
/// empty ACL (a second identity is not available to tests; this is the spec's fallback proof). The
/// file inside already carries the original's ACL, its one inherited entry.
#[test]
fn k7_f3_a_reader_the_folder_acl_would_admit_cannot_reach_the_staged_bytes() {
    let directory = temp();
    give_inherited_read(directory.path());
    // The positive control: an item created here the ordinary way does inherit the entry.
    let document = write(directory.path(), "doc.txt", "opened\n");
    assert_eq!(acl_entry_count(&document), 1);
    let binding = load(&document);
    let mut seen = Vec::new();

    save_hooked(&document, "mine\n", &binding, &mut |step| {
        if step != Step::Staged {
            return Ok(());
        }
        for name in own_entries(directory.path()) {
            let entry = directory.path().join(&name);
            let info = fs::symlink_metadata(&entry).expect("lstat");
            let mut children = BTreeMap::new();
            if info.is_dir() {
                for child in entries(&entry) {
                    let count = acl_entry_count(&entry.join(&child));
                    children.insert(child, count);
                }
            }
            seen.push((
                info.is_dir(),
                info.uid(),
                info.mode() & 0o7777,
                acl_entry_count(&entry),
                children,
            ));
        }
        Ok(())
    })
    .expect("save");

    // SAFETY: `getuid` has no preconditions.
    let me = unsafe { libc::getuid() };
    let expected = vec![(true, me, 0o700, 0, BTreeMap::from([("doc".to_owned(), 1)]))];
    assert_eq!(seen, expected);
    assert_eq!(read(&document), "mine\n");
    // The file gets the original's ACL back, as it gets its mode (ENC-EX-3).
    assert_eq!(acl_entry_count(&document), 1);
    assert!(own_entries(directory.path()).is_empty());
}

/// K7 finding 4, at load: the path is swapped for a link right after the bytes were read. The
/// binding is the first file's, taken from the descriptor that read them, so Save refuses.
#[test]
fn k7_f4_the_binding_comes_from_the_descriptor_that_read_the_bytes() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let unrelated = write(directory.path(), "secret.txt", "private\n");
    let mut swapped = false;

    let (bytes, binding) = read_bound_with(
        &document,
        &mut Seams {
            step: Some(&mut |step| {
                if step == Step::Read && !swapped {
                    swapped = true;
                    fs::remove_file(&document).expect("rm");
                    symlink(&unrelated, &document).expect("ln -s");
                }
                Ok(())
            }),
            ..Seams::default()
        },
    )
    .expect("load");
    assert!(swapped);
    assert_eq!(bytes, b"opened\n");

    assert_eq!(save(&document, "mine\n", &binding), Err(changed(&document)));
    assert_eq!(read(&unrelated), "private\n");
}

/// K7 finding 4, after a save: the path is swapped for a link the moment the save put the file in
/// place. The returned binding is the file it wrote, so the next Save refuses.
#[test]
fn k7_f4_a_save_binds_to_the_file_it_wrote_not_to_what_the_path_names_afterwards() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let unrelated = write(directory.path(), "secret.txt", "private\n");
    let aside = directory.path().join("doc.aside");
    let mut swapped = false;

    let written = save_hooked(&document, "first\n", &load(&document), &mut |step| {
        if step == Step::Written && !swapped {
            swapped = true;
            rename(&document, &aside);
            symlink(&unrelated, &document).expect("ln -s");
        }
        Ok(())
    })
    .expect("save");
    assert!(swapped);
    assert_eq!(read(&aside), "first\n");

    assert_eq!(
        save(&document, "second\n", &written),
        Err(changed(&document))
    );
    assert_eq!(read(&unrelated), "private\n");
}

#[test]
fn a_save_keeps_its_revision_when_another_editor_writes_after_publication() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let mut saved_revision = None;

    let written = save_hooked(&document, "first\n", &load(&document), &mut |step| {
        if step == Step::Written {
            assert_eq!(read(&document), "first\n");
            saved_revision = load(&document).revision();
            fs::write(&document, "external edit\n").expect("another editor saves in place");
            fs::File::options()
                .write(true)
                .open(&document)
                .expect("open external edit")
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(86_400))
                .expect("give the external edit a distinct revision");
        }
        Ok(())
    })
    .expect("save");

    let current = load(&document);
    assert_ne!(saved_revision, current.revision(), "the edit changed mtime");
    assert_eq!(written.revision(), saved_revision);
    assert_eq!(
        write_atomically_checking_revision(&document, b"second\n", &written, written.revision()),
        Err(SaveError::FileModifiedOnDisk {
            path: document.clone(),
        })
    );
    assert_eq!(read(&document), "external edit\n");
}

/// K7 step 5: the swap itself finds another file, renamed over the path after every check. The
/// swap is undone and their file is back at the path untouched.
#[test]
fn k7_5_a_swap_that_takes_out_another_file_is_undone() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let binding = load(&document);

    let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
        if step == Step::Swap {
            let racer = write(directory.path(), "racer.new", "theirs\n");
            rename(&racer, &document);
        }
        Ok(())
    });

    assert_eq!(result, Err(changed(&document)));
    assert_eq!(read(&document), "theirs\n");
    assert_eq!(entries(directory.path()), ["doc.txt"]);
}

#[test]
fn a_swap_that_takes_out_a_newer_revision_of_the_same_file_is_undone() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let binding = load(&document);
    let mut undoing = false;
    let mut hook = |step| {
        match step {
            Step::Swap => {
                fs::write(&document, "external edit\n").expect("another editor saves in place");
                fs::File::options()
                    .write(true)
                    .open(&document)
                    .expect("open external edit")
                    .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(86_400))
                    .expect("give the external edit a distinct revision");
            }
            Step::Undoing => {
                assert_eq!(read(&document), "mine\n", "the staged file was published");
                undoing = true;
            }
            _ => {}
        }
        Ok(())
    };
    let result = resolve_and_write(
        &document,
        b"mine\n",
        &binding,
        binding.revision(),
        Publish::Save,
        &mut Seams {
            step: Some(&mut hook),
            ..Seams::default()
        },
    );

    assert_eq!(
        result,
        Err(SaveError::FileModifiedOnDisk {
            path: document.clone(),
        })
    );
    assert!(undoing, "the writer undid the completed swap");
    assert_eq!(read(&document), "external edit\n");
    assert_eq!(entries(directory.path()), ["doc.txt"]);
}

/// K7 step 7: a volume without the swap answers ENOTSUP; the name is checked once more through the
/// folder's descriptor, then renamed. A changed file is refused; an unchanged one saves, twice.
#[test]
fn k7_7_a_volume_without_the_swap_saves_through_the_checked_rename() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let binding = load(&document);
    let racing = Cell::new(true);
    let mut hook = |step| {
        if step != Step::Swap {
            return Ok(());
        }
        if racing.get() {
            let racer = write(directory.path(), "racer.new", "theirs\n");
            rename(&racer, &document);
        }
        Err(libc::ENOTSUP)
    };

    assert_eq!(
        save_hooked(&document, "mine\n", &binding, &mut hook),
        Err(changed(&document))
    );
    assert_eq!(read(&document), "theirs\n");
    assert_eq!(entries(directory.path()), ["doc.txt"]);

    let mut binding = load(&document);
    racing.set(false);
    for text in ["mine\n", "again\n"] {
        binding = save_hooked(&document, text, &binding, &mut hook).expect("save");
        assert_eq!(read(&document), text);
    }
    assert_eq!(entries(directory.path()), ["doc.txt"]);
}

/// K7 step 7, a kept deletion: no exclusive rename either, so the name is checked to be still free.
#[test]
fn k7_7_a_volume_without_the_swap_recreates_a_kept_deletion() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let binding = load(&document);
    fs::remove_file(&document).expect("rm");

    save_hooked(
        &document,
        "opened\n",
        &binding.after_deletion(),
        &mut |step| {
            if step == Step::Swap {
                Err(libc::ENOTSUP)
            } else {
                Ok(())
            }
        },
    )
    .expect("save");

    assert_eq!(read(&document), "opened\n");
    assert_eq!(entries(directory.path()), ["doc.txt"]);
}

// MARK: - K7.1

/// K7.1 F1: the folder is swapped, before resolution, for another one holding a hard link to the
/// bound file (renamed into place, or a link put at its name). The file has the bound identity, the
/// folder does not: nothing is written.
#[test]
fn k7_1_f1_a_parent_swapped_for_one_holding_a_hard_link_is_not_written() {
    for linked in [false, true] {
        let directory = temp();
        let folder = directory.path().join("D");
        let other = directory.path().join("E");
        let aside = directory.path().join("D.aside");
        fs::create_dir(&folder).expect("mkdir");
        fs::create_dir(&other).expect("mkdir");
        let document = write(&folder, "doc.txt", "opened\n");
        fs::hard_link(&document, other.join("doc.txt")).expect("ln");
        let binding = load(&document);

        let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
            if step == Step::Resolving {
                rename(&folder, &aside);
                if linked {
                    symlink(&other, &folder).expect("ln -s");
                } else {
                    rename(&other, &folder);
                }
            }
            Ok(())
        });

        assert_eq!(result, Err(changed(&document)), "linked: {linked}");
        let alias = if linked { &other } else { &folder }.join("doc.txt");
        assert_eq!(read(&alias), "opened\n");
        assert_eq!(read(&aside.join("doc.txt")), "opened\n");
    }
}

/// K7.1 F1, second form: Save As to a free name, then the approved folder is swapped for another
/// one where the name is free too. The file is created in neither.
#[test]
fn k7_1_f1_a_save_as_parent_swapped_after_the_panel_returned_is_not_written() {
    let directory = temp();
    let approved = directory.path().join("P");
    let other = directory.path().join("Q");
    let aside = directory.path().join("P.aside");
    fs::create_dir(&approved).expect("mkdir");
    fs::create_dir(&other).expect("mkdir");
    let destination = approved.join("new.txt");
    let binding = FileBinding::destination(&destination).expect("destination");

    let result = save_hooked(&destination, "mine\n", &binding, &mut |step| {
        if step == Step::Resolving {
            rename(&approved, &aside);
            rename(&other, &approved);
        }
        Ok(())
    });

    assert_eq!(result, Err(changed(&destination)));
    assert!(entries(&approved).is_empty());
    assert!(entries(&aside).is_empty());
}

/// K7.1 F2: right after the staging directory is created, it is renamed aside and a directory of
/// this user's that already holds a `doc` is put at its name. The save fails before it changes
/// anything there: the file is not deleted and the mode is not touched.
#[test]
fn k7_1_f2_a_staging_name_substituted_with_an_owners_full_directory_loses_nothing() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let vault = directory.path().join("vault");
    fs::create_dir(&vault).expect("mkdir");
    write(&vault, "doc", "precious\n");
    chmod(&vault, 0o750);
    let binding = load(&document);
    let mut staging_name = None;

    let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
        if step == Step::StagingCreated && staging_name.is_none() {
            let name = own_entries(directory.path())
                .into_iter()
                .next()
                .expect("the staging directory");
            let entry = directory.path().join(&name);
            rename(&entry, &directory.path().join(format!("{name}.moved")));
            rename(&vault, &entry);
            staging_name = Some(name);
        }
        Ok(())
    });

    assert!(result.is_err());
    let substituted = directory.path().join(staging_name.expect("the hook ran"));
    assert_eq!(read(&substituted.join("doc")), "precious\n");
    assert_eq!(mode_of(&substituted), 0o750);
    assert_eq!(read(&document), "opened\n");
}

/// K7.1 F3: the swap finds another file, and before the undo the original is put back at the
/// path. The undo then takes the original out: it is kept in the staging directory, and the error
/// names where (the real path).
#[test]
fn k7_1_f3_an_undo_after_a_second_change_keeps_the_original_and_names_it() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let aside = directory.path().join("doc.aside");
    let mine_aside = directory.path().join("mine.aside");
    let binding = load(&document);

    let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
        match step {
            Step::Swap => {
                rename(&document, &aside);
                let racer = write(directory.path(), "racer.new", "theirs\n");
                rename(&racer, &document);
            }
            Step::Undoing => {
                rename(&document, &mine_aside);
                rename(&aside, &document);
            }
            _ => {}
        }
        Ok(())
    });

    assert_eq!(read(&document), "theirs\n");
    let kept: Vec<PathBuf> = own_entries(directory.path())
        .iter()
        .map(|name| directory.path().join(name).join("doc"))
        .collect();
    assert_eq!(
        kept.iter().map(|path| read(path)).collect::<Vec<_>>(),
        ["opened\n"]
    );
    assert_eq!(
        result,
        Err(SaveError::FileChangedOnDiskKeptAside {
            path: document.clone(),
            kept_at: real_path(&kept[0]),
        })
    );
}

/// K7.1 F4: a snapshot restored binds to what the path names at restore (a file, or nothing); a
/// file put there afterwards is a change.
#[test]
fn k7_1_f4_a_snapshot_restored_onto_a_path_that_then_changes_is_not_written_over() {
    for absent_at_restore in [false, true] {
        let directory = temp();
        let document = directory.path().join("doc.txt");
        if !absent_at_restore {
            write(directory.path(), "doc.txt", "on disk\n");
        }
        let binding = FileBinding::destination(&document).unwrap_or(FileBinding::Absent {
            folder: None,
            previous: None,
        });
        let fresh = write(directory.path(), "doc.new", "theirs\n");
        rename(&fresh, &document);

        assert_eq!(
            save(&document, "payload\n", &binding),
            Err(changed(&document)),
            "absent at restore: {absent_at_restore}"
        );
        assert_eq!(read(&document), "theirs\n");
    }
}

/// K7.1 F5 and K7.2 N2: the original's group cannot be kept (EPERM), so the staged file keeps the
/// folder's group, and group and other bits both go: a 0604 original excluded its group's members,
/// who would otherwise read the file through "other".
#[test]
fn k7_1_f5_a_group_that_cannot_be_kept_leaves_the_owner_only() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "old\n");
    chmod(&document, 0o604);
    chgrp(&document, another_group(directory.path()));
    let folder_group = fs::metadata(directory.path()).expect("stat").gid();

    save_hooked(&document, "new\n", &FileBinding::Unknown, &mut |step| {
        if step == Step::Group {
            Err(libc::EPERM)
        } else {
            Ok(())
        }
    })
    .expect("save");

    assert_eq!(mode_of(&document) & 0o777, 0o600);
    assert_eq!(fs::metadata(&document).expect("stat").gid(), folder_group);
    assert_eq!(read(&document), "new\n");
}

// MARK: - K7.2

/// K7.2 N1: in the bound folder, a hard link `q` to the bound file; `p` is swapped for a link to
/// `q` before resolution and put back after it. Folder and file match, the name does not.
#[test]
fn k7_2_n1_a_same_folder_hard_link_alias_is_not_written() {
    let directory = temp();
    let document = write(directory.path(), "p", "opened\n");
    let alias = directory.path().join("q");
    let aside = directory.path().join("p.aside");
    fs::hard_link(&document, &alias).expect("ln");
    let binding = load(&document);

    let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
        match step {
            Step::Resolving => {
                rename(&document, &aside);
                symlink(&alias, &document).expect("ln -s");
            }
            Step::Resolved => {
                fs::remove_file(&document).expect("rm");
                rename(&aside, &document);
            }
            _ => {}
        }
        Ok(())
    });

    assert_eq!(result, Err(changed(&document)));
    assert_eq!(read(&document), "opened\n");
    assert_eq!(read(&alias), "opened\n");
}

/// K7.2 N1 for a Save As destination: the same alias, after the panel returned.
#[test]
fn k7_2_n1_a_save_as_destination_aliased_after_the_panel_returned_is_not_written() {
    let directory = temp();
    let destination = write(directory.path(), "p", "there\n");
    let alias = directory.path().join("q");
    let aside = directory.path().join("p.aside");
    fs::hard_link(&destination, &alias).expect("ln");
    let binding = FileBinding::destination(&destination).expect("destination");

    let result = save_hooked(&destination, "mine\n", &binding, &mut |step| {
        match step {
            Step::Resolving => {
                rename(&destination, &aside);
                symlink(&alias, &destination).expect("ln -s");
            }
            Step::Resolved => {
                fs::remove_file(&destination).expect("rm");
                rename(&aside, &destination);
            }
            _ => {}
        }
        Ok(())
    });

    assert_eq!(result, Err(changed(&destination)));
    assert_eq!(read(&destination), "there\n");
    assert_eq!(read(&alias), "there\n");
}

/// K7.2 N4: on a volume that ignores ownership the save takes the checked rename: a file swapped
/// in before it is refused by the check, never swapped out and back. Unraced, it saves.
#[test]
fn k7_2_n4_a_volume_that_ignores_ownership_saves_through_the_checked_rename() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let binding = load(&document);
    let racing = Cell::new(true);
    let undone = Cell::new(false);
    let mut hook = |step| {
        match step {
            Step::Volume => return Err(libc::ENOTSUP),
            Step::Swap if racing.get() => {
                let racer = write(directory.path(), "racer.new", "theirs\n");
                rename(&racer, &document);
            }
            Step::Undoing => undone.set(true),
            _ => {}
        }
        Ok(())
    };

    assert_eq!(
        save_hooked(&document, "mine\n", &binding, &mut hook),
        Err(changed(&document))
    );
    assert!(!undone.get());
    assert_eq!(read(&document), "theirs\n");
    assert_eq!(entries(directory.path()), ["doc.txt"]);

    let binding = load(&document);
    racing.set(false);
    save_hooked(&document, "mine\n", &binding, &mut hook).expect("save");
    assert_eq!(read(&document), "mine\n");
}

/// K7.2 N4, read from the volume's flags: `MNT_IGNORE_OWNERSHIP` in the `statfs` flags takes the
/// checked rename; without it the same race takes the swap and its undo. The flags are supplied,
/// because no test can mount such a volume.
/// A volume that treats every user as the owner, and one that keeps ownership, as `sys::volume`
/// reports each.
#[cfg(target_os = "macos")]
const OWNERLESS_VOLUME: sys::Volume = libc::MNT_IGNORE_OWNERSHIP as u32;
#[cfg(target_os = "macos")]
const OWNED_VOLUME: sys::Volume = 0;
#[cfg(target_os = "linux")]
const OWNERLESS_VOLUME: sys::Volume = libc::MSDOS_SUPER_MAGIC;
#[cfg(target_os = "linux")]
const OWNED_VOLUME: sys::Volume = libc::BTRFS_SUPER_MAGIC;

#[test]
fn k7_2_n4_the_volume_flags_decide_whether_the_save_swaps() {
    for ignores_ownership in [true, false] {
        let directory = temp();
        let document = write(directory.path(), "doc.txt", "opened\n");
        let binding = load(&document);
        let mut undone = false;
        let result = write_atomically_with(
            &document,
            b"mine\n",
            &binding,
            &mut Seams {
                step: Some(&mut |step| {
                    match step {
                        Step::Swap => {
                            let racer = write(directory.path(), "racer.new", "theirs\n");
                            rename(&racer, &document);
                        }
                        Step::Undoing => undone = true,
                        _ => {}
                    }
                    Ok(())
                }),
                volume: Some(if ignores_ownership {
                    OWNERLESS_VOLUME
                } else {
                    OWNED_VOLUME
                }),
                ..Seams::default()
            },
        );
        assert_eq!(result, Err(changed(&document)));
        assert_eq!(
            undone, !ignores_ownership,
            "ignores ownership: {ignores_ownership}"
        );
        assert_eq!(read(&document), "theirs\n");
    }
}

// MARK: - K9: a kept deletion is recreated owner-only

/// K9 (supersedes K8 N6): a file renamed away, kept, then saved, comes back with only the owner's
/// bits of the mode it last had.
#[test]
fn k9_a_kept_deletion_comes_back_owner_only() {
    for (mode, expected) in [
        (0o600, 0o600),
        (0o660, 0o600),
        (0o644, 0o600),
        (0o755, 0o700),
        (0o640, 0o600),
    ] {
        let directory = temp();
        let document = write(directory.path(), "doc.txt", "private\n");
        chmod(&document, mode);
        let binding = load(&document);
        rename(&document, &directory.path().join("doc.aside"));

        save(&document, "private + edit\n", &binding.after_deletion()).expect("save");

        assert_eq!(mode_of(&document) & 0o777, expected, "mode {mode:o}");
        assert_eq!(read(&document), "private + edit\n");
    }
}

/// K9, group: a 0640 file in a group other than the folder's comes back 0600 in the folder's
/// group; the group is never changed, so the `Group` step never runs.
#[test]
fn k9_a_kept_deletion_comes_back_in_the_folders_group() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "private\n");
    let folder_group = fs::metadata(directory.path()).expect("stat").gid();
    chgrp(&document, another_group(directory.path()));
    chmod(&document, 0o640);
    let binding = load(&document);
    rename(&document, &directory.path().join("doc.aside"));
    let mut group_steps = 0;

    save_hooked(
        &document,
        "private + edit\n",
        &binding.after_deletion(),
        &mut |step| {
            if step == Step::Group {
                group_steps += 1;
            }
            Ok(())
        },
    )
    .expect("save");

    assert_eq!(mode_of(&document) & 0o777, 0o600);
    assert_eq!(fs::metadata(&document).expect("stat").gid(), folder_group);
    assert_eq!(group_steps, 0);
}

/// K9, G2: a `chmod 0600` made after loading is not in the cached permissions; the kept deletion
/// still comes back 0600, not the cached 0644.
#[test]
fn k9_g2_a_kept_deletion_narrowed_after_loading_comes_back_owner_only() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "private\n");
    chmod(&document, 0o644);
    let binding = load(&document);
    chmod(&document, 0o600);
    rename(&document, &directory.path().join("doc.aside"));

    save(&document, "private + edit\n", &binding.after_deletion()).expect("save");

    assert_eq!(mode_of(&document) & 0o777, 0o600);
    assert_eq!(read(&document), "private + edit\n");
}

/// K9, G1: a 0644 file whose ACL denied `nobody` reading comes back 0600 with no ACL entries.
#[test]
fn k9_g1_a_kept_deletion_whose_acl_denied_a_reader_comes_back_owner_only() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "private\n");
    chmod(&document, 0o644);
    if !deny_nobody_reading(&document) {
        return;
    }
    assert_eq!(acl_entry_count(&document), 1);
    let binding = load(&document);
    rename(&document, &directory.path().join("doc.aside"));

    save(&document, "private + edit\n", &binding.after_deletion()).expect("save");

    assert_eq!(mode_of(&document) & 0o777, 0o600);
    assert_eq!(acl_entry_count(&document), 0);
    assert_eq!(read(&document), "private + edit\n");
}

/// K10, N4: the original's ACL is on the staged file before its bytes. At `Staged` (bytes written,
/// metadata not yet copied) the staged file already carries the original's deny entry.
#[test]
fn k10_the_originals_acl_is_on_the_staged_file_before_its_bytes() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "private\n");
    if !deny_nobody_reading(&document) {
        return;
    }
    let binding = load(&document);
    let mut staged_entries = Vec::new();

    save_hooked(&document, "private + edit\n", &binding, &mut |step| {
        if step == Step::Staged {
            for name in own_entries(directory.path()) {
                let staged = directory.path().join(name).join("doc");
                staged_entries.push(acl_entry_count(&staged));
                // The entry itself, not only how many: a deny turned into a grant counts the same.
                #[cfg(target_os = "linux")]
                assert_eq!(
                    posix_acl::named(&staged, posix_acl::ACCESS),
                    [posix_acl::nobody(0)]
                );
            }
        }
        Ok(())
    })
    .expect("save");

    assert_eq!(staged_entries, [1]);
    assert_eq!(acl_entry_count(&document), 1);
    #[cfg(target_os = "linux")]
    assert_eq!(
        posix_acl::named(&document, posix_acl::ACCESS),
        [posix_acl::nobody(0)]
    );
    assert_eq!(read(&document), "private + edit\n");
}

/// An ACL put on the original while the save stages (Sol, U5 F1): its mask narrows the group bits
/// of the mode read before it, and that older mode would unmask the `nobody` entry. The save is
/// refused, and the file stays as the change left it.
#[cfg(target_os = "linux")]
#[test]
fn an_acl_put_on_the_original_while_staging_refuses_the_save() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "private\n");
    chmod(&document, 0o640);
    let binding = load(&document);
    let mut supported = true;

    let result = save_hooked(&document, "private + edit\n", &binding, &mut |step| {
        if step == Step::StagedFileCreated {
            match set_xattr(&document, posix_acl::ACCESS, &posix_acl::masked_read()) {
                Ok(()) => {}
                Err(libc::ENOTSUP) => supported = false,
                Err(code) => panic!("setxattr: {}", strerror(code)),
            }
        }
        Ok(())
    });
    if !supported {
        eprintln!("Skipped: the volume has no ACLs (ENOTSUP)");
        return;
    }

    assert_eq!(
        result,
        Err(SaveError::FileModifiedOnDisk {
            path: document.clone(),
        })
    );
    assert_eq!(mode_of(&document), 0o600);
    assert_eq!(
        posix_acl::named(&document, posix_acl::ACCESS),
        [posix_acl::nobody(posix_acl::R)]
    );
    assert_eq!(read(&document), "private\n");
}

/// A regular file's `stat` with `mode`'s permission bits, owned by this process.
#[cfg(target_os = "linux")]
fn stat_with(mode: u32) -> libc::stat {
    // SAFETY: `libc::stat` is plain data; all-zero is a valid value.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    stat.st_mode = libc::S_IFREG | mode;
    // SAFETY: neither call takes a pointer or can fail.
    (stat.st_uid, stat.st_gid) = unsafe { (libc::getuid(), libc::getgid()) };
    stat
}

/// F1, Sol's U5 third pass: the mode is read while the source is `0640` with no ACL, the ACL while
/// it is `0600` with `nobody` masked out. Publishing that pair runs `fchmod(0640)` over the mask
/// and lets `nobody` read; the pair is refused because the ACL's bits are not the mode's.
#[cfg(target_os = "linux")]
#[test]
fn a_mode_and_acl_from_two_moments_do_not_agree() {
    let acl = posix_acl::masked_read();
    let mode = stat_with(0o640);

    assert!(!sys::agrees(&mode, Some(&acl), &mode, Some(&acl)));
}

/// The same ACL with the mode the kernel keeps beside it still agrees: a stable source is never
/// refused.
#[cfg(target_os = "linux")]
#[test]
fn an_acl_agrees_with_the_mode_it_was_stored_with() {
    for (acl, mode) in [
        (posix_acl::masked_read(), 0o600),
        (posix_acl::group_kept_out(), 0o640),
        (posix_acl::read(), 0o644),
        (posix_acl::nobody_denied(), 0o644),
        (posix_acl::inherited_read(), 0o755),
    ] {
        let stat = stat_with(mode);
        assert!(
            sys::agrees(&stat, Some(&acl), &stat, Some(&acl)),
            "{mode:o}"
        );
    }
    let stat = stat_with(0o640);
    assert!(sys::agrees(&stat, None, &stat, None));
}

/// An ACL value that is not a version 2 list of whole entries is refused, not trusted.
#[cfg(target_os = "linux")]
#[test]
fn a_malformed_acl_does_not_agree() {
    let stat = stat_with(0o600);
    let mut truncated = posix_acl::masked_read();
    truncated.pop();
    let mut version = posix_acl::masked_read();
    version[0] = 3;
    for acl in [truncated, version, Vec::new()] {
        assert!(
            !sys::agrees(&stat, Some(&acl), &stat, Some(&acl)),
            "{acl:?}"
        );
    }
}

/// An ACL removed from the original while the save stages, its mode narrowed first (Sol, U5
/// second pass, 1). The mode read before staging gives the owning group the read the ACL kept from
/// it, so the save is refused rather than publish a pair the file never held.
#[cfg(target_os = "linux")]
#[test]
fn an_acl_removed_from_the_original_while_staging_refuses_the_save() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "private\n");
    match set_xattr(&document, posix_acl::ACCESS, &posix_acl::group_kept_out()) {
        Ok(()) => {}
        Err(libc::ENOTSUP) => {
            eprintln!("Skipped: the volume has no ACLs (ENOTSUP)");
            return;
        }
        Err(code) => panic!("setxattr: {}", strerror(code)),
    }
    assert_eq!(mode_of(&document), 0o640, "the mask is the group bits");
    let binding = load(&document);

    let result = save_hooked(&document, "private + edit\n", &binding, &mut |step| {
        if step == Step::StagedFileCreated {
            chmod(&document, 0o600);
            let path = c(&document);
            // SAFETY: the path and the name are NUL-terminated.
            let removed = unsafe { libc::removexattr(path.as_ptr(), posix_acl::ACCESS.as_ptr()) };
            assert_eq!(removed, 0, "removexattr: {}", strerror(errno()));
        }
        Ok(())
    });

    assert_eq!(
        result,
        Err(SaveError::FileModifiedOnDisk {
            path: document.clone(),
        })
    );
    assert_eq!(mode_of(&document), 0o600);
    assert!(posix_acl::named(&document, posix_acl::ACCESS).is_empty());
    assert_eq!(read(&document), "private\n");
}

/// A new file in a folder that hands its group down (setgid) takes that group, as a plain create
/// would, not the user's primary group (Sol, U5 F5). Needs a group the user is in besides the
/// primary one.
#[cfg(target_os = "linux")]
#[test]
fn a_new_file_in_a_setgid_folder_takes_the_folders_group() {
    // SAFETY: `getegid` takes no arguments and cannot fail.
    let primary = unsafe { libc::getegid() };
    // SAFETY: a size of 0 asks for the count only; nothing is written through the null pointer.
    let count = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
    let mut groups = vec![0; usize::try_from(count).expect("a group count")];
    // SAFETY: `groups` is writable for the `count` entries passed.
    let count = unsafe { libc::getgroups(count, groups.as_mut_ptr()) };
    groups.truncate(usize::try_from(count).expect("the groups"));
    let Some(&team) = groups.iter().find(|group| **group != primary) else {
        eprintln!("Skipped: the user is in no group besides the primary one");
        return;
    };
    let directory = temp();
    std::os::unix::fs::chown(directory.path(), None, Some(team)).expect("chown");
    chmod(directory.path(), 0o2775);
    let document = directory.path().join("new.txt");
    let binding = FileBinding::destination(&document).expect("a destination");

    save(&document, "new\n", &binding).expect("save");

    assert_eq!(fs::metadata(&document).expect("stat").gid(), team);
    assert_eq!(read(&document), "new\n");
}

/// FILE-BACKUP-1: a copy carries its source's ACL with its mode, so a file a deny entry protects
/// never gets a more open copy. At `Staged` (bytes written) the staged file is still owner-only and
/// already has the entry.
#[test]
fn a_copy_carries_its_sources_acl() {
    let directory = temp();
    let source = write(directory.path(), "doc.txt", "private\n");
    chmod(&source, 0o644);
    if !deny_nobody_reading(&source) {
        return;
    }
    let folder = directory.path().join("backups");
    let target = folder.join("doc.txt.bak");
    let mut staged = Vec::new();
    save_with_backup(
        &source,
        "new\n",
        &BackupDestination::Subdir {
            subdir: OsString::from("backups"),
            name: OsString::from("doc.txt.bak"),
        },
        &mut |_| Ok(()),
        &mut |step| {
            if step == Step::Staged {
                for name in own_entries(&folder) {
                    let doc = folder.join(name).join("doc");
                    staged.push((mode_of(&doc) & 0o777, acl_entry_count(&doc)));
                }
            }
            Ok(())
        },
    )
    .expect("a save with its backup");

    assert_eq!(
        staged,
        [(0o600, 1)],
        "owner-only, with the ACL, before its mode"
    );
    assert_eq!(read(&target), "private\n");
    assert_eq!(mode_of(&target) & 0o777, 0o644);
    assert_eq!(acl_entry_count(&target), 1, "the copy keeps the deny entry");
}

/// A copy's source narrowed while the copy stages (Sol, U5 second pass, 2): the ACL read before
/// the change still lets `nobody` read, the source no longer does, and the copy is refused.
#[cfg(target_os = "linux")]
#[test]
fn a_copy_whose_source_is_narrowed_while_staging_is_refused() {
    let directory = temp();
    let source = write(directory.path(), "doc.txt", "private\n");
    match set_xattr(&source, posix_acl::ACCESS, &posix_acl::read()) {
        Ok(()) => {}
        Err(libc::ENOTSUP) => {
            eprintln!("Skipped: the volume has no ACLs (ENOTSUP)");
            return;
        }
        Err(code) => panic!("setxattr: {}", strerror(code)),
    }
    let folder = directory.path().join("backups");
    let target = folder.join("doc.txt.bak");

    let result = save_with_backup(
        &source,
        "new\n",
        &BackupDestination::Subdir {
            subdir: OsString::from("backups"),
            name: OsString::from("doc.txt.bak"),
        },
        &mut |_| Ok(()),
        &mut |step| {
            if step == Step::Staged {
                chmod(&source, 0o600);
            }
            Ok(())
        },
    );

    assert!(
        matches!(
            &result,
            Err(WriteWithBackupError::Backup(SaveError::FileModifiedOnDisk { path })) if *path == target
        ),
        "{result:?}"
    );
    assert!(!target.exists(), "no copy is published");
    assert!(own_entries(&folder).is_empty());
    assert_eq!(read(&source), "private\n", "and nothing is saved");
}

// MARK: - K8

/// K8 N5: the bound name is compared as bytes. The file is renamed to a canonically equivalent
/// spelling with other bytes (precomposed é to e + combining acute); APFS and Linux's volumes keep
/// the new bytes, so the save sees another name: nothing is written. (APFS still finds the file
/// under the old spelling; Linux does not.)
#[test]
fn k8_n5_a_name_respelled_with_equivalent_but_different_bytes_is_a_change() {
    let directory = temp();
    let composed = "caf\u{E9}.txt";
    let decomposed = "cafe\u{301}.txt";
    let document = write(directory.path(), composed, "opened\n");
    // A volume that normalizes names would make this test prove nothing: it must fail loudly.
    assert_eq!(entries(directory.path()), [composed]);
    let binding = load(&document);
    rename(&document, &directory.path().join(decomposed));
    assert_eq!(entries(directory.path()), [decomposed]);

    assert_eq!(save(&document, "mine\n", &binding), Err(changed(&document)));
    assert_eq!(entries(directory.path()), [decomposed]);
    assert_eq!(read(&directory.path().join(decomposed)), "opened\n");
}

/// K7.1 F4: only "no such file" at the final name reads as absent. A name longer than NAME_MAX
/// opens the folder, then `fstatat` answers ENAMETOOLONG, and the destination is refused there.
#[test]
fn k7_1_f4_a_destination_that_cannot_be_checked_is_refused_not_taken_as_absent() {
    let directory = temp();
    let destination = directory.path().join("a".repeat(256));

    assert_eq!(
        FileBinding::destination(&destination),
        Err(write_failed(&destination, libc::ENAMETOOLONG))
    );
}

// MARK: - K7: protections pinned one at a time

/// K7 step 3: the staging directory is opened without following. A link put at its name right
/// after `mkdirat`, to an empty folder of this user's, is refused, and nothing happens there.
#[test]
fn k7_3_a_link_swapped_in_at_the_staging_name_is_not_followed() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let elsewhere = directory.path().join("elsewhere");
    fs::create_dir(&elsewhere).expect("mkdir");
    chmod(&elsewhere, 0o755);
    let binding = load(&document);
    let mut planted = false;

    let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
        if step == Step::StagingCreated && !planted {
            planted = true;
            let name = own_entries(directory.path())
                .into_iter()
                .next()
                .expect("the staging directory");
            let entry = directory.path().join(&name);
            rename(&entry, &directory.path().join(format!("{name}.moved")));
            symlink(&elsewhere, &entry).expect("ln -s");
        }
        Ok(())
    });

    assert!(planted);
    match result {
        Err(SaveError::WriteFailed { reason, .. }) => {
            assert_eq!(reason, "the staging directory was replaced");
        }
        other => panic!("expected WriteFailed, got {other:?}"),
    }
    assert_eq!(mode_of(&elsewhere), 0o755);
    assert!(entries(&elsewhere).is_empty());
    assert_eq!(read(&document), "opened\n");
}

/// K7 step 4: a read-only file renamed over the path is a change, not a read-only file: the user
/// is asked about the change, not told the file is read-only.
#[test]
fn k7_4_a_read_only_file_renamed_over_the_path_is_a_change_not_a_read_only_file() {
    assert_ne!(
        // SAFETY: `geteuid` takes no arguments, touches no memory and cannot fail.
        unsafe { libc::geteuid() },
        0,
        "root passes every permission check"
    );
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let binding = load(&document);
    let fresh = write(directory.path(), "doc.txt.new", "theirs\n");
    chmod(&fresh, 0o444);
    rename(&fresh, &document);

    assert_eq!(save(&document, "mine\n", &binding), Err(changed(&document)));
    assert_eq!(read(&document), "theirs\n");
}

/// K7 step 4: the entry at the name is opened without following. A link put there after
/// resolution, leading to the bound file itself (moved away, now read-only), is a change.
#[test]
fn k7_4_a_link_put_at_the_name_after_resolution_is_a_change_not_the_file_it_leads_to() {
    assert_ne!(
        // SAFETY: `geteuid` takes no arguments, touches no memory and cannot fail.
        unsafe { libc::geteuid() },
        0,
        "root passes every permission check"
    );
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let elsewhere = directory.path().join("elsewhere");
    fs::create_dir(&elsewhere).expect("mkdir");
    let moved = elsewhere.join("doc.txt");
    let binding = load(&document);

    let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
        if step == Step::Resolved {
            rename(&document, &moved);
            chmod(&moved, 0o444);
            symlink(&moved, &document).expect("ln -s");
        }
        Ok(())
    });

    assert_eq!(result, Err(changed(&document)));
    assert_eq!(fs::read_link(&document).expect("readlink"), moved);
    assert_eq!(read(&moved), "opened\n");
}

/// K7.1 F1, at load: the folder is swapped, right after the bytes were read, for another one
/// holding a hard link to the file. The binding keeps the folder the file was read from.
#[test]
fn k7_1_f1_the_folder_in_the_binding_is_the_one_the_file_was_read_from() {
    let directory = temp();
    let folder = directory.path().join("D");
    let other = directory.path().join("E");
    let aside = directory.path().join("D.aside");
    fs::create_dir(&folder).expect("mkdir");
    fs::create_dir(&other).expect("mkdir");
    let document = write(&folder, "doc.txt", "opened\n");
    fs::hard_link(&document, other.join("doc.txt")).expect("ln");
    let mut swapped = false;

    let (_, binding) = read_bound_with(
        &document,
        &mut Seams {
            step: Some(&mut |step| {
                if step == Step::Read && !swapped {
                    swapped = true;
                    rename(&folder, &aside);
                    rename(&other, &folder);
                }
                Ok(())
            }),
            ..Seams::default()
        },
    )
    .expect("load");
    assert!(swapped);

    assert_eq!(save(&document, "mine\n", &binding), Err(changed(&document)));
    assert_eq!(read(&document), "opened\n");
    assert_eq!(read(&aside.join("doc.txt")), "opened\n");
}

/// K7.1 F2: cleanup removes `doc` only when it is the save's own. The swap fails after another
/// program put its own `doc` in the staging directory; that file is still there afterwards.
#[test]
fn k7_1_f2_a_failed_save_leaves_a_staged_entry_that_is_not_its_own() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let binding = load(&document);
    let mut planted = None;

    let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
        if step != Step::Swap {
            return Ok(());
        }
        let stage = directory.path().join(
            own_entries(directory.path())
                .into_iter()
                .next()
                .expect("the staging directory"),
        );
        let theirs = write(&stage, "theirs.new", "theirs\n");
        let doc = stage.join("doc");
        rename(&theirs, &doc);
        planted = Some(doc);
        Err(libc::EIO)
    });

    assert_eq!(result, Err(write_failed(&document, libc::EIO)));
    assert_eq!(read(&planted.expect("the hook ran")), "theirs\n");
    assert_eq!(read(&document), "opened\n");
}

/// K7.1 F4: a snapshot restored where the path cannot be looked up (its folder is gone) binds "no
/// file, folder unknown", so a folder and file found there later are a change.
#[test]
fn k7_1_f4_a_snapshot_restored_where_the_path_cannot_be_looked_up_takes_a_later_file_as_a_change() {
    let directory = temp();
    let folder = directory.path().join("gone");
    let document = folder.join("doc.txt");
    let unknown = FileBinding::Absent {
        folder: None,
        previous: None,
    };
    let binding = FileBinding::destination(&document).unwrap_or(unknown.clone());
    assert_eq!(binding, unknown);
    fs::create_dir(&folder).expect("mkdir");
    write(&folder, "doc.txt", "theirs\n");

    assert_eq!(
        save(&document, "payload\n", &binding),
        Err(changed(&document))
    );
    assert_eq!(read(&document), "theirs\n");
}

/// K7.1 F4: a destination whose folder cannot be opened (the name above it is a file) is refused.
#[test]
fn k7_1_f4_a_destination_whose_folder_cannot_be_opened_is_refused() {
    let directory = temp();
    let not_a_folder = write(directory.path(), "file.txt", "a file\n");
    let destination = not_a_folder.join("new.txt");

    assert_eq!(
        FileBinding::destination(&destination),
        Err(write_failed(&destination, libc::ENOTDIR))
    );
}

/// K7.1 F3: the swap takes out another file, and before the undo that file is moved away and the
/// save's own file put into the staging directory, so the path names nothing and the undo fails.
/// The path the error names holds the saved bytes.
#[test]
fn k7_1_f3_an_undo_that_finds_nothing_at_the_path_keeps_the_saved_bytes_where_the_error_says() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    let racer_aside = directory.path().join("racer.aside");
    let binding = load(&document);

    let result = save_hooked(&document, "mine\n", &binding, &mut |step| {
        match step {
            Step::Swap => {
                let racer = write(directory.path(), "racer.new", "theirs\n");
                rename(&racer, &document);
            }
            Step::Undoing => {
                let stage = directory.path().join(
                    own_entries(directory.path())
                        .into_iter()
                        .next()
                        .expect("the staging directory"),
                );
                let doc = stage.join("doc");
                rename(&doc, &racer_aside);
                rename(&document, &doc);
            }
            _ => {}
        }
        Ok(())
    });

    match result {
        Err(SaveError::FileChangedOnDiskKeptAside { path, kept_at }) => {
            assert_eq!(path, document);
            assert_eq!(read(&kept_at), "mine\n");
        }
        other => panic!("expected FileChangedOnDiskKeptAside, got {other:?}"),
    }
    assert_eq!(read(&racer_aside), "theirs\n");
}

// MARK: - Seams for protections a save alone cannot reach

/// K7 step 2: the folder is opened with `O_NOFOLLOW_ANY` after resolution, so a link put at the
/// folder, or at a folder above it, in between fails the open instead of being followed. Only an
/// `Unknown` binding shows this alone: a bound save is also refused by the folder's identity.
#[test]
fn k7_2_a_link_put_in_the_resolved_path_before_the_folder_is_opened_is_not_followed() {
    for at_ancestor in [false, true] {
        let directory = temp();
        let above = directory.path().join("A");
        let folder = above.join("D");
        let victim_above = directory.path().join("V");
        let victim_folder = victim_above.join("D");
        fs::create_dir_all(&folder).expect("mkdir");
        fs::create_dir_all(&victim_folder).expect("mkdir");
        let document = write(&folder, "doc.txt", "opened\n");
        let victim = write(&victim_folder, "doc.txt", "victim\n");
        let (swapped, target) = if at_ancestor {
            (&above, &victim_above)
        } else {
            (&folder, &victim_folder)
        };
        let aside = swapped.with_extension("aside");
        let mut linked = false;

        let result = save_hooked(&document, "mine\n", &FileBinding::Unknown, &mut |step| {
            if step == Step::FolderResolved && !linked {
                linked = true;
                rename(swapped, &aside);
                symlink(target, swapped).expect("ln -s");
            }
            Ok(())
        });

        assert_eq!(
            result,
            Err(changed(&document)),
            "at ancestor: {at_ancestor}"
        );
        assert!(linked);
        assert_eq!(read(&victim), "victim\n");
        assert!(own_entries(&victim_folder).is_empty());
        let moved = if at_ancestor {
            aside.join("D/doc.txt")
        } else {
            aside.join("doc.txt")
        };
        assert_eq!(read(&moved), "opened\n");
    }
}

/// K7 step 3: the opened staging directory must be this user's. A test cannot give a directory
/// away, so the owner the check expects is injected; the real owner then differs from it, as it
/// would for a directory another user put at the staging name.
#[test]
fn k7_3_a_staging_directory_owned_by_someone_else_is_refused() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    // SAFETY: `geteuid` has no preconditions.
    let someone_else = if unsafe { libc::geteuid() } == 0 {
        1
    } else {
        0
    };

    let result = write_atomically_with(
        &document,
        b"mine\n",
        &FileBinding::Unknown,
        &mut Seams {
            staging_owner: Some(someone_else),
            ..Seams::default()
        },
    );

    assert_eq!(read(&document), "opened\n");
    match result {
        Err(SaveError::WriteFailed { reason, .. }) => {
            assert_eq!(reason, "the staging directory was replaced");
        }
        other => panic!("expected WriteFailed, got {other:?}"),
    }
}

/// K7-3g: the staged file is fsynced before it is published. A failing `fsync` (an errno at
/// `Syncing` stands in for it) refuses the save, keeps the original and removes the staging
/// directory. Without the sync the save would report success.
#[test]
fn k7_3g_a_sync_that_fails_refuses_the_save_and_keeps_the_original() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "old\n");

    let result = save_hooked(&document, "new\n", &FileBinding::Unknown, &mut |step| {
        if step == Step::Syncing {
            Err(libc::EIO)
        } else {
            Ok(())
        }
    });

    assert_eq!(result, Err(write_failed(&document, libc::EIO)));
    assert_eq!(read(&document), "old\n");
    assert_eq!(entries(directory.path()), ["doc.txt"]);
}

/// The staged file is fsynced again once the original's group, mode, extended attributes and
/// flags are on it, before it is published; and once it is in place its folder is fsynced, before
/// the save reports success. Without both a crash after success could lose the metadata or the
/// new entry.
#[test]
fn a_save_syncs_the_staged_metadata_before_the_swap_and_the_folder_after_it() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "old\n");
    let binding = load(&document);
    let mut steps = Vec::new();

    save_hooked(&document, "new\n", &binding, &mut |step| {
        steps.push(step);
        Ok(())
    })
    .expect("the save succeeds");

    let at = |wanted: Step| steps.iter().position(|step| *step == wanted);
    let order = [
        Step::Syncing,
        Step::Staged,
        Step::MetadataSyncing,
        Step::Swap,
        Step::FolderSyncing,
        Step::Written,
    ]
    .map(|step| (step, at(step)));
    assert!(
        order.iter().all(|(_, position)| position.is_some())
            && order.windows(2).all(|pair| pair[0].1 < pair[1].1),
        "every sync happens, in this order: {order:?} in {steps:?}"
    );
    assert_eq!(read(&document), "new\n");
}

/// A failing `fsync` after the metadata is copied (an errno at `MetadataSyncing`) refuses the save
/// before anything is published.
#[test]
fn a_metadata_sync_that_fails_refuses_the_save_and_keeps_the_original() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "old\n");
    let binding = load(&document);

    let result = save_hooked(&document, "new\n", &binding, &mut |step| {
        if step == Step::MetadataSyncing {
            Err(libc::EIO)
        } else {
            Ok(())
        }
    });

    assert_eq!(result, Err(write_failed(&document, libc::EIO)));
    assert_eq!(read(&document), "old\n");
    assert_eq!(entries(directory.path()), ["doc.txt"]);
}

/// A failing `fsync` of the folder after the rename (an errno at `FolderSyncing`) never fails the
/// save, since an error means the old bytes are there: the new bytes are in place, through the
/// swap, the exclusive rename of a new file and the plain rename of a volume without the swap, and
/// `Saved::unsynced` names the error. A file system that cannot sync a directory (EINVAL) has
/// nothing more to do, and the save is synced.
#[test]
fn a_folder_sync_that_fails_after_publication_saves_and_says_it_is_unsynced() {
    for (case, swap) in [
        ("swap", None),
        ("new file", None),
        ("no swap", Some(libc::ENOTSUP)),
    ] {
        for (code, expected) in [(libc::EIO, true), (libc::EINVAL, false)] {
            let directory = temp();
            let document = directory.path().join("doc.txt");
            let binding = if case == "new file" {
                FileBinding::destination(&document).expect("the destination binds")
            } else {
                fs::write(&document, "old\n").expect("the fixture is written");
                load(&document)
            };

            let saved = save_reporting(&document, "new\n", &binding, &mut |step| match step {
                Step::Swap => swap.map_or(Ok(()), Err),
                Step::FolderSyncing => Err(code),
                _ => Ok(()),
            })
            .unwrap_or_else(|error| panic!("{case}: {error:?}"));

            assert_eq!(saved.unsynced, expected.then(|| strerror(code)), "{case}");
            let published = saved.binding;
            assert_eq!(
                read(&document),
                "new\n",
                "{case}: the new bytes are in place"
            );
            assert_eq!(
                entries(directory.path()),
                ["doc.txt"],
                "{case}: no leftovers"
            );
            assert!(
                save_hooked(&document, "newer\n", &published, &mut |_| Ok(())).is_ok(),
                "{case}: the binding returned is the next save's"
            );
        }
    }
}

/// A folder its file system cannot sync (EINVAL at `FolderSyncing`) still leaves the staging
/// directory's sync to do: the rename changed both, and one that cannot be synced says nothing
/// of the other. Its failure is `Saved::unsynced`, as the folder's would be.
#[test]
fn a_folder_that_cannot_be_synced_still_has_its_staging_directory_synced() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "old\n");
    let binding = load(&document);
    let mut steps = Vec::new();

    let result = save_hooked(&document, "new\n", &binding, &mut |step| {
        steps.push(step);
        if step == Step::FolderSyncing {
            Err(libc::EINVAL)
        } else {
            Ok(())
        }
    });

    assert!(result.is_ok(), "{result:?}");
    assert!(steps.contains(&Step::StagingSyncing), "{steps:?}");
    for first in [libc::EINVAL, 0] {
        let document = write(directory.path(), "doc.txt", "old\n");
        let binding = load(&document);
        let result = save_reporting(&document, "new\n", &binding, &mut |step| match step {
            Step::FolderSyncing if first != 0 => Err(first),
            Step::StagingSyncing => Err(libc::EIO),
            _ => Ok(()),
        });
        assert!(
            matches!(&result, Ok(saved) if saved.unsynced == Some(strerror(libc::EIO))),
            "{first}: {result:?}"
        );
        assert_eq!(read(&document), "new\n");
    }
}

// MARK: - ENC-SAVE-1 / ENC-EX-3: the atomic save (EncodingTests)

/// ENC-SAVE-1 step 4: the original's permission bits, group, extended attributes and, on macOS,
/// creation date stay; the modification time is the save's own (no `COPYFILE_STAT`). Linux cannot
/// set a creation date.
#[test]
fn enc_save_1_4_keeps_permissions_group_xattrs_and_creation_date() {
    let directory = temp();
    let document = write(directory.path(), "notes.txt", "old\n");
    chmod(&document, 0o640);
    let (name, value) = (c"user.tessera.test", b"keep me");
    set_xattr(&document, name, value).expect("setxattr");
    #[cfg(target_os = "macos")]
    {
        let mut list = libc::attrlist {
            bitmapcount: libc::ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: libc::ATTR_CMN_CRTIME,
            volattr: 0,
            dirattr: 0,
            fileattr: 0,
            forkattr: 0,
        };
        let mut created = libc::timespec {
            tv_sec: 1_000_000_000,
            tv_nsec: 0,
        };
        // SAFETY: `list` asks for the creation time alone, and `created` is its `timespec` buffer.
        let set = unsafe {
            libc::setattrlist(
                c(&document).as_ptr(),
                (&raw mut list).cast(),
                (&raw mut created).cast(),
                std::mem::size_of::<libc::timespec>(),
                0,
            )
        };
        assert_eq!(set, 0, "setattrlist");
    }
    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_100_000_000);
    fs::File::options()
        .write(true)
        .open(&document)
        .expect("open")
        .set_modified(modified)
        .expect("set the modification time");
    let group = another_group(directory.path());
    chgrp(&document, group);

    save(&document, "new\n", &FileBinding::Unknown).expect("save");

    assert_eq!(read(&document), "new\n");
    let info = fs::metadata(&document).expect("stat");
    assert_eq!(info.mode() & 0o777, 0o640);
    assert_eq!(info.gid(), group);
    #[cfg(target_os = "macos")]
    assert_eq!(
        info.created().expect("a creation date"),
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
    );
    assert!(info.modified().expect("a modification time") > modified);
    assert_eq!(get_xattr(&document, name).expect("getxattr"), value);
}

/// ENC-SAVE-1 step 1: saving through a symbolic link replaces its target; the link survives.
#[test]
fn enc_save_1_1_saving_through_a_symlink_keeps_the_link() {
    let directory = temp();
    let target = write(directory.path(), "target.txt", "old\n");
    let link = directory.path().join("link.txt");
    symlink(&target, &link).expect("ln -s");

    save(&link, "new\n", &FileBinding::Unknown).expect("save");

    assert_eq!(fs::read_link(&link).expect("readlink"), target);
    assert_eq!(read(&target), "new\n");
    assert_eq!(read(&link), "new\n");
}

/// ENC-SAVE-1 step 3 / K7 step 3: at the moment the bytes are durable, the save's entry is a
/// directory of this user's, 0700, holding the staged file, 0600, with the bytes.
#[test]
fn enc_save_1_3_the_staged_bytes_live_in_a_private_directory() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "old\n");
    let mut seen = Vec::new();

    save_hooked(&document, "bytes\n", &FileBinding::Unknown, &mut |step| {
        if step != Step::Staged {
            return Ok(());
        }
        for name in own_entries(directory.path()) {
            let stage = directory.path().join(name);
            let doc = stage.join("doc");
            let stage_info = fs::symlink_metadata(&stage).expect("lstat");
            // SAFETY: `getuid` has no preconditions.
            let mine = stage_info.uid() == unsafe { libc::getuid() };
            seen.push(format!(
                "{} {:o} {} {:o} {}",
                stage_info.is_dir(),
                stage_info.mode() & 0o7777,
                mine,
                mode_of(&doc),
                read(&doc)
            ));
        }
        Ok(())
    })
    .expect("save");

    assert_eq!(seen, ["true 700 true 600 bytes\n"]);
    assert_eq!(read(&document), "bytes\n");
}

/// K2: an iOS sandbox refusal is safe only when the descriptor proves the ACL is absent.
#[cfg(target_os = "macos")]
#[test]
fn k2_ios_staging_accepts_only_eperm_with_a_proven_absent_acl() {
    use std::os::fd::AsRawFd;

    let dir = temp();
    let path = write(dir.path(), "stage", "");
    let file = fs::File::open(&path).expect("open");
    let fd = file.as_raw_fd();
    let denied = |_, _| libc::EPERM;
    assert_eq!(sys::clear_ios_staging_acl(fd, &denied), Ok(()));
    assert_eq!(sys::clear_ios_staging_acl(-1, &denied), Err(libc::EPERM));
    assert_eq!(
        sys::clear_ios_staging_acl(fd, &|_, _| libc::EIO),
        Err(libc::EIO)
    );
    assert_eq!(sys::clear_acl(fd, &denied), Err(libc::EPERM));

    add_acl("everyone deny execute", &path);
    assert_eq!(sys::clear_ios_staging_acl(fd, &denied), Err(libc::EPERM));
    give_read(&path);
    assert_eq!(sys::clear_ios_staging_acl(fd, &denied), Err(libc::EPERM));
}

/// K2: a volume without ACLs (FAT, ExFAT: `acl_set_fd` answers ENOTSUP) inherits nothing.
/// An unverified refusal stops the save before a byte is written.
#[test]
fn k2_clearing_the_acl_is_skipped_only_where_acls_are_not_supported() {
    let fat = Path::new("/fat/doc.txt");
    assert_eq!(clear_inherited_acl(-1, fat, &|_, _| libc::ENOTSUP), Ok(()));
    let apfs = Path::new("/apfs/doc.txt");
    assert_eq!(
        clear_inherited_acl(-1, apfs, &|_, _| libc::EPERM),
        Err(write_failed(apfs, libc::EPERM))
    );
}

/// K2: a folder whose ACL hands a read entry to every new item gives it neither to the staging
/// directory nor to the staged file. The original has no ACL, so the staged file carries none.
#[test]
fn k2_the_staged_file_carries_no_inherited_acl() {
    let directory = temp();
    let original = write(directory.path(), "doc.txt", "old\n");
    give_inherited_read(directory.path());
    // The positive control: a file created here the ordinary way does inherit the entry.
    let probe = write(directory.path(), "probe.txt", "probe\n");
    assert_eq!(acl_entry_count(&probe), 1);
    assert_eq!(acl_entry_count(&original), 0);
    let mut counts = Vec::new();

    save_hooked(&original, "new\n", &FileBinding::Unknown, &mut |step| {
        if step == Step::Staged {
            for name in own_entries(directory.path()) {
                let stage = directory.path().join(name);
                counts.push(acl_entry_count(&stage));
                counts.push(acl_entry_count(&stage.join("doc")));
            }
        }
        Ok(())
    })
    .expect("save");

    assert_eq!(counts, [0, 0]);
    assert_eq!(read(&original), "new\n");
    assert_eq!(acl_entry_count(&original), 0);
}

/// K2: the staged file clears its own ACL too: an entry it carries when created (put there by the
/// hook, as nothing else can after the staging directory's clear) is gone before any byte.
#[test]
fn k2_the_staged_file_clears_its_own_acl() {
    let directory = temp();
    let original = write(directory.path(), "doc.txt", "old\n");
    let mut given = false;
    let mut counts = Vec::new();

    save_hooked(&original, "new\n", &FileBinding::Unknown, &mut |step| {
        let staged: Vec<PathBuf> = own_entries(directory.path())
            .iter()
            .map(|name| directory.path().join(name).join("doc"))
            .collect();
        match step {
            Step::StagedFileCreated => {
                for file in &staged {
                    give_read(file);
                    given = acl_entry_count(file) == 1;
                }
            }
            Step::Staged => counts.extend(staged.iter().map(|file| acl_entry_count(file))),
            _ => {}
        }
        Ok(())
    })
    .expect("save");

    assert!(given);
    assert_eq!(counts, [0]);
    assert_eq!(read(&original), "new\n");
    assert_eq!(acl_entry_count(&original), 0);
}

fn open_directory(path: &Path) -> Fd {
    Fd::open(&c(path), libc::O_RDONLY | libc::O_DIRECTORY).expect("the folder opens")
}

/// K7 step 3: `mkdirat` fails on a name already taken: a staging directory is never reused.
#[test]
fn k7_3_the_staging_directory_refuses_an_existing_name() {
    let directory = temp();
    let taken = write(directory.path(), ".tessera-probe", "first\n");
    let folder = open_directory(directory.path());

    let result = make_staging_directory(
        &folder,
        ".tessera-probe",
        &directory.path().join("doc.txt"),
        &mut Seams::default(),
    );

    assert_eq!(
        result.err(),
        Some(write_failed_because(
            &directory.path().join(".tessera-probe"),
            "the name is already taken"
        ))
    );
    assert_eq!(read(&taken), "first\n");
}

/// K7 step 3: a link planted at the staging name is refused by `mkdirat`, which never follows;
/// nothing appears in the linked folder.
#[test]
fn k7_3_a_symlink_planted_at_the_staging_name_is_refused() {
    let directory = temp();
    let victim = directory.path().join("victim");
    fs::create_dir(&victim).expect("mkdir");
    let planted = directory.path().join(".tessera-planted");
    symlink(&victim, &planted).expect("ln -s");
    let folder = open_directory(directory.path());

    let result = make_staging_directory(
        &folder,
        ".tessera-planted",
        &directory.path().join("doc.txt"),
        &mut Seams::default(),
    );

    assert!(result.is_err());
    assert!(entries(&victim).is_empty());
    assert_eq!(fs::read_link(&planted).expect("readlink"), victim);
}

/// ENC-SAVE-1 steps 5 and 6: the staged file is swapped in, or removed when the swap fails, and
/// the staging directory goes either way.
#[test]
fn enc_save_1_6_a_save_leaves_no_temporary_file_behind() {
    let directory = temp();
    let document = write(directory.path(), "document.txt", "original\n");

    save(&document, "saved\n", &FileBinding::Unknown).expect("save");
    assert_eq!(read(&document), "saved\n");
    assert_eq!(entries(directory.path()), ["document.txt"]);

    let result = save_hooked(
        &document,
        "replacement\n",
        &FileBinding::Unknown,
        &mut |step| {
            if step == Step::Swap {
                Err(libc::EIO)
            } else {
                Ok(())
            }
        },
    );
    assert!(result.is_err());
    assert_eq!(entries(directory.path()), ["document.txt"]);
    assert_eq!(read(&document), "saved\n");
}

/// ENC-SAVE-1 step 4: the hidden and no-dump flags stay on the saved file. Linux has no such flags.
#[cfg(target_os = "macos")]
#[test]
fn enc_save_1_4_keeps_the_hidden_and_no_dump_flags() {
    let directory = temp();
    let document = write(directory.path(), "notes.txt", "old\n");
    let flags = libc::UF_HIDDEN | libc::UF_NODUMP;
    // SAFETY: the path is NUL-terminated.
    assert_eq!(unsafe { libc::chflags(c(&document).as_ptr(), flags) }, 0);

    save(&document, "new\n", &FileBinding::Unknown).expect("save");

    let file = fs::File::open(&document).expect("open");
    use std::os::fd::AsRawFd;
    let info = sys::fstat(file.as_raw_fd()).expect("fstat");
    assert_eq!(info.st_flags & flags, flags);
    assert_eq!(read(&document), "new\n");
}

/// K7 step 9: a file whose permissions refuse this user's write is not saved over, though the
/// folder would let the swap replace it: nothing is staged and the bytes stay.
#[test]
fn k7_9_saving_over_a_read_only_file_is_refused() {
    assert_ne!(
        // SAFETY: `geteuid` takes no arguments, touches no memory and cannot fail.
        unsafe { libc::geteuid() },
        0,
        "root passes every permission check"
    );
    let directory = temp();
    let document = write(directory.path(), "readonly.txt", "locked\n");
    chmod(&document, 0o444);

    assert_eq!(
        save(&document, "new\n", &FileBinding::Unknown),
        Err(SaveError::NotWritable {
            path: document.clone()
        })
    );
    assert_eq!(read(&document), "locked\n");
    assert_eq!(entries(directory.path()), ["readonly.txt"]);
}

fn save_with_free_space(
    path: &Path,
    text: &str,
    free: FreeSpace,
) -> Result<FileBinding, SaveError> {
    write_atomically_with(
        path,
        text.as_bytes(),
        &FileBinding::Unknown,
        &mut Seams {
            free_space: Some(free),
            ..Seams::default()
        },
    )
    .map(|saved| saved.binding)
}

/// ENC-SAVE-1 step 2: the volume's free space below the bytes refuses the save (`Buffer.cpp:1540`).
#[test]
fn enc_save_1_2_refuses_when_the_volume_has_no_room() {
    let directory = temp();
    let document = write(directory.path(), "big.txt", "original\n");

    assert_eq!(
        save_with_free_space(&document, "123456789", FreeSpace::Reported(8)),
        Err(SaveError::NotEnoughRoom {
            path: document.clone(),
            needed: 9,
            available: 8
        })
    );
    assert_eq!(read(&document), "original\n");
}

/// ENC-SAVE-1 step 2: `Buffer.cpp:1547` only refuses when the query succeeded; an unknown answer
/// is not zero free bytes.
#[test]
fn enc_save_1_2_skips_the_check_when_the_volume_does_not_report_it() {
    let directory = temp();
    let document = write(directory.path(), "unknown.txt", "original\n");

    assert!(save_with_free_space(&document, "replacement\n", FreeSpace::Reported(0)).is_err());
    save_with_free_space(&document, "replacement\n", FreeSpace::Unknown).expect("save");

    assert_eq!(read(&document), "replacement\n");
}

/// ENC-SAVE-1 step 6: a folder that does not accept the staging directory fails with a typed error
/// and the original stays untouched.
#[test]
fn enc_save_1_6_fails_when_the_folder_refuses_a_temporary_file() {
    let directory = temp();
    let _writable = Writable(directory.path().to_path_buf());
    let document = write(directory.path(), "locked.txt", "original\n");
    chmod(directory.path(), 0o555);

    assert_eq!(
        save(&document, "replacement\n", &FileBinding::Unknown),
        Err(SaveError::DirectoryNotWritable {
            path: document.clone()
        })
    );
    assert_eq!(read(&document), "original\n");
}

/// ENC-SAVE-1 step 6: a new file in a read-only folder is the same typed error.
#[test]
fn enc_save_1_6_creating_a_new_file_in_a_read_only_folder_fails_with_a_typed_error() {
    let directory = temp();
    let _writable = Writable(directory.path().to_path_buf());
    chmod(directory.path(), 0o555);
    let document = directory.path().join("new-file.txt");

    assert_eq!(
        save(&document, "hello\n", &FileBinding::Unknown),
        Err(SaveError::DirectoryNotWritable {
            path: document.clone()
        })
    );
    assert!(!document.exists());
}

/// ENC-SAVE-1 step 6: the bytes are staged, then the swap fails: the original is untouched and the
/// staging directory removed.
#[test]
fn enc_save_1_6_a_failed_swap_keeps_the_original() {
    let directory = temp();
    let document = write(directory.path(), "target.txt", "original\n");
    let binding = load(&document);

    let result = save_hooked(&document, "edited\n", &binding, &mut |step| {
        if step == Step::Swap {
            Err(libc::EIO)
        } else {
            Ok(())
        }
    });

    assert_eq!(result, Err(write_failed(&document, libc::EIO)));
    assert_eq!(read(&document), "original\n");
    assert_eq!(entries(directory.path()), ["target.txt"]);
}

/// ENC-SAVE-1: the swap would trade a directory for the file: refused before writing.
#[test]
fn enc_save_1_saving_over_a_directory_is_refused() {
    let directory = temp();
    let target = directory.path().join("a-directory");
    fs::create_dir(&target).expect("mkdir");

    assert_eq!(
        save(&target, "x", &FileBinding::Unknown),
        Err(SaveError::NotWritable {
            path: target.clone()
        })
    );
    assert!(target.is_dir());
}

/// ENC-SAVE-1 step 5: a new file gets `0666 & !umask`, the mode a plain create gives (read from a
/// probe file, not `umask()`, which would race the other tests' threads).
#[test]
fn enc_save_1_5_a_new_file_gets_the_mode_a_plain_open_would_give() {
    let directory = temp();
    let document = directory.path().join("created.txt");
    let probe = directory.path().join("probe.txt");
    fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o666)
        .open(&probe)
        .expect("probe");

    save(&document, "hello\n", &FileBinding::Unknown).expect("save");

    assert_eq!(mode_of(&document), mode_of(&probe));
}

/// ENC-SAVE-1 step 6: a read-only file in a read-only folder fails and keeps the original.
#[test]
fn enc_save_1_6_a_failed_save_keeps_the_original() {
    assert_ne!(
        // SAFETY: `geteuid` takes no arguments, touches no memory and cannot fail.
        unsafe { libc::geteuid() },
        0,
        "root passes every permission check"
    );
    let directory = temp();
    let _writable = Writable(directory.path().to_path_buf());
    let document = write(directory.path(), "document.txt", "original\n");
    let binding = load(&document);
    chmod(directory.path(), 0o555);
    chmod(&document, 0o444);

    assert!(save(&document, "edited\n", &binding).is_err());
    assert_eq!(read(&document), "original\n");
}

/// ENC-SAVE-1 step 2: a 0 important-usage value means "no answer" (NFS, autofs); neither value
/// known means no check at all.
#[test]
fn enc_save_1_2_the_free_space_answer_prefers_a_positive_important_usage_value() {
    assert_eq!(free_space(Some(0), Some(500)), FreeSpace::Reported(500));
    assert_eq!(free_space(Some(100), Some(500)), FreeSpace::Reported(100));
    assert_eq!(free_space(None, Some(500)), FreeSpace::Reported(500));
    assert_eq!(free_space(None, None), FreeSpace::Unknown);
    assert_eq!(free_space(Some(0), None), FreeSpace::Unknown);
}

// MARK: - New in the port

/// ENC-SAVE-1 step 2: the real volume query answers for a local folder (the Core Foundation
/// declarations are right), with a positive capacity. Linux has only the plain figure.
#[test]
fn enc_save_1_2_the_volume_reports_its_free_space() {
    let directory = temp();
    let folder = real_path(directory.path());
    let (important, plain) = sys::volume_capacity(&folder);
    if cfg!(target_os = "macos") {
        assert!(
            important.is_some_and(|value| value > 0),
            "important usage: {important:?}"
        );
    } else {
        assert_eq!(important, None);
    }
    assert!(plain.is_some_and(|value| value > 0), "plain: {plain:?}");
    match volume_free_space(&folder) {
        FreeSpace::Reported(available) => assert!(available > 0),
        FreeSpace::Unknown => panic!("a local volume reports its capacity"),
    }
}

/// The messages are the archived writer's (`DocumentIOError.errorDescription`).
#[test]
fn the_error_messages_are_the_archived_ones() {
    let path = PathBuf::from("/tmp/doc.txt");
    let cases = [
        (
            SaveError::NotReadable {
                path: path.clone(),
                reason: "it is not a regular file".to_owned(),
            },
            "“/tmp/doc.txt” could not be read: it is not a regular file",
        ),
        (
            SaveError::NotWritable { path: path.clone() },
            "“/tmp/doc.txt”\nThe file is read-only and cannot be saved.\nPlease remove read-only then save your file.",
        ),
        (
            SaveError::NotEnoughRoom {
                path: path.clone(),
                needed: 9,
                available: 8,
            },
            "“/tmp/doc.txt” cannot be saved: 9 bytes are needed and 8 are free.",
        ),
        (
            SaveError::DirectoryNotWritable { path: path.clone() },
            "“/tmp/doc.txt” cannot be saved: its folder does not allow a temporary file.",
        ),
        (
            write_failed(&path, libc::EIO),
            "“/tmp/doc.txt” could not be written: Input/output error",
        ),
        (
            changed(&path),
            "“/tmp/doc.txt” was replaced on disk after it was opened. It was not saved.",
        ),
        (
            SaveError::FileChangedOnDiskKeptAside {
                path: path.clone(),
                kept_at: PathBuf::from("/tmp/.tessera-X/doc"),
            },
            "“/tmp/doc.txt” changed on disk while it was being saved. The file found at its place \
             is kept at “/tmp/.tessera-X/doc”. Check “/tmp/doc.txt” before saving again.",
        ),
    ];
    for (error, message) in cases {
        assert_eq!(error.to_string(), message);
    }
}

/// K1: `read_bound` refuses what is not a regular file, and the binding names the file read.
#[test]
fn k1_read_bound_binds_the_file_it_read() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "opened\n");
    chmod(&document, 0o640);
    let (bytes, binding) = read_bound(&document).expect("load");
    assert_eq!(bytes, b"opened\n");
    let info = fs::metadata(&document).expect("stat");
    let folder = fs::metadata(directory.path()).expect("stat");
    assert_eq!(
        binding,
        FileBinding::File {
            folder: NodeIdentity::of_metadata(&folder),
            file: NodeIdentity::of_metadata(&info),
            name: OsString::from("doc.txt"),
            permissions: FilePermissions {
                mode: 0o640,
                uid: info.uid(),
                gid: info.gid() as gid_t,
            },
            revision: FileRevision {
                seconds: info.mtime(),
                nanoseconds: info.mtime_nsec(),
            },
        }
    );
    assert_eq!(
        read_bound(directory.path()).err(),
        Some(SaveError::NotReadable {
            path: directory.path().to_path_buf(),
            reason: "it is not a regular file".to_owned()
        })
    );
}

/// VIEW-EXT-1 / K9: a deletion keeps the folder and the permissions the file last had; an absent
/// binding stays as it is.
#[test]
fn after_deletion_keeps_the_folder_and_the_last_permissions() {
    let permissions = FilePermissions {
        mode: 0o644,
        uid: 501,
        gid: 20,
    };
    let folder = NodeIdentity { dev: 1, ino: 2 };
    let binding = FileBinding::File {
        folder,
        file: NodeIdentity { dev: 1, ino: 3 },
        name: OsString::from("doc.txt"),
        permissions: permissions.clone(),
        revision: FileRevision {
            seconds: 1,
            nanoseconds: 2,
        },
    };
    let deleted = binding.after_deletion();
    assert_eq!(
        deleted,
        FileBinding::Absent {
            folder: Some(folder),
            previous: Some(permissions)
        }
    );
    assert_eq!(deleted.after_deletion(), deleted);
    assert_eq!(
        FileBinding::Unknown.after_deletion(),
        FileBinding::Absent {
            folder: None,
            previous: None
        }
    );
}

/// `FileId` (Codex m1h): a hard link and another spelling are one file, a gone file's name in
/// another case is the same place where the volume ignores case, and a folder holds what is in
/// it under any spelling.
#[test]
fn file_ids_compare_files_not_spellings() {
    use crate::FileId;
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path();
    let file = dir.join("P.txt");
    std::fs::write(&file, b"p").expect("write");
    let other = dir.join("other.txt");
    std::fs::write(&other, b"o").expect("write");
    let link = dir.join("H.txt");
    std::fs::hard_link(&file, &link).expect("hard link");
    let id = |path: &std::path::Path| FileId::of(path).expect("an id");
    assert!(id(&file).is(&id(&link)), "a hard link is the same file");
    assert!(!id(&file).is(&id(&other)), "two files are two");
    let sub = dir.join("Sub");
    std::fs::create_dir(&sub).expect("folder");
    let inside = sub.join("inside.txt");
    std::fs::write(&inside, b"i").expect("write");
    assert!(id(dir).holds(&id(&inside)));
    assert!(!id(&sub).holds(&id(&file)));
    std::fs::remove_file(&inside).expect("remove");
    assert!(
        id(&sub).holds(&id(&inside)),
        "a gone file is still in its folder"
    );
    let ignores_case = std::fs::metadata(dir.join("p.TXT")).is_ok();
    if ignores_case {
        assert!(
            id(&dir.join("sub")).holds(&id(&inside)),
            "another case of the folder"
        );
        let gone = sub.join("Gone.txt");
        assert!(
            id(&gone).is(&id(&sub.join("gone.txt"))),
            "a gone name in another case"
        );
    } else {
        assert!(!id(&sub.join("Gone.txt")).is(&id(&sub.join("gone.txt"))));
    }
    // Unicode normalization (05-encodings.md, ENC-SAVEAS-1): an existing file's NFD name reaches
    // its NFC file where the volume ignores normalization (APFS). A deleted file keeps that
    // identity through NFC comparison too (m1i), only there: Linux's volumes keep both names.
    let (nfc, nfd) = (sub.join("caf\u{e9}.txt"), sub.join("cafe\u{301}.txt"));
    std::fs::write(&nfc, b"c").expect("write");
    if std::fs::metadata(&nfd).is_ok() {
        assert!(id(&nfc).is(&id(&nfd)), "one file under both normalizations");
    }
    std::fs::remove_file(&nfc).expect("remove");
    assert_eq!(
        id(&nfc).is(&id(&nfd)),
        sys::NAMES_IGNORE_NORMALIZATION,
        "deleted names keep their NFC identity where the volume ignores normalization"
    );
}

#[test]
fn deleted_unicode_names_and_parents_keep_file_identity() {
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let parent = dir.join("Parent");
    std::fs::create_dir(&parent).expect("parent");
    let nfc = parent.join("café.txt");
    let nfd = parent.join("cafe\u{301}.txt");
    std::fs::write(&nfc, b"a").expect("seed");
    let insensitive = std::fs::metadata(parent.join("CAFÉ.TXT")).is_ok();
    std::fs::remove_file(&nfc).expect("delete");
    assert_eq!(
        FileId::of(&nfc)
            .expect("NFC")
            .is(&FileId::of(&nfd).expect("NFD")),
        sys::NAMES_IGNORE_NORMALIZATION
    );
    std::fs::remove_dir(&parent).expect("delete parent");
    let other = if insensitive {
        dir.join("parent/CAFÉ.TXT")
    } else {
        nfd
    };
    assert_eq!(
        FileId::of(&nfc)
            .expect("deleted parent")
            .is(&FileId::of(&other).expect("alias")),
        insensitive || sys::NAMES_IGNORE_NORMALIZATION
    );
}

#[test]
fn deleted_names_use_unicode_case_folding_on_case_insensitive_volumes() {
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let name = dir.join("Σ.txt");
    std::fs::write(&name, b"a").expect("seed");
    let insensitive = std::fs::metadata(dir.join("σ.TXT")).is_ok();
    std::fs::remove_file(&name).expect("delete");
    let same = FileId::of(&name)
        .expect("name")
        .is(&FileId::of(&dir.join("ς.txt")).expect("alias"));
    assert_eq!(
        same, insensitive,
        "final sigma shares its case-folded identity only on insensitive volumes"
    );
}

#[test]
fn case_folding_keeps_real_ancestor_identity() {
    let folder = tempfile::tempdir().expect("folder");
    let parent = folder.path().join("Straße");
    std::fs::create_dir(&parent).expect("parent");
    let file = parent.join("a.txt");
    std::fs::write(&file, b"a").expect("seed");
    assert!(
        FileId::of(&parent)
            .expect("parent")
            .holds(&FileId::of(&file).expect("file"))
    );
    std::fs::remove_file(&file).expect("delete");
    assert!(
        FileId::of(&parent)
            .expect("parent")
            .holds(&FileId::of(&file).expect("deleted file"))
    );
}

/// A bound read's id is the file the read read, even when the name moved on before it was taken:
/// renamed away, it is still that file by its inode; the new file at the name is not, but by place.
#[test]
fn bound_id_is_the_file_read() {
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let path = dir.join("a.txt");
    std::fs::write(&path, b"a").expect("seed");
    let (_, binding) = read_bound(&path).expect("read");
    let renamed = dir.join("renamed.txt");
    std::fs::rename(&path, &renamed).expect("rename");
    std::fs::write(&path, b"new").expect("a new file at the name");
    let read = FileId::bound(&path, &binding).expect("an id");
    assert!(
        read.is(&FileId::of(&renamed).expect("renamed")),
        "the file read, by inode"
    );
    std::fs::remove_file(&path).expect("delete the new file");
    std::fs::write(dir.join("other.txt"), b"o").expect("other");
    assert!(
        !read.is(&FileId::of(&dir.join("other.txt")).expect("other")),
        "another file is not it"
    );
}

/// Codex review of 2521491, P1 2: on a volume that ignores case, `FileId::is` takes P.txt for
/// p.txt by its folded place even after p.txt was renamed to P.txt and replaced. `same_file`
/// compares identity only: the replacement is another file, a hard link is the same one, and a
/// gone file is no file.
#[test]
fn same_file_is_identity_only() {
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().canonicalize().expect("canonical");
    let lower = dir.join("p.txt");
    std::fs::write(&lower, b"i").expect("seed");
    let (_, binding) = read_bound(&lower).expect("read");
    let read = FileId::bound(&lower, &binding).expect("an id");
    let link = dir.join("link.txt");
    std::fs::hard_link(&lower, &link).expect("hard link");
    assert!(
        read.same_file(&FileId::of(&link).expect("link")),
        "a hard link"
    );

    let upper = dir.join("P.txt");
    std::fs::rename(&lower, &upper).expect("case-only rename");
    let incoming = dir.join("incoming");
    std::fs::write(&incoming, b"j").expect("replacement");
    std::fs::rename(&incoming, &upper).expect("replace P.txt");
    let now = FileId::of(&upper).expect("P.txt");
    if std::fs::metadata(dir.join("P.TXT")).is_ok() {
        assert!(read.is(&now), "is() still matches the folded place");
    }
    assert!(!read.same_file(&now), "the replacement is another file");

    let gone = dir.join("gone.txt");
    let absent = FileId::of(&gone).expect("an absent name");
    assert!(
        !absent.same_file(&FileId::of(&gone).expect("again")),
        "no file"
    );
}

/// Codex on d99e3c9, P2: `dev_t` is a signed 32-bit number on macOS. `MetadataExt::dev` widens it
/// with its sign, `fstat`'s caller without; both must give one identity, or a volume whose device
/// number has the high bit set never matches its own folders.
#[cfg(target_os = "macos")]
#[test]
fn a_negative_dev_t_is_one_identity() {
    let raw: i32 = -2;
    let sign_extended = i64::from(raw) as u64;
    let zero_extended = u64::from(raw as u32);
    assert_ne!(sign_extended, zero_extended);
    assert_eq!(
        NodeIdentity::from_raw(sign_extended, 9),
        NodeIdentity::from_raw(zero_extended, 9)
    );
}

/// Linux's `dev_t` is 64 bits, and a major number above 4095 lives in its high half: two devices
/// that differ only there are two identities.
#[cfg(target_os = "linux")]
#[test]
fn a_device_number_is_kept_whole_on_linux() {
    let low = 5u64;
    let high = (1u64 << 32) | low;
    assert_ne!(
        NodeIdentity::from_raw(high, 9),
        NodeIdentity::from_raw(low, 9)
    );
}

// MARK: - Move to the Trash

/// A folder of documents and a folder standing in for the Trash, on one volume.
fn trash_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = temp();
    let docs = dir.path().join("docs");
    let trash = dir.path().join("Trash");
    fs::create_dir(&docs).expect("docs");
    fs::create_dir(&trash).expect("trash");
    (dir, docs, trash)
}

fn trash_hooked(
    path: &Path,
    binding: &FileBinding,
    trash: &Path,
    hook: &mut Hook<'_>,
) -> Result<PathBuf, SaveError> {
    trash_bound_with(
        path,
        binding,
        &mut Seams {
            step: Some(hook),
            trash: Some(trash.to_path_buf()),
            ..Seams::default()
        },
    )
    .map(|trashed| trashed.at)
}

fn trash_record(path: &Path, trash: &Path) -> Trashed {
    trash_bound_with(
        path,
        &load(path),
        &mut Seams {
            trash: Some(trash.to_path_buf()),
            ..Seams::default()
        },
    )
    .expect("trashed")
}

fn trash(path: &Path, binding: &FileBinding, trash: &Path) -> Result<PathBuf, SaveError> {
    trash_hooked(path, binding, trash, &mut |_| Ok(()))
}

/// The bound file goes to the Trash under its name, then as Finder names a second one; nothing
/// is left beside it.
#[test]
fn a_move_to_the_trash_takes_the_bound_file_and_leaves_nothing() {
    let (_dir, docs, bin) = trash_fixture();
    let path = write(&docs, "a.txt", "a");
    let at = trash(&path, &load(&path), &bin).expect("trashed");
    assert_eq!(at, bin.canonicalize().expect("real").join("a.txt"));
    assert_eq!(read(&at), "a");
    assert_eq!(entries(&docs), Vec::<String>::new());
    write(&docs, "a.txt", "second");
    trash(&path, &load(&path), &bin).expect("trashed");
    assert_eq!(entries(&bin), ["a 2.txt", "a.txt"]);
    assert_eq!(read(&bin.join("a 2.txt")), "second");
}

/// A file put at the name since the read is never moved, and the file read stays where it went.
#[test]
fn a_move_to_the_trash_refuses_a_replaced_file() {
    let (_dir, docs, bin) = trash_fixture();
    let path = write(&docs, "a.txt", "a");
    let binding = load(&path);
    rename(&path, &docs.join("moved.txt"));
    write(&docs, "a.txt", "theirs");
    assert_eq!(trash(&path, &binding, &bin), Err(changed(&path)));
    assert_eq!(read(&path), "theirs");
    assert_eq!(entries(&docs), ["a.txt", "moved.txt"]);
    assert_eq!(entries(&bin), Vec::<String>::new());
}

/// Codex on 97c9b96, P3: a name at `NAME_MAX` (255 bytes) still goes to the Trash beside one of
/// the same name: its stem is cut, never inside a UTF-8 character, so the suffix fits.
#[test]
fn a_name_at_name_max_gets_a_suffix_that_fits() {
    let (_dir, docs, bin) = trash_fixture();
    let name = format!("{}a.txt", "é".repeat(125));
    assert_eq!(name.len(), 255);
    write(&bin, &name, "older");
    let path = write(&docs, &name, "a");
    let at = trash(&path, &load(&path), &bin).expect("trashed");
    let unique = at
        .file_name()
        .and_then(|name| name.to_str())
        .expect("UTF-8");
    assert_eq!(unique, format!("{} 2.txt", "é".repeat(124)));
    assert!(unique.len() <= 255);
    assert_eq!(read(&at), "a");
    assert_eq!(read(&bin.join(&name)), "older");
}

/// Codex on d82a7e1, P1: another program swaps the entry just before the move, or swaps the one
/// that arrived in the Trash before it is checked. The swapped-in file never stays in the Trash,
/// and the file read is at its name or in the Trash.
#[test]
fn a_file_swapped_in_around_the_move_never_stays_in_the_trash() {
    let (_dir, docs, bin) = trash_fixture();
    let path = write(&docs, "a.txt", "a");
    let binding = load(&path);
    let refused = trash_hooked(&path, &binding, &bin, &mut |step| {
        if step == Step::TrashMove {
            rename(&path, &docs.join("moved.txt"));
            write(&docs, "a.txt", "theirs");
        }
        Ok(())
    });
    assert_eq!(refused, Err(changed(&path)));
    assert_eq!(read(&path), "theirs", "put back");
    assert_eq!(read(&docs.join("moved.txt")), "a");
    assert_eq!(entries(&bin), Vec::<String>::new());

    let (_dir, docs, bin) = trash_fixture();
    let path = write(&docs, "a.txt", "a");
    let binding = load(&path);
    let refused = trash_hooked(&path, &binding, &bin, &mut |step| {
        if step == Step::Trashed {
            rename(&bin.join("a.txt"), &bin.join("kept.txt"));
            write(&bin, "a.txt", "theirs");
        }
        Ok(())
    });
    assert_eq!(refused, Err(changed(&path)));
    assert_eq!(read(&path), "theirs", "the swapped-in file left the Trash");
    assert_eq!(entries(&bin), ["kept.txt"]);
    assert_eq!(
        read(&bin.join("kept.txt")),
        "a",
        "the file read is in the Trash"
    );
}

/// Codex on d82a7e1, P1: another program renames the document's folder, or a folder above it,
/// and plants a decoy at the old path, before the move or before its check. The move goes
/// through descriptors, so the file read reaches the Trash and the decoy stays.
#[test]
fn a_folder_renamed_around_the_move_redirects_nothing() {
    for step in [Step::TrashMove, Step::Trashed] {
        for depth in [0, 1] {
            let (_dir, docs, bin) = trash_fixture();
            let parent = docs.join("x").join("y");
            fs::create_dir_all(&parent).expect("folders");
            let path = write(&parent, "a.txt", "a");
            let binding = load(&path);
            let renamed = parent
                .ancestors()
                .nth(depth)
                .expect("a folder")
                .to_path_buf();
            let at = trash_hooked(&path, &binding, &bin, &mut |at| {
                if at == step {
                    rename(&renamed, &renamed.with_file_name("elsewhere"));
                    fs::create_dir_all(&parent).expect("a decoy folder");
                    write(&parent, "a.txt", "decoy");
                }
                Ok(())
            })
            .expect("trashed");
            assert_eq!(read(&at), "a", "{step:?} at depth {depth}");
            assert_eq!(read(&path), "decoy");
            assert_eq!(entries(&bin), ["a.txt"]);
        }
    }
}

/// Codex on 97c9b96, P2: a link at the Trash's name is refused, never followed, so nothing lands
/// in the folder it leads to and the file stays at its name.
#[test]
fn a_link_at_the_trash_name_is_refused() {
    let (dir, docs, _bin) = trash_fixture();
    let elsewhere = dir.path().join("elsewhere");
    fs::create_dir(&elsewhere).expect("a folder");
    let link = dir.path().join("LinkedTrash");
    symlink(&elsewhere, &link).expect("link");
    let path = write(&docs, "a.txt", "a");
    assert_eq!(
        trash(&path, &load(&path), &link),
        Err(SaveError::WriteFailed {
            path: path.clone(),
            reason: NO_TRASH.to_owned()
        })
    );
    assert_eq!(read(&path), "a");
    assert_eq!(entries(&elsewhere), Vec::<String>::new());
}

/// A crash right after the move leaves the file in the Trash and no private folder anywhere.
#[test]
fn a_crash_after_the_move_leaves_the_file_in_the_trash() {
    let (_dir, docs, bin) = trash_fixture();
    let path = write(&docs, "a.txt", "a");
    let binding = load(&path);
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        trash_hooked(&path, &binding, &bin, &mut |step| {
            assert_ne!(step, Step::Trashed, "the app dies here");
            Ok(())
        })
    }));
    assert!(crashed.is_err());
    assert_eq!(entries(&docs), Vec::<String>::new());
    assert_eq!(entries(&bin), ["a.txt"]);
    assert_eq!(read(&bin.join("a.txt")), "a");
}

/// Codex on 97c9b96, P1: a volume without `RENAME_EXCL` (ENOTSUP) refuses the move with a clear
/// message: a plain rename could replace an entry made at the Trash name after a check. The file
/// stays at its name and nothing in the Trash changes.
#[test]
fn a_volume_without_exclusive_rename_refuses_the_trash() {
    let (_dir, docs, bin) = trash_fixture();
    write(&bin, "a.txt", "older");
    let path = write(&docs, "a.txt", "a");
    let refused = trash_hooked(&path, &load(&path), &bin, &mut |step| {
        if step == Step::TrashMove {
            return Err(libc::ENOTSUP);
        }
        Ok(())
    });
    assert_eq!(
        refused,
        Err(SaveError::WriteFailed {
            path: path.clone(),
            reason: NO_EXCLUSIVE_RENAME.to_owned()
        })
    );
    assert_eq!(read(&path), "a");
    assert_eq!(entries(&bin), ["a.txt"]);
    assert_eq!(read(&bin.join("a.txt")), "older");
}

/// When the name is taken by the time a swapped-in file goes back, it stays in the Trash and the
/// error says where.
#[test]
fn a_swapped_in_file_that_cannot_go_back_is_named() {
    let (_dir, docs, bin) = trash_fixture();
    let path = write(&docs, "a.txt", "a");
    let binding = load(&path);
    let refused = trash_hooked(&path, &binding, &bin, &mut |step| {
        if step == Step::Trashed {
            rename(&bin.join("a.txt"), &bin.join("kept.txt"));
            write(&bin, "a.txt", "theirs");
            write(&docs, "a.txt", "newer");
        }
        Ok(())
    });
    assert_eq!(
        refused,
        Err(SaveError::NotPutBack {
            path: path.clone(),
            kept_at: bin.canonicalize().expect("real").join("a.txt"),
            reason: "it was found replaced".into()
        })
    );
    assert_eq!(read(&path), "newer", "never overwritten");
}

/// A document opened through a link: the link is what goes, and only while it leads to the bound
/// file. Its target stays.
#[test]
fn a_move_to_the_trash_takes_a_link_to_the_bound_file_not_its_target() {
    let (_dir, docs, bin) = trash_fixture();
    let target = write(&docs, "real.txt", "a");
    let link = docs.join("link.txt");
    symlink(&target, &link).expect("link");
    let binding = load(&link);
    let at = trash(&link, &binding, &bin).expect("trashed");
    assert!(
        fs::symlink_metadata(&at)
            .expect("in the Trash")
            .is_symlink()
    );
    assert_eq!(entries(&docs), ["real.txt"]);
    assert_eq!(read(&target), "a");

    symlink(docs.join("other.txt"), &link).expect("a link elsewhere");
    write(&docs, "other.txt", "o");
    assert_eq!(trash(&link, &binding, &bin), Err(changed(&link)));
    assert!(fs::symlink_metadata(&link).is_ok(), "the link stays");
}

/// Codex on d82a7e1, P2: a relative link to a file in its own folder is trashed; nothing is
/// resolved from the Trash.
#[test]
fn a_move_to_the_trash_takes_a_relative_link_in_the_same_folder() {
    let (_dir, docs, bin) = trash_fixture();
    let target = write(&docs, "real.txt", "a");
    let link = docs.join("link.txt");
    symlink("real.txt", &link).expect("link");
    let at = trash(&link, &load(&link), &bin).expect("trashed");
    assert_eq!(fs::read_link(&at).expect("a link"), Path::new("real.txt"));
    assert_eq!(entries(&docs), ["real.txt"]);
    assert_eq!(read(&target), "a");
}

/// What was trashed goes back to a free name, and never over a taken one.
#[test]
fn a_trashed_entry_goes_back_only_to_a_free_name() {
    let (_dir, docs, bin) = trash_fixture();
    let path = write(&docs, "a.txt", "a");
    let trashed = trash_record(&path, &bin);
    write(&docs, "a.txt", "newer");
    assert_eq!(restore_trashed(&trashed, &path), Err(libc::EEXIST));
    assert_eq!(read(&path), "newer");
    fs::remove_file(&path).expect("freed");
    restore_trashed(&trashed, &path).expect("put back");
    assert_eq!(read(&path), "a");
    assert_eq!(entries(&bin), Vec::<String>::new());
}

/// Codex on 97c9b96, P2: an old Trash record never restores a newer entry at its Trash name, nor
/// into a folder put where the one it left was.
#[test]
fn a_restore_checks_the_entry_and_the_folder_it_left() {
    let (_dir, docs, bin) = trash_fixture();
    let path = write(&docs, "a.txt", "a");
    let trashed = trash_record(&path, &bin);
    rename(&trashed.at, &bin.join("emptied.txt"));
    write(&bin, "a.txt", "newer");
    assert_eq!(restore_trashed(&trashed, &path), Err(libc::ESTALE));
    assert!(!path.exists());
    assert_eq!(read(&bin.join("a.txt")), "newer");

    let (dir, docs, bin) = trash_fixture();
    let path = write(&docs, "a.txt", "a");
    let trashed = trash_record(&path, &bin);
    rename(&docs, &dir.path().join("docs-old"));
    fs::create_dir(&docs).expect("a new folder at the name");
    assert_eq!(restore_trashed(&trashed, &path), Err(libc::ESTALE));
    assert_eq!(entries(&docs), Vec::<String>::new());
    assert_eq!(read(&trashed.at), "a");
}

// MARK: - The folders a move changed are synced (residual 8)

/// A rename is durable only once the folders it changed are synced. A sync failure comes after
/// the move, so the rename succeeds and says it is unsynced, as a save does.
#[test]
fn rename_bound_reports_a_folder_sync_failure_after_the_move() {
    let folder = temp();
    let path = write(folder.path(), "a.txt", "alpha\n");
    let binding = load(&path);
    fs::create_dir(folder.path().join("sub")).expect("mkdir");
    let to = folder.path().join("sub/b.txt");
    let chosen = target(&to);
    crate::fault::fail_next(crate::fault::Point::FolderSync, libc::EIO);
    let moved = rename_bound(&path, &binding, &chosen).expect("renamed");
    assert!(!path.exists());
    assert_eq!(read(&to), "alpha\n");
    assert_eq!(moved.unsynced, Some(strerror(libc::EIO)));
    assert_eq!(moved.binding, load(&to));
}

/// A move to the Trash syncs the Trash and the folder the entry left, each one tried: a failure
/// at the second is reported too, and EINVAL (a file system that cannot sync a folder) is not a
/// failure.
#[test]
fn a_move_to_the_trash_syncs_both_folders() {
    let (_dir, docs, bin) = trash_fixture();
    let trash_with = |path: &Path, fail: c_int| {
        let mut syncs = 0;
        let mut hook = |step| {
            if step == Step::FolderSyncing {
                syncs += 1;
                if fail == libc::EINVAL || syncs == 2 {
                    return Err(fail);
                }
            }
            Ok(())
        };
        let trashed = trash_bound_with(
            path,
            &load(path),
            &mut Seams {
                step: Some(&mut hook),
                trash: Some(bin.clone()),
                ..Seams::default()
            },
        )
        .expect("trashed");
        (trashed, syncs)
    };
    let path = write(&docs, "a.txt", "a");
    let (trashed, syncs) = trash_with(&path, libc::EIO);
    assert_eq!(syncs, 2, "both folders are synced");
    assert_eq!(trashed.unsynced, Some(strerror(libc::EIO)));
    assert!(!path.exists());
    assert_eq!(read(&trashed.at), "a");

    let path = write(&docs, "b.txt", "b");
    let (trashed, syncs) = trash_with(&path, libc::EINVAL);
    assert_eq!(syncs, 2);
    assert_eq!(trashed.unsynced, None);
}

/// A create-only write never replaces: an entry at the name is refused, and so is a volume
/// without an exclusive rename, whose fallback would rename over an entry made after the check.
#[test]
fn a_folder_creates_only_where_nothing_is() {
    let directory = temp();
    let folder = Folder::open(directory.path()).expect("the root opens");
    let made = folder.path().join("new.txt");
    let other = folder.path().join("other.txt");

    let binding = folder
        .create(OsStr::new("new.txt"), b"one")
        .expect("created");
    assert_eq!(read(&made), "one");
    assert!(folder.create(OsStr::new("new.txt"), b"two").is_err());
    assert_eq!(read(&made), "one", "an entry at the name stays");
    folder
        .write(OsStr::new("new.txt"), b"three", &binding.binding)
        .expect("the binding returned is the next write's");

    crate::fault::fail_next(crate::fault::Point::Publish, libc::ENOTSUP);
    assert_eq!(
        folder.create(OsStr::new("other.txt"), b"x"),
        Err(write_failed_because(&other, NO_EXCLUSIVE_CREATE))
    );
    assert!(!other.exists());
    assert_eq!(entries(folder.path()), ["new.txt"], "no leftovers");
}

/// A `Folder` reads by name from its descriptor and refuses a link at the file's name; a folder
/// reached through a link is read but never written; a write is refused once the folder has left
/// the place it was opened at, even when a link puts it back on the old path.
#[test]
fn a_folder_reads_and_writes_only_where_it_was_opened() {
    let directory = temp();
    let root = directory.path().canonicalize().expect("canonical");
    let outside = temp();
    let outside_root = outside.path().canonicalize().expect("canonical");
    fs::create_dir(root.join("sub")).expect("mkdir");
    write(&root.join("sub"), "doc.txt", "mine\n");
    let target = write(&outside_root, "doc.txt", "theirs\n");
    symlink(&target, root.join("file-link.txt")).expect("ln -s");
    symlink(&outside_root, root.join("folder-link")).expect("ln -s");

    let top = Folder::open(directory.path()).expect("the root opens");
    assert_eq!(
        top.path(),
        root,
        "the path the root was opened at, links resolved once"
    );
    let mut entries = top.entries().expect("entries");
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<_> = entries
        .iter()
        .map(|entry| (entry.name.clone(), entry.folder.is_some(), entry.link))
        .collect();
    assert_eq!(
        names,
        [
            ("file-link.txt".into(), false, true),
            ("folder-link".into(), true, true),
            ("sub".into(), true, false),
        ]
    );
    assert_eq!(
        top.read(OsStr::new("file-link.txt")),
        Err(SaveError::ThroughLink {
            path: root.join("file-link.txt")
        })
    );
    let (bytes, followed) = top
        .read_followed(OsStr::new("file-link.txt"))
        .expect("a search reads the link's target");
    assert_eq!(bytes, b"theirs\n");
    assert_eq!(
        top.write(OsStr::new("file-link.txt"), b"new\n", &followed),
        Err(changed(&root.join("file-link.txt"))),
        "the target's binding names another folder"
    );
    let linked = top
        .sub_folder(OsStr::new("folder-link"))
        .expect("a linked folder opens");
    assert!(linked.linked());
    let (bytes, binding) = linked
        .read(OsStr::new("doc.txt"))
        .expect("read behind the link");
    assert_eq!(bytes, b"theirs\n");
    assert_eq!(
        linked.write(OsStr::new("doc.txt"), b"new\n", &binding),
        Err(SaveError::ThroughLink {
            path: root.join("folder-link/doc.txt")
        })
    );
    assert_eq!(read(&target), "theirs\n");

    let sub = top.sub_folder(OsStr::new("sub")).expect("sub opens");
    assert!(!sub.linked());
    let (bytes, binding) = sub.read(OsStr::new("doc.txt")).expect("a plain file reads");
    assert_eq!(bytes, b"mine\n");
    // Moved out of the root, a link left at its old name: same folder, same file, refused.
    fs::rename(root.join("sub"), outside_root.join("sub")).expect("mv");
    symlink(outside_root.join("sub"), root.join("sub")).expect("ln -s");
    assert_eq!(
        sub.write(OsStr::new("doc.txt"), b"new\n", &binding),
        Err(SaveError::FileChangedOnDisk {
            path: root.join("sub/doc.txt")
        })
    );
    assert_eq!(read(&outside_root.join("sub/doc.txt")), "mine\n");
    // Back in place, the bound write goes through the descriptor.
    fs::remove_file(root.join("sub")).expect("rm");
    fs::rename(outside_root.join("sub"), root.join("sub")).expect("mv");
    sub.write(OsStr::new("doc.txt"), b"new\n", &binding)
        .expect("written in place");
    assert_eq!(read(&root.join("sub/doc.txt")), "new\n");
}

/// A capped read takes a file at the cap whole and refuses one past it, naming the cap
/// (02-formats/project.md, PRJ-FMT-7).
#[test]
fn read_bound_at_most_refuses_a_file_past_its_cap() {
    let directory = temp();
    let document = write(directory.path(), "doc.workspace", "12345");
    let (bytes, _) = read_bound_at_most(&document, 5).expect("at the cap");
    assert_eq!(bytes, b"12345");
    assert_eq!(
        read_bound_at_most(&document, 4).err(),
        Some(SaveError::NotReadable {
            path: document.clone(),
            reason: "it is larger than 4 bytes".to_owned()
        })
    );
}

/// EDIT-RO-2: the owner write bit flips on the bound file only, the other bits kept; a save is
/// refused while it is clear, as Notepad++'s save of a read-only file is.
#[test]
fn owner_write_toggles_on_the_bound_file_only() {
    let folder = temp();
    let path = write(folder.path(), "doc.txt", "a\n");
    chmod(&path, 0o640);
    let binding = load(&path);
    assert_eq!(toggle_owner_write_bound(&path, &binding), Ok(true));
    assert_eq!(mode_of(&path), 0o440);
    assert!(matches!(
        save(&path, "b\n", &binding),
        Err(SaveError::NotWritable { .. })
    ));
    assert_eq!(toggle_owner_write_bound(&path, &binding), Ok(false));
    assert_eq!(mode_of(&path), 0o640);
    save(&path, "b\n", &binding).expect("writable again");
}

/// Another file at the name, a hard link elsewhere, a link planted at the name and a binding
/// with no file are refused, their modes untouched.
#[test]
fn owner_write_refuses_any_other_file() {
    let folder = temp();
    let path = write(folder.path(), "doc.txt", "a\n");
    chmod(&path, 0o644);
    let binding = load(&path);
    // Replaced by another file.
    let other = write(folder.path(), "other.txt", "x\n");
    rename(&other, &path);
    assert_eq!(
        toggle_owner_write_bound(&path, &binding),
        Err(changed(&path))
    );
    assert_eq!(mode_of(&path), 0o644);
    // The bound file reached through a hard link in another folder.
    let original = write(folder.path(), "orig.txt", "a\n");
    let bound = load(&original);
    let elsewhere = temp();
    let linked = elsewhere.path().join("orig.txt");
    fs::hard_link(&original, &linked).expect("hard link");
    assert_eq!(
        toggle_owner_write_bound(&linked, &bound),
        Err(changed(&linked))
    );
    assert_eq!(mode_of(&original), 0o644);
    // Nothing bound.
    assert_eq!(
        toggle_owner_write_bound(&original, &FileBinding::Unknown),
        Err(changed(&original))
    );
}

// MARK: - Rename (File › Rename, NppIO.cpp:2097-2133)

/// The bound file moves to the new name in another folder, the same inode, and the binding
/// returned is the file at its new name, which a later save is bound to.
#[test]
fn rename_bound_moves_the_bound_file_and_binds_its_new_name() {
    let folder = temp();
    let path = write(folder.path(), "a.txt", "alpha\n");
    let binding = load(&path);
    fs::create_dir(folder.path().join("sub")).expect("mkdir");
    let to = folder.path().join("sub/b.txt");
    let inode = fs::metadata(&path).expect("stat").ino();
    let moved = rename_bound(&path, &binding, &target(&to)).expect("renamed");
    assert!(!path.exists());
    assert_eq!(read(&to), "alpha\n");
    assert_eq!(fs::metadata(&to).expect("stat").ino(), inode);
    assert_eq!(moved.binding, load(&to));
    assert_eq!(moved.unsynced, None);
    save(&to, "beta\n", &moved.binding).expect("saved at its new name");
    assert_eq!(read(&to), "beta\n");
}

/// A name that exists is never replaced (`RENAME_EXCL`): refused, both files as they were.
#[test]
fn rename_bound_refuses_a_name_that_exists() {
    let folder = temp();
    let path = write(folder.path(), "a.txt", "alpha\n");
    let other = write(folder.path(), "b.txt", "beta\n");
    let binding = load(&path);
    assert_eq!(
        rename_bound(&path, &binding, &target(&other)),
        Err(SaveError::NameTaken {
            path: other.clone()
        })
    );
    assert_eq!(read(&path), "alpha\n");
    assert_eq!(read(&other), "beta\n");
}

fn target(to: &Path) -> RenameTarget {
    RenameTarget::open(to).expect("the picked folder")
}

/// Final review, finding 2: the file moves only into the folder picked when the panel returned.
/// A folder or a link to one put at its path since is never entered: refused, nothing moved.
#[test]
fn rename_bound_never_enters_a_folder_swapped_in_after_the_pick() {
    let folder = temp();
    let path = write(folder.path(), "a.txt", "alpha\n");
    let binding = load(&path);
    let (sub, picked, elsewhere) = (
        folder.path().join("sub"),
        folder.path().join("picked"),
        folder.path().join("elsewhere"),
    );
    fs::create_dir(&sub).expect("mkdir");
    fs::create_dir(&elsewhere).expect("mkdir");
    let to = sub.join("b.txt");
    let chosen = target(&to);
    rename(&sub, &picked);
    fs::create_dir(&sub).expect("their folder");
    let replaced = Err(SaveError::WriteFailed {
        path: to.clone(),
        reason: FOLDER_REPLACED.to_owned(),
    });
    assert_eq!(rename_bound(&path, &binding, &chosen), replaced);
    fs::remove_dir(&sub).expect("rmdir");
    std::os::unix::fs::symlink(&elsewhere, &sub).expect("their link");
    assert_eq!(rename_bound(&path, &binding, &chosen), replaced);
    assert_eq!(read(&path), "alpha\n");
    assert!(!elsewhere.join("b.txt").exists());
    assert!(!picked.join("b.txt").exists());
}

/// A file put at the name since the binding is not the document's: refused, nothing moved.
#[test]
fn rename_bound_refuses_a_file_replaced_since_its_read() {
    let folder = temp();
    let path = write(folder.path(), "a.txt", "alpha\n");
    let binding = load(&path);
    let theirs = write(folder.path(), "theirs.txt", "theirs\n");
    rename(&theirs, &path);
    let to = folder.path().join("b.txt");
    assert_eq!(
        rename_bound(&path, &binding, &target(&to)),
        Err(changed(&path))
    );
    assert_eq!(read(&path), "theirs\n");
    assert!(!to.exists());
}

/// Red team P2 (plugin removal): the entry moves by descriptor into the Trash folder, never
/// over an entry there; a name not in the listing, a link entry and a linked ancestor are
/// refused.
#[test]
fn trash_entry_moves_only_a_listed_folder() {
    use std::os::fd::AsFd as _;
    let tmp = temp();
    let base = fs::canonicalize(tmp.path()).expect("real");
    let (folder, trash) = (base.join("plugins"), base.join("Trash"));
    fs::create_dir_all(folder.join("p")).expect("p");
    fs::write(folder.join("p").join("f"), "x").expect("f");
    fs::create_dir_all(trash.join("p")).expect("taken");
    // Through the writer's own open, so the no-link flag means the same on each system.
    let open_folder = |path: &Path| {
        Fd::open(
            &c(path),
            libc::O_RDONLY | libc::O_DIRECTORY | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
        )
        .map(Fd::into_file)
    };
    let opened = open_folder(&folder).expect("the folder");
    let moving = |name: &str| trash_entry(opened.as_fd(), &folder, name, &trash);
    assert_eq!(moving("p").expect("moved"), trash.join("p 2"));
    assert_eq!(read(&trash.join("p 2").join("f")), "x");
    assert!(trash.join("p").is_dir(), "the taken name kept its entry");

    for name in ["missing", "..", "a/b", ""] {
        assert!(moving(name).is_err(), "{name:?}");
    }
    fs::create_dir_all(base.join("elsewhere")).expect("dir");
    symlink(base.join("elsewhere"), folder.join("link")).expect("link");
    assert!(moving("link").is_err(), "a link entry");
    assert!(base.join("elsewhere").is_dir());

    fs::create_dir_all(base.join("real").join("q")).expect("q");
    symlink(base.join("real"), base.join("linked")).expect("link");
    assert!(
        open_folder(&base.join("linked")).is_err(),
        "a linked folder"
    );
    assert!(base.join("real").join("q").is_dir(), "nothing moved");
}

#[test]
fn folder_read_at_most_stops_at_the_limit_when_the_file_grows_after_the_size_check() {
    let directory = temp();
    let root = directory.path().canonicalize().expect("canonical");
    let file = write(&root, "grows.txt", "12345");
    let folder = Folder::open(&root).expect("the root opens");
    let mut sized = 0;
    let mut hook = |step: Step| {
        if step == Step::Sized {
            sized += 1;
            fs::write(&file, vec![b'x'; 3 << 20]).expect("grow");
        }
        Ok(())
    };
    let result = folder.read_at_most_with(
        OsStr::new("grows.txt"),
        5,
        &mut Seams {
            step: Some(&mut hook),
            ..Seams::default()
        },
    );
    assert_eq!(sized, 1, "the file grew after its size was checked");
    assert_eq!(
        result,
        Err(SaveError::NotReadable {
            path: root.join("grows.txt"),
            reason: "it is larger than 5 bytes".to_owned(),
        })
    );
}

#[test]
fn no_follow_listing_and_open_never_look_through_a_link() {
    let directory = temp();
    let root = directory.path().canonicalize().expect("canonical");
    let outside = temp();
    fs::create_dir(root.join("sub")).expect("mkdir");
    symlink(outside.path(), root.join("folder-link")).expect("ln -s");
    let top = Folder::open(&root).expect("the root opens");

    let mut entries = top.entries_no_follow().expect("entries");
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let seen: Vec<_> = entries
        .iter()
        .map(|entry| (entry.name.clone(), entry.folder.is_some(), entry.link))
        .collect();
    assert_eq!(
        seen,
        [
            ("folder-link".into(), false, true),
            ("sub".into(), true, false)
        ],
        "a link's target is never stat'ed"
    );
    assert!(
        top.real_sub_folder(OsStr::new("folder-link"))
            .expect("no error")
            .is_none(),
        "a link is never opened"
    );
    let sub = top
        .real_sub_folder(OsStr::new("sub"))
        .expect("no error")
        .expect("a real folder opens");
    assert!(!sub.linked());
}

#[test]
fn folder_read_at_most_refuses_over_the_limit_and_never_follows_a_link() {
    let directory = temp();
    let root = directory.path().canonicalize().expect("canonical");
    let outside = temp();
    write(&root, "at.txt", "12345");
    write(&root, "over.txt", "123456");
    let target = write(outside.path(), "secret.txt", "1");
    symlink(&target, root.join("link.txt")).expect("ln -s");

    let folder = Folder::open(&root).expect("the root opens");
    let (bytes, _) = folder
        .read_at_most(OsStr::new("at.txt"), 5)
        .expect("a file at the limit reads");
    assert_eq!(bytes, b"12345");
    assert_eq!(
        folder.read_at_most(OsStr::new("over.txt"), 5),
        Err(SaveError::NotReadable {
            path: root.join("over.txt"),
            reason: "it is larger than 5 bytes".to_owned(),
        })
    );
    assert_eq!(
        folder.read_at_most(OsStr::new("link.txt"), 5),
        Err(SaveError::ThroughLink {
            path: root.join("link.txt")
        })
    );
}

/// Every `Folder` entry that takes a name takes exactly one entry of the folder itself: never an
/// empty name, `.`, `..`, a nested or absolute path, or one with a NUL, any of which would reach
/// past the folder. Each is refused before anything is opened, and a name that only looks like
/// one (`..x`, `.x`) is still a name.
#[test]
fn a_folder_takes_only_a_single_name_at_every_entry() {
    use std::os::unix::ffi::OsStrExt as _;

    let directory = temp();
    let root = directory.path().canonicalize().expect("canonical");
    let inner = root.join("inner");
    fs::create_dir(&inner).expect("mkdir");
    fs::create_dir(inner.join("sub")).expect("mkdir");
    fs::create_dir(root.join("d")).expect("mkdir");
    let outside = write(&root, "x", "outside\n");
    write(&inner, "..x", "dots\n");
    write(&inner, ".x", "hidden\n");
    let folder = Folder::open(&inner).expect("the folder opens");
    let reason = "it is not a single name in its folder";
    let absolute = outside.clone().into_os_string();
    let bad: [&OsStr; 11] = [
        OsStr::new("../x"),
        OsStr::new(""),
        OsStr::new("."),
        OsStr::new(".."),
        OsStr::new("../d"),
        OsStr::new("sub/"),
        OsStr::new("sub/.."),
        OsStr::new("/"),
        &absolute,
        OsStr::from_bytes(b"x\0"),
        OsStr::from_bytes(b"sub\0/../x"),
    ];

    fn refused<T>(result: &Result<T, SaveError>, reason: &str) -> bool {
        matches!(result, Err(SaveError::NotReadable { reason: found, .. }) if found == reason)
    }
    for name in bad {
        let got = folder.read(name);
        assert!(refused(&got, reason), "read {name:?}: {got:?}");
        let got = folder.read_at_most(name, 1 << 20);
        assert!(refused(&got, reason), "read_at_most {name:?}: {got:?}");
        let got = folder.read_followed(name);
        assert!(refused(&got, reason), "read_followed {name:?}: {got:?}");
        let got = folder.read_followed_at_most(name, 1 << 20);
        assert!(
            refused(&got, reason),
            "read_followed_at_most {name:?}: {got:?}"
        );
        let got = folder.sub_folder(name).map(|_| ());
        assert!(refused(&got, reason), "sub_folder {name:?}: {got:?}");
        let got = folder.real_sub_folder(name).map(|_| ());
        assert!(refused(&got, reason), "real_sub_folder {name:?}: {got:?}");
        assert_eq!(folder.file_identity(name), None, "file_identity {name:?}");
        let got = folder.write(name, b"escaped\n", &FileBinding::Unknown);
        assert!(
            matches!(&got, Err(SaveError::WriteFailed { reason: found, .. }) if found == reason),
            "write {name:?}: {got:?}"
        );
    }

    assert_eq!(read(&outside), "outside\n", "nothing outside was written");
    assert_eq!(entries(&root), ["d", "inner", "x"]);
    assert_eq!(entries(&root.join("d")), Vec::<String>::new());
    assert_eq!(entries(&inner), ["..x", ".x", "sub"]);
    assert_eq!(folder.read(OsStr::new("..x")).expect("a name").0, b"dots\n");
    assert_eq!(
        folder.read(OsStr::new(".x")).expect("a name").0,
        b"hidden\n"
    );
    assert!(folder.file_identity(OsStr::new("..x")).is_some());
}

// MARK: - After publication, and FILE-BACKUP-1 on a volume without the swap

/// Saves `text` over `document` with a backup at `destination`, the document's and the backup's
/// steps hooked separately.
fn save_with_backup(
    document: &Path,
    text: &str,
    destination: &BackupDestination,
    doc_hook: &mut Hook<'_>,
    backup_hook: &mut Hook<'_>,
) -> Result<Saved, WriteWithBackupError> {
    write_atomically_with_backup_with(
        document,
        text.as_bytes(),
        &load(document),
        None,
        Some(destination),
        1 << 20,
        |_| Ok(()),
        &mut Seams {
            step: Some(doc_hook),
            ..Seams::default()
        },
        &mut Seams {
            step: Some(backup_hook),
            ..Seams::default()
        },
    )
}

/// A backup whose folder cannot be synced after its rename makes the whole save unsynced, even
/// when the document's own folders sync: the backup is the only other copy of the old bytes.
#[test]
fn a_backup_folder_that_fails_to_sync_makes_the_save_unsynced() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "old\n");
    let saved = save_with_backup(
        &document,
        "new\n",
        &BackupDestination::Sibling {
            name: OsString::from("doc.txt.bak"),
        },
        &mut |_| Ok(()),
        &mut |step| {
            if step == Step::FolderSyncing {
                Err(libc::EIO)
            } else {
                Ok(())
            }
        },
    )
    .expect("the save is in place");
    assert_eq!(read(&document), "new\n");
    assert_eq!(read(&directory.path().join("doc.txt.bak")), "old\n");
    assert_eq!(saved.unsynced, Some(strerror(libc::EIO)));
}

/// Once the rename has published the new bytes, nothing after it may fail the save (an errno at
/// `Written` stands in for the published file's `fstat`): an error there would remove the old file
/// from the staging directory and, with a backup, put the prior backup back over the only other
/// copy of the old bytes (SafeSave.tla `OldBytesKept`, `ErrLeavesDoc`; finding S1).
#[test]
fn a_failure_after_publication_never_loses_the_old_bytes() {
    let directory = temp();
    let mut failing_after_publication = |step| {
        if step == Step::Written {
            Err(libc::EIO)
        } else {
            Ok(())
        }
    };

    let document = write(directory.path(), "doc.txt", "old\n");
    let backup = write(directory.path(), "doc.txt.bak", "prior\n");
    let result = save_with_backup(
        &document,
        "new\n",
        &BackupDestination::Sibling {
            name: OsString::from("doc.txt.bak"),
        },
        &mut failing_after_publication,
        &mut |_| Ok(()),
    );
    assert!(
        read(&document) == "old\n" || read(&backup) == "old\n",
        "OldBytesKept: {result:?}, document {:?}, backup {:?}",
        read(&document),
        read(&backup)
    );
    if result.is_err() {
        assert_eq!(read(&document), "old\n", "ErrLeavesDoc: {result:?}");
    }

    let document = write(directory.path(), "plain.txt", "old\n");
    let result = save_hooked(
        &document,
        "new\n",
        &load(&document),
        &mut failing_after_publication,
    );
    if result.is_err() {
        assert_eq!(read(&document), "old\n", "ErrLeavesDoc: {result:?}");
    }
    assert!(own_entries(directory.path()).is_empty());
}

/// Without the swap, the prior backup is moved into the staging directory before the new one is
/// published. When publishing fails and the prior one cannot be put back (the folder turned
/// read-only in between), the prior backup stays in the staging directory and the error says
/// where (finding S3).
#[test]
fn a_backup_neither_published_nor_put_back_names_where_the_prior_one_is_kept() {
    let directory = temp();
    let document = write(directory.path(), "doc.txt", "old\n");
    let backups = real_path(directory.path()).join("backups");
    fs::create_dir(&backups).expect("mkdir");
    let backup = write(&backups, "doc.txt.bak", "prior\n");
    let _writable = Writable(backups.clone());

    let result = save_with_backup(
        &document,
        "new\n",
        &BackupDestination::Custom {
            dir: backups.clone(),
            name: OsString::from("doc.txt.bak"),
        },
        &mut |_| Ok(()),
        &mut |step| match step {
            Step::Swap => Err(libc::ENOTSUP),
            Step::Publishing => {
                chmod(&backups, 0o500);
                Ok(())
            }
            _ => Ok(()),
        },
    );
    chmod(&backups, 0o755);

    let Err(WriteWithBackupError::Backup(SaveError::NotPutBack { path, kept_at, .. })) = &result
    else {
        panic!("the error must name the kept prior backup: {result:?}");
    };
    assert_eq!(path, &backup);
    assert_eq!(read(kept_at), "prior\n");
    assert_eq!(read(&document), "old\n");
}

/// Without the swap, a prior backup that cannot be parked for `BackupCommit::restore` stays in the
/// staging directory; when the document then fails to save, the error names the exact entry that
/// holds it (finding S3). Either the park's rename is not made (an errno at `Parking`), and it is
/// still `prior`; or the rename is made but the volume renumbers the file (a copy put in its place
/// at `Parking` stands in for that), and it is `doc`. In the second case another entry then
/// appears at `prior`, so only the park's own result, not a later look, names the right one.
#[test]
fn a_prior_backup_that_could_not_be_parked_is_named_when_the_save_fails() {
    for renumbered in [false, true] {
        let directory = temp();
        let document = write(directory.path(), "doc.txt", "old\n");
        let backup = write(directory.path(), "doc.txt.bak", "prior\n");
        let stage = std::cell::OnceCell::new();

        let result = save_with_backup(
            &document,
            "new\n",
            &BackupDestination::Sibling {
                name: OsString::from("doc.txt.bak"),
            },
            &mut |step| {
                if step != Step::Swap {
                    return Ok(());
                }
                if renumbered {
                    let stage: &PathBuf = stage.get().expect("the backup was parked first");
                    write(stage, "prior", "another\n");
                }
                Err(libc::EIO)
            },
            &mut |step| match step {
                Step::Swap => Err(libc::ENOTSUP),
                Step::Parking => {
                    let folder = real_path(directory.path());
                    let found = own_entries(&folder)
                        .into_iter()
                        .map(|name| folder.join(name))
                        .find(|candidate| candidate.join("prior").exists())
                        .expect("the prior backup is in the backup's stage");
                    if !renumbered {
                        stage.set(found).expect("one park");
                        return Err(libc::EIO);
                    }
                    fs::copy(found.join("prior"), found.join("copy")).expect("copy");
                    rename(&found.join("copy"), &found.join("prior"));
                    stage.set(found).expect("one park");
                    Ok(())
                }
                _ => Ok(()),
            },
        );

        let Err(WriteWithBackupError::SaveWithKeptBackup { kept_at, .. }) = &result else {
            panic!("the error must name the kept prior backup: {result:?}");
        };
        let stage = stage.get().expect("parked");
        let expected = stage.join(if renumbered { "doc" } else { "prior" });
        assert_eq!(kept_at, &expected, "renumbered: {renumbered}");
        assert_eq!(read(kept_at), "prior\n");
        assert_eq!(read(&document), "old\n");
        assert_eq!(read(&backup), "old\n");
    }
}

#[test]
fn the_disallowed_path_characters_are_the_documented_set() {
    let refused = [
        '\\', '\u{0007}', '\u{0085}', '\u{061C}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{200E}',
        '\u{200F}', '\u{202A}', '\u{202E}', '\u{2060}', '\u{2069}', '\u{FEFF}', '\u{2024}',
        '\u{2044}', '\u{2215}', '\u{29F8}', '\u{FE52}', '\u{FF0E}', '\u{FF0F}', '\u{FF3C}',
    ];
    for c in refused {
        assert!(crate::is_disallowed_path_char(c), "{c:?} is allowed");
    }
    for c in ['a', 'é', '中', '.', '-', ' ', '(', ')'] {
        assert!(!crate::is_disallowed_path_char(c), "{c:?} is refused");
    }
}

#[test]
fn initial_read_capacity_keeps_eof_probe_byte_at_64_mib() {
    let cap_64m = 64usize << 20;
    assert_eq!(crate::initial_read_capacity(0, 1024), 1025);
    assert_eq!(crate::initial_read_capacity(0, 1 << 20), 4096);
    assert_eq!(crate::initial_read_capacity(128, 1 << 20), 129);
    assert_eq!(
        crate::initial_read_capacity(cap_64m as libc::off_t, cap_64m as u64),
        cap_64m + 1
    );
    assert_eq!(
        crate::initial_read_capacity(cap_64m as libc::off_t, u64::MAX),
        cap_64m + 1
    );
    assert_eq!(
        crate::initial_read_capacity((cap_64m as libc::off_t) * 2, u64::MAX),
        cap_64m + 1
    );
    assert_eq!(crate::initial_read_capacity(-1, 512), 513);
}
