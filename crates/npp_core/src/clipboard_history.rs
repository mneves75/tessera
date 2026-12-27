//! Clipboard History (07-panels, CH-*): the copies, newest first, and their labels. Source:
//! `src/WinControls/ClipboardHistory/clipboardHistoryPanel.cpp` (`ch:`) at v8.9.9.

/// Records a copy (`addToClipboadHistory`, ch:140-167, :224-252): a copy equal to the newest entry
/// changes nothing; one equal to an older entry moves it to the top; any other goes on top.
/// The list has no cap: Notepad++ v8.9.9 never drops an entry.
pub fn add(entries: &mut Vec<String>, copied: &str) {
    match entries.iter().position(|entry| entry == copied) {
        Some(0) => {}
        Some(found) => entries[..=found].rotate_right(1),
        None => entries.insert(0, copied.to_owned()),
    }
}

/// The list's label for an entry (`getDisplayStr`, ch:169-222): at most 256 UTF-16 units, one
/// fewer when the cut would split a surrogate pair, then "..." when anything was cut.
pub fn label(entry: &str) -> String {
    const MAX_UNITS: usize = 256; // MAX_PATH - 3 - 1, the list view's label limit
    let units: Vec<u16> = entry.encode_utf16().collect();
    if units.len() <= MAX_UNITS {
        return entry.to_owned();
    }
    let mut len = MAX_UNITS;
    if (0xD800..=0xDBFF).contains(&units[len - 1]) {
        len -= 1;
    }
    let mut shown = String::from_utf16_lossy(&units[..len]);
    shown.push_str("...");
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CH-ADD-1.
    #[test]
    fn a_copy_goes_on_top_once_and_nothing_is_dropped() {
        let mut entries = Vec::new();
        for copied in ["a", "b", "c", "c", "a"] {
            add(&mut entries, copied);
        }
        assert_eq!(entries, ["a", "c", "b"]);
        for n in 0..1000 {
            add(&mut entries, &n.to_string());
        }
        assert_eq!(entries.len(), 1003);
    }

    /// CH-SHOW-1.
    #[test]
    fn a_label_stops_at_256_utf16_units_without_splitting_a_pair() {
        assert_eq!(label(&"x".repeat(256)), "x".repeat(256));
        assert_eq!(label(&"x".repeat(257)), format!("{}...", "x".repeat(256)));
        // 255 units, then a pair across the cut: the pair goes.
        let split = format!("{}😀tail", "x".repeat(255));
        assert_eq!(label(&split), format!("{}...", "x".repeat(255)));
    }
}
