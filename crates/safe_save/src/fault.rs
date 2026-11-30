//! A write made to fail on purpose, for the tests of the crates that call this one: their own
//! handling of an error only a failing system call gives (a folder sync after publication, a
//! volume without an exclusive rename) is otherwise out of their reach. It can only make a write
//! fail, once, on the thread that asked. It is built only into this crate's tests and with the
//! `fault` feature, which only the callers' `[dev-dependencies]` turn on.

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
}

thread_local! {
    static NEXT: Cell<Option<(Point, c_int)>> = const { Cell::new(None) };
}

/// The next write on this thread to reach `point` fails there as if its system call had answered
/// `errno`; the writes after it do not.
pub fn fail_next(point: Point, errno: c_int) {
    NEXT.with(|next| next.set(Some((point, errno))));
}

pub(crate) fn at(step: Step) -> Result<(), c_int> {
    let point = match step {
        Step::Swap => Point::Publish,
        Step::FolderSyncing => Point::FolderSync,
        _ => return Ok(()),
    };
    NEXT.with(|next| match next.get() {
        Some((armed, errno)) if armed == point => {
            next.set(None);
            Err(errno)
        }
        _ => Ok(()),
    })
}
