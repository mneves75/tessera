//! Keep this test in its own process so unrelated I/O cannot keep the pool busy.
use std::{cell::Cell, sync::mpsc, time::Duration};

#[test]
fn an_idle_io_worker_retires_after_a_burst() {
    thread_local! {
        static UNTIL_EXIT: Cell<Option<mpsc::Sender<()>>> = const { Cell::new(None) };
    }
    let (sender, receiver) = mpsc::channel();
    smol::block_on(smol::unblock(move || UNTIL_EXIT.set(Some(sender))));
    // The worker owns the sole sender until its thread-local storage is destroyed.
    // Allow several 500 ms idle intervals even on a busy runner.
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(4)),
        Err(mpsc::RecvTimeoutError::Disconnected),
        "idle worker is still waking for empty queue checks"
    );
}
