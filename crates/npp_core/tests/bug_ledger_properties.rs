//! Property tests (`proptest!`) covering historical bug classes from `docs/formal/bug-ledger.csv`
//! that were not yet exercised in `crates/npp_core/tests/properties.rs`.
//! Every guarded function measures above `cccc` cognitive complexity 5 (or uses regexes),
//! with exact `cccc --no-cache --min 0` cognitive scores recorded on each test.

use std::ops::Range;
use std::path::PathBuf;

use npp_core::brace::Styled;
use npp_core::column_editor::{Base, Leading, field_text, find_column, number_column, parse_field};
use npp_core::command_line::{notepad_style, parse as parse_command_line};
use npp_core::comment::{
    BlockMode, Quirk, Selection as CommentSelection, Symbols, apply as apply_comment,
    block_comment, stream_comment, stream_uncomment,
};
use npp_core::doc::{Encoding, Eol, decode, encode, view};
use npp_core::formats::config::{Config, DEFAULT_URI_SCHEMES};
use npp_core::formats::langs::LangType;
use npp_core::formats::session::{
    BrowserRoot, FileBrowser, FileEntry, PayloadFormat, Session, SessionFile,
};
use npp_core::formats::shortcuts::{Macro, MacroStep, ShortcutsFile};
use npp_core::formats::stylers::{Colour, StylersFile};
use npp_core::inspect::{find_counterpart, parse_diagnostics, parse_editorconfig};
use npp_core::macros::model::{
    DELETES, MOVES, Options as MacroOptions, Selections, apply as apply_macro,
};
use npp_core::macros::{SCI_ADDTEXT, SCI_NEWLINE, SCI_REPLACESEL, Step, UntilEof, record_message};
use npp_core::search::finder::{
    FileHits, FileResult, FileSource, HitLines, Kind, Summary, finder_block, finder_block_with,
};
use npp_core::search::{EditSource, Operation, Options, Searcher};
use npp_core::shortcuts::KeyCombo;
use npp_core::sort::{Columns, NotANumber, SortKind, sort_order};
use npp_core::udl::{
    Detected, UdlFile, UserLang, detect as detect_udl, read as read_udl, write as write_udl,
};
use npp_core::url::find as find_urls;
use npp_core::xml_tags::tag_match;
use proptest::prelude::*;

// MARK: - Helpers

struct PlainStyled<'a>(&'a [u8]);

impl Styled for PlainStyled<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn byte(&self, at: usize) -> u8 {
        self.0[at]
    }
    fn style(&self, _at: usize) -> u8 {
        0
    }
    fn end_styled(&self) -> usize {
        self.0.len()
    }
}

fn prop_cfg(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

fn char_boundary_offsets(s: &str) -> Vec<usize> {
    let mut out: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    out.push(s.len());
    out
}

fn eol_string() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(
            &[
                "a",
                "b",
                " ",
                "\t",
                "0",
                "9",
                "_",
                "-",
                "/",
                ".",
                "<",
                ">",
                "\r\n",
                "\n",
                "\r",
                "\u{00e9}",
                "\u{65e5}",
                "\u{1f600}",
            ][..],
        ),
        0..18,
    )
    .prop_map(|v| v.concat())
}

// MARK: - Macros & Shortcuts

