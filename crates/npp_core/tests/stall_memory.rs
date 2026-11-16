//! A long run of stalls over a 64 KiB region keeps O(states) words, not each step's bytes. Its
//! own test binary, so the counting allocator sees only this test.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use npp_core::search::{Mode, Options, Searcher};

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is forwarded to `System` unchanged; the counters only observe sizes.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = CURRENT.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(now, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        CURRENT.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > layout.size() {
            let now = CURRENT.fetch_add(new_size - layout.size(), Ordering::Relaxed) + new_size
                - layout.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        } else {
            CURRENT.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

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
    assert_eq!((done.count, &done.stopped), (151, &None));
    assert_eq!(done.selection, Some(65_536..65_688));
    assert_eq!(
        searcher.text(),
        format!("{}{}Zc", "a".repeat(65_536), "c".repeat(150))
    );
    // Each step's bytes kept would be about 149 x 64 KiB (9.8 MB).
    assert!(peak < 4 << 20, "peak {peak} bytes above the start");
    assert!(took < Duration::from_secs(20), "took {took:?}");
}
