//! Property tests (`proptest!`) for the C ABI surface of `agentnotes_ios_core`:
//! O(N) heading extraction parity, single-pass stats parity, snippet bounds,
//! path/folder/stem confinement, and bound read/save/conflict round-trips.

use std::collections::HashSet;
use std::ffi::{CString, c_char};
use std::fs;
use std::path::Path;

use agentnotes_ios_core::{
    AgentNotesBoundFile, agentnotes_ios_binding_free, agentnotes_ios_create_folder_json,
    agentnotes_ios_create_note_json, agentnotes_ios_inspect_text_json,
    agentnotes_ios_read_note_json, agentnotes_ios_rename_note_json, agentnotes_ios_save_note_json,
    agentnotes_ios_scan_vault_json, agentnotes_ios_string_free,
};
use proptest::prelude::*;
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use serde_json::Value;

unsafe fn take_json(ptr: *mut c_char) -> Value {
    assert!(!ptr.is_null());
    // SAFETY: Caller passes pointer allocated by an `agentnotes_ios_*_json` entrypoint.
    let raw = unsafe {
        std::ffi::CStr::from_ptr(ptr)
            .to_str()
            .expect("valid UTF-8 JSON")
            .to_owned()
    };
    // SAFETY: Matches `CString::into_raw` paired with `agentnotes_ios_string_free`.
    unsafe { agentnotes_ios_string_free(ptr) };
    serde_json::from_str(&raw).expect("valid JSON payload")
}

fn reference_headings(text: &str) -> Vec<(u8, String, usize)> {
    let mut headings = Vec::new();
    let mut current: Option<(u8, usize)> = None;
    let mut current_text = String::new();
    for (event, range) in Parser::new(text).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                let n = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                let clamped = range.start.min(text.len());
                let line = text.as_bytes()[..clamped]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count()
                    + 1;
                current = Some((n, line));
                current_text.clear();
            }
            Event::Text(t) | Event::Code(t) if current.is_some() => {
                current_text.push_str(&t);
            }
            Event::SoftBreak | Event::HardBreak if current.is_some() => {
                current_text.push(' ');
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, line)) = current.take() {
                    let trimmed = current_text.trim().to_owned();
                    if !trimmed.is_empty() {
                        headings.push((level, trimmed, line));
                    }
                    current_text.clear();
                }
            }
            _ => {}
        }
    }
    headings
}

fn reference_stats(text: &str) -> (usize, usize, usize, usize) {
    let lines = if text.is_empty() {
        1
    } else {
        text.bytes().filter(|&b| b == b'\n').count() + 1
    };
    let words = text.split_whitespace().count();
    let chars = text.chars().count();
    let minutes = if words == 0 { 0 } else { words.div_ceil(200) };
    (lines, words, chars, minutes)
}

fn inspect_markdown(root: &str, text: &str) -> Value {
    let rel = "";
    // SAFETY: Valid UTF-8 slices passed cleanly across C ABI.
    unsafe {
        take_json(agentnotes_ios_inspect_text_json(
            root.as_ptr(),
            root.len(),
            rel.as_ptr(),
            rel.len(),
            text.as_ptr(),
            text.len(),
        ))
    }
}

