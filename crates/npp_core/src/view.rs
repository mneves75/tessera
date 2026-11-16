//! View menu behavior with no UI.

/// View › Hide Lines (`ScintillaEditView::hideLines`, ScintillaEditView.cpp:4126-4148): the
/// lines from the selection's first to its last, both zero-based, minus the document's first and
/// last line, which Notepad++ never hides. `None` when nothing is left to hide.
pub fn hidden_lines(first: usize, last: usize, line_count: usize) -> Option<(usize, usize)> {
    if line_count < 3 {
        return None;
    }
    let first = first.max(1);
    let last = last.min(line_count - 2);
    (first <= last).then_some((first, last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hide_lines_keeps_the_first_and_last_line() {
        assert_eq!(hidden_lines(1, 3, 5), Some((1, 3)));
        assert_eq!(hidden_lines(0, 4, 5), Some((1, 3)), "the edges stay");
        assert_eq!(hidden_lines(2, 2, 5), Some((2, 2)), "one line");
        assert_eq!(hidden_lines(0, 0, 5), None, "only the first line");
        assert_eq!(hidden_lines(4, 4, 5), None, "only the last line");
        assert_eq!(hidden_lines(0, 1, 2), None, "fewer than three lines");
    }
}
