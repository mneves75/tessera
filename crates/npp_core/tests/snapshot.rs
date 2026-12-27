//! SES-SNAP-1 and SES-EX-1 payload names.

use std::collections::HashSet;

use npp_core::snapshot::{LocalTime, payload_name};

const AT: LocalTime = LocalTime {
    year: 2026,
    month: 3,
    day: 7,
    hour: 9,
    minute: 5,
    second: 2,
};

#[test]
fn a_payload_is_named_by_file_name_and_local_time() {
    assert_eq!(
        payload_name("report.txt", AT, |_| false),
        "report.txt@2026-03-07_090502"
    );
    assert_eq!(
        payload_name("new 1", AT, |_| false),
        "new 1@2026-03-07_090502"
    );
}

/// SES-EX-1: two `report.txt` from different folders snapshotted in the same second get two
/// payloads; a third gets the next suffix.
#[test]
fn ses_ex_1_same_basename_same_second() {
    let mut taken = HashSet::new();
    for expected in [
        "report.txt@2026-03-07_090502",
        "report.txt@2026-03-07_090502-2",
        "report.txt@2026-03-07_090502-3",
    ] {
        let name = payload_name("report.txt", AT, |name| taken.contains(name));
        assert_eq!(name, expected);
        taken.insert(name);
    }
}