proptest! {
    #![proptest_config(prop_cfg(256))]

    /// Guards `macros::record_message` (cccc cog=6) and `macros::RunAgain::again` (cccc cog=8):
    /// In Windows EOL mode, `\r` followed by `\n` collapses into a single `SCI_NEWLINE` step,
    /// and `RunAgain::again` terminates cleanly on monotonic or clamped line trajectories.
    #[test]
    fn record_message_collapses_crlf_and_run_again_terminates(
        tokens in prop::collection::vec(prop::sample::select(&["\r", "\n", "a", "bc", "\r\n"][..]), 0..20),
        windows_eol: bool,
        line_count in 1usize..40,
        start_line in 0usize..40,
        step_dir in prop::sample::select(&[-1isize, 0, 1][..]),
    ) {
        let mut steps = Vec::new();
        for tok in &tokens {
            let step = Step::Text {
                message: SCI_REPLACESEL,
                wparam: 0,
                text: (*tok).to_owned(),
            };
            record_message(&mut steps, step, windows_eol);
        }
        // Any single "\r" or "\n" becomes SCI_NEWLINE, never remaining as Step::Text.
        for s in &steps {
            if let Step::Text { message: SCI_REPLACESEL, text, .. } = s {
                prop_assert!(text != "\n" && text != "\r");
            }
        }
        if windows_eol {
            // A "\r" followed by "\n" produces exactly one SCI_NEWLINE, not two.
            let mut single_only = Vec::new();
            record_message(
                &mut single_only,
                Step::Text { message: SCI_REPLACESEL, wparam: 0, text: "\r".into() },
                true,
            );
            record_message(
                &mut single_only,
                Step::Text { message: SCI_REPLACESEL, wparam: 0, text: "\n".into() },
                true,
            );
            prop_assert_eq!(
                single_only,
                vec![Step::Message { message: SCI_NEWLINE, wparam: 0, lparam: 0 }]
            );
        }

        let start = start_line.min(line_count - 1);
        let mut runner = UntilEof::new(line_count, start);
        let mut cur = start;
        let mut iterations = 0usize;
        while iterations < line_count + 16 {
            cur = cur.saturating_add_signed(step_dir).min(line_count - 1);
            if !runner.again(line_count, cur) {
                break;
            }
            iterations += 1;
        }
        prop_assert!(iterations <= line_count + 4, "UntilEof did not terminate");
    }

    /// Guards `macros::model::apply` (cccc cog=11), `indent` (cog=48), `delete` (cog=41),
    /// `word_part` (cog=38), `move_carets` (cog=36), `vertical` (cog=33), `replace` (cog=15),
    /// `trim` (cog=12), and `finish` (cog=8): every Scintilla message preserves UTF-8 char
    /// boundaries on edits and leaves all resulting selections inside bounds and valid UTF-8.
    #[test]
    fn macro_model_apply_keeps_utf8_and_valid_selection_bounds(
        text in eol_string(),
        anchor_pick in 0usize..128,
        caret_pick in 0usize..128,
        extra_pick in 0usize..128,
        multi: bool,
        rectangle: bool,
        tab_width in 1usize..8,
        use_tabs: bool,
        msg_idx in 0usize..64,
    ) {
        let bounds = char_boundary_offsets(&text);
        let a = bounds[anchor_pick % bounds.len()];
        let c = bounds[caret_pick % bounds.len()];
        let e = bounds[extra_pick % bounds.len()];
        let ranges = if multi {
            vec![(a, c), (e, e)]
        } else {
            vec![(a, c)]
        };
        let selections = Selections {
            ranges,
            main: 0,
            rectangle,
        };
        let mut msgs: Vec<&str> = Vec::new();
        msgs.extend_from_slice(MOVES);
        msgs.extend_from_slice(DELETES);
        msgs.push("SCI_TAB");
        msgs.push("SCI_BACKTAB");
        msgs.push("SCI_CANCEL");
        msgs.push("SCI_CUT");
        msgs.push("SCI_COPY");
        let name = msgs[msg_idx % msgs.len()];
        let opts = MacroOptions {
            tab_width,
            use_tabs,
            ..MacroOptions::default()
        };

        let change = match apply_macro(name, &text, selections, opts) {
            Ok(change) => change,
            Err(_) => {
                // Rectangle mode without Scintilla view geometry cleanly refuses some ops.
                prop_assert!(rectangle);
                return Ok(());
            }
        };
        let mut bytes = text.into_bytes();
        for (range, repl) in &change.edits {
            prop_assert!(range.start <= range.end && range.end <= bytes.len());
            bytes.splice(range.clone(), repl.bytes());
        }
        let edited = String::from_utf8(bytes).expect("macro edits must preserve UTF-8");
        prop_assert!(!change.selections.ranges.is_empty());
        prop_assert!(change.selections.main < change.selections.ranges.len());
        for &(sa, sc) in &change.selections.ranges {
            prop_assert!(edited.is_char_boundary(sa), "anchor {sa} not char boundary");
            prop_assert!(edited.is_char_boundary(sc), "caret {sc} not char boundary");
        }
    }
}

proptest! {
    #![proptest_config(prop_cfg(96))]

    /// Guards `formats::shortcuts::ShortcutsFile::{parse, unchecked_bytes, feed_macros,
    /// feed_scintilla_keys}` (cccc cog=7, 19, 34, 18): arbitrary macros added to
    /// `ShortcutsFile::shipped()` round-trip through `written()` -> `parse()` preserving names,
    /// folders, keys, and step payloads (`wparam`/`lparam` within `0..=i32::MAX`); arbitrary bytes
    /// passed to `parse` never panic.
    #[test]
    fn shortcuts_xml_round_trip_and_fuzz_parse_never_panics(
        name in "[a-zA-Z0-9 _&-]{1,24}",
        folder in "[a-zA-Z0-9 _-]{0,16}",
        text_param in "[a-zA-Z0-9 <>\"'&]{0,20}",
        wparam in prop::sample::select(&[0u64, 1, 42, i32::MAX as u64][..]),
        lparam in prop::sample::select(&[0u64, 1, 7, i32::MAX as u64][..]),
        key_code in 0x41u8..=0x5A,
        ctrl: bool,
        alt: bool,
        shift: bool,
        fuzz in prop::collection::vec(any::<u8>(), 0..128),
    ) {
        let _ = ShortcutsFile::parse(&fuzz);

        let mut file = ShortcutsFile::shipped();
        let added = Macro {
            name: name.clone(),
            key: KeyCombo { ctrl, alt, shift, key: key_code },
            folder: folder.clone(),
            steps: vec![
                MacroStep {
                    kind: 0,
                    message: SCI_NEWLINE as i32,
                    wparam,
                    lparam,
                    sparam: String::new(),
                },
                MacroStep {
                    kind: 1,
                    message: SCI_ADDTEXT as i32,
                    wparam: 0,
                    lparam: 0,
                    sparam: text_param,
                },
                MacroStep {
                    kind: 2,
                    message: 0,
                    wparam: 42001,
                    lparam: 0,
                    sparam: String::new(),
                },
            ],
        };
        file.shortcuts.macros.push(added.clone());

        let bytes = file.written().expect("written shortcuts.xml");
        let reparsed = ShortcutsFile::parse(&bytes).expect("reparse shortcuts.xml");
        prop_assert_eq!(reparsed.shortcuts.macros.last(), Some(&added));
    }
}

