//! Property tests (proptest) generalizing the historical bug classes in `run_workspace`.
//! Every property guards functions measuring above cognitive complexity 5 (`cccc --no-cache --min 0`)
//! and maps to fix commits tracked in `docs/formal/bug-ledger.csv`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::symlink;
use std::time::{Duration, UNIX_EPOCH};

use proptest::prelude::*;
use run_workspace::{
    ChangeKind, ConflictCause, Document, Error, ExcludeSet, MAX_CHANGED_BYTES, MAX_CHANGED_FILES,
    MAX_RUN_AGE, PathError, RelPath, RunWorkspace, Scope, SecretKind, count, scan_secrets, sweep,
    trash_context,
};
use safe_save::is_disallowed_path_char;
use unicode_normalization::UnicodeNormalization as _;

fn cfg(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

fn synth(parts: &[&str]) -> String {
    parts.concat()
}

fn is_trash_folded(name: &str) -> bool {
    name.nfc()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .eq("trash".chars())
}

fn expected_rel_path_valid(path: &str) -> bool {
    if path.is_empty() || path.contains('\0') || path.starts_with('/') {
        return false;
    }
    if path.chars().any(is_disallowed_path_char) || path.nfc().ne(path.chars()) {
        return false;
    }
    for (idx, part) in path.split('/').enumerate() {
        if matches!(part, "" | "." | "..") || part.starts_with('.') {
            return false;
        }
        if idx == 0 && is_trash_folded(part) {
            return false;
        }
    }
    true
}

fn secret_line_strategy() -> impl Strategy<Value = (SecretKind, String)> {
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
        30..38,
    )
    .prop_map(|v| v.into_iter().collect::<String>());
    let cred_val = prop::collection::vec(
        prop::sample::select(&['a', 'b', 'c', '1', '2', '3', '_', '-'][..]),
        3..10,
    )
    .prop_map(|v| v.into_iter().collect::<String>());

    prop_oneof![
        alnum.clone().prop_map(|body| (
            SecretKind::AnthropicKey,
            format!("{}{body}", synth(&["sk-", "ant-"]))
        )),
        alnum
            .clone()
            .prop_map(|body| (SecretKind::OpenAiKey, format!("sk-{body}"))),
        upper_alnum.prop_map(|body| (
            SecretKind::AwsAccessKey,
            format!("{}{body}", synth(&["AK", "IA"]))
        )),
        gh_alnum.prop_map(|body| (
            SecretKind::GithubToken,
            format!("{}{body}", synth(&["gh", "p_"]))
        )),
        alnum.clone().prop_map(|body| (
            SecretKind::GithubToken,
            format!("{}{body}", synth(&["github_", "pat_"]))
        )),
        prop::sample::select(&["RSA ", "EC ", "OPENSSH ", ""][..]).prop_map(|alg| (
            SecretKind::PrivateKey,
            synth(&["-----BEGIN ", alg, "PRIVATE", " KEY-----"])
        )),
        (alnum.clone(), alnum.clone(), alnum).prop_map(|(a, b, c)| {
            let h = synth(&["eyJ", &a]);
            let p = synth(&["eyJ", &b]);
            (SecretKind::Jwt, format!("{h}.{p}.{c}"))
        }),
        (
            prop::sample::select(&["password", "senha", "Password", "SENHA"][..]),
            prop::sample::select(&[": ", "=", " = ", "\": \""][..]),
            cred_val,
        )
            .prop_map(|(w, sep, v)| (SecretKind::Password, format!("{w}{sep}{v}"))),
    ]
}

fn benign_line_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("plain prose without secrets".to_owned()),
        Just(synth(&["foo", "AK", "IA0123456789ABCDEF"])),
        Just(synth(&["AK", "IA0123456789ABCDEFZ"])),
        Just("xeyJabcdefghij.eyJklmnopqrst.uvwxyz0123".to_owned()),
        Just("mypassword: abcdef".to_owned()),
        Just("password: ab".to_owned()),
        Just("sk-short123".to_owned()),
    ]
}

// MARK: - RelPath and ExcludeSet (`exclude.rs`)

