use npp_regex::{FindFlags, SearchDocument};

#[test]
fn simultaneous_first_searches_preserve_each_documents_capture() {
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for n in 0..8 {
            let start = &start;
            scope.spawn(move || {
                let value = n.to_string();
                let text = format!("foo{value}");
                start.wait();
                for _ in 0..128 {
                    let mut doc = SearchDocument::new(&text);
                    let found = doc
                        .find(r"foo(\d)", 0, 4, FindFlags::default())
                        .expect("find a digit in this document");
                    assert_eq!(found, Some(0..4));
                    assert_eq!(doc.format_all("$1").as_deref(), Ok(value.as_str()));
                }
            });
        }
    });
}