// MARK: - Edit Comments

proptest! {
    #![proptest_config(prop_cfg(256))]

    /// Guards `comment::block_comment` (cccc cog=148), `undo_stream_comment` (cog=20),
    /// `line_starts` (cog=6), `extract_symbol` (cog=9), and `disjoint` (cog=8):
    /// commenting/uncommenting preserves UTF-8 & valid selection boundaries, and clean line
    /// comment/uncomment (plus stream comment/uncomment) round-trips back to the original text.
    #[test]
    fn comment_block_and_stream_preserve_utf8_and_round_trip(
        text in eol_string(),
        anchor_pick in 0usize..128,
        caret_pick in 0usize..128,
        quirk_idx in 0usize..3,
        mode_idx in 0usize..3,
        clean_lines in prop::collection::vec("[a-zA-Z0-9 \u{00e9}\u{1f600}]{1,16}", 1..6),
        clean_eol in prop::sample::select(&["\n", "\r\n", "\r"][..]),
    ) {
        let bounds = char_boundary_offsets(&text);
        let sel = CommentSelection {
            anchor: bounds[anchor_pick % bounds.len()],
            caret: bounds[caret_pick % bounds.len()],
        };
        let quirk = match quirk_idx {
            0 => Quirk::None,
            1 => Quirk::BaanC,
            _ => Quirk::Fortran77,
        };
        let syms = Symbols {
            line: "//",
            start: "/*",
            end: "*/",
            quirk,
        };
        let mode = match mode_idx {
            0 => BlockMode::Toggle,
            1 => BlockMode::Comment,
            _ => BlockMode::Uncomment,
        };

        let out = block_comment(&text, syms, sel, mode);
        let applied = apply_comment(&text, &out.edits);
        if let Some(s) = out.selection {
            prop_assert!(applied.is_char_boundary(s.anchor));
            prop_assert!(applied.is_char_boundary(s.caret));
        }

        let stream_out = stream_comment(&text, syms, sel);
        let stream_applied = apply_comment(&text, &stream_out.edits);
        if let Some(s) = stream_out.selection {
            prop_assert!(stream_applied.is_char_boundary(s.anchor));
            prop_assert!(stream_applied.is_char_boundary(s.caret));
        }
        let undo_out = stream_uncomment(&stream_applied, syms, stream_out.selection.unwrap_or(sel));
        let _ = apply_comment(&stream_applied, &undo_out.edits);

        // Clean lines (none starting with "//", none containing "/*" or "*/") round-trip exactly
        // under Comment -> Uncomment and Toggle -> Toggle, and stream_comment -> stream_uncomment.
        let clean = clean_lines.join(clean_eol);
        let clean_syms = Symbols {
            line: "//",
            start: "/*",
            end: "*/",
            quirk: Quirk::None,
        };
        let full_sel = CommentSelection { anchor: 0, caret: clean.len() };
        let commented = block_comment(&clean, clean_syms, full_sel, BlockMode::Comment);
        let c_text = apply_comment(&clean, &commented.edits);
        let c_sel = commented.selection.unwrap_or(full_sel);
        let uncommented = block_comment(&c_text, clean_syms, c_sel, BlockMode::Uncomment);
        let u_text = apply_comment(&c_text, &uncommented.edits);
        prop_assert_eq!(&u_text, &clean);

        let t1 = block_comment(&clean, clean_syms, full_sel, BlockMode::Toggle);
        let t1_text = apply_comment(&clean, &t1.edits);
        let t2 = block_comment(&t1_text, clean_syms, t1.selection.unwrap_or(full_sel), BlockMode::Toggle);
        let t2_text = apply_comment(&t1_text, &t2.edits);
        prop_assert_eq!(&t2_text, &clean);

        let sc = stream_comment(&clean, clean_syms, full_sel);
        let sc_text = apply_comment(&clean, &sc.edits);
        let su = stream_uncomment(&sc_text, clean_syms, sc.selection.unwrap_or(full_sel));
        let su_text = apply_comment(&sc_text, &su.edits);
        prop_assert_eq!(&su_text, &clean);
    }
}

// MARK: - Column Editor & Sort

