//! Frozen release benchmark harness for `notes_core`.
//!
//! Run with:
//! `cargo run --release --locked --offline -p notes_core --features test-support --example bench_vault`

use std::hint::black_box;
use std::time::{Duration, Instant};

use notes_core::fixtures::{SYNTHETIC_NOTES, write_synthetic_vault};
use notes_core::{Index, PathList, Vault};

const RUNS: usize = 10;

fn median_duration(samples: &mut [Duration]) -> Duration {
    samples.sort_unstable();
    let mid = samples.len() / 2;
    if samples.len().is_multiple_of(2) {
        (samples[mid - 1] + samples[mid]) / 2
    } else {
        samples[mid]
    }
}

fn measure<T>(runs: usize, mut op: impl FnMut() -> T) -> (Duration, T) {
    let warmup = op();
    black_box(&warmup);
    let mut samples = Vec::with_capacity(runs);
    let mut last = warmup;
    for _ in 0..runs {
        let started = Instant::now();
        last = op();
        samples.push(started.elapsed());
        black_box(&last);
    }
    (median_duration(&mut samples), last)
}

fn run_suite(note_count: usize) -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    write_synthetic_vault(dir.path(), note_count)?;
    let vault = Vault::open(dir.path())?;
    let pins = PathList::pins(dir.path());

    let mut errors = 0usize;

    let (build_dur, index) = measure(RUNS, || Index::build(&vault));
    let index_ok = match index {
        Ok(ref idx) => {
            if idx.notes().count() != note_count || !idx.skipped().is_empty() {
                errors += 1;
            }
            true
        }
        Err(_) => {
            errors += 1;
            false
        }
    };
    if !index_ok {
        println!("notes={note_count} errors={errors}");
        return Ok(());
    }
    let mut index = index?;

    let queries: [(&str, Option<&str>, bool); 7] = [
        ("acao", None, true),
        ("coracao onibus", None, true),
        ("nota 1234", None, note_count > 1234),
        ("zzz nada", None, false),
        ("", None, true),
        ("acao", Some("Trabalho"), true),
        ("euni", None, true), // mid-word substring in "reunião"
    ];

    let mut slowest_us = 0.0f64;
    let mut query_metrics = Vec::with_capacity(queries.len());
    for (query, folder, expect_non_empty) in queries {
        let (dur, count) = measure(RUNS, || index.search(query, folder, &pins).len());
        if (count > 0) != expect_non_empty {
            errors += 1;
        }
        let us = dur.as_secs_f64() * 1_000_000.0;
        if us > slowest_us {
            slowest_us = us;
        }
        query_metrics.push((query, folder, count, us));
    }

    let refresh_target = "Nota 0007 música.md";
    let (refresh_dur, refresh_res) = measure(RUNS, || index.refresh(&vault, refresh_target));
    if !matches!(refresh_res, Ok(notes_core::Refresh::Updated)) {
        errors += 1;
    }

    let resolved = index.resolve("nota 0001 REUNIÃO").map(|n| n.path.clone());
    let backlinks_us = if let Some(ref target_path) = resolved {
        let (dur, count) = measure(RUNS, || index.backlinks(target_path).len());
        if count == 0 {
            errors += 1;
        }
        dur.as_secs_f64() * 1_000_000.0
    } else {
        errors += 1;
        0.0
    };

    println!(
        "suite=notes_core notes={note_count} errors={errors} build_ms={:.3} slowest_search_us={:.2} refresh_us={:.2} backlinks_us={:.2}",
        build_dur.as_secs_f64() * 1_000.0,
        slowest_us,
        refresh_dur.as_secs_f64() * 1_000_000.0,
        backlinks_us,
    );
    for (query, folder, count, us) in query_metrics {
        let label = match folder {
            Some(f) => format!("{query}@{f}"),
            None => query.to_owned(),
        };
        println!("  query={label:?} hits={count} median_us={us:.2}");
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Sensitivity check: 10x smaller vault vs full R14 synthetic vault.
    run_suite(SYNTHETIC_NOTES / 10)?;
    run_suite(SYNTHETIC_NOTES)?;
    Ok(())
}