proptest! {
    #![proptest_config(cfg(256))]

    /// `RelPath::new` accepts NFC relative paths without traversal, hidden segments, disallowed
    /// controls/bidi/lookalikes, or root spellings that Unicode-case-fold to `Trash`; `RelPath`
    /// round-trips through JSON; and `ExcludeSet::contains` matches folder containment without
    /// prefix-matching sibling names.
    /// Guards `RelPath::new` (cog 9) and `ExcludeSet::contains` / `entries_in` (cog 3).
    /// Covers `b3ef6134` and `96408ddf`.
    #[test]
    fn rel_path_validates_nfc_disallowed_trash_and_exclude_set(
        parts in prop::collection::vec(
            prop::sample::select(
                &[
                    "nota.md",
                    "pasta",
                    "secret",
                    "secret2",
                    "café",
                    "cafe\u{0301}",
                    ".hidden",
                    "..",
                    ".",
                    "",
                    "Trash",
                    "trash",
                    "TRASH",
                    "TrAsH",
                    "a\0b",
                    "x\u{202e}y",
                    "x\u{200b}y",
                    "x\u{2215}y",
                    "x\u{ff0f}y",
                    "x\u{2024}y",
                ][..],
            ),
            0..5,
        ),
        leading_slash: bool,
    ) {
        let joined = if leading_slash {
            format!("/{}", parts.join("/"))
        } else {
            parts.join("/")
        };
        let parsed = RelPath::new(&joined);
        prop_assert_eq!(parsed.is_ok(), expected_rel_path_valid(&joined), "path={:?} -> {:?}", joined, parsed);

        if let Ok(rel) = parsed {
            let json = serde_json::to_string(&rel).expect("serialize");
            let back: RelPath = serde_json::from_str(&json).expect("deserialize");
            prop_assert_eq!(back, rel);
        }

        // `sub/Trash/nota.md` is valid; root `Trash` spellings are always PathError::Trash.
        prop_assert!(RelPath::new("sub/Trash/nota.md").is_ok());
        for spelling in ["Trash", "trash", "TRASH/nota.md", "tRaSh/a.md"] {
            prop_assert_eq!(RelPath::new(spelling), Err(PathError::Trash));
        }

        // ExcludeSet containment never prefix-matches sibling paths.
        let excluded = RelPath::new("secret").expect("secret");
        let set = ExcludeSet::new([excluded.clone()]);
        prop_assert!(set.contains(&excluded));
        prop_assert!(set.contains(&RelPath::new("secret/nested.md").expect("nested")));
        prop_assert!(!set.contains(&RelPath::new("secret2").expect("secret2")));
        prop_assert!(!set.contains(&RelPath::new("secret2/nested.md").expect("secret2/nested")));
        prop_assert!(!set.contains(&RelPath::new("secret.md").expect("secret.md")));
    }
}

// MARK: - Secret scanner (`run_workspace::secrets`)

proptest! {
    #![proptest_config(cfg(128))]

    /// `run_workspace::scan_secrets` flags every secret kind on its exact 1-based line, sorts and
    /// deduplicates `(line, kind)` pairs, and rejects word-embedded or short tokens.
    /// Guards `scan_line` (cog 19).
    #[test]
    fn run_workspace_scan_secrets_flags_all_kinds_and_dedups_per_line(
        lines in prop::collection::vec(
            prop_oneof![
                benign_line_strategy().prop_map(|s| (None, s)),
                secret_line_strategy().prop_map(|(k, s)| (Some(k), s)),
                secret_line_strategy().prop_map(|(k, s)| (Some(k), format!("{s} {s}"))),
            ],
            0..12,
        ),
    ) {
        let text = lines.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join("\n");
        let findings = scan_secrets(&text);

        // Strictly sorted and deduplicated by (line, kind).
        for pair in findings.windows(2) {
            prop_assert!(
                (pair[0].line, pair[0].kind) < (pair[1].line, pair[1].kind),
                "findings not strictly sorted/deduped: {:?}",
                findings
            );
        }

        for (idx, (expected, line_text)) in lines.iter().enumerate() {
            let line_no = idx + 1;
            let on_line: Vec<SecretKind> = findings
                .iter()
                .filter(|f| f.line == line_no)
                .map(|f| f.kind)
                .collect();
            match expected {
                Some(kind) => prop_assert!(
                    on_line.contains(kind),
                    "expected {:?} on line {line_no} ({line_text:?}), got {:?}",
                    kind,
                    on_line
                ),
                None => prop_assert!(
                    on_line.is_empty(),
                    "benign line {line_no} ({line_text:?}) produced {:?}",
                    on_line
                ),
            }
        }
    }
}

// MARK: - Vault snapshot planning & attachment resolution (`snapshot.rs`)

