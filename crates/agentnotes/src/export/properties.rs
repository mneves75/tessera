//! Property tests (`proptest!`) for `agentnotes` export & slide pipelines covering
//! historical bug classes in `docs/formal/bug-ledger.csv`.
//! Every guarded function measures above `cccc` cognitive complexity 5.

use std::collections::HashSet;

use proptest::prelude::*;

use super::{html, pdf, png};
use crate::slides::split_slides;

fn prop_cfg(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

fn markdown_chunk() -> BoxedStrategy<String> {
    prop_oneof![
        Just("# Título\n\n".to_owned()),
        Just("## Subtítulo `código`\n\n".to_owned()),
        Just("Texto com **negrito**, *itálico* e ~~riscado~~.\n\n".to_owned()),
        Just("- Item A\n- [x] Tarefa B\n\n".to_owned()),
        Just("> Citação com ac\u{0327}a\u{0303}o e emoji \u{1F600}\n\n".to_owned()),
        Just("```rust\nlet x = 1 < 2 && 3 > 1;\n---\n```\n\n".to_owned()),
        Just("| Col 1 | Col 2 |\n| :--- | ---: |\n| a | b |\n\n".to_owned()),
        Just("<script>alert(1)</script>\n\n".to_owned()),
        Just("<iframe src=\"https://evil.example\"></iframe>\n\n".to_owned()),
        Just("<img src=\"https://evil.example/a.png\" onerror=\"alert(1)\">\n\n".to_owned()),
        Just("[xss](javascript:alert(1))\n\n".to_owned()),
        Just("[vb](  VbScRiPt:msgbox(1))\n\n".to_owned()),
        Just("[data](data:text/html,<script>1</script>)\n\n".to_owned()),
        Just("![remote](https://example.com/pic.png)\n\n".to_owned()),
        Just("![proto-rel](//example.com/pic.png)\n\n".to_owned()),
        Just("![escape](../secret.png)\n\n".to_owned()),
        Just("Nota normal com caracteres WinAnsi: café, nação, €, —.\n\n".to_owned()),
        "[a-zA-Z0-9 áéíóúçãõ<>\"'&/\\\\()\\[\\]{}*_`#:-]{0,40}".prop_map(|s| format!("{s}\n\n")),
    ]
    .boxed()
}

fn markdown_doc(max_chunks: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(markdown_chunk(), 0..=max_chunks).prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(prop_cfg(128))]

    /// Guards `export::html::render_event` (cccc cog=65), `emit_image` (cog=12),
    /// `read_vault_image` (cog=15), `percent_decode` (cog=7), and `encode_base64` (cog=7):
    /// HTML export enforces the zero-network CSP meta tag, escapes all raw `<script>`/`<iframe>`
    /// tags, blocks `javascript:`/`vbscript:`/`data:` link hrefs, and never emits external
    /// `http(s)://` or `//` `<img src=...>` subresource fetches.
    #[test]
    fn html_export_enforces_zero_network_csp_and_escapes_scripts_and_urls(
        md in markdown_doc(10),
        title in "[a-zA-Z0-9 <>\"'&áéíóú]{0,30}",
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = dir.path().join("vault");
        std::fs::create_dir_all(&vault).expect("vault dir");
        std::fs::write(dir.path().join("secret.png"), b"\x89PNG\r\n\x1a\n").expect("outside file");

        let out = html::export_html(&md, &title, Some(&vault), Some(&vault), None);
        prop_assert!(out.contains(
            "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:;\">"
        ));

        let main_start = out.find("<main>").expect("<main>");
        let main_end = out.rfind("</main>").expect("</main>");
        let body = &out[main_start..main_end];
        let lower = body.to_ascii_lowercase();

        prop_assert!(!lower.contains("<script"), "unescaped <script in body: {body}");
        prop_assert!(!lower.contains("<iframe"), "unescaped <iframe in body: {body}");
        prop_assert!(!lower.contains("<img src=\"http"), "remote img src in body: {body}");
        prop_assert!(!lower.contains("<img src=\"//"), "protocol-relative img src in body: {body}");
        prop_assert!(!lower.contains("href=\"javascript:"), "javascript href in body: {body}");
        prop_assert!(!lower.contains("href=\"vbscript:"), "vbscript href in body: {body}");
        prop_assert!(!lower.contains("href=\"data:"), "data href in body: {body}");
        prop_assert!(!lower.contains("<img src=\"data:"), "outside secret.png leaked: {body}");
    }
}

