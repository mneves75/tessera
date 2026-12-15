//! Property tests (proptest) for the stderr drain.

use super::*;
use proptest::prelude::*;

/// A reader that hands its bytes over in the given chunk sizes, as a pipe does.
struct Chunked {
    bytes: Vec<u8>,
    at: usize,
    sizes: Vec<usize>,
    call: usize,
}

impl Read for Chunked {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let size = self.sizes[self.call % self.sizes.len()];
        self.call += 1;
        let n = size.min(buffer.len()).min(self.bytes.len() - self.at);
        buffer[..n].copy_from_slice(&self.bytes[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// A line's length: short, or next to the cap on either side.
fn line_length() -> impl Strategy<Value = usize> {
    prop_oneof![
        3 => 0usize..40,
        1 => (STDERR_LINE_MAX - 2)..=(STDERR_LINE_MAX + 2),
        1 => (2 * STDERR_LINE_MAX)..=(2 * STDERR_LINE_MAX + 1),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Every stderr line reaches the log once, LF removed, cut to `STDERR_LINE_MAX` bytes with
    /// the cut reported, however the pipe splits it; a last line without LF counts too, and the
    /// drain goes on after a cut line. Guards `drain_lines` (cog 19). Would have caught
    /// bce967ad (each line of pi's stderr drain bounded) and its follow-up behavior that the
    /// drain continues past a line with no end.
    #[test]
    fn each_stderr_line_is_logged_once_and_cut_at_the_cap(
        lengths in prop::collection::vec(line_length(), 0..5),
        final_lf: bool,
        sizes in prop::collection::vec(1usize..9000, 1..6),
    ) {
        let lines: Vec<Vec<u8>> = lengths
            .iter()
            .enumerate()
            .map(|(i, &n)| vec![b'a' + (i % 26) as u8; n])
            .collect();
        let mut bytes = lines.join(&b'\n');
        if final_lf && !lines.is_empty() {
            bytes.push(b'\n');
        }
        let mut expected: Vec<(Vec<u8>, bool)> = lines
            .iter()
            .map(|line| (line[..line.len().min(STDERR_LINE_MAX)].to_vec(), line.len() > STDERR_LINE_MAX))
            .collect();
        // Without a final LF an empty last line is no line at all.
        if !final_lf && expected.last().is_some_and(|(line, _)| line.is_empty()) {
            expected.pop();
        }
        let mut seen = Vec::new();
        drain_lines(Chunked { bytes, at: 0, sizes, call: 0 }, |line, cut| {
            seen.push((line.to_vec(), cut));
        });
        let shape = |v: &[(Vec<u8>, bool)]| v.iter().map(|(l, c)| (l.len(), *c)).collect::<Vec<_>>();
        prop_assert_eq!(shape(&seen), shape(&expected));
        prop_assert!(seen == expected);
    }
}
