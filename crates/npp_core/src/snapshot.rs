//! Snapshot payload names (SES-SNAP-1, SES-EX-1; docs/spec/02-formats/session.md).

/// The local time a payload's name is taken at, as `localtime` gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// A new payload's file name: the document's file name, `@` and the local time as
/// `%Y-%m-%d_%H%M%S` (`ScintillaComponent/Buffer.cpp:1318-1336`). When that name is `taken`,
/// SES-EX-1 adds the first free suffix from `-2`, so one document never replaces another's
/// payload; upstream would reuse the name.
pub fn payload_name(file_name: &str, at: LocalTime, taken: impl Fn(&str) -> bool) -> String {
    let base = format!(
        "{file_name}@{:04}-{:02}-{:02}_{:02}{:02}{:02}",
        at.year, at.month, at.day, at.hour, at.minute, at.second
    );
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|suffix| format!("{base}-{suffix}"))
        .find(|name| !taken(name))
        .expect("an unbounded range has a free suffix")
}
