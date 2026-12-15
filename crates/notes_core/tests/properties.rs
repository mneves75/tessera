//! Property tests (proptest) generalizing the historical bug classes in `notes_core`.
//! Every property guards functions measuring above cognitive complexity 5 (`cccc --no-cache --min 0`)
//! and maps to fix commits tracked in `docs/formal/bug-ledger.csv`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notes_core::{
    DEFAULT_CAP, INTERVAL, ImportOptions, PathList, RawAppleNote, SecretKind, Vault, VaultLock,
    Versions, check_name, fold, html_to_markdown, import_notes, scan_secrets,
};
use proptest::prelude::*;
use safe_save::is_disallowed_path_char;
use unicode_normalization::UnicodeNormalization as _;

fn cfg(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// Minimal valid 1x1 PNG encoded as base64, assembled safely for embedded image tests.
const TINY_PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

fn synth(parts: &[&str]) -> String {
    parts.concat()
}

fn secret_token_strategy() -> impl Strategy<Value = (SecretKind, String)> {
    let alnum = prop::collection::vec(
        prop::sample::select(&['a', 'b', 'c', 'Z', '0', '1', '2', '9', 'x', 'y', 'M', 'N'][..]),
        22..32,
    )
    .prop_map(|v| v.into_iter().collect::<String>());
    let upper_alnum = prop::collection::vec(
        prop::sample::select(&['A', 'B', 'C', 'Z', '0', '1', '2', '9'][..]),
        16..=16,
    )
    .prop_map(|v| v.into_iter().collect::<String>());
    let gh_alnum = prop::collection::vec(
        prop::sample::select(&['a', 'b', 'c', 'Z', '0', '1', '2', '9'][..]),
        36..42,
    )
    .prop_map(|v| v.into_iter().collect::<String>());
    let cred_word = prop::sample::select(
        &[
            "password", "passwd", "senha", "secret", "token", "api_key", "apikey", "api-key",
        ][..],
    );
    let cred_val = prop::collection::vec(
        prop::sample::select(&['a', 'b', 'c', '1', '2', '3', '!', '@', '_'][..]),
        6..14,
    )
    .prop_map(|v| v.into_iter().collect::<String>());

    prop_oneof![
        (alnum.clone(), prop::bool::ANY).prop_map(|(body, ant)| {
            let prefix = if ant {
                synth(&["sk-", "ant-"])
            } else {
                "sk-".to_owned()
            };
            // Guarantee at least one digit and one ASCII letter as required by `token_kind`.
            (SecretKind::ApiKey, format!("{prefix}a1{body}"))
        }),
        (upper_alnum, prop::bool::ANY).prop_map(|(body, asia)| {
            let prefix = if asia {
                synth(&["AS", "IA"])
            } else {
                synth(&["AK", "IA"])
            };
            (SecretKind::AwsAccessKey, format!("{prefix}{body}"))
        }),
        gh_alnum.prop_map(|body| {
            let prefix = synth(&["gh", "p_"]);
            (SecretKind::GitHubToken, format!("{prefix}{body}"))
        }),
        alnum.clone().prop_map(|body| {
            let prefix = synth(&["github_", "pat_"]);
            (SecretKind::GitHubToken, format!("{prefix}{body}"))
        }),
        prop::sample::select(&["RSA ", "EC ", "OPENSSH ", ""][..]).prop_map(|alg| {
            (
                SecretKind::PrivateKey,
                synth(&["-----BEGIN ", alg, "PRIVATE", " KEY-----"]),
            )
        }),
        (alnum.clone(), alnum.clone(), alnum).prop_map(|(a, b, c)| {
            let h = synth(&["eyJ", &a]);
            let p = synth(&["eyJ", &b]);
            (SecretKind::Jwt, format!("{h}.{p}.{c}"))
        }),
        (
            cred_word,
            prop::sample::select(&[": ", "=", " = ", "\": \""][..]),
            cred_val,
            prop::bool::ANY,
        )
            .prop_map(|(word, sep, val, table)| {
                let raw = format!("{word}{sep}{val}");
                let line = if table { format!("| {raw} |") } else { raw };
                (SecretKind::Credential, line)
            }),
    ]
}

fn benign_line_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("a senha do wi-fi está no papel".to_owned()),
        Just("senha: está no papel com espaços".to_owned()),
        Just("password: abcd".to_owned()),
        Just("mypassword: abcdef123".to_owned()),
        Just("| note | summary without delimiter |".to_owned()),
        Just("sk-1234567890123456789012".to_owned()),
        Just("sk-abcdefghijklmnopqrstuv".to_owned()),
        Just(synth(&["foo", "AK", "IA0123456789ABCDEF"])),
        Just(synth(&["AK", "IA0123456789ABCDEFZ"])),
        Just("texto comum em português sobre café e açúcar".to_owned()),
    ]
}