proptest! {
    #![proptest_config(cfg(32))]

    /// `RunWorkspace::from_vault` and `count` agree; hidden files, `Trash/`, symlinks, and
    /// excluded notes never enter the snapshot; attachments used only by excluded or trashed notes
    /// (with `trash_context`) stay out; an attachment outside a `Folder`/`Note` scope comes along
    /// only when an in-scope non-excluded note links it via Markdown (never from prose/code, and
    /// never a `.md` note under `i/`); and `Folder("pasta")` never leaks `pasta2/`.
    /// Guards `plan` (cog 8), `walk_into` (cog 24), `walk_trash_notes` (cog 9), and
    /// `orphaned_attachments` (cog 16).
    /// Covers `f174edf2`, `18e7e075`, `9190d045`, `96408ddf`, `b3ef6134`, `144a414d`,
    /// `796bb54b`, `f0bac761`, `6cf4b412`, `4dfd2866`, `85e85f27`, `104d3f6b`, and `2be34543`.
    #[test]
    fn snapshot_respects_scope_exclusions_trash_symlinks_and_attachments(
        note_body in "[a-z ]{5,20}",
        scope_kind in 0usize..3,
        allow_clone: bool,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = fs::canonicalize(dir.path()).expect("canonical");
        let vault = root.join("vault");
        let data = root.join("data");
        let outside = root.join("outside.txt");
        fs::create_dir_all(&vault).expect("vault");
        fs::create_dir_all(&data).expect("data");
        fs::write(&outside, "OUTSIDE_SECRET").expect("outside");

        fs::create_dir_all(vault.join("pasta")).expect("pasta");
        fs::create_dir_all(vault.join("pasta2")).expect("pasta2");
        fs::create_dir_all(vault.join("i")).expect("i");
        fs::create_dir_all(vault.join("files")).expect("files");
        fs::create_dir_all(vault.join(".hidden")).expect(".hidden");
        fs::create_dir_all(vault.join("Trash")).expect("Trash");

        // Attachments
        fs::write(vault.join("i/shared.png"), b"PNG_SHARED").expect("shared");
        fs::write(vault.join("i/only_excluded.png"), b"PNG_EXCL").expect("only_excl");
        fs::write(vault.join("i/only_trashed.png"), b"PNG_TRASH").expect("only_trash");
        fs::write(vault.join("i/prose_only.png"), b"PNG_PROSE").expect("prose_only");
        fs::write(vault.join("i/note_in_i.md"), "note inside i").expect("note_in_i");
        fs::write(vault.join("files/scoped doc.pdf"), b"PDF_SCOPED").expect("scoped_doc");

        // In-scope note links shared.png and percent-encoded scoped doc.pdf with fragment,
        // mentions prose_only.png in prose & inline code (NOT a Markdown link), and links note_in_i.md.
        fs::write(
            vault.join("pasta/in_scope.md"),
            format!(
                "{note_body}\n![s](../i/shared.png)\n[d](../files/scoped%20doc.pdf#p=1)\n\
                 prose: i/prose_only.png `i/prose_only.png`\n[m](../i/note_in_i.md)\n"
            ),
        )
        .expect("in_scope");
        fs::write(
            vault.join("pasta/secret.md"),
            "![s](../i/shared.png)\n![x](../i/only_excluded.png)\n",
        )
        .expect("secret");
        fs::write(vault.join("pasta2/sibling.md"), "sibling note").expect("sibling");
        fs::write(vault.join(".hidden/secret.md"), "hidden").expect("hidden");
        fs::write(vault.join("Trash/deleted.md"), "![t](../i/only_trashed.png)\n").expect("trashed");
        trash_context::record(
            &vault,
            &vault.join("Trash/deleted.md"),
            &vault.join("pasta/deleted.md"),
        )
        .expect("trash_context");
        let _ = symlink(&outside, vault.join("pasta/sym.md"));

        let exclude = ExcludeSet::new([RelPath::new("pasta/secret.md").expect("rel")]);
        let scope = match scope_kind {
            0 => Scope::Vault,
            1 => Scope::Folder(RelPath::new("pasta").expect("pasta")),
            _ => Scope::Note(RelPath::new("pasta/in_scope.md").expect("note")),
        };

        let counted = count(&vault, &scope, &exclude).expect("count");
        let (run, report) = RunWorkspace::from_vault(&data, "run-1", &vault, &scope, &exclude)
            .expect("from_vault");
        let _ = allow_clone;

        let snap = run.snapshot_dir();
        prop_assert!(snap.join("pasta/in_scope.md").is_file());
        prop_assert!(!snap.join("pasta/secret.md").exists());
        prop_assert!(!snap.join("pasta/sym.md").exists());
        prop_assert!(!snap.join(".hidden/secret.md").exists());
        prop_assert!(!snap.join("Trash/deleted.md").exists());
        prop_assert!(!snap.join("i/only_excluded.png").exists());
        prop_assert!(!snap.join("i/only_trashed.png").exists());
        prop_assert!(snap.join("i/shared.png").is_file());
        prop_assert!(snap.join("files/scoped doc.pdf").is_file());

        // `pasta2/sibling.md`, `i/prose_only.png`, and `i/note_in_i.md` must stay out of narrowed scopes.
        if scope != Scope::Vault {
            prop_assert!(!snap.join("pasta2/sibling.md").exists());
            prop_assert!(!snap.join("i/prose_only.png").exists());
            prop_assert!(!snap.join("i/note_in_i.md").exists());
        }

        // `count()` agrees with the snapshot's note counts.
        let excluded_notes = report
            .excluded
            .iter()
            .chain(&report.hard_linked)
            .filter(|p| p.as_str().ends_with(".md"))
            .count();
        prop_assert_eq!(counted.excluded, excluded_notes);
        let kept_notes = if scope == Scope::Vault { 3 } else { 1 };
        prop_assert_eq!(counted.notes, kept_notes);

        // Fresh snapshot has an empty changeset.
        prop_assert!(run.changeset().expect("changeset").is_empty());
    }
}