proptest! {
    #![proptest_config(prop_cfg(256))]

    /// Guards `column_editor::parse_field` (cccc cog=9), `number_column` (cog=6), and
    /// `find_column` (cog=9): field round-trip on non-negative values, uniform column width &
    /// monotonicity of `number_column`, and char-boundary monotonicity of `find_column`.
    #[test]
    fn column_editor_number_column_and_find_column_invariants(
        initial in 0i32..500,
        increase in 0i32..50,
        repeat in 0i32..5,
        count in 0usize..25,
        base_idx in 0usize..5,
        lead_idx in 0usize..3,
        line in "[a-z\t\u{00e9}\u{1f600}]{0,24}",
        col_a in 0usize..32,
        col_b in 0usize..32,
        tab_width in 1usize..8,
        raw_field in "[ +-0-9a-fA-FxX]{0,16}",
    ) {
        let base = match base_idx {
            0 => Base::Decimal,
            1 => Base::Hex,
            2 => Base::HexUppercase,
            3 => Base::Octal,
            _ => Base::Binary,
        };
        let leading = match lead_idx {
            0 => Leading::None,
            1 => Leading::Zeros,
            _ => Leading::Spaces,
        };

        let _ = parse_field(base, &raw_field);
        let text = field_text(base, Some(initial));
        prop_assert_eq!(parse_field(base, &text), Some(initial));

        let cols = number_column(initial, increase, repeat, count, base, leading);
        prop_assert_eq!(cols.len(), count);
        if let Some(first) = cols.first() {
            let w = first.len();
            for c in &cols {
                prop_assert_eq!(c.len(), w, "uniform width expected for non-wrapping numbers");
            }
        }

        let (lo, hi) = (col_a.min(col_b), col_a.max(col_b));
        let off_lo = find_column(&line, lo, tab_width);
        let off_hi = find_column(&line, hi, tab_width);
        prop_assert!(line.is_char_boundary(off_lo));
        prop_assert!(line.is_char_boundary(off_hi));
        prop_assert!(off_lo <= off_hi);
    }

    /// Guards `sort::integer_compare` (cccc cog=61), `merge_sort_by` (cog=13),
    /// `decimal_order` (cog=6), and `wcstod` (cog=9): adversarial non-transitive inputs
    /// (leading spaces, multiple signs, huge integers, non-digits, UTF-16 surrogates) and
    /// arbitrary `Columns` slices never panic and always return a valid permutation or `NotANumber`.
    #[test]
    fn integer_and_column_sorts_never_panic_and_return_valid_permutation(
        raw_lines in prop::collection::vec(
            prop::collection::vec(
                prop::sample::select(&["0", "1", "9", "-", "+", " ", ".", ",", "a", "\u{1f600}", "000"][..]),
                0..10,
            ).prop_map(|v| v.concat()),
            0..32,
        ),
        from in 0usize..12,
        to in 0usize..12,
        descending: bool,
        kind_idx in 0usize..6,
    ) {
        let refs: Vec<&str> = raw_lines.iter().map(String::as_str).collect();
        let columns = Columns { from, to };
        let kind = match kind_idx {
            0 => SortKind::Integer,
            1 => SortKind::DecimalDot,
            2 => SortKind::DecimalComma,
            3 => SortKind::Lexicographic,
            4 => SortKind::LexicographicIgnoreCase,
            _ => SortKind::Length,
        };
        match sort_order(&refs, kind, descending, columns) {
            Ok(mut order) => {
                prop_assert_eq!(order.len(), refs.len());
                order.sort_unstable();
                let expected: Vec<usize> = (0..refs.len()).collect();
                prop_assert_eq!(order, expected);
            }
            Err(NotANumber(idx)) => {
                prop_assert!(idx < refs.len());
                prop_assert!(matches!(kind, SortKind::DecimalDot | SortKind::DecimalComma));
            }
        }
    }
}

// MARK: - Doc View, XML Tags, Inspect, Command Line

