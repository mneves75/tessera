//! Search › Change History › Go to Next Change and Go to Previous Change
//! (`Notepad_plus::changedHistoryGoTo`, `Notepad_plus.cpp:9379-9454`; docs/spec/04-search.md,
//! SRCH-CHG-1): from the caret's line, the first changed line of another block of changed lines,
//! wrapping around. `changed[i]` is whether line `i` carries a change-history marker.

/// The next change from `current`, or `None` when no line changed.
pub fn next(changed: &[bool], current: usize) -> Option<usize> {
    let mut block = current;
    // From `current` itself, in case it is unchanged and the next line is changed (`:9394`).
    for (line, &marked) in changed.iter().enumerate().skip(current) {
        if marked {
            if line != block {
                return Some(line);
            }
            block += 1;
        }
    }
    // Wrap around, up to and including `current` (`:9411-9421`).
    changed.iter().take(current + 1).position(|&marked| marked)
}

/// The previous change from `current`, or `None` when no line changed.
pub fn previous(changed: &[bool], current: usize) -> Option<usize> {
    // `SCI_MARKERPREVIOUS`: the last marked line at or before `from`.
    let marked_at_or_before = |from: usize| {
        changed
            .iter()
            .take(from.saturating_add(1))
            .rposition(|&marked| marked)
    };
    let mut block = current;
    loop {
        match marked_at_or_before(block) {
            Some(line) if line == block => {
                if block == 0 {
                    break;
                }
                block -= 1;
            }
            Some(line) => return Some(line),
            None => break,
        }
    }
    // Wrap around from the last line (`:9436-9439`).
    marked_at_or_before(changed.len().checked_sub(1)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(marks: &str) -> Vec<bool> {
        marks.chars().map(|mark| mark == 'x').collect()
    }

    #[test]
    fn next_skips_the_current_block_and_wraps() {
        let changed = lines(".xx..x.");
        assert_eq!(next(&changed, 0), Some(1));
        assert_eq!(
            next(&changed, 1),
            Some(5),
            "the rest of the block is skipped"
        );
        assert_eq!(next(&changed, 3), Some(5));
        assert_eq!(next(&changed, 5), Some(1), "wraps to the first change");
        assert_eq!(next(&changed, 6), Some(1));
        assert_eq!(next(&lines("...."), 2), None);
    }

    #[test]
    fn previous_skips_the_current_block_and_wraps() {
        let changed = lines(".xx..x.");
        assert_eq!(previous(&changed, 6), Some(5));
        assert_eq!(
            previous(&changed, 5),
            Some(2),
            "the block's last line before it"
        );
        assert_eq!(
            previous(&changed, 2),
            Some(5),
            "the whole block is passed, then wraps"
        );
        assert_eq!(previous(&changed, 0), Some(5), "wraps to the last change");
        assert_eq!(previous(&lines("...."), 2), None);
        assert_eq!(previous(&[], 0), None);
    }
}