// MARK: - Tessera open documents snapshot (`from_documents`)

proptest! {
    #![proptest_config(cfg(48))]

    /// `RunWorkspace::from_documents` produces unique valid `RelPath` keys for every document,
    /// places untitled documents under `untitled/`, preserves exact bytes with an empty initial
    /// changeset, and rejects any document whose path lies inside `<data>/runs/<id>`.
    /// Guards `fill_from_documents` (cog 9), `clean_name` (cog 6), and `unique_name` (cog 7).
    #[test]
    fn from_documents_sanitizes_deduplicates_and_rejects_run_paths(
        specs in prop::collection::vec(
            (
                prop::bool::ANY,
                prop::sample::select(
                    &[
                        "note.md",
                        "Trash",
                        "untitled",
                        ".hidden",
                        "..",
                        "cafe\u{0301}.txt",
                        "a\u{202e}b.md",
                    ][..],
                ),
                "[a-z0-9 ]{0,20}",
            ),
            1..7,
        ),
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        let work = dir.path().join("work");
        fs::create_dir_all(&data).expect("data");
        fs::create_dir_all(&work).expect("work");

        let docs: Vec<Document> = specs
            .iter()
            .enumerate()
            .map(|(idx, (saved, name, text))| {
                if *saved {
                    let sub = work.join(format!("d{idx}"));
                    fs::create_dir_all(&sub).expect("sub");
                    Document {
                        path: Some(sub.join(name)),
                        title: (*name).to_owned(),
                        text: text.clone(),
                    }
                } else {
                    Document {
                        path: None,
                        title: (*name).to_owned(),
                        text: text.clone(),
                    }
                }
            })
            .collect();

        let run = RunWorkspace::from_documents(&data, "doc-run", &docs).expect("from_documents");
        prop_assert_eq!(run.documents().len(), docs.len());
        prop_assert!(run.changeset().expect("changeset").is_empty());

        let mut actual_pairs: Vec<(String, String)> = Vec::new();
        for (rel, source) in run.documents() {
            let bytes = fs::read_to_string(run.snapshot_dir().join(rel.as_str())).expect("snap");
            let key = match source {
                run_workspace::DocumentSource::Untitled(t) => {
                    prop_assert!(rel.as_str().starts_with("untitled/"));
                    format!("U:{t}")
                }
                run_workspace::DocumentSource::File(p) => {
                    prop_assert!(!rel.as_str().contains('/'));
                    format!("F:{}", p.display())
                }
            };
            actual_pairs.push((key, bytes));
        }
        let mut expected_pairs: Vec<(String, String)> = docs
            .iter()
            .map(|d| match &d.path {
                Some(p) => (format!("F:{}", p.display()), d.text.clone()),
                None => (format!("U:{}", d.title), d.text.clone()),
            })
            .collect();
        actual_pairs.sort();
        expected_pairs.sort();
        prop_assert_eq!(actual_pairs, expected_pairs);

        // A document inside `<data>/runs/<id>` must be refused with Error::RealPathInRun.
        let inside_doc = Document {
            path: Some(data.join("runs/bad-run/snapshot/evil.md")),
            title: "evil".to_owned(),
            text: "x".to_owned(),
        };
        let err = RunWorkspace::from_documents(&data, "bad-run", &[inside_doc]);
        prop_assert!(matches!(err, Err(Error::RealPathInRun(_))));
    }
}

// MARK: - Changeset, Discard, Apply, Undo, and Sweep

