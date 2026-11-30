//! Property tests (proptest) for the CLI's argument parser and its terminal escaping.

use proptest::prelude::*;
use std::path::Path;
use tessera_cli::{escape_list_name, escape_terminal_text, parse};

fn args() -> impl Strategy<Value = Vec<String>> {
    let word = prop::collection::vec(
        prop::sample::select(
            &[
                "-",
                "--",
                "n",
                "c",
                "l",
                "p",
                "g",
                "e",
                "w",
                "1",
                "2",
                "x",
                "/",
                "\u{e9}",
                "\u{65e5}",
                "\u{1f600}",
                " ",
            ][..],
        ),
        0..5,
    )
    .prop_map(|v| v.concat());
    let command = prop::sample::select(
        &[
            "",
            "open",
            "wait",
            "list",
            "goto",
            "run",
            "text",
            "results",
            "find",
            "diff",
            "-",
            "-p",
            "-t",
            "--gui",
            "-n",
            "-multiInst",
            "-ro",
            "-nosession",
        ][..],
    )
    .prop_map(str::to_owned);
    prop::collection::vec(prop_oneof![command, word], 0..6)
}

/// Characters a terminal acts on rather than prints: controls, and the format characters
/// `escape_list_name` names (bidi overrides and isolates, zero-width and invisible operators).
fn acts_on_terminal(c: char) -> bool {
    c.is_control()
        || matches!(
            c as u32,
            0x00AD
                | 0x0600..=0x0605
                | 0x061C
                | 0x06DD
                | 0x070F
                | 0x0890..=0x0891
                | 0x08E2
                | 0x180E
                | 0x200B..=0x200F
                | 0x202A..=0x202E
                | 0x2060..=0x2064
                | 0x2066..=0x206F
                | 0xFEFF
        )
}

fn names() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(
            &[
                "a", "\\", "u", "{", "}", "\n", "\t", "\r", "\u{1b}", "\u{7f}", "\u{85}",
                "\u{200b}", "\u{202e}", "\u{2066}", "\u{feff}", "\u{ad}", "\u{e9}",
            ][..],
        ),
        0..10,
    )
    .prop_map(|v| v.concat())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Any argument list parses to a request or an error, never a panic, multibyte flags and
    /// values included. Guards `parse` (cog 8), `parse_find` (cog 14) and `open` (cog 26).
    /// Would have caught a5488103 (a multibyte flag panicked instead of being taken as unknown).
    #[test]
    fn any_arguments_parse_without_panicking(args in args()) {
        let _ = parse(&args, Path::new("/work"));
    }

    /// `list` prints no character a terminal acts on, and two different names never print the
    /// same (the backslash is escaped too), a control character and its own printed escape
    /// included. `text` keeps every line feed and tab and escapes every other such character.
    /// Guards `escape_list_name` (cog 8) and `escape_terminal_text` (cog 8), the output-spoofing
    /// hardening recorded in the ledger for tessera_cli.
    #[test]
    fn printed_names_and_text_carry_no_terminal_controls(
        a in names(),
        b in names(),
        control in prop::sample::select(
            &['\n', '\t', '\r', '\u{1b}', '\u{7f}', '\u{85}', '\u{200b}', '\u{202e}', '\u{feff}'][..],
        ),
    ) {
        let (shown_a, shown_b) = (escape_list_name(&a), escape_list_name(&b));
        prop_assert!(!shown_a.chars().any(acts_on_terminal), "{:?}", shown_a);
        prop_assert_eq!(a == b, shown_a == shown_b, "{:?} {:?}", a, b);
        let real = format!("{a}{control}{b}");
        let spelled = format!("{a}{}{b}", control.escape_default());
        prop_assert_ne!(escape_list_name(&real), escape_list_name(&spelled), "{:?}", real);
        let text = escape_terminal_text(&a);
        prop_assert!(!text.chars().any(|c| !matches!(c, '\n' | '\t') && acts_on_terminal(c)));
        prop_assert_eq!(text.matches('\n').count(), a.matches('\n').count());
        prop_assert_eq!(text.matches('\t').count(), a.matches('\t').count(), "{:?}", a);
    }
}
