//! Extended mode (SRCH-EXT-1): `Searching::convertExtendedToString` and `readBase`
//! (`PowerEditor/src/ScintillaComponent/FindReplaceDlg.cpp:132-255`), on UTF-16 units.

/// The query with its escapes converted, as `convertExtendedToString` writes it.
///
/// The C loop reads `query[i + 1]` and the digits after an escape from a NUL-terminated copy
/// (`wcscpy_s`, `:2994-2996`), so a unit past the end reads as 0. After a numeric escape the
/// remaining count is not reduced by the digits (`:191-197`): a later backslash can then pair
/// with that terminating 0 (`\x41\` gives `A`, `\`, NUL).
pub fn convert_extended(query: &[u16]) -> Vec<u16> {
    let unit = |at: usize| query.get(at).copied().unwrap_or(0);
    let mut result = Vec::with_capacity(query.len());
    let mut i = 0;
    let mut chars_left = query.len();
    while i < query.len() {
        let mut current = unit(i);
        chars_left -= 1;
        if current == u16::from(b'\\') && chars_left > 0 {
            i += 1;
            chars_left -= 1;
            current = unit(i);
            let numeric = match current {
                0x62 => Some((8, 2)),  // b
                0x6F => Some((3, 8)),  // o
                0x64 => Some((3, 10)), // d
                0x78 => Some((2, 16)), // x
                0x75 => Some((4, 16)), // u
                _ => None,
            };
            match current {
                0x72 => result.push(u16::from(b'\r')),
                0x6E => result.push(u16::from(b'\n')),
                0x30 => result.push(0),
                0x74 => result.push(u16::from(b'\t')),
                0x5C => result.push(u16::from(b'\\')),
                _ => match numeric.and_then(|(size, base)| {
                    (chars_left >= size)
                        .then(|| read_base(&unit, i + 1, base, size))
                        .flatten()
                        .map(|value| (size, value))
                }) {
                    Some((size, value)) => {
                        result.push(value);
                        i += size;
                    }
                    None => result.extend([u16::from(b'\\'), current]),
                },
            }
        } else {
            result.push(current);
        }
        i += 1;
    }
    result
}

/// `readBase` (`:225-255`): `size` digits of `base` from `start`, or `None` at the first unit that
/// is not one. A unit at or above `A` has bit 5 cleared and 7 taken off first, so `a`-`f` and
/// `A`-`F` read as 10-15; `wchar_t` is 16 bits on Windows, so the arithmetic wraps there.
fn read_base(unit: &impl Fn(usize) -> u16, start: usize, base: u32, size: usize) -> Option<u16> {
    let max = u16::from(b'0') + base as u16 - 1;
    let mut value: u32 = 0;
    for at in start..start + size {
        let mut current = unit(at);
        if current >= u16::from(b'A') {
            current &= 0xDF;
            current = current.wrapping_sub(u16::from(b'A') - u16::from(b'0') - 10);
        } else if current > u16::from(b'9') {
            return None;
        }
        if current < u16::from(b'0') || current > max {
            return None;
        }
        value = value * base + u32::from(current - u16::from(b'0'));
    }
    // static_cast<wchar_t>: the largest values (\d999, \o777, ￿) all fit 16 bits.
    Some(value as u16)
}