proptest! {
    #![proptest_config(cfg(32))]

    /// `changeset` ignores planted symlinks, `.hidden` entries, and `Trash/` inside the snapshot;
    /// `discard` restores exact baseline bytes and strips all extra/symlink/hidden/`Trash/` entries;
    /// `apply` + `undo` round-trips vault, snapshot, and baseline cleanly when uncontested; `apply`
    /// preserves user edits on `UnsavedEdits` or `ChangedInVault` conflicts; and `undo` refuses any
    /// post-apply vault modification without changing anything.
    /// Guards `changeset` (cog 28), `prune` (cog 17), `walk` (cog 15), `apply` (cog 16),
    /// `apply_one` (cog 11), `undo` (cog 20), and `trash_context::{load, forget, save}` (cog 6..8).
    /// Covers `f174edf2`, `18e7e075`, `804f257c`, `20c8abbf`, `5f9dac5d`, `85e85f27`, `104d3f6b`,
    /// and `2be34543`.
    #[test]
    fn changeset_discard_apply_and_undo_preserve_invariants(
        init_a in "[a-z]{4,16}",
        init_b in "[a-z]{4,16}",
        edit_a in "[A-Z]{4,16}",
        add_c in "[0-9]{4,16}",
        delete_b: bool,
        unsaved_a: bool,
        tamper_after_apply: bool,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = fs::canonicalize(dir.path()).expect("canonical");
        let vault = root.join("vault");
        let data = root.join("data");
        let outside = root.join("outside.txt");
        fs::create_dir_all(vault.join("sub")).expect("vault/sub");
        fs::create_dir_all(&data).expect("data");
        fs::write(&outside, "OUTSIDE").expect("outside");

        fs::write(vault.join("a.md"), &init_a).expect("a");
        fs::write(vault.join("sub/b.md"), &init_b).expect("b");

        let (mut run, _) =
            RunWorkspace::from_vault(&data, "run-ops", &vault, &Scope::Vault, &ExcludeSet::default())
                .expect("from_vault");
        let snap = run.snapshot_dir();

        // Plant edits + symlinks + hidden + Trash in snapshot.
        fs::write(snap.join("a.md"), &edit_a).expect("edit a");
        fs::write(snap.join("c.md"), &add_c).expect("add c");
        if delete_b {
            fs::remove_file(snap.join("sub/b.md")).expect("del b");
        }
        let _ = symlink(&outside, snap.join("planted_link.md"));
        fs::write(snap.join(".hidden.md"), "hidden").expect("hidden");
        fs::create_dir_all(snap.join("Trash")).expect("snap Trash");
        fs::write(snap.join("Trash/x.md"), "trash").expect("snap trash file");

        let cs = run.changeset().expect("changeset");
        let by_path: BTreeMap<String, ChangeKind> = cs
            .changes
            .iter()
            .map(|c| (c.path.as_str().to_owned(), c.kind))
            .collect();
        prop_assert_eq!(by_path.get("a.md"), Some(&ChangeKind::Modified));
        prop_assert_eq!(by_path.get("c.md"), Some(&ChangeKind::Added));
        prop_assert_eq!(
            by_path.get("sub/b.md"),
            if delete_b { Some(&ChangeKind::Deleted) } else { None }
        );
        prop_assert!(!by_path.contains_key("planted_link.md"));
        prop_assert!(!by_path.contains_key(".hidden.md"));
        prop_assert!(!by_path.keys().any(|k| k.starts_with("Trash")));

        // `discard` strips all non-baseline entries and restores baseline bytes.
        run.discard().expect("discard");
        prop_assert!(!snap.join("c.md").exists());
        prop_assert!(!snap.join("planted_link.md").exists());
        prop_assert!(!snap.join(".hidden.md").exists());
        prop_assert!(!snap.join("Trash").exists());
        prop_assert_eq!(&fs::read_to_string(snap.join("a.md")).expect("a"), &init_a);
        prop_assert_eq!(&fs::read_to_string(snap.join("sub/b.md")).expect("b"), &init_b);
        prop_assert!(run.changeset().expect("after discard").is_empty());

        // Re-apply agent edits and test `apply` + `undo`.
        fs::write(snap.join("a.md"), &edit_a).expect("edit a 2");
        fs::write(snap.join("c.md"), &add_c).expect("add c 2");
        if delete_b {
            fs::remove_file(snap.join("sub/b.md")).expect("del b 2");
        }
        let cs2 = run.changeset().expect("cs2");
        let mut unsaved = BTreeSet::new();
        if unsaved_a {
            unsaved.insert(RelPath::new("a.md").expect("a.md"));
        }

        let mut report = run.apply(&cs2, &vault, &unsaved).expect("apply");
        prop_assert!(report.failed.is_empty());

        if unsaved_a {
            prop_assert_eq!(report.conflicts.len(), 1);
            prop_assert_eq!(report.conflicts[0].cause, ConflictCause::UnsavedEdits);
            prop_assert_eq!(&fs::read_to_string(vault.join("a.md")).expect("vault a"), &init_a);
            prop_assert!(vault.join("a (agente).md").is_file());
        } else {
            prop_assert!(report.conflicts.is_empty());
            prop_assert_eq!(&fs::read_to_string(vault.join("a.md")).expect("vault a"), &edit_a);
        }
        prop_assert_eq!(&fs::read_to_string(vault.join("c.md")).expect("vault c"), &add_c);
        if delete_b {
            prop_assert!(!vault.join("sub/b.md").exists());
            prop_assert!(vault.join("Trash/b.md").is_file());
        }

        if tamper_after_apply {
            fs::write(vault.join("c.md"), "user edited after apply").expect("tamper");
            let err = run.undo(&mut report.undo);
            prop_assert!(matches!(err, Err(Error::UndoRefused(_))));
            // Nothing was reverted on UndoRefused.
            prop_assert_eq!(
                fs::read_to_string(vault.join("c.md")).expect("still tampered"),
                "user edited after apply"
            );
        } else {
            run.undo(&mut report.undo).expect("undo");
            prop_assert_eq!(&fs::read_to_string(vault.join("a.md")).expect("restored a"), &init_a);
            prop_assert!(!vault.join("c.md").exists());
            prop_assert!(!vault.join("a (agente).md").exists());
            prop_assert_eq!(&fs::read_to_string(vault.join("sub/b.md")).expect("restored b"), &init_b);
            prop_assert_eq!(&fs::read_to_string(snap.join("a.md")).expect("snap a"), &init_a);
            prop_assert!(!snap.join("c.md").exists());
            prop_assert!(run.changeset().expect("after undo").is_empty());
        }
    }

    /// `sweep` removes only valid marked runs created strictly before `now - MAX_RUN_AGE`,
    /// leaving newer runs and unmarked/foreign folders untouched.
    /// Guards `sweep` (cog 6).
    #[test]
    fn sweep_removes_only_expired_marked_runs(
        ages_days in prop::collection::vec(0u64..15, 1..6),
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        let vault = dir.path().join("vault");
        fs::create_dir_all(&data).expect("data");
        fs::create_dir_all(&vault).expect("vault");

        let now_secs = 1_800_000_000u64;
        let now = UNIX_EPOCH + Duration::from_secs(now_secs);
        let cutoff = now_secs - MAX_RUN_AGE.as_secs();

        let mut expected_removed = Vec::new();
        let mut expected_kept = Vec::new();

        for (idx, days) in ages_days.iter().enumerate() {
            let id = format!("run-{idx}");
            let (run, _) = RunWorkspace::from_vault(
                &data,
                &id,
                &vault,
                &Scope::Vault,
                &ExcludeSet::default(),
            )
            .expect("create run");
            drop(run);
            let manifest_path = data.join("runs").join(&id).join("run.json");
            let mut val: serde_json::Value =
                serde_json::from_slice(&fs::read(&manifest_path).expect("read manifest"))
                    .expect("json");
            let created_at = now_secs - days * 24 * 60 * 60;
            val["created_at"] = serde_json::json!(created_at);
            fs::write(&manifest_path, serde_json::to_vec(&val).expect("ser")).expect("write");
            if created_at < cutoff {
                expected_removed.push(id);
            } else {
                expected_kept.push(id);
            }
        }

        // Foreign folder without marker must never be deleted.
        let foreign = data.join("runs/foreign-dir");
        fs::create_dir_all(&foreign).expect("foreign");
        fs::write(foreign.join("keep.txt"), "keep").expect("keep");

        expected_removed.sort();
        let removed = sweep(&data, now).expect("sweep");
        prop_assert_eq!(removed, expected_removed);
        for id in expected_kept {
            prop_assert!(data.join("runs").join(id).is_dir());
        }
        prop_assert!(foreign.join("keep.txt").is_file());
    }
}