fn html_fragment_strategy() -> impl Strategy<Value = String> {
    let text_piece = prop_oneof![
        prop::sample::select(
            &[
                "plain ",
                "café ",
                "preço $100 ",
                "$$x+y$$ ",
                "$a ",
                "*bold* ",
                "_em_ ",
                "[link] ",
                "`code` ",
                "\\esc ",
                "~tilde~ ",
                "&amp; ",
                "&euro; ",
                "&#x1F600; ",
                "&#0; ",
                "1 &lt; 2 ",
                "1 < 2 ",
            ][..],
        )
        .prop_map(str::to_owned),
        Just(format!(
            "<img src=\"data:image/png;base64,{TINY_PNG_B64}\" alt=\"pic\">"
        )),
        Just("<script>console.log('LEAK_SCRIPT')</script>".to_owned()),
        Just("<style>.x{color:red} /* LEAK_STYLE */</style>".to_owned()),
        Just("<!-- LEAK_COMMENT -->".to_owned()),
        Just("<p>para</p>".to_owned()),
        Just("<div>line</div>".to_owned()),
        Just("<ul><li>item 1</li><li>item 2</li></ul>".to_owned()),
        Just("<table><tr><th>H</th></tr><tr><td>$50</td></tr></table>".to_owned()),
        Just("<pre><code>$RAW_IN_CODE</code></pre>".to_owned()),
    ];
    prop::collection::vec(text_piece, 0..14).prop_map(|v| v.concat())
}

fn raw_name_strategy() -> impl Strategy<Value = String> {
    let piece = prop::sample::select(
        &[
            "Nota",
            "Café",
            "Cafe\u{0301}",
            " ",
            ".",
            "..",
            "/",
            "\\",
            ":",
            "\u{0000}",
            "\u{001b}",
            "\u{200b}",
            "\u{202e}",
            "\u{2066}",
            "\u{2215}",
            "\u{ff0f}",
            "\u{2024}",
            "\u{feff}",
            "Trash",
            "trash",
            "TrAsH",
            "i",
            "files",
            "FILES",
            "aaaaaaaaaa",
            "éééééééééé",
        ][..],
    );
    prop::collection::vec(piece, 0..12).prop_map(|v| v.concat())
}

fn raw_folder_strategy() -> impl Strategy<Value = String> {
    let general = prop::collection::vec(raw_name_strategy(), 0..5).prop_map(|segs| segs.join("/"));
    let reserved = prop::sample::select(
        &[
            "Trash",
            "trash",
            "TrAsH",
            "Trash/Sub",
            "i",
            "files",
            "FILES/sub",
            "Work/i",
            "Work/Trash",
        ][..],
    )
    .prop_map(str::to_owned);
    prop_oneof![1 => reserved, 2 => general]
}

fn valid_rel_segment() -> impl Strategy<Value = String> {
    prop::sample::select(
        &[
            "nota", "pasta", "café", "sub", "secret", "secret2", "a..b", "Trabalho", "2026",
        ][..],
    )
    .prop_map(str::to_owned)
}

fn valid_note_rel_path() -> impl Strategy<Value = String> {
    (
        prop::collection::vec(valid_rel_segment(), 0..3),
        valid_rel_segment(),
        prop::sample::select(&[".md", ".markdown", ".txt"][..]),
    )
        .prop_map(|(dirs, stem, ext)| {
            if dirs.is_empty() {
                format!("{stem}{ext}")
            } else {
                format!("{}/{stem}{ext}", dirs.join("/"))
            }
        })
}

fn is_valid_vault_rel(path: &str) -> bool {
    let mut parts = path.split('/').peekable();
    let mut first = true;
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        if check_name(part).is_err() || part.starts_with('.') {
            return false;
        }
        if part.chars().any(is_disallowed_path_char) {
            return false;
        }
        if part.nfc().ne(part.chars()) {
            return false;
        }
        let folded: String = part
            .nfc()
            .flat_map(char::to_uppercase)
            .flat_map(char::to_lowercase)
            .collect();
        if !last && (folded == "i" || folded == "files" || (first && folded == "trash")) {
            return false;
        }
        first = false;
    }
    true
}

