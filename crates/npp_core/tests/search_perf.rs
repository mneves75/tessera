//! Public search operations, excluding rendering and disk I/O.
use npp_core::search::finder::{FileHits, Summary, finder_block};
use npp_core::search::marks::{FOUND, MarkOptions, Marks};
use npp_core::search::{Options, Searcher};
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