/// `changeset` streams files above `MAX_CHANGED_BYTES` without OOM when unchanged, and fails with
/// `Error::TooManyFiles` above `MAX_CHANGED_FILES` / `Error::TooLarge` above `MAX_CHANGED_BYTES`.
/// Guards `digest` (cog 14) and `changeset` (cog 28). Covers `28ed45d9` and `df010c16`.
#[test]
fn changeset_enforces_streaming_caps_and_file_count_bounds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let vault = dir.path().join("vault");
    let data = dir.path().join("data");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(&data).expect("data");

    // Unchanged file larger than MAX_CHANGED_BYTES streams cleanly and reports empty changeset.
    let big = vec![b'a'; (MAX_CHANGED_BYTES as usize) + 4096];
    fs::write(vault.join("big.md"), &big).expect("big");
    let (run, _) = RunWorkspace::from_vault(
        &data,
        "cap-run",
        &vault,
        &Scope::Vault,
        &ExcludeSet::default(),
    )
    .expect("from_vault");
    assert!(run.changeset().expect("unchanged big").is_empty());

    // Adding a large new file above MAX_CHANGED_BYTES triggers Error::TooLarge.
    fs::write(run.snapshot_dir().join("added_big.md"), &big).expect("added_big");
    assert!(matches!(run.changeset(), Err(Error::TooLarge { .. })));
    fs::remove_file(run.snapshot_dir().join("added_big.md")).expect("rm");

    // Adding more than MAX_CHANGED_FILES files triggers Error::TooManyFiles.
    for idx in 0..=MAX_CHANGED_FILES {
        fs::write(run.snapshot_dir().join(format!("extra_{idx}.md")), "x").expect("extra");
    }
    assert!(matches!(run.changeset(), Err(Error::TooManyFiles { .. })));
}

// MARK: - Historical bug classes from the 0.8.0 security rounds (Track B, overhaul 0.9.0)

/// Paragraphs of plain prose, about `kib` KiB in all.
fn prose(kib: usize) -> String {
    "texto comum de uma nota longa.\n\n".repeat(kib * 1024 / 32)
}

