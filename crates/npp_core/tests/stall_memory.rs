//! A long run of stalls over a 64 KiB region keeps O(states) words, not each step's bytes, on
//! either side of the bridge. Its own test binary, so the counting allocator sees only this
//! test's Rust heap, and the process's peak resident memory covers the C++ side too (the
//! bridge's gap buffer and each formatted replacement, `npp_regex.cpp`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use npp_core::search::{Mode, Options, Searcher};

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is forwarded to `System` unchanged; the counters only observe sizes.
unsafe impl GlobalAlloc for Counting {
    /// # Safety
    ///
    /// `GlobalAlloc::alloc`'s: `layout` has a non-zero size.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = CURRENT.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(now, Ordering::Relaxed);
        // SAFETY: the caller's `layout` passes on unchanged, with the non-zero size it promised.
        unsafe { System.alloc(layout) }
    }

    /// # Safety
    ///
    /// `GlobalAlloc::dealloc`'s: `ptr` came from this allocator with `layout`.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        CURRENT.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: every block of this allocator is `System`'s, so `ptr` came from `System` with
        // `layout`, as the caller promised.
        unsafe { System.dealloc(ptr, layout) }
    }

    /// # Safety
    ///
    /// `GlobalAlloc::realloc`'s: `ptr` came from this allocator with `layout`, and `new_size`
    /// is non-zero and does not overflow `isize` once rounded to `layout.align()`.
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > layout.size() {
            let now = CURRENT.fetch_add(new_size - layout.size(), Ordering::Relaxed) + new_size
                - layout.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        } else {
            CURRENT.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
        }
        // SAFETY: `ptr` is a `System` block with `layout`, and `new_size` is the caller's, which
        // meets `realloc`'s bounds.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The process's peak resident memory so far, in bytes (`ru_maxrss` is bytes on macOS).
fn peak_resident() -> usize {
    // SAFETY: getrusage writes only into the zeroed struct it is given.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, &mut usage), 0);
        usage
    };
    usage.ru_maxrss as usize
}

/// The bound on the process's peak resident growth during the run: about 3 MiB measured
/// (code pages, both heaps); each step's bytes kept on either side would add some 10 MB.
const RESIDENT_BOUND: usize = 8 << 20;

#[test]
fn stalls_over_a_64_kib_region_keep_little() {
    // a x 65536 then Z, In selection over 65536..65537 (so no search walks the 64 KiB prefix
    // position by position); (?<!c{150})(?<=\K.{65536}) -> $&c. Each match is the 65536 bytes
    // before the search start, a stall that puts one more c before Z: 150 of them; with 150
    // c's the next match ends after Z, at the range end. By hand: 151 replacements, a x 65536,
    // c x 150, Z, c, and the selection 65536..65688.
    let text = format!("{}Z", "a".repeat(65_536));
    let options = Options {
        mode: Mode::Regex,
        in_selection: true,
        ..Options::default()
    };
    let mut searcher = Searcher::new(&text);
    let resident = peak_resident();
    let baseline = CURRENT.load(Ordering::Relaxed);
    PEAK.store(baseline, Ordering::Relaxed);
    let begun = Instant::now();
    let done = searcher
        .replace_all(
            "(?<!c{150})(?<=\\K.{65536})",
            "$&c",
            &options,
            65_536..65_537,
        )
        .expect("replace");
    let took = begun.elapsed();
    let peak = PEAK.load(Ordering::Relaxed) - baseline;
    let resident = peak_resident() - resident;
    assert_eq!((done.count, &done.stopped), (151, &None));
    assert_eq!(done.selection, Some(65_536..65_688));
    assert_eq!(
        searcher.text(),
        format!("{}{}Zc", "a".repeat(65_536), "c".repeat(150))
    );
    // Each step's bytes kept would be about 149 x 64 KiB (9.8 MB): the byte store grew the
    // peak resident memory by 15 MB and the Rust heap by 10 MB.
    assert!(
        resident < RESIDENT_BOUND,
        "peak resident memory grew {resident} bytes"
    );
    assert!(
        peak < 4 << 20,
        "Rust heap peak {peak} bytes above the start"
    );
    assert!(took < Duration::from_secs(20), "took {took:?}");
}
