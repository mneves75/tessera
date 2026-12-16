//! Public search operations, excluding rendering and disk I/O.
use npp_core::search::finder::{FileHits, Summary, finder_block};
use npp_core::search::marks::{FOUND, MarkOptions, Marks};
use npp_core::search::{Operation, Options, Searcher};
use std::{hint::black_box, time::Instant};

#[test]
#[ignore = "release benchmark, run with --ignored --nocapture"]
fn dense_search() {
    let options = Options {
        match_case: true,
        wrap: true,
        ..Options::default()
    };
    let summary = Summary {
        query: "x",
        options: &options,
        selection: false,
        line_filter: false,
        searched: 1,
        grouping: ",",
    };
    for (width, rows) in [(10, 10), (500, 40)] {
        let text = format!("{}\n", "x y ".repeat(width)).repeat(rows);
        let hits: Vec<_> = text.match_indices('x').map(|(i, _)| i..i + 1).collect();
        let file = FileHits {
            name: "sample.txt",
            view: &text,
            hits: &hits,
        };
        let mut marks = Marks::new(text.len());
        let mut searcher = Searcher::new(&text);
        let mut mark = |q| {
            marks
                .mark_all(&mut searcher, q, &options, MarkOptions::default(), 0..0)
                .expect("mark")
                .count
        };
        let start = Instant::now();
        assert_eq!(mark("x"), hits.len());
        let first = start.elapsed();
        let start = Instant::now();
        assert_eq!(mark("x"), hits.len());
        let repeat = start.elapsed();
        let start = Instant::now();
        assert_eq!(mark("y"), hits.len());
        let merge = start.elapsed();
        assert_eq!(marks.layers[FOUND].runs().len(), 2 * hits.len());
        let start = Instant::now();
        let block = black_box(finder_block(&summary, &[file], true));
        let find = start.elapsed();
        assert_eq!(block.lines.len(), rows + 2);
        assert_eq!(
            block.lines.iter().map(|l| l.segments.len()).sum::<usize>(),
            hits.len()
        );
        println!(
            "hits={} first={} repeat={} merge={} find={} ns",
            hits.len(),
            first.as_nanos(),
            repeat.as_nanos(),
            merge.as_nanos(),
            find.as_nanos()
        );
    }
}

#[test]
#[ignore = "release benchmark, run with --ignored --nocapture"]
fn plain_backward_search() {
    let mut text = "Lorem ipsum dolor sit amet, consectetur adipiscing elit.\n".repeat(160_000);
    text.replace_range(..12, "needle_head ");
    text.push_str(" café needle_tail\n");
    let head_end = "needle_head".len();
    let len = text.len();
    for (label, match_case, query) in [
        ("exact_miss_all", true, "ZZZ_NOT_PRESENT"),
        ("ci_miss_all", false, "zzz_not_present"),
        ("exact_long_scan", true, "needle_head"),
        ("ci_long_scan", false, "NEEDLE_HEAD"),
        ("ci_tail_s_scan", false, "s_not_present"),
    ] {
        let mut searcher = Searcher::new(&text);
        let opts = Options {
            match_case,
            ..Options::default()
        };
        let mut min_ns = u128::MAX;
        let mut total_hits = 0usize;
        for _ in 0..5 {
            let start = Instant::now();
            let hit = black_box(searcher.find(query, len as isize, 0, &opts, Operation::FindNext))
                .expect("find");
            min_ns = min_ns.min(start.elapsed().as_nanos());
            if hit.is_some() {
                total_hits += 1;
            }
            if query.eq_ignore_ascii_case("needle_head") {
                assert_eq!(hit, Some(0..head_end));
            } else {
                assert_eq!(hit, None);
            }
        }
        assert!(total_hits == 0 || total_hits == 5);
        println!("backward_{label} bytes={} min_ns={min_ns}", len);
    }
}