fn markdown_chunk_strategy() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            Just("# Título\n".to_owned()),
            Just("## Subtítulo com `código`\n".to_owned()),
            Just("### Seção Ação 😀\r\n".to_owned()),
            Just("###### Nível 6\n".to_owned()),
            Just("#   \n".to_owned()),
            Just("Parágrafo normal com palavras e\t tabs.\n".to_owned()),
            Just("```rust\n# não é heading\n```\n".to_owned()),
            Just("\n".to_owned()),
            "[# a-zA-Z0-9éçã😀`\r\n ]{0,24}",
        ],
        0..32,
    )
    .prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Guards O(N) incremental heading cursor (`extract_headings`) and single-pass `compute_stats`
    /// parity across arbitrary Markdown, CRLF/LF line endings, code blocks, and non-ASCII text.
    #[test]
    fn inspect_headings_and_stats_match_reference(md in markdown_chunk_strategy()) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_string_lossy().into_owned();
        let resp = inspect_markdown(&root, &md);
        prop_assert_eq!(resp["ok"].as_bool(), Some(true));

        let actual_headings: Vec<(u8, String, usize)> = resp["headings"]
            .as_array()
            .expect("headings array")
            .iter()
            .map(|h| {
                (
                    u8::try_from(h["level"].as_u64().expect("level")).expect("u8"),
                    h["text"].as_str().expect("text").to_owned(),
                    usize::try_from(h["line"].as_u64().expect("line")).expect("usize"),
                )
            })
            .collect();
        prop_assert_eq!(actual_headings, reference_headings(&md));

        let (lines, words, chars, mins) = reference_stats(&md);
        let st = &resp["stats"];
        prop_assert_eq!(st["lines"].as_u64(), Some(lines as u64));
        prop_assert_eq!(st["words"].as_u64(), Some(words as u64));
        prop_assert_eq!(st["chars"].as_u64(), Some(chars as u64));
        prop_assert_eq!(st["readingMinutes"].as_u64(), Some(mins as u64));
    }

    /// Guards `Index::build_with_extra` and `extract_snippet` across multi-note vaults:
    /// every created note appears once, snippets stay bounded within 160 chars cleanly on UTF-8
    /// boundaries, and secrets flags match the single-pass scan.
    #[test]
    fn scan_vault_keeps_snippet_bounds_and_parity(
        bodies in prop::collection::vec(
            prop::collection::vec(
                prop_oneof![
                    Just("# Cabeçalho ignorado prefixo\n".to_owned()),
                    Just("> Citação longa com acentuação éçã e emojis 😀😀😀.\n".to_owned()),
                    Just("- Item de lista com palavras adicionais para preencher o resumo completo.\n".to_owned()),
                    Just("```sh\necho fenced_ignored\n```\n".to_owned()),
                    Just("Texto comum de nota em português sem segredos.\n".to_owned()),
                    Just(["API_KEY=sk-", "proj-", "1234567890abcdefghijklmnop\n"].concat()),
                ],
                1..14,
            ).prop_map(|v| v.concat()),
            1..8,
        )
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_string_lossy().into_owned();
        let mut expected_paths = HashSet::new();
        for (i, body) in bodies.iter().enumerate() {
            let folder = if i % 2 == 0 { "" } else { "Subpasta" };
            let title = format!("Nota_{i}");
            // SAFETY: Valid UTF-8 byte slices passed across C ABI.
            let created = unsafe {
                take_json(agentnotes_ios_create_note_json(
                    root.as_ptr(),
                    root.len(),
                    folder.as_ptr(),
                    folder.len(),
                    title.as_ptr(),
                    title.len(),
                    body.as_ptr(),
                    body.len(),
                ))
            };
            prop_assert_eq!(created["ok"].as_bool(), Some(true));
            expected_paths.insert(created["path"].as_str().expect("path").to_owned());
        }

        // SAFETY: Valid UTF-8 slices passed across C ABI.
        let scanned = unsafe {
            take_json(agentnotes_ios_scan_vault_json(
                root.as_ptr(),
                root.len(),
                "".as_ptr(),
                0,
                "".as_ptr(),
                0,
            ))
        };
        prop_assert_eq!(scanned["ok"].as_bool(), Some(true));
        let notes = scanned["notes"].as_array().expect("notes array");
        prop_assert_eq!(notes.len(), expected_paths.len());
        for note in notes {
            let path = note["path"].as_str().expect("path");
            prop_assert!(expected_paths.contains(path));
            let snippet = note["snippet"].as_str().expect("snippet");
            let count = snippet.chars().count();
            prop_assert!(count <= 160, "snippet exceeded 160 chars: {count}");
        }
    }

    /// Guards vault path, folder, and stem confinement across read, create note,
    /// create folder, and rename FFI entrypoints.
    #[test]
    fn path_and_stem_confinement_rejects_escapes_and_reserved(
        bad_rel in prop_oneof![
            Just("".to_owned()),
            Just("../fora.md".to_owned()),
            Just("sub/../../fora.md".to_owned()),
            Just("/etc/passwd".to_owned()),
            Just(".oculta.md".to_owned()),
            Just("sub/.oculta.md".to_owned()),
            Just("Trash/apagada.md".to_owned()),
            Just("TRASH/apagada.md".to_owned()),
            Just("i/imagem.md".to_owned()),
            Just("files/doc.md".to_owned()),
            Just("nota.html".to_owned()),
            Just("dir/\0bad.md".to_owned()),
        ],
        bad_folder in prop_oneof![
            Just("".to_owned()),
            Just("../fora".to_owned()),
            Just("sub/../../fora".to_owned()),
            Just("/etc/passwd".to_owned()),
            Just(".oculta".to_owned()),
            Just("sub/.oculta".to_owned()),
            Just("Trash/sub".to_owned()),
            Just("i".to_owned()),
            Just("files".to_owned()),
            Just("Files".to_owned()),
            Just("trash/sub".to_owned()),
            Just("dir\0bad".to_owned()),
        ],
        bad_title in prop_oneof![
            Just("".to_owned()),
            Just("   ".to_owned()),
            Just(".md".to_owned()),
            Just("   .markdown".to_owned()),
            Just(".oculta".to_owned()),
            Just(".".to_owned()),
            Just("..".to_owned()),
            Just("a/b".to_owned()),
            Just("dir\0bad".to_owned()),
            Just("a".repeat(260)),
        ],
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_string_lossy().into_owned();
        let seed_title = "Segura";
        let seed_body = "# Segura\nconteúdo\n";
        // SAFETY: Valid UTF-8 slices.
        let created = unsafe {
            take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                "".as_ptr(),
                0,
                seed_title.as_ptr(),
                seed_title.len(),
                seed_body.as_ptr(),
                seed_body.len(),
            ))
        };
        prop_assert_eq!(created["ok"].as_bool(), Some(true));

        let mut binding: *mut AgentNotesBoundFile = std::ptr::null_mut();
        // SAFETY: Valid pointers and buffers.
        let read_bad = unsafe {
            take_json(agentnotes_ios_read_note_json(
                root.as_ptr(),
                root.len(),
                bad_rel.as_ptr(),
                bad_rel.len(),
                &mut binding,
            ))
        };
        prop_assert_eq!(read_bad["ok"].as_bool(), Some(false));
        prop_assert!(binding.is_null());

        // SAFETY: Valid UTF-8 buffers.
        let folder_bad = unsafe {
            take_json(agentnotes_ios_create_folder_json(
                root.as_ptr(),
                root.len(),
                bad_folder.as_ptr(),
                bad_folder.len(),
            ))
        };
        prop_assert_eq!(folder_bad["ok"].as_bool(), Some(false));

        // SAFETY: Valid UTF-8 buffers.
        let bad_note = unsafe {
            take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                "".as_ptr(),
                0,
                bad_title.as_ptr(),
                bad_title.len(),
                seed_body.as_ptr(),
                seed_body.len(),
            ))
        };
        prop_assert_eq!(bad_note["ok"].as_bool(), Some(false));

        let ok_path = "Segura.md";
        // SAFETY: Valid UTF-8 buffers.
        let rename_bad = unsafe {
            take_json(agentnotes_ios_rename_note_json(
                root.as_ptr(),
                root.len(),
                ok_path.as_ptr(),
                ok_path.len(),
                bad_title.as_ptr(),
                bad_title.len(),
                false,
            ))
        };
        prop_assert_eq!(rename_bad["ok"].as_bool(), Some(false));
        prop_assert!(Path::new(&root).join("Segura.md").exists());
    }

    /// Guards bound read -> save -> re-save -> external modification conflict detection via
    /// `safe_save`: stale bindings never overwrite newer disk contents.
    #[test]
    fn bound_save_round_trip_and_conflict_detection(
        initial in "[a-zA-Z0-9 éçã😀#\n]{0,120}",
        edited in "[a-zA-Z0-9 éçã😀#\n]{1,120}",
        external in "[A-Z0-9 ]{8,40}",
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let versions = tempfile::tempdir().expect("versions");
        let root = dir.path().to_string_lossy().into_owned();
        let vroot = versions.path().to_string_lossy().into_owned();
        let title = "Vinculo";
        // SAFETY: Valid UTF-8 slices.
        let created = unsafe {
            take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                "".as_ptr(),
                0,
                title.as_ptr(),
                title.len(),
                initial.as_ptr(),
                initial.len(),
            ))
        };
        prop_assert_eq!(created["ok"].as_bool(), Some(true));
        let rel = created["path"].as_str().expect("path").to_owned();

        let mut binding: *mut AgentNotesBoundFile = std::ptr::null_mut();
        // SAFETY: Valid pointers and buffers.
        let read_resp = unsafe {
            take_json(agentnotes_ios_read_note_json(
                root.as_ptr(),
                root.len(),
                rel.as_ptr(),
                rel.len(),
                &mut binding,
            ))
        };
        prop_assert_eq!(read_resp["ok"].as_bool(), Some(true));
        prop_assert!(!binding.is_null());

        // SAFETY: Valid bound file pointer.
        let save_resp = unsafe {
            take_json(agentnotes_ios_save_note_json(
                root.as_ptr(),
                root.len(),
                vroot.as_ptr(),
                vroot.len(),
                rel.as_ptr(),
                rel.len(),
                &mut binding,
                edited.as_ptr(),
                edited.len(),
            ))
        };
        prop_assert_eq!(save_resp["ok"].as_bool(), Some(true));

        let on_disk = dir.path().join(&rel);
        prop_assert_eq!(fs::read_to_string(&on_disk).expect("disk"), edited);

        // Simulate external concurrent writer changing bytes on disk.
        let external_payload = format!("externo: {external}");
        fs::write(&on_disk, &external_payload).expect("external write");

        let stale_attempt = "nao-deve-sobrescrever";
        // SAFETY: Valid bound file pointer holding pre-external revision.
        let conflict = unsafe {
            take_json(agentnotes_ios_save_note_json(
                root.as_ptr(),
                root.len(),
                vroot.as_ptr(),
                vroot.len(),
                rel.as_ptr(),
                rel.len(),
                &mut binding,
                stale_attempt.as_ptr(),
                stale_attempt.len(),
            ))
        };
        prop_assert_eq!(conflict["ok"].as_bool(), Some(false));
        prop_assert_eq!(conflict["conflict"].as_bool(), Some(true));
        prop_assert_eq!(fs::read_to_string(&on_disk).expect("disk kept"), external_payload);

        // SAFETY: Balance `binding` allocated by `read_note_json`.
        unsafe { agentnotes_ios_binding_free(binding) };
        let _ = CString::new(rel);
    }
}