proptest! {
    #![proptest_config(cfg(6))]

    /// An excluded note and an in-scope note are each read as one Markdown document however
    /// large (up to 20 MiB) and however far apart a reference link's use and definition sit:
    /// the attachment an excluded note names through a reference definition more than 1 MiB
    /// away stays out, a link inside a fenced block that spans more than 1 MiB never carries a
    /// file from outside the folder, and a real link after that block still does.
    /// Guards `scan_one_included` (cog 16) and `analyze_attachments` (cog 41), which reads
    /// excluded notes. Covers `a5052380` (windows), `87cb9a2f` and `85facc9b`.
    #[test]
    fn markdown_context_spans_the_whole_note_however_far_apart(
        lead_kib in 3200usize..3600,
        gap_kib in 1100usize..1500,
        definition_first: bool,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = fs::canonicalize(dir.path()).expect("canonical");
        let (vault, data) = (root.join("vault"), root.join("data"));
        for folder in ["pasta/i", "files"] {
            fs::create_dir_all(vault.join(folder)).expect("folder");
        }
        fs::create_dir_all(&data).expect("data");
        fs::write(vault.join("pasta/i/longe.png"), b"PNG_FAR").expect("far");
        fs::write(vault.join("files/fora.pdf"), b"PDF_OUT").expect("out");
        fs::write(vault.join("files/dentro.pdf"), b"PDF_IN").expect("in");

        // A Markdown backslash escape keeps the name out of the prose match, which decodes
        // percent escapes, so only the parsed link marks it.
        let (use_ref, definition) = ("![x][longe]\n\n", "[longe]: i/longe\\.png\n\n");
        let (first, second) = if definition_first {
            (definition, use_ref)
        } else {
            (use_ref, definition)
        };
        let secret = format!("{}{first}{}{second}", prose(lead_kib), prose(gap_kib));
        fs::write(vault.join("pasta/segredo.md"), secret).expect("secret");

        let code_line = "    let x = 1; // código dentro de um bloco cercado\n";
        let fenced = code_line.repeat(gap_kib * 1024 / code_line.len());
        let open = format!(
            "{}```rust\n{fenced}![](../files/fora.pdf)\n{fenced}```\n\n[d](../files/dentro.pdf)\n",
            prose(lead_kib)
        );
        fs::write(vault.join("pasta/aberta.md"), open).expect("open");

        let exclude = ExcludeSet::new([RelPath::new("pasta/segredo.md").expect("rel")]);
        let scope = Scope::Folder(RelPath::new("pasta").expect("pasta"));
        let (run, _) = RunWorkspace::from_vault(&data, "ctx", &vault, &scope, &exclude)
            .expect("from_vault");
        let snap = run.snapshot_dir();
        prop_assert!(snap.join("pasta/aberta.md").is_file());
        prop_assert!(!snap.join("pasta/segredo.md").exists());
        prop_assert!(!snap.join("pasta/i/longe.png").exists(), "reference split from its use");
        prop_assert!(!snap.join("files/fora.pdf").exists(), "a fenced link carried a file");
        prop_assert!(snap.join("files/dentro.pdf").is_file(), "the real link after the block");
    }
}

/// Spellings of one note name that a case- or normalization-insensitive volume opens as the
/// same file, and that full Unicode case folding in NFC holds equal.
fn trash_name_variant(name: &str, kind: usize) -> String {
    match kind {
        0 => name.to_owned(),
        1 => name.to_uppercase(),
        2 => name.to_lowercase(),
        3 => name.nfd().collect(),
        _ => name.to_uppercase().nfd().collect(),
    }
}