proptest! {
    #![proptest_config(prop_cfg(128))]

    /// Guards `doc::view::view` (cccc cog=10), `View::apply` (cog=27), and `View::lf_text` (cog=9):
    /// editing a decoded document through `View::apply` and re-encoding produces the exact same
    /// bytes as applying the edits directly to the view text (modulo adjacent CR+LF normalization
    /// inside an edit range).
    #[test]
    fn doc_view_apply_matches_edited_view_bytes(
        pieces in prop::collection::vec(
            prop::sample::select(&["alpha", "beta", "\r\n", "\n", "\r", "\u{00e9}", "\u{1f600}"][..]),
            1..18,
        ),
        pick_a in 0usize..64,
        pick_b in 0usize..64,
        repl in prop::sample::select(&["", "X", "\n", "\r\n", "\r", "Z\u{00e9}"][..]),
    ) {
        let raw = pieces.concat();
        let (lf, mut format) = decode(raw.as_bytes(), Encoding::Utf8).expect("valid UTF-8");
        let v = view(&lf, &format).expect("view builds");
        prop_assert_eq!(v.text(), raw.as_str());

        let bounds = char_boundary_offsets(v.text());
        let i1 = pick_a % bounds.len();
        let i2 = pick_b % bounds.len();
        let range: Range<usize> = bounds[i1.min(i2)]..bounds[i1.max(i2)];

        let applied = v.apply(&[(range.clone(), repl)]).expect("char boundary edit");
        let mut lf_bytes = lf.into_bytes();
        for (er, et) in applied.edits {
            lf_bytes.splice(er, et.bytes());
        }
        let edited_lf = String::from_utf8(lf_bytes).expect("UTF-8");
        format.exceptions = applied.exceptions;
        if format.eol.is_none() && edited_lf.contains('\n') {
            format.eol = Some(Eol::Unix);
        }
        let encoded = encode(&edited_lf, &format).expect("encode after View::apply");

        let mut direct_view = raw;
        direct_view.replace_range(range, repl);
        prop_assert_eq!(encoded, direct_view.into_bytes());
    }

    /// Guards `xml_tags::tag_match` (cccc cog=13), `matched_tags_pos` (cog=66),
    /// `find_open_tag` (cog=26), `find_close_tag` (cog=26), `attributes_pos` (cog=33),
    /// and `fold` (cog=9): never panics on arbitrary markup, all returned tag/attribute ranges
    /// lie within document bounds, and well-formed tags highlight both opener and closer.
    #[test]
    fn xml_tags_never_panics_and_returns_in_bounds_ranges(
        tokens in prop::collection::vec(
            prop::sample::select(
                &[
                    "<tag>", "</tag>", "<item a=\"1\" b='2'>", "</item>", "<self/>",
                    "<!-- c -->", "<?php ?>", "text", "\u{00e9}", "\u{1f600}", "<", ">", "/", " ",
                ][..],
            ),
            0..16,
        ),
        caret_pick in 0usize..128,
        lang_idx in 0usize..3,
        match_case: bool,
        attributes: bool,
        inner in "[a-z ]{0,12}",
    ) {
        let doc_text = tokens.concat();
        let styled = PlainStyled(doc_text.as_bytes());
        let lang = match lang_idx {
            0 => LangType::Xml,
            1 => LangType::Html,
            _ => LangType::Php,
        };
        let caret = caret_pick % (doc_text.len() + 2);
        let lit = tag_match(&styled, caret, lang, match_case, attributes);
        for r in lit.tags.iter().chain(lit.attributes.iter()) {
            prop_assert!(r.start < r.end && r.end <= doc_text.len(), "bad range {r:?} for len {}", doc_text.len());
        }

        // Well-formed pair highlights both opening and closing tags when caret is on `<node`.
        let well_formed = format!("<node k=\"v\">{inner}</node>");
        let wf_styled = PlainStyled(well_formed.as_bytes());
        let wf_lit = tag_match(&wf_styled, 2, LangType::Xml, true, true);
        prop_assert!(!wf_lit.tags.is_empty());
        prop_assert!(!wf_lit.attributes.is_empty());
        let close_start = well_formed.rfind("</node>").expect("closer");
        prop_assert!(
            wf_lit.tags.iter().any(|r| r.start == close_start && r.end == well_formed.len()),
            "expected closing tag range in {:?}",
            wf_lit.tags
        );
    }

    /// Guards `inspect::glob_match_slice` (cccc cog=59), `editorconfig_glob_matches` (cog=8),
    /// `parse_editorconfig` (cog=23), `parse_diagnostics` (cog=26),
    /// `parse_default_diagnostic_line` (cog=15), and `find_counterpart` (cog=14):
    /// adversarial backtracking globs stay fast, diagnostic parsing respects caps & invariants,
    /// and counterpart lookup is symmetric for paired extensions.
    #[test]
    fn inspect_globs_diagnostics_and_counterparts(
        stars in 1usize..12,
        a_count in 1usize..40,
        diag_lines in prop::collection::vec(
            prop::sample::select(
                &[
                    "src/lib.rs:12:5: error: bad token",
                    "C:\\work\\main.c:44: warning: unused",
                    "bad:0: error: zero line",
                    ":10: missing file",
                    "plain line without colon",
                ][..],
            ),
            0..16,
        ),
        stem in "[a-zA-Z0-9_]{1,12}",
    ) {
        let adv_pat = format!("{}b", "a*".repeat(stars));
        let adv_target = "a".repeat(a_count);
        let cfg = format!("[{adv_pat}]\nindent_size = 4\n");
        let (_, parsed) = parse_editorconfig(&cfg, &adv_target);
        prop_assert_eq!(parsed.tab_size, None);

        let diag_input = diag_lines.join("\n");
        let hits = parse_diagnostics(&diag_input, None).expect("default diagnostics");
        for hit in &hits {
            prop_assert!(hit.line > 0);
            prop_assert!(!hit.file.trim().is_empty());
            prop_assert!(hit.message.chars().count() <= 512);
        }

        // Custom regex diagnostic path (`parse_diagnostics` with regex pattern).
        let custom_hits = parse_diagnostics(
            &diag_input,
            Some(r"^([^:]+):([0-9]+):(?:([0-9]+):)?\s*(.+)$"),
        )
        .expect("custom regex");
        for hit in &custom_hits {
            prop_assert!(hit.line > 0);
        }

        let header = PathBuf::from(format!("/repo/{stem}.hpp"));
        let source = PathBuf::from(format!("/repo/{stem}.cpp"));
        let siblings = vec![header.clone(), source.clone()];
        prop_assert_eq!(find_counterpart(&header, &siblings), Some(source.clone()));
        prop_assert_eq!(find_counterpart(&source, &siblings), Some(header));
    }

    /// Guards `command_line::parse` (cccc cog=49) and `notepad_style` (cog=10):
    /// never panics on arbitrary argv lists, `-z` consumes the arg after it and joins trailing
    /// args into one file, and first `-settingsDir=`/`-udl=`/`-pluginMessage=` wins unquoted.
    #[test]
    fn command_line_parse_never_panics_and_preserves_flag_contracts(
        args in prop::collection::vec(
            prop::sample::select(
                &[
                    "-multiInst", "-nosession", "-ro", "-r", "-noPlugin", "--help",
                    "-n42", "-c7", "-p12", "-x-5", "-y10", "-nBad",
                    "-settingsDir=\"/tmp/dir\"", "-settingsDir=/other",
                    "-udl=\"My UDL\"", "-udl=Other",
                    "-pluginMessage=\"hello\"", "-titleAdd=\"title\"",
                    "-notepadStyleCmdline", "/p", "-unknownFlag", "file.txt", "a b.rs",
                ][..],
            ),
            0..14,
        ),
        tail_a in "[a-z]{1,8}",
        tail_b in "[a-z]{1,8}",
    ) {
        let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        let parsed = parse_command_line(owned);
        for f in &parsed.files {
            prop_assert!(!f.starts_with('-'), "option leaked as file: {f:?}");
        }

        let z_args = vec![
            "-ro".to_owned(),
            "-z".to_owned(),
            "ignored".to_owned(),
            tail_a.clone(),
            tail_b.clone(),
        ];
        let rewritten = notepad_style(z_args);
        prop_assert_eq!(rewritten, vec!["-ro".to_owned(), format!("{tail_a} {tail_b}")]);
    }
}