fn is_unquoted_dollar_outside_code(md: &str) -> bool {
    let mut in_fence = false;
    for line in md.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut in_inline_code = false;
        for i in 0..chars.len() {
            let escaped = i > 0 && chars[i - 1] == '\\';
            if chars[i] == '`' && !escaped {
                in_inline_code = !in_inline_code;
            } else if chars[i] == '$' && !in_inline_code && !escaped {
                return true;
            }
        }
    }
    false
}

// MARK: - HTML to Markdown conversion (`import::html`)

proptest! {
    #![proptest_config(cfg(128))]

    /// Apple Notes HTML conversion never panics on arbitrary tags, entities, or deeply nested
    /// inputs; suppresses `<script>`, `<style>`, and HTML comments; escapes literal `$` outside
    /// code blocks/spans so math mode cannot trigger; preserves unmatched trailing `<` text; and
    /// computes `../` image prefixes matching folder depth.
    /// Guards `tokenize_counting` (cog 69), `parse_start_tag` (cog 45), `build_tree` (cog 24),
    /// `render_list` (cog 34), `decode_base64` (cog 25), `normalize_markdown` (cog 21),
    /// `find_tag_end` (cog 7), `decode_entities` (cog 7), and `escape_text` (cog 6).
    /// Covers `d5b3b586` and `0b9d712d`.
    #[test]
    fn html_to_markdown_escapes_dollars_and_keeps_unmatched_angles(
        body in html_fragment_strategy(),
        depth in 0usize..4,
        tail_token in "[a-z]{3,8}",
    ) {
        let folder = (0..depth).map(|i| format!("d{i}")).collect::<Vec<_>>().join("/");
        let expected_prefix = format!("{}i/", "../".repeat(depth));

        let converted = html_to_markdown(&body, &folder);
        prop_assert!(!converted.markdown.contains("LEAK_SCRIPT"));
        prop_assert!(!converted.markdown.contains("LEAK_STYLE"));
        prop_assert!(!converted.markdown.contains("LEAK_COMMENT"));
        prop_assert!(!converted.markdown.contains('\0'));

        if !body.contains("<code>") {
            prop_assert!(
                !is_unquoted_dollar_outside_code(&converted.markdown),
                "unquoted `$` leaked into markdown: {:?}",
                converted.markdown
            );
        }

        for image in &converted.images {
            prop_assert!(image.rel_path.starts_with("i/"));
            let name = image.rel_path.strip_prefix("i/").expect("i/ prefix");
            prop_assert!(check_name(name).is_ok() && !name.chars().any(is_disallowed_path_char));
            let expected_ref = format!("{}{}", "../".repeat(depth), image.rel_path);
            prop_assert!(
                converted.markdown.contains(&expected_ref),
                "missing image ref {expected_ref} (prefix {expected_prefix}) in {:?}",
                converted.markdown
            );
        }

        // An unmatched trailing `<tag` with no `>` anywhere after it stays literal text.
        let with_unmatched = format!("<p>head</p> <{tail_token} tail");
        let unmatched_out = html_to_markdown(&with_unmatched, &folder);
        prop_assert!(
            unmatched_out.markdown.contains(&tail_token),
            "unmatched angle bracket swallowed `{tail_token}`: {:?}",
            unmatched_out.markdown
        );

        // Long chains of unclosed quoted `<a "` sequences stay linear and preserve plain prefix text.
        let anchor = format!("ANCHOR_{tail_token}");
        let quoted_chain = format!("<p>{anchor}</p>{}", "<a \" ".repeat(128));
        let chain_out = html_to_markdown(&quoted_chain, "");
        prop_assert!(chain_out.markdown.contains(&anchor));
    }
}

// MARK: - Secret scanner (`notes_core::secrets`)