proptest! {
    #![proptest_config(cfg(32))]

    /// A trashed note's links resolve from the vault root and, when `trash-context.json` names
    /// its origin under any spelling that opens the very same Trash file (same inode), from that
    /// origin too: the attachment its relative link names in either folder stays out. Where the
    /// recorded spelling opens no file or another one, the origin is not borrowed and the
    /// origin-folder attachment, linked by nothing else, is carried (the twin case: a name that
    /// folds equal to the note's but is another file).
    /// Guards `trashed_note_folders` (cog 9) and `analyze_attachments` (cog 41). Covers
    /// `a5052380` (N02, inode binding) and `87cb9a2f` (symmetric folding, root union).
    #[test]
    fn a_trashed_note_keeps_its_origin_only_through_its_own_inode(
        stem in prop::sample::select(&["Nota", "Straße", "Ôlá", "résumé", "MiXeD", "ÉTÉ"][..]),
        suffix in "[a-zA-Z]{0,4}",
        kind in 0usize..6,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = fs::canonicalize(dir.path()).expect("canonical");
        let (vault, data) = (root.join("vault"), root.join("data"));
        for folder in ["pasta/i", "i", "Trash"] {
            fs::create_dir_all(vault.join(folder)).expect("folder");
        }
        fs::create_dir_all(&data).expect("data");
        fs::write(vault.join("pasta/i/a.png"), b"PNG_ORIGIN").expect("origin attachment");
        fs::write(vault.join("i/a.png"), b"PNG_ROOT").expect("root attachment");
        fs::write(vault.join("aberta.md"), "nada").expect("open note");

        // Kind 5 records the origin for a twin: another Trash file whose name folds equal
        // (dotless `ı` against `i`) but that APFS, like a case-sensitive volume, keeps apart.
        let twin = kind == 5;
        let name = format!("{stem}{suffix}{}.md", if twin { "i" } else { "" });
        let trashed = vault.join("Trash").join(&name);
        // A Markdown backslash escape keeps the name out of the prose match, which decodes
        // percent escapes, so only the resolved link marks it.
        fs::write(&trashed, "![](i/a\\.png)\n").expect("trashed");
        let variant = if twin {
            let variant = format!("{stem}{suffix}\u{131}.md");
            // `create_new` never replaces the note on a volume that folds `ı` into `i`; there
            // the twin is the note itself and the same-file branch below holds.
            let _ = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(vault.join("Trash").join(&variant));
            variant
        } else {
            trash_name_variant(&name, kind)
        };
        trash_context::record(
            &vault,
            &vault.join("Trash").join(&variant),
            &vault.join("pasta/nota.md"),
        )
        .expect("record");
        let ino = |path: &std::path::Path| {
            fs::symlink_metadata(path).ok().map(|m| std::os::unix::fs::MetadataExt::ino(&m))
        };
        let same_file = ino(&vault.join("Trash").join(&variant)) == ino(&trashed);

        let (run, _) = RunWorkspace::from_vault(
            &data, "trash", &vault, &Scope::Vault, &ExcludeSet::default(),
        )
        .expect("from_vault");
        let snap = run.snapshot_dir();
        prop_assert!(!snap.join("i/a.png").exists(), "root reading of the trashed link");
        prop_assert_eq!(
            !snap.join("pasta/i/a.png").exists(),
            same_file,
            "origin {:?} recorded as {:?}",
            name,
            variant
        );
    }
}

/// Restores owner access to every folder in `levels` when dropped, so the temporary folder can be
/// removed even when an assertion fails midway.
struct RestoreModes(Vec<std::path::PathBuf>);

impl Drop for RestoreModes {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;
        for level in &self.0 {
            let _ = fs::set_permissions(level, fs::Permissions::from_mode(0o700));
        }
    }
}

proptest! {
    #![proptest_config(cfg(48))]

    /// Both ancestor walkers (`safe_save::Folder::verify_unshared_parent` and
    /// `run_workspace::create_private_dir`) accept a chain of this user's folders whatever its
    /// owner bits, also search-only (`0711`, `0311`, `0100`) ones they can climb but not list,
    /// and refuse it exactly when some folder lets another account rename entries (group or
    /// other write without the sticky bit).
    /// Guards `verify_unshared_parent` (cog 3, its `check_dir` cog 6) and `check_unshared_fd`
    /// (cog 8). Covers `f7b3058b` (descriptor walk), `87cb9a2f` (O_SEARCH)
    /// and `85facc9b` (O_PATH on Linux).
    #[test]
    fn ancestor_checks_climb_search_only_folders_and_refuse_shared_ones(
        modes in prop::collection::vec(
            prop::sample::select(
                &[0o700u32, 0o711, 0o755, 0o750, 0o311, 0o100, 0o500, 0o770, 0o777, 0o1777, 0o1770][..],
            ),
            1..5,
        ),
    ) {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let base = fs::canonicalize(dir.path()).expect("canonical");
        // The machine's own chain above the temporary folder must pass for the model to hold.
        let base_ok = safe_save::Folder::open(&base)
            .and_then(|folder| folder.verify_unshared_parent())
            .is_ok();
        prop_assume!(base_ok);

        let mut levels = Vec::new();
        let mut current = base.clone();
        for idx in 0..modes.len() {
            current = current.join(format!("n{idx}"));
            levels.push(current.clone());
        }
        let leaf = current.join("folha");
        fs::create_dir_all(&leaf).expect("chain");
        let _restore = RestoreModes(levels.clone());
        for (level, mode) in levels.iter().zip(&modes).rev() {
            fs::set_permissions(level, fs::Permissions::from_mode(*mode)).expect("chmod");
        }
        let shared = modes.iter().any(|mode| mode & 0o022 != 0 && mode & 0o1000 == 0);
        let octal = modes.iter().map(|mode| format!("{mode:o}")).collect::<Vec<_>>();

        let verified = safe_save::Folder::open(&leaf)
            .and_then(|folder| folder.verify_unshared_parent());
        prop_assert_eq!(verified.is_ok(), !shared, "{:?}: {:?}", octal, verified);
        let created = run_workspace::create_private_dir(&leaf.join("nova"));
        prop_assert_eq!(created.is_ok(), !shared, "{:?}: {:?}", octal, created);
    }
}