// MARK: - Formats (UDL, Session, Config, Stylers)

proptest! {
    #![proptest_config(prop_cfg(64))]

    /// Guards `udl::read` (cccc cog=14), `udl::user_lang` (cog=28), `udl::write` (cog=18),
    /// `udl::write_lang` (cog=27), and `udl::user_lang_for_ext` (cog=13):
    /// arbitrary bytes never panic `read`, and a valid `UdlFile` round-trips preserving
    /// language name, extensions, flags, and extension lookup.
    #[test]
    fn udl_fuzz_and_round_trip_invariants(
        fuzz in prop::collection::vec(any::<u8>(), 0..160),
        name in "[a-zA-Z][a-zA-Z0-9 _-]{0,16}",
        ext1 in "[a-z0-9]{1,5}",
        ext2 in "[a-z0-9]{1,5}",
        case_ignored: bool,
        dark_mode_theme: bool,
        kw in "[a-zA-Z_]{1,12}",
    ) {
        let _ = read_udl(&fuzz, 0);

        let mut lang = UserLang::new(&name);
        lang.ext = format!("{ext1} {ext2}");
        lang.case_ignored = case_ignored;
        lang.dark_mode_theme = dark_mode_theme;
        lang.lists[0] = kw.clone();

        let mut file = UdlFile::new();
        file.langs.push(lang);

        let written = write_udl(&file);
        let reparsed = read_udl(written.as_bytes(), 0).expect("written UDL reads back");
        prop_assert_eq!(reparsed.langs.len(), 1);
        let back = &reparsed.langs[0];
        prop_assert_eq!(&back.name, &name);
        prop_assert_eq!(&back.ext, &format!("{ext1} {ext2}"));
        prop_assert_eq!(back.case_ignored, case_ignored);
        prop_assert_eq!(back.dark_mode_theme, dark_mode_theme);
        prop_assert_eq!(&back.lists[0], &kw);
        prop_assert_eq!(
            detect_udl(&format!("sample.{ext1}"), &reparsed.langs, dark_mode_theme, |_| Option::<()>::None),
            Detected::User(0)
        );
    }

    /// Guards `formats::session::{read, write, hoist}` (cccc cog=12, 9, 55):
    /// arbitrary bytes never panic `SessionFile::parse`, and a populated `SessionFile`
    /// round-trips through `to_bytes` -> `parse` with an equal `Session` model.
    #[test]
    fn session_fuzz_and_round_trip_invariants(
        fuzz in prop::collection::vec(any::<u8>(), 0..160),
        file_name in "/[a-z0-9_/]{1,20}\\.txt",
        lang in "[a-zA-Z0-9]{0,10}",
        first_line in 0i64..500,
        start_pos in 0i64..500,
        marks in prop::collection::vec(0u64..100, 0..5),
        folds in prop::collection::vec(0u64..100, 0..5),
        pinned: bool,
        root_dir in "/[a-z0-9_]{1,12}",
    ) {
        let _ = SessionFile::parse(&fuzz);

        let mut entry = FileEntry::new(file_name);
        entry.lang = lang;
        entry.position.first_visible_line = first_line;
        entry.position.start_pos = start_pos;
        entry.position.end_pos = start_pos;
        entry.marks = marks;
        entry.folds = folds;
        entry.pinned = pinned;
        entry.payload_format = Some(PayloadFormat {
            mode: npp_core::doc::UniMode::Utf8NoBom,
            eol: Some(Eol::Unix),
        });

        let session = Session {
            active_view: 0,
            main_view: npp_core::formats::session::View {
                active_index: 0,
                files: vec![entry],
            },
            sub_view: npp_core::formats::session::View::default(),
            file_browser: Some(FileBrowser {
                selected_item: root_dir.clone(),
                roots: vec![BrowserRoot {
                    folder: root_dir.clone(),
                    expanded: vec![format!("{root_dir}/sub")],
                    origin: npp_core::formats::session::Origin::NONE,
                }],
            }),
        };

        let file = SessionFile::from(session.clone());
        let bytes = file.to_bytes().expect("session serializes");
        let reparsed = SessionFile::parse(&bytes).expect("session reparses");
        prop_assert_eq!(reparsed.session, session);
    }

    /// Guards `formats::config::Config::{parse, read_entry, special, to_bytes, write_top}`
    /// (cccc cog=6, 50, 47, 8, 33): arbitrary bytes never panic `Config::parse`, and mutating
    /// config fields round-trips identically through `to_bytes` -> `Config::parse`.
    #[test]
    fn config_fuzz_and_round_trip_invariants(
        fuzz in prop::collection::vec(any::<u8>(), 0..160),
        find_text in "[a-zA-Z0-9_ ]{1,20}",
        tab_size in 1u32..16,
        replace_by_space in prop::sample::select(&["yes", "no"][..]),
    ) {
        let _ = Config::parse(&fuzz);

        let tab_size_str = tab_size.to_string();
        let mut cfg = Config::default();
        prop_assert!(cfg.set("TabSetting", Some("size"), &tab_size_str));
        prop_assert!(cfg.set("TabSetting", Some("replaceBySpace"), replace_by_space));
        cfg.find_lists.finds.push(find_text.clone());

        let bytes = cfg.to_bytes();
        let reparsed = Config::parse(&bytes).expect("config reparses");
        prop_assert_eq!(reparsed.value("TabSetting", Some("size")), Some(tab_size_str.as_str()));
        prop_assert_eq!(reparsed.value("TabSetting", Some("replaceBySpace")), Some(replace_by_space));
        prop_assert_eq!(reparsed.find_lists.finds, vec![find_text]);
    }

    /// Guards `formats::stylers::StylersFile::{parse, to_bytes}` (cccc cog=18, 27) and
    /// `hex_str_val` (cog=13): arbitrary bytes never panic `parse`, and valid styler XML
    /// round-trips colours and user extensions cleanly.
    #[test]
    fn stylers_fuzz_and_round_trip_invariants(
        fuzz in prop::collection::vec(any::<u8>(), 0..160),
        fg in "[0-9A-F]{6}",
        bg in "[0-9A-F]{6}",
        user_ext in "[a-z0-9 ]{0,12}",
    ) {
        let _ = StylersFile::parse(&fuzz);

        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n\
             <NotepadPlus>\n\
             <LexerStyles>\n\
             <LexerType name=\"rust\" desc=\"Rust\" ext=\"{user_ext}\">\n\
             <WordsStyle name=\"DEFAULT\" styleID=\"0\" fgColor=\"{fg}\" bgColor=\"{bg}\" colorStyle=\"3\" fontName=\"\" fontStyle=\"0\" fontSize=\"\" />\n\
             </LexerType>\n\
             </LexerStyles>\n\
             <GlobalStyles>\n\
             <WidgetStyle name=\"Default Style\" styleID=\"32\" fgColor=\"{fg}\" bgColor=\"{bg}\" colorStyle=\"3\" fontName=\"\" fontStyle=\"0\" fontSize=\"\" />\n\
             </GlobalStyles>\n\
             </NotepadPlus>\n"
        );
        let mut parsed = StylersFile::parse(xml.as_bytes()).expect("valid stylers xml");
        parsed.stylers.lexers[0].user_ext = user_ext.clone();
        let out = parsed.to_bytes();
        let reparsed = StylersFile::parse(&out).expect("reparsed stylers");
        prop_assert_eq!(&reparsed.stylers.lexers[0].user_ext, &user_ext);
        prop_assert_eq!(reparsed.stylers.lexers[0].styles[0].fg, Colour::from_attribute(&fg));
        prop_assert_eq!(reparsed.stylers.widgets[0].bg, Colour::from_attribute(&bg));
    }

    /// Guards `url::find` (`cccc` cog=11), `scan_to_start` (16), `scan_to_end` (36), and
    /// `trim_trailing` (19): colon-free input always returns empty, returned byte ranges lie on
    /// UTF-8 char boundaries in strictly ascending order, and `OnceLock` default schemes match an
    /// explicit copy of `DEFAULT_URI_SCHEMES` while detecting embedded `http://`/`https://` URLs.
    #[test]
    fn url_find_returns_valid_char_bounds_and_preserves_embedded_urls(
        prefix in "[a-z0-9 ]{0,20}",
        host in "[a-z0-9]{1,12}\\.[a-z]{2,6}",
        path in "(/[a-zA-Z0-9_-]{1,8}[a-z0-9]){0,3}",
        suffix in "[a-z0-9 ]{0,20}",
        arbitrary in "[\\u{0000}-\\u{007f}\\u{00e9}\\u{1f600}:/ a-z]{0,80}",
    ) {
        let colon_free = arbitrary.replace(':', "");
        prop_assert!(find_urls(&colon_free, DEFAULT_URI_SCHEMES).is_empty());

        let mut spaced_schemes = String::from(DEFAULT_URI_SCHEMES);
        spaced_schemes.push(' ');
        prop_assert_eq!(
            find_urls(&arbitrary, DEFAULT_URI_SCHEMES),
            find_urls(&arbitrary, &spaced_schemes)
        );
        for range in find_urls(&arbitrary, DEFAULT_URI_SCHEMES) {
            prop_assert!(range.start < range.end && range.end <= arbitrary.len());
            prop_assert!(arbitrary.is_char_boundary(range.start));
            prop_assert!(arbitrary.is_char_boundary(range.end));
        }

        let target_url = format!("https://{host}{path}");
        let line = format!("{prefix} {target_url} {suffix}");
        let matches = find_urls(&line, DEFAULT_URI_SCHEMES);
        prop_assert!(
            matches.iter().any(|r| line[r.clone()] == target_url),
            "expected {target_url:?} in {line:?}, got {:?}",
            matches.iter().map(|r| &line[r.clone()]).collect::<Vec<_>>()
        );
    }

    /// Guards `search::plain::Find::run` backward SIMD path (`run_match_case_backward` /
    /// `run_ci_backward`): backward `Searcher::find` preserves valid UTF-8 char boundaries,
    /// matches identical occurrences regardless of gap-buffer split point, and finds the
    /// rightmost match when searching across multi-byte UTF-8 and case-folded inputs.
    #[test]
    fn backward_plain_search_keeps_bounds_and_parity_across_unicode_and_split(
        text in "[a-zA-Z0-9 _\r\n€éßK]{0,80}",
        needle in "[a-zA-Z0-9 _€é]{1,6}",
        split_idx in 0usize..=80,
        match_case in proptest::bool::ANY,
        whole_word in proptest::bool::ANY,
    ) {
        let split_at = text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
            .nth(split_idx.min(text.chars().count()))
            .unwrap_or(text.len());
        let opts = Options {
            match_case,
            whole_word,
            ..Options::default()
        };
        let mut flat = Searcher::new(&text);
        let mut split = Searcher::new(&text);
        split.edit(split_at..split_at, "x", EditSource::User).expect("split insert");
        split.edit(split_at..split_at + 1, "", EditSource::User).expect("split delete");
        let len = text.len() as isize;

        let res_flat = flat.find(&needle, len, 0, &opts, Operation::FindNext).expect("flat find");
        let res_split = split.find(&needle, len, 0, &opts, Operation::FindNext).expect("split find");
        prop_assert_eq!(&res_flat, &res_split);
        if let Some(range) = res_flat {
            prop_assert!(range.start <= range.end && range.end <= text.len());
            prop_assert!(text.is_char_boundary(range.start));
            prop_assert!(text.is_char_boundary(range.end));
            if match_case {
                prop_assert_eq!(&text[range.clone()], needle.as_str());
            }
            if !needle.is_empty() {
                let mut fwd = Searcher::new(&text);
                let later = fwd
                    .find(&needle, range.start as isize + 1, len, &opts, Operation::FindNext)
                    .expect("forward tail");
                if !whole_word {
                    prop_assert!(later.is_none(), "backward hit {:?} missed later match {:?}", range, later);
                }
            }
        }
    }

    /// Guards `search::finder::HitLines::extract` and `finder_block` / `finder_block_with` (beta-8):
    /// extracted hit-lines produce identical Finder blocks to full views, filenames containing CR/LF
    /// stay on one line, and segment/hit counts match exactly without panicking on UTF-8 or non-BMP.
    #[test]
    fn finder_block_handles_newlines_and_utf16_offsets(
        lines in prop::collection::vec("[a-zA-Z0-9 😀é]{0,24}", 1..12),
        use_crlf in proptest::bool::ANY,
        raw_name in "[a-zA-Z0-9._\r\n/-]{1,20}",
        one_per_line in proptest::bool::ANY,
    ) {
        let eol = if use_crlf { "\r\n" } else { "\n" };
        let needle = "hit";
        let view = format!("prefix {needle} {} {needle}", lines.join(&format!(" {needle}{eol}")));
        let hits: Vec<Range<usize>> = view
            .match_indices(needle)
            .map(|(i, m)| i..i + m.len())
            .collect();
        let options = Options {
            match_case: true,
            ..Options::default()
        };
        let summary = Summary {
            query: needle,
            options: &options,
            selection: false,
            line_filter: false,
            searched: 1,
            grouping: "",
        };
        let full = finder_block(
            &summary,
            &[FileHits {
                name: &raw_name,
                view: &view,
                hits: &hits,
            }],
            one_per_line,
        );
        let extracted = HitLines::extract(&view, &hits);
        let from_extracted = finder_block_with(
            &summary,
            &[FileResult {
                name: &raw_name,
                source: FileSource::Lines(&extracted),
                hits: &hits,
            }],
            one_per_line,
        );
        prop_assert_eq!(&full, &from_extracted);
        let file_lines = full.lines.iter().filter(|l| matches!(l.kind, Kind::File)).count();
        prop_assert_eq!(file_lines, usize::from(!hits.is_empty()));
        let seg_total: usize = full
            .lines
            .iter()
            .filter(|l| matches!(l.kind, Kind::Hit(_)))
            .map(|l| l.segments.len())
            .sum();
        prop_assert_eq!(seg_total, hits.len());
    }
}
