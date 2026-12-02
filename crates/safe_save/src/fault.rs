//! A write made to fail on purpose, for the tests of the crates that call this one: their own
//! handling of an error only a failing system call gives (a folder sync after publication, a
//! volume without an exclusive rename) is otherwise out of their reach. It can only make writes
//! fail, a given number of times, on the thread that asked. It is built only into this crate's
//! tests and with the `fault` feature, which only the callers' `[dev-dependencies]` turn on.

use std::cell::Cell;
use std::ffi::c_int;

use crate::Step;

/// Where [`fail_next`] makes a write fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    /// The rename that publishes the staged file: the swap, or the exclusive rename of a new one.
    Publish,
    /// The folder's sync once the file is published.
    FolderSync,
    /// The sync of a folder that holds a new entry ([`crate::sync_parent`]).
    ParentSync,
}

thread_local! {
    static NEXT: Cell<Option<(Point, c_int, u32)>> = const { Cell::new(None) };
}

/// The next write on this thread to reach `point` fails there as if its system call had answered
/// `errno`; the writes after it do not.
pub fn fail_next(point: Point, errno: c_int) {
    fail_next_times(point, errno, 1);
}

/// [`fail_next`] for the next `times` writes on this thread to reach `point`.
pub fn fail_next_times(point: Point, errno: c_int, times: u32) {
    NEXT.with(|next| next.set((times > 0).then_some((point, errno, times))));
}

pub(crate) fn at(step: Step) -> Result<(), c_int> {
    let point = match step {
        Step::Swap => Point::Publish,
        Step::FolderSyncing => Point::FolderSync,
        Step::ParentSyncing => Point::ParentSync,
        _ => return Ok(()),
    };
    NEXT.with(|next| match next.get() {
        Some((armed, errno, times)) if armed == point => {
            next.set((times > 1).then_some((armed, errno, times - 1)));
            Err(errno)
        }
        _ => Ok(()),
    })
}