proptest! {
    #![proptest_config(prop_cfg(64))]

    /// Guards `export::pdf::render_markdown_to_pages` (cccc cog=70), `flush_inline_block` (cog=22),
    /// `draw_code_block` (cog=13), `wrap_spans` (cog=41), `serialize_pdf` (cog=6), and
    /// `extract_tj_from_stream` (cog=49): arbitrary Markdown + Unicode produces valid PDF 1.4
    /// bytes, extractable text layer, and deduplicated unsupported non-control characters.
    #[test]
    fn pdf_export_never_panics_and_produces_valid_pdf_1_4(
        md in markdown_doc(8),
        title in "[a-zA-Z0-9 áéíóúçãõ\u{1F600}()\\\\]{0,30}",
    ) {
        let exported = pdf::export_pdf(&md, &title);
        prop_assert!(exported.bytes.starts_with(b"%PDF-1.4\n"));
        prop_assert!(exported.bytes.ends_with(b"%%EOF\n"));

        let _text = pdf::extract_text_layer(&exported.bytes);
        let mut seen = HashSet::new();
        for &ch in &exported.unsupported {
            prop_assert_ne!(ch, '?');
            prop_assert!(!ch.is_control());
            prop_assert!(seen.insert(ch), "duplicate unsupported char {ch:?}");
        }
    }
}

proptest! {
    #![proptest_config(prop_cfg(32))]

    /// Guards `export::png::build_svg` (cccc cog=78), `flush_block` (cog=10),
    /// `draw_code_box` (cog=9), `render_wrapped_segs` (cog=31), `draw_text` (cog=7), and
    /// `push_text` (cog=6): arbitrary Markdown never panics and returns either valid PNG bytes
    /// or a clean height-limit error.
    #[test]
    fn png_export_never_panics_and_produces_png_or_clean_limit_error(
        md in markdown_doc(5),
        title in "[a-zA-Z0-9 áéíóú<>\"'&]{0,24}",
    ) {
        match png::export_png(&md, &title, None) {
            Ok(bytes) => {
                prop_assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
            }
            Err(msg) => {
                prop_assert!(!msg.is_empty());
            }
        }
    }
}

fn slide_fragment() -> BoxedStrategy<(String, bool)> {
    prop_oneof![
        Just(("```rust\n---\nNote: inside code\n```\n".to_owned(), true)),
        Just((
            "~~~\n---\n<!-- notes: inside tilde -->\n~~~\n".to_owned(),
            true
        )),
        Just(("# Slide Heading\n\nBody paragraph.\n".to_owned(), false)),
        Just((
            "Body line.\n\nNote: hidden speaker note\nMore note.\n".to_owned(),
            false
        )),
        Just((
            "Body line.\n<!-- notes: secret comment -->\n".to_owned(),
            false
        )),
        "[a-zA-Z0-9 áéíóú]{1,20}".prop_map(|s| (format!("Paragraph {s}\n"), false)),
    ]
    .boxed()
}

proptest! {
    #![proptest_config(prop_cfg(64))]

    /// Guards `slides::split_slides` (cccc cog=13), `update_fence_state` (cog=11),
    /// `parse_slide_chunk` (cog=96), and `export::pdf::render_slides_pdf` (cog=18):
    /// `---` inside fenced code blocks never splits a slide, speaker notes stay off the
    /// exported PDF deck, and slide PDFs are always valid PDF 1.4 documents.
    #[test]
    fn slides_split_and_pdf_export_preserve_fence_and_notes_invariants(
        slides_data in prop::collection::vec(
            prop::collection::vec(slide_fragment(), 1..=3),
            1..=4,
        ),
        deck_title in "[a-zA-Z0-9 áéíóú]{0,20}",
    ) {
        let mut deck_md = String::new();
        for (idx, frags) in slides_data.iter().enumerate() {
            if idx > 0 {
                deck_md.push_str("\n---\n\n");
            }
            deck_md.push_str(&format!("# Slide {}\n\n", idx + 1));
            for (text, _) in frags {
                deck_md.push_str(text);
                deck_md.push('\n');
            }
            deck_md.push_str(&format!("\nNote: PRIVATE_MARKER_{idx}\n"));
        }

        let slides = split_slides(&deck_md);
        prop_assert_eq!(slides.len(), slides_data.len(), "fenced --- must not split slides");
        for (idx, slide) in slides.iter().enumerate() {
            let expected_title = format!("Slide {}", idx + 1);
            prop_assert_eq!(slide.title.as_deref(), Some(expected_title.as_str()));
            prop_assert!(
                slide.notes.as_deref().is_some_and(|n| n.contains(&format!("PRIVATE_MARKER_{idx}"))),
                "missing speaker note on slide {idx}"
            );
        }

        let exported = pdf::export_slides_pdf(&slides, &deck_title);
        prop_assert!(exported.bytes.starts_with(b"%PDF-1.4\n"));
        prop_assert!(exported.bytes.ends_with(b"%%EOF\n"));
        let layer = pdf::extract_text_layer(&exported.bytes);
        for idx in 0..slides_data.len() {
            prop_assert!(
                !layer.contains(&format!("PRIVATE_MARKER_{idx}")),
                "speaker note leaked into slide PDF"
            );
        }
    }
}