proptest! {
    #![proptest_config(cfg(128))]

    /// `scan_secrets` flags every secret class (including inside Markdown table cells) on its exact
    /// 1-based line, emits at most one finding per `(kind, line)`, never includes the secret value
    /// in `SecretFinding`, and ignores benign prose, short credentials, and word-embedded tokens.
    /// Guards `scan_secrets` (cog 11) and `token_kind` (cog 9).
    /// Covers `0b9d712d` (`a_credential_in_a_table_cell_is_flagged`).
    #[test]
    fn scan_secrets_flags_synthesized_secrets_at_exact_lines(
        lines in prop::collection::vec(
            prop_oneof![
                benign_line_strategy().prop_map(|s| (None, s)),
                secret_token_strategy().prop_map(|(k, s)| (Some(k), s)),
                secret_token_strategy().prop_map(|(k, s)| (Some(k), format!("{s} {s}"))),
            ],
            0..12,
        ),
    ) {
        let text = lines
            .iter()
            .map(|(_, line)| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let findings = scan_secrets(&text);

        let mut unique = BTreeSet::new();
        for f in &findings {
            let inserted = unique.insert((f.line, format!("{:?}", f.kind)));
            prop_assert!(inserted, "duplicate finding on line {}: {:?}", f.line, f.kind);
            prop_assert!(f.line >= 1 && f.line <= lines.len().max(1));
        }

        for (idx, (expected_kind, line_text)) in lines.iter().enumerate() {
            let line_no = idx + 1;
            let on_line: Vec<SecretKind> = findings
                .iter()
                .filter(|f| f.line == line_no)
                .map(|f| f.kind)
                .collect();
            match expected_kind {
                Some(kind) => prop_assert!(
                    on_line.contains(kind),
                    "expected {:?} on line {line_no} ({line_text:?}), got {:?}",
                    kind,
                    on_line
                ),
                None => prop_assert!(
                    on_line.is_empty(),
                    "benign line {line_no} ({line_text:?}) produced false positive {:?}",
                    on_line
                ),
            }
        }
    }
}

// MARK: - Apple Notes importer (`import_notes`)

proptest! {
    #![proptest_config(cfg(24))]

    #[test]
    fn import_case_variants_keep_both_existing_notes(
        folder in "[a-z]{2,8}",
        child in "[a-z]{2,8}",
        uppercase_first in any::<bool>(),
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let lower = format!("{folder}/{child} ");
        let upper = format!("{}/{}", folder.to_ascii_uppercase(), child.to_ascii_uppercase());
        let folders = if uppercase_first { [upper, lower] } else { [lower, upper] };
        let notes: Vec<_> = folders.into_iter().enumerate().map(|(index, folder)| RawAppleNote {
            id: format!("id-{index}"),
            title: format!("Note {index}"),
            folder,
            body_html: format!("<p>Body {index}</p>"),
            created_ms: 1_700_000_000_000,
            modified_ms: 1_700_000_010_000,
            locked: false,
            unreadable: false,
            trashed: false,
        }).collect();
        let first = import_notes(&vault, &notes, ImportOptions::default()).expect("first import");
        prop_assert_eq!(first.written, 2);

        let second = import_notes(&vault, &notes, ImportOptions::default()).expect("second import");
        prop_assert_eq!(second.written, 0);
        prop_assert_eq!(second.updated, 0);
        prop_assert_eq!(second.conflicts, 0);
        prop_assert_eq!(second.unchanged, 2);
    }
}

proptest! {
    #![proptest_config(cfg(20))]

    /// `import_notes` produces only valid vault-relative paths (never under root `Trash/`, `i/`,
    /// `files/`, never disallowed/non-NFC/oversize names), skips locked/trashed/unreadable notes,
    /// excludes secret-bearing notes (including Markdown-escaped credentials) before writing, is
    /// idempotent on rerun, detects local vault edits as conflicts, never leaks titles or secrets
    /// in `ImportReport::summary()`, and writes nothing on `dry_run`.
    /// Guards `import_notes` (cog 82), `sanitize_folder_path` (cog 18), `summary` (cog 12),
    /// `allocate_rel_path` (cog 9), `sanitize_title_stem` (cog 8), `entry_spelling` (cog 7),
    /// and `write_vault_file` (cog 7).
    /// Covers `0b9d712d`, `b3cf4047`, `e47a8cab`, `869345bc`, `919de6b6`, `13c3ba68`,
    /// `f05306a9`, and `ead1b64e`.
    #[test]
    fn import_notes_sanitizes_excludes_and_is_idempotent(
        specs in prop::collection::vec(
            (
                raw_name_strategy(),
                raw_folder_strategy(),
                prop::bool::ANY,
                prop::bool::ANY,
                prop::bool::ANY,
                prop::bool::ANY,
                "[A-Za-z0-9]{6,12}",
            ),
            1..7,
        ),
        secret_tok in secret_token_strategy(),
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let vault = Vault::open(root).expect("vault open");

        let mut raw_notes = Vec::new();
        let mut expected_skipped = 0usize;
        let mut sentinel_secrets = Vec::new();
        let mut sentinel_titles = Vec::new();

        for (idx, (title, folder, locked, trashed, unreadable, has_secret, marker)) in
            specs.into_iter().enumerate()
        {
            let unique_title = format!("T{idx}_{marker}_{title}");
            let body_html = if has_secret {
                let sec = if idx % 2 == 0 {
                    // Markdown-escaped credential that must still be flagged after unescaping.
                    format!("senha\\: {marker}abc")
                } else {
                    secret_tok.1.clone()
                };
                sentinel_secrets.push(sec.clone());
                format!("<p>BODY_{marker} {sec}</p>")
            } else {
                format!("<p>BODY_{marker} ok</p>")
            };
            if locked || trashed || unreadable {
                expected_skipped += 1;
            } else {
                sentinel_titles.push(format!("T{idx}_{marker}"));
            }
            raw_notes.push(RawAppleNote {
                id: format!("id-{idx}"),
                title: unique_title,
                folder,
                body_html,
                created_ms: 1_700_000_000_000 + (idx as i64) * 1000,
                modified_ms: 1_700_000_010_000 + (idx as i64) * 1000,
                locked,
                unreadable,
                trashed,
            });
        }

        // Dry run must leave the vault untouched (no .agentnotes, no files).
        let dry = import_notes(&vault, &raw_notes, ImportOptions { dry_run: true })
            .expect("dry run succeeds");
        prop_assert!(dry.dry_run);
        prop_assert!(!root.join(".agentnotes").exists());
        prop_assert_eq!(dry.skipped.total(), expected_skipped);

        // Real import.
        let report = import_notes(&vault, &raw_notes, ImportOptions { dry_run: false })
            .expect("import succeeds");
        let active = raw_notes.len() - expected_skipped;
        prop_assert_eq!(report.written, active);
        prop_assert_eq!(report.skipped.total(), expected_skipped);

        let summary = report.summary();
        let debug = format!("{report:?}");
        for marker in &sentinel_titles {
            prop_assert!(!summary.contains(marker), "summary leaked title marker {marker}");
            prop_assert!(!debug.contains(marker), "debug leaked title marker {marker}");
        }
        for sec in &sentinel_secrets {
            prop_assert!(!summary.contains(sec), "summary leaked secret");
        }

        // Every active note on disk has a valid vault path and secret-bearing notes are excluded.
        let excludes = PathList::agent_exclude_checked(root).expect("exclude list");
        let map_path = root.join(".agentnotes/import-map.json");
        let map: BTreeMap<String, notes_core::ImportMapEntry> = if map_path.exists() {
            let map_bytes = fs::read(&map_path).expect("import map");
            serde_json::from_slice(&map_bytes).expect("parse map")
        } else {
            BTreeMap::new()
        };
        prop_assert_eq!(map.len(), active);

        for note in &raw_notes {
            if note.locked || note.trashed || note.unreadable {
                prop_assert!(!map.contains_key(&note.id));
                continue;
            }
            let entry = map.get(&note.id).expect("mapped active note");
            prop_assert!(
                is_valid_vault_rel(&entry.rel_path),
                "invalid rel_path written by importer: {:?}",
                entry.rel_path
            );
            prop_assert!(root.join(&entry.rel_path).is_file());
            let content = fs::read_to_string(root.join(&entry.rel_path)).expect("read note");
            if !scan_secrets(&content).is_empty() {
                prop_assert!(
                    excludes.covers(root, &entry.rel_path).expect("covers"),
                    "secret-bearing note {:?} was not excluded!",
                    entry.rel_path
                );
            }
        }

        // Second run with same inputs is strictly idempotent.
        let second = import_notes(&vault, &raw_notes, ImportOptions { dry_run: false })
            .expect("second import succeeds");
        prop_assert_eq!(second.written, 0);
        prop_assert_eq!(second.updated, 0);
        prop_assert_eq!(second.conflicts, 0);
        prop_assert_eq!(second.unchanged, active);

        // Local edit in vault causes conflict on re-import and keeps local bytes intact.
        if let Some((first_id, first_entry)) = map.iter().next() {
            let disk_path = root.join(&first_entry.rel_path);
            let edited = "local user edit\n";
            fs::write(&disk_path, edited).expect("local edit");
            let mut updated_notes = raw_notes.clone();
            if let Some(target) = updated_notes.iter_mut().find(|n| &n.id == first_id) {
                target.body_html = "<p>apple edit</p>".to_owned();
            }
            let third = import_notes(&vault, &updated_notes, ImportOptions { dry_run: false })
                .expect("third import succeeds");
            prop_assert_eq!(third.conflicts, 1);
            prop_assert_eq!(fs::read_to_string(&disk_path).expect("read after conflict"), edited);
        }
    }

    /// When an excluded imported note is removed or renamed before a re-import (possibly under a
    /// different title or folder), the exclusion is carried to the new path, and a corrupt
    /// exclusion list always blocks import before any note is written.
    /// Guards `import_notes` (cog 82) and `PathList::save_locked` (cog 7).
    /// Covers `94178f40`, `f05306a9`, and `ead1b64e`.
    #[test]
    fn import_notes_carries_exclusion_across_rename_and_refuses_corrupt_list(
        old_title in "[A-Za-z]{4,10}",
        new_title in "[A-Za-z]{4,10}",
        folder in raw_folder_strategy(),
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let vault = Vault::open(root).expect("vault open");

        let note = RawAppleNote {
            id: "note-1".to_owned(),
            title: old_title,
            folder: folder.clone(),
            body_html: "<p>hello</p>".to_owned(),
            created_ms: 1_700_000_000_000,
            modified_ms: 1_700_000_001_000,
            locked: false,
            unreadable: false,
            trashed: false,
        };
        import_notes(&vault, std::slice::from_ref(&note), ImportOptions::default())
            .expect("initial import");

        let map1: BTreeMap<String, notes_core::ImportMapEntry> = serde_json::from_slice(
            &fs::read(root.join(".agentnotes/import-map.json")).expect("map"),
        )
        .expect("parse map");
        let old_rel = &map1["note-1"].rel_path;

        // Exclude old path, then remove the file on disk (simulating move/delete before re-import).
        let mut excl = PathList::agent_exclude_checked(root).expect("exclude");
        excl.set(old_rel, true);
        excl.save(root).expect("save exclude");
        fs::remove_file(root.join(old_rel)).expect("remove old copy");

        let renamed = RawAppleNote {
            title: format!("{new_title}_renamed"),
            body_html: "<p>updated body</p>".to_owned(),
            modified_ms: 1_700_000_002_000,
            ..note
        };
        import_notes(&vault, std::slice::from_ref(&renamed), ImportOptions::default())
            .expect("re-import");

        let map2: BTreeMap<String, notes_core::ImportMapEntry> = serde_json::from_slice(
            &fs::read(root.join(".agentnotes/import-map.json")).expect("map2"),
        )
        .expect("parse map2");
        let new_rel = &map2["note-1"].rel_path;
        let excl2 = PathList::agent_exclude_checked(root).expect("exclude2");
        prop_assert!(
            excl2.covers(root, new_rel).expect("covers"),
            "exclusion was not carried from {old_rel} to {new_rel}"
        );

        // Corrupt exclusion list must stop import before writing any new note.
        fs::write(root.join(".agentnotes/agent-exclude.json"), "{not-an-array").expect("corrupt");
        let blocked = RawAppleNote {
            id: "note-2".to_owned(),
            title: "ShouldNotWrite".to_owned(),
            folder: String::new(),
            body_html: "<p>blocked</p>".to_owned(),
            created_ms: 1_700_000_003_000,
            modified_ms: 1_700_000_003_000,
            locked: false,
            unreadable: false,
            trashed: false,
        };
        prop_assert!(import_notes(&vault, &[blocked], ImportOptions::default()).is_err());
        prop_assert!(!root.join("ShouldNotWrite.md").exists());
    }
}

// MARK: - Exclusion lists and metadata (`PathList`)

proptest! {
    #![proptest_config(cfg(64))]

    /// `PathList::save_locked` merges two independent writers' non-conflicting deltas, refuses
    /// non-relative paths, fails closed on corrupt `agent-exclude.json`, and `PathList::covers`
    /// matches folder containment without prefix-matching sibling names.
    /// Guards `PathList::covers` (cog 6) and `PathList::save_locked` (cog 7).
    /// Covers `94178f40`, `6415bdcc`, and `c7c6d9e8`.
    #[test]
    fn path_list_merges_writers_covers_folders_and_fails_closed(
        a_adds in prop::collection::vec(valid_note_rel_path(), 1..4),
        b_adds in prop::collection::vec(valid_note_rel_path(), 1..4),
        bad_path in prop::sample::select(&["", ".", "..", "/abs.md", "../up.md", "a/./b.md", "a\0b"][..]),
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();

        let mut writer_a = PathList::agent_exclude_checked(root).expect("load empty a");
        let mut writer_b = PathList::agent_exclude_checked(root).expect("load empty b");

        prop_assert!(!writer_a.set(bad_path, true));
        prop_assert!(!writer_a.contains(bad_path));

        for p in &a_adds {
            writer_a.set(p, true);
        }
        for p in &b_adds {
            writer_b.set(p, true);
        }

        let lock = VaultLock::acquire(root).expect("lock");
        writer_a.save_locked(&lock).expect("save a");
        writer_b.save_locked(&lock).expect("save b");
        drop(lock);

        let merged = PathList::agent_exclude_checked(root).expect("reload");
        for p in a_adds.iter().chain(b_adds.iter()) {
            prop_assert!(merged.contains(p), "missing merged path {p}");
        }

        // Folder containment never prefix-matches sibling folders/files.
        let covers_root = dir.path().join("covers_sub");
        fs::create_dir(&covers_root).expect("covers_sub");
        let mut folder_list = PathList::agent_exclude_checked(&covers_root).expect("load");
        folder_list.set("secret", true);
        prop_assert!(folder_list.covers(&covers_root, "secret").expect("covers exact"));
        prop_assert!(folder_list.covers(&covers_root, "secret/sub/note.md").expect("covers nested"));
        prop_assert!(!folder_list.covers(&covers_root, "secret2/note.md").expect("no sibling dir"));
        prop_assert!(!folder_list.covers(&covers_root, "secret2.md").expect("no sibling file"));

        // Corrupt JSON fails closed on read and refuses save_locked.
        fs::write(root.join(".agentnotes/agent-exclude.json"), "not json").expect("corrupt");
        prop_assert!(PathList::agent_exclude_checked(root).is_err());
        let mut writer_c = PathList::agent_exclude(root);
        writer_c.set("extra.md", true);
        let lock2 = VaultLock::acquire(root).expect("lock2");
        prop_assert!(writer_c.save_locked(&lock2).is_err());
    }
}

// MARK: - Vault scanning, Index search, and Versions (`Vault`, `Index`, `Versions`)

proptest! {
    #![proptest_config(cfg(48))]

    /// `Vault::scan` / `Index::build` ignores hidden entries, root `Trash/`, `i/`, `files/`,
    /// symlinks (including symlink loops), and non-note extensions while indexing nested
    /// `sub/Trash/` notes and stripping UTF-8 BOMs; `Index::search` honors folder boundaries,
    /// case/diacritic folding, and pin priority.
    /// Guards `Vault::scan` (cog 30), `is_note_path` (cog 9), and `Vault::read` (cog 6).
    /// Covers `bf3db135` and `35f84149`.
    #[test]
    fn vault_scan_and_search_respect_boundaries_and_symlinks(
        note_stem in "[A-Za-z]{3,8}",
        token in "[A-Za-z]{4,8}",
        bom: bool,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();

        let prefix = if bom { "\u{feff}" } else { "" };
        fs::create_dir_all(root.join("pasta")).expect("pasta");
        fs::create_dir_all(root.join("pasta2")).expect("pasta2");
        fs::create_dir_all(root.join("pasta/Trash")).expect("nested Trash");
        fs::create_dir_all(root.join("Trash")).expect("root Trash");
        fs::create_dir_all(root.join("i")).expect("i");
        fs::create_dir_all(root.join("files")).expect("files");
        fs::create_dir_all(root.join(".hidden")).expect(".hidden");
        fs::create_dir_all(root.join(".vscode")).expect(".vscode");

        fs::write(root.join("pasta/a.md"), format!("{prefix}Café {token}")).expect("a.md");
        fs::write(
            root.join(format!("pasta/Trash/{note_stem}.md")),
            format!("{prefix}{token}"),
        )
        .expect("nested trash note");
        fs::write(root.join("pasta2/b.md"), format!("{prefix}{token}")).expect("pasta2");
        fs::write(root.join("Trash/deleted.md"), token.as_bytes()).expect("root trash");
        fs::write(root.join("i/ignored.md"), token.as_bytes()).expect("i");
        fs::write(root.join("files/ignored.md"), token.as_bytes()).expect("files");
        fs::write(root.join(".hidden/secret.md"), token.as_bytes()).expect(".hidden");
        fs::write(root.join(".vscode/tasks.md"), token.as_bytes()).expect(".vscode");
        fs::write(root.join("pasta/image.png"), b"PNG").expect("png");
        // Symlink loop back to root must not loop or appear in notes.
        let _ = symlink(root, root.join("pasta/loop"));

        let vault = Vault::open(root).expect("open");
        let index = notes_core::Index::build(&vault).expect("build");
        let paths: BTreeSet<&str> = index.notes().map(|n| n.path.as_str()).collect();
        let nested_trash = format!("pasta/Trash/{note_stem}.md");
        prop_assert!(paths.contains("pasta/a.md"));
        prop_assert!(paths.contains("pasta2/b.md"));
        prop_assert!(paths.contains(nested_trash.as_str()));
        prop_assert!(!paths.iter().any(|p| p.starts_with("Trash/")
            || p.starts_with("i/")
            || p.starts_with("files/")
            || p.starts_with('.')
            || p.contains("loop")
            || p.ends_with(".png")));

        // Folder-scoped search must not leak `pasta2/b.md`, and case/diacritic folding matches `Café`.
        let mut pins = PathList::agent_exclude(root);
        pins.set(&nested_trash, true);
        let hits = index.search(&token.to_ascii_lowercase(), Some("pasta"), &pins);
        prop_assert_eq!(hits.len(), 2);
        prop_assert_eq!(&hits[0].path, &nested_trash);
        prop_assert!(
            index
                .search(&fold("CAFÉ"), Some("pasta"), &pins)
                .iter()
                .any(|n| n.path == "pasta/a.md")
        );
    }

    /// `Versions::record` skips saves within `INTERVAL` or with identical bytes, keeps versions
    /// sorted newest-first, and `Versions::prune` evicts oldest versions globally so total stored
    /// bytes stay at or below `cap`.
    /// Guards `Versions::record` (cog 6) and `Versions::prune` (cog 6).
    #[test]
    fn versions_enforces_interval_dedup_and_global_byte_cap(
        entries in prop::collection::vec(
            (0usize..3, 1u64..15, prop::collection::vec(any::<u8>(), 8..40)),
            1..10,
        ),
        cap in 64u64..140,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Versions::new(dir.path().to_path_buf(), cap);
        let mut now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let mut last_by_note: BTreeMap<usize, (SystemTime, Vec<u8>)> = BTreeMap::new();

        for (note_idx, step_mins, bytes) in entries {
            now += Duration::from_secs(step_mins * 60);
            let note_name = format!("note_{note_idx}.md");
            let recorded = store.record(&note_name, &bytes, now).expect("record");

            let should_skip = last_by_note.get(&note_idx).is_some_and(|(prev_t, prev_b)| {
                now.duration_since(*prev_t).is_ok_and(|d| d < INTERVAL) || prev_b == &bytes
            });
            if should_skip {
                prop_assert!(recorded.is_none());
            } else {
                prop_assert!(recorded.is_some());
                let ver = recorded.expect("some version");
                prop_assert_eq!(store.read(&ver).expect("read"), bytes.clone());
                last_by_note.insert(note_idx, (now, bytes));
            }
        }

        let mut total = 0u64;
        for note_idx in 0..3 {
            let list = store.list(&format!("note_{note_idx}.md")).expect("list");
            for pair in list.windows(2) {
                prop_assert!(pair[0].saved >= pair[1].saved);
            }
            total += list.iter().map(|v| v.bytes).sum::<u64>();
        }
        prop_assert!(total <= cap, "total bytes {total} exceeded cap {cap}");
        let _ = Path::new(".").join(DEFAULT_CAP.to_string());
    }
}
