use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use crate::fixtures::{SYNTHETIC_NOTES, write_synthetic_vault};
use crate::*;

fn vault_with(files: &[(&str, &str)]) -> (tempfile::TempDir, Vault) {
    let dir = tempfile::tempdir().expect("a temporary folder");
    for (path, text) in files {
        write(dir.path(), path, text);
    }
    let vault = Vault::open(dir.path()).expect("the vault opens");
    (dir, vault)
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("a folder")).expect("the folder is made");
    fs::write(path, text).expect("the fixture is written");
}

fn touch(root: &Path, path: &str, seconds: u64) {
    fs::File::options()
        .write(true)
        .open(root.join(path))
        .expect("the fixture opens")
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .expect("the time is set");
}

fn paths(notes: &[&Note]) -> Vec<String> {
    notes.iter().map(|note| note.path.clone()).collect()
}

/// A synthetic key body, generated so no key-shaped literal sits in the source.
fn fake(len: usize, upper: bool) -> String {
    let alphabet = if upper {
        "QWERTYUIOP0123456789ASDFGHJKL"
    } else {
        "aB3dE5gH7jK9mN1pQ2rS4tU6vW8xY0z"
    };
    alphabet.chars().cycle().take(len).collect()
}

#[test]
fn search_ignores_case_and_diacritics() {
    let (dir, vault) = vault_with(&[
        ("Plano de ação.md", "Próximos passos"),
        ("Outra.md", "Uma REUNIÃO longa"),
        ("Nada.md", "acaso"),
    ]);
    let index = Index::build(&vault).expect("the index builds");
    let pins = PathList::pins(dir.path());
    assert_eq!(
        paths(&index.search("acao", None, &pins)),
        ["Plano de ação.md"]
    );
    assert_eq!(paths(&index.search("reuniao", None, &pins)), ["Outra.md"]);
    assert_eq!(
        paths(&index.search("PROXIMOS ação", None, &pins)),
        ["Plano de ação.md"]
    );
    assert_eq!(index.search("", None, &pins).len(), 3);
}

#[test]
fn folder_scope_takes_subfolders_only() {
    let (dir, vault) = vault_with(&[
        ("A/x.md", "nota"),
        ("A/B/y.md", "nota"),
        ("AB/z.md", "nota"),
        ("w.md", "nota"),
    ]);
    let index = Index::build(&vault).expect("the index builds");
    let pins = PathList::pins(dir.path());
    let mut found = paths(&index.search("nota", Some("A"), &pins));
    found.sort();
    assert_eq!(found, ["A/B/y.md", "A/x.md"]);
    assert_eq!(paths(&index.search("", Some("A/B/"), &pins)), ["A/B/y.md"]);
    assert_eq!(index.search("", Some(""), &pins).len(), 4);
}

#[test]
fn pinned_notes_come_first_then_newest() {
    let (dir, vault) = vault_with(&[("old.md", "x"), ("mid.md", "x"), ("new.md", "x")]);
    touch(dir.path(), "old.md", 1_000);
    touch(dir.path(), "mid.md", 2_000);
    touch(dir.path(), "new.md", 3_000);
    let index = Index::build(&vault).expect("the index builds");
    let mut pins = PathList::pins(dir.path());
    assert_eq!(
        paths(&index.search("", None, &pins)),
        ["new.md", "mid.md", "old.md"]
    );
    assert!(pins.set("old.md", true));
    pins.save(dir.path()).expect("the pins save");
    let pins = PathList::pins(dir.path());
    assert_eq!(
        paths(&index.search("", None, &pins)),
        ["old.md", "new.md", "mid.md"]
    );
}

/// A vault can come from anyone: a link at a list file, or at `.agentnotes`, is never read
/// through nor written through, so pinning a note cannot overwrite a file outside the vault.
#[cfg(unix)]
#[test]
fn a_link_in_the_list_files_is_never_followed() {
    let (dir, _vault) = vault_with(&[("a.md", "a")]);
    let outside = tempfile::tempdir().expect("an outside folder");
    let target = outside.path().join("alvo");
    fs::write(&target, "[\"b.md\"]").expect("the target is written");
    fs::create_dir(dir.path().join(".agentnotes")).expect("the meta folder");
    let link = dir.path().join(".agentnotes/pins.json");
    std::os::unix::fs::symlink(&target, &link).expect("the link");

    let mut pins = PathList::pins(dir.path());
    assert_eq!(pins.paths().count(), 0, "the link is not read");
    assert!(pins.set("a.md", true));
    assert!(pins.save(dir.path()).is_err(), "the link is not written");
    assert_eq!(fs::read_to_string(&target).expect("read"), "[\"b.md\"]");
    assert!(link.symlink_metadata().expect("lstat").is_symlink());

    // With the link gone the same save goes through, and a link at `.agentnotes` is refused.
    fs::remove_file(&link).expect("unlink");
    pins.save(dir.path()).expect("the pins save");
    assert!(PathList::pins(dir.path()).contains("a.md"));
    fs::remove_dir_all(dir.path().join(".agentnotes")).expect("rm meta");
    std::os::unix::fs::symlink(outside.path(), dir.path().join(".agentnotes")).expect("link");
    let outside_pins = outside.path().join("pins.json");
    fs::write(&outside_pins, "[\"b.md\"]").expect("the outside list");
    assert_eq!(PathList::pins(dir.path()).paths().count(), 0, "not read");
    assert!(pins.save(dir.path()).is_err());
    assert_eq!(
        fs::read_to_string(&outside_pins).expect("read"),
        "[\"b.md\"]"
    );
    assert_eq!(fs::read_to_string(&target).expect("read"), "[\"b.md\"]");
}

#[test]
fn the_checked_exclusions_fail_closed() {
    let (dir, _vault) = vault_with(&[("a.md", "# A\n")]);
    let checked = |dir: &tempfile::TempDir| PathList::agent_exclude_checked(dir.path());
    assert_eq!(checked(&dir).expect("no folder").paths().count(), 0);
    fs::create_dir(dir.path().join(".agentnotes")).expect("folder");
    assert_eq!(checked(&dir).expect("no file").paths().count(), 0);
    write(dir.path(), ".agentnotes/agent-exclude.json", r#"["a.md"]"#);
    assert_eq!(
        checked(&dir).expect("a list").paths().collect::<Vec<_>>(),
        ["a.md"]
    );
    for corrupt in ["{ not json", r#"["a.md", 3]"#, ""] {
        write(dir.path(), ".agentnotes/agent-exclude.json", corrupt);
        assert!(
            matches!(checked(&dir), Err(MetaError::Unreadable { .. })),
            "{corrupt:?} is no list"
        );
        assert_eq!(PathList::agent_exclude(dir.path()).paths().count(), 0);
    }
    let elsewhere = tempfile::tempdir().expect("dir");
    fs::write(elsewhere.path().join("list.json"), r#"["a.md"]"#).expect("write");
    fs::remove_file(dir.path().join(".agentnotes/agent-exclude.json")).expect("remove");
    std::os::unix::fs::symlink(
        elsewhere.path().join("list.json"),
        dir.path().join(".agentnotes/agent-exclude.json"),
    )
    .expect("link");
    assert!(checked(&dir).is_err(), "a link at the file is refused");
}

/// `.agentnotes` holds the pins and the exclusion list; another local user must not be able to
/// list it, whatever umask made it or an older build left it with.
#[cfg(unix)]
#[test]
fn the_metadata_folder_is_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;

    let (dir, _vault) = vault_with(&[("a.md", "a")]);
    let mut pins = PathList::pins(dir.path());
    assert!(pins.set("a.md", true));
    pins.save(dir.path()).expect("the pins save");
    let meta = dir.path().join(".agentnotes");
    let mode = fs::metadata(&meta).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "a new .agentnotes is not owner-only");
    let list_mode = fs::metadata(meta.join("pins.json"))
        .expect("pins.json")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(list_mode, 0o600, "a new list file is not owner-only");

    // A folder an older build or its creator left open is narrowed before its lists are trusted.
    fs::set_permissions(&meta, fs::Permissions::from_mode(0o755)).expect("loosen");
    assert!(PathList::pins(dir.path()).contains("a.md"));
    let mode = fs::metadata(&meta).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "a permissive .agentnotes was read as it was");

    // A non-sticky group/other-writable vault root lets another account rename `.agentnotes` away,
    // and a group/other-writable exclusion file lets another writer tamper with it: fail closed.
    let mut exclude = PathList::agent_exclude(dir.path());
    assert!(exclude.set("a.md", true));
    exclude.save(dir.path()).expect("save exclude");
    let exclude_path = meta.join("agent-exclude.json");
    fs::set_permissions(&exclude_path, fs::Permissions::from_mode(0o664)).expect("loosen file");
    assert!(
        PathList::agent_exclude_checked(dir.path()).is_err(),
        "a group-writable exclusion list must be refused"
    );
    fs::set_permissions(&exclude_path, fs::Permissions::from_mode(0o600)).expect("restore file");
    assert!(PathList::agent_exclude_checked(dir.path()).is_ok());

    let orig_root_mode = fs::metadata(dir.path()).expect("root").permissions().mode();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o777)).expect("loosen root");
    let shared_res = PathList::agent_exclude_checked(dir.path());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(orig_root_mode)).expect("restore");
    assert!(
        shared_res.is_err(),
        "a non-sticky world-writable vault root must refuse checked exclusions"
    );
}

/// An exclusion list no one can read is refused by a snapshot; a save must not swap it for the
/// list in memory, which would drop what the user excluded and let the snapshot run without it.
#[test]
fn a_damaged_exclusion_list_is_never_saved_over() {
    let (dir, _vault) = vault_with(&[("a.md", "a"), ("b.md", "b")]);
    let mut excluded = PathList::agent_exclude(dir.path());
    let damaged = r#"["a.md", "segredo.md""#;
    write(dir.path(), ".agentnotes/agent-exclude.json", damaged);
    assert!(excluded.set("b.md", true));
    let saved = excluded.save(dir.path());
    assert!(
        matches!(saved, Err(MetaError::Unreadable { .. })),
        "{saved:?}"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join(".agentnotes/agent-exclude.json")).expect("read"),
        damaged,
        "the damaged list stays as it was"
    );
}

#[test]
fn two_exclusion_writers_keep_each_others_changes() {
    let (dir, _vault) = vault_with(&[("a.md", "a"), ("b.md", "b"), ("c.md", "c")]);
    let checked = || PathList::agent_exclude_checked(dir.path()).expect("the list");
    let mut first = checked();
    let mut second = checked();
    assert!(first.set("a.md", true));
    first.save(dir.path()).expect("the first save");
    assert!(second.set("b.md", true));
    second.save(dir.path()).expect("the second save");
    assert_eq!(
        checked().paths().collect::<Vec<_>>(),
        ["a.md", "b.md"],
        "the second writer kept the first one's entry"
    );

    // A removal holds too: a writer that read the entry before it went does not bring it back.
    let mut third = checked();
    assert!(second.set("a.md", false));
    second.save(dir.path()).expect("the removal");
    assert!(third.set("c.md", true));
    third.save(dir.path()).expect("the third save");
    assert_eq!(checked().paths().collect::<Vec<_>>(), ["b.md", "c.md"]);
}

#[test]
fn corrupt_or_missing_lists_are_empty() {
    let (dir, _vault) = vault_with(&[(".agentnotes/pins.json", "{ not json")]);
    assert_eq!(PathList::pins(dir.path()).paths().count(), 0);
    assert_eq!(PathList::agent_exclude(dir.path()).paths().count(), 0);
    write(
        dir.path(),
        ".agentnotes/agent-exclude.json",
        r#"["a.md", "../fora.md", "/abs.md", 3]"#,
    );
    assert_eq!(PathList::agent_exclude(dir.path()).paths().count(), 0);
    write(
        dir.path(),
        ".agentnotes/agent-exclude.json",
        r#"["a.md", "../fora.md", "b/c.md"]"#,
    );
    let mut excluded = PathList::agent_exclude(dir.path());
    assert_eq!(excluded.paths().collect::<Vec<_>>(), ["a.md", "b/c.md"]);
    assert!(excluded.rename("a.md", "d.md"));
    excluded
        .save(dir.path())
        .expect("the list saves over the old file");
    assert_eq!(
        PathList::agent_exclude(dir.path())
            .paths()
            .collect::<Vec<_>>(),
        ["b/c.md", "d.md"]
    );
}

#[test]
fn wikilink_forms_parse() {
    let links =
        parse_wikilinks("[[Alvo]] e [[ Outro #Seção | apelido ]] e [[]] e [[x\ny]] [[Fim|f]]");
    let summary: Vec<_> = links
        .iter()
        .map(|link| {
            (
                link.target.as_str(),
                link.heading.as_deref(),
                link.alias.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("Alvo", None, None),
            ("Outro", Some("Seção"), Some("apelido")),
            ("Fim", None, Some("f")),
        ]
    );
    assert_eq!(
        rewrite_links("[[old]] [[Old#h|x]] [[Older]]", "Old", "Novo").as_deref(),
        Some("[[Novo]] [[Novo#h|x]] [[Older]]")
    );
    assert_eq!(rewrite_links("[[Outra]]", "Old", "Novo"), None);
}

/// Beta 11's link scan: the reference for what counts as a link. It searched for the same distant
/// `]]` again at every `[[`, so a note of unclosed links took quadratic time.
fn links_by_rescanning(body: &str) -> Vec<String> {
    let (mut from, mut found) = (0, Vec::new());
    while let Some(open) = body[from..].find("[[") {
        let start = from + open + 2;
        let Some(close) = body[start..].find("]]") else {
            break;
        };
        let inner = &body[start..start + close];
        if inner.contains(['[', ']', '\n']) {
            from = start;
            continue;
        }
        from = start + close + 2;
        let target = inner[..inner.find(['#', '|']).unwrap_or(inner.len())].trim();
        if !target.is_empty() {
            found.push(target.to_owned());
        }
    }
    found
}

proptest::proptest! {
    #[test]
    fn links_are_the_ones_a_rescan_finds(body in "[\\[\\]#| \na]{0,40}") {
        let targets: Vec<_> = parse_wikilinks(&body).into_iter().map(|link| link.target).collect();
        proptest::prop_assert_eq!(targets, links_by_rescanning(&body));
    }
}

#[test]
fn unclosed_links_take_linear_time() {
    let body = format!("{}]]", "[[a\n".repeat(400_000));
    let started = std::time::Instant::now();
    assert!(parse_wikilinks(&body).is_empty());
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(5), "took {took:?}");
}

#[test]
fn a_trash_folder_in_any_case_holds_no_notes() {
    let (_dir, vault) = vault_with(&[("TRASH/a.md", "fora"), ("pasta/trash/b.md", "dentro")]);
    let mut index = Index::build(&vault).expect("the index builds");
    let found: Vec<_> = index.notes().map(|note| note.path.clone()).collect();
    assert_eq!(found, ["pasta/trash/b.md"]);
    assert_eq!(
        index.refresh(&vault, "TRASH/a.md").expect("refresh"),
        Refresh::Unchanged
    );
}

#[test]
fn links_resolve_from_names_as_they_do_from_the_index() {
    let (_dir, vault) = vault_with(&[
        ("b/Alvo.md", ""),
        ("a/alvo.txt", ""),
        ("Trash/Fora.md", ""),
        ("Ação.md", ""),
        ("d/Dupla.md", ""),
    ]);
    std::fs::create_dir_all(vault.root().join("c")).expect("folder");
    std::fs::write(vault.root().join("c/Dupla.md"), [0xff]).expect("not a note");
    // Unique oversized note: excluded from Index and must also not resolve via resolve_links.
    let large = std::fs::File::create(vault.root().join("Large.md")).expect("large note");
    large
        .set_len(crate::vault::NOTE_READ_LIMIT + 1)
        .expect("sparse oversized note");
    let index = Index::build(&vault).expect("the index builds");
    let links = parse_wikilinks("[[ALVO]] [[ação#x|y]] [[Fora]] [[Nada]] [[Dupla]] [[Large]]");
    let from_index: Vec<_> = links
        .iter()
        .map(|link| index.resolve(&link.target).map(|note| note.path.clone()))
        .collect();
    assert_eq!(
        from_index,
        [
            Some("a/alvo.txt".to_owned()),
            Some("Ação.md".to_owned()),
            None,
            None,
            Some("d/Dupla.md".to_owned()),
            None,
        ]
    );
    assert_eq!(vault.resolve_links(&links).expect("resolves"), from_index);
}

#[test]
fn scanning_many_sibling_folders_keeps_open_descriptors_bounded() {
    let dir = tempfile::tempdir().expect("tempdir");
    for i in 0..320 {
        let folder = dir.path().join(format!("dir-{i:03}"));
        std::fs::create_dir(&folder).expect("subdir");
        std::fs::write(
            folder.join(format!("note-{i:03}.md")),
            format!("# Note {i}\n"),
        )
        .expect("note");
    }
    let vault = Vault::open(dir.path()).expect("vault");
    let open_fd_count = || {
        std::fs::read_dir("/dev/fd")
            .map(|entries| entries.count())
            .unwrap_or(0)
    };
    let baseline_fds = open_fd_count();
    let peak_fds = std::sync::atomic::AtomicUsize::new(baseline_fds);
    let (notes, skipped) = vault
        .scan_map(|note, _body| {
            let now = open_fd_count();
            peak_fds.fetch_max(now, std::sync::atomic::Ordering::Relaxed);
            note.path
        })
        .expect("scan succeeds");
    assert!(skipped.is_empty(), "unexpected skipped: {skipped:?}");
    assert_eq!(notes.len(), 320);
    // Peak descriptors during scan must stay far below the 320 sibling directories.
    let delta = peak_fds
        .load(std::sync::atomic::Ordering::Relaxed)
        .saturating_sub(baseline_fds);
    assert!(
        delta < 64,
        "expected bounded open FDs while scanning 320 sibling folders, saw +{delta}"
    );
}

#[test]
fn scanning_deep_multi_branch_tree_keeps_open_descriptors_bounded() {
    let dir = tempfile::tempdir().expect("tempdir");
    // 16 independent branches of depth 9 (144 nested directories total): holding multiple
    // branches open at once would multiply depth * branches (~144 FDs), whereas processing each
    // directory immediately keeps open FDs bounded by single-branch depth (~10 FDs).
    for branch in 0..16 {
        let mut path = dir.path().join(format!("b{branch:02}"));
        for level in 1..9 {
            path.push(format!("l{level}"));
        }
        std::fs::create_dir_all(&path).expect("nested branch");
        std::fs::write(
            path.join(format!("leaf-{branch:02}.md")),
            format!("# Leaf {branch}\n"),
        )
        .expect("leaf note");
    }
    let vault = Vault::open(dir.path()).expect("vault");
    let open_fd_count = || {
        std::fs::read_dir("/dev/fd")
            .map(|entries| entries.count())
            .unwrap_or(0)
    };
    let baseline_fds = open_fd_count();
    let peak_fds = std::sync::atomic::AtomicUsize::new(baseline_fds);
    let (notes, skipped) = vault
        .scan_map(|note, _body| {
            let now = open_fd_count();
            peak_fds.fetch_max(now, std::sync::atomic::Ordering::Relaxed);
            note.path
        })
        .expect("deep scan succeeds");
    assert!(skipped.is_empty(), "unexpected skipped: {skipped:?}");
    assert_eq!(notes.len(), 16);
    let delta = peak_fds
        .load(std::sync::atomic::Ordering::Relaxed)
        .saturating_sub(baseline_fds);
    assert!(
        delta < 32,
        "expected single-branch FD depth bound on 16x9 tree, saw +{delta}"
    );
}

#[test]
fn coverage_answers_as_covers_does() {
    let (dir, _vault) = vault_with(&[("Pasta/a.md", ""), ("b.md", ""), ("Pasta2/c.md", "")]);
    let mut list = PathList::agent_exclude(dir.path());
    for path in ["pasta", "b.md", "sumiu.md"] {
        list.set(path, true);
    }
    let coverage = list.coverage(dir.path());
    for path in ["Pasta/a.md", "b.md", "Pasta2/c.md", "sumiu.md", "outra.md"] {
        assert_eq!(
            coverage.covers(path).expect("lookup"),
            list.covers(dir.path(), path).expect("lookup"),
            "{path}"
        );
    }
}

#[test]
fn backlinks_follow_a_rename() {
    let (dir, vault) = vault_with(&[
        ("Old.md", "alvo [[Old]]"),
        ("A.md", "veja [[old]]"),
        ("pasta/B.md", "veja [[Old#Topo|ali]]"),
        ("C.md", "veja [[Outra]]"),
    ]);
    let mut index = Index::build(&vault).expect("the index builds");
    assert_eq!(
        paths(&index.backlinks("Old.md")),
        ["A.md", "Old.md", "pasta/B.md"]
    );
    assert_eq!(
        index.resolve("OLD").map(|note| note.path.as_str()),
        Some("Old.md")
    );

    fs::rename(dir.path().join("Old.md"), dir.path().join("New.md")).expect("the rename");
    let mut linkers = index
        .rename(&vault, "Old.md", "New.md")
        .expect("the index follows");
    linkers.sort();
    assert_eq!(linkers, ["A.md", "New.md", "pasta/B.md"]);
    assert!(index.note("Old.md").is_none());
    for path in &linkers {
        let body = fs::read_to_string(dir.path().join(path)).expect("the note reads");
        let rewritten = rewrite_links(&body, "Old", "New").expect("a link changes");
        write(dir.path(), path, &rewritten);
        assert_eq!(
            index.refresh(&vault, path).expect("refresh"),
            Refresh::Updated
        );
    }
    assert_eq!(
        paths(&index.backlinks("New.md")),
        ["A.md", "New.md", "pasta/B.md"]
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("pasta/B.md")).expect("reads"),
        "veja [[New#Topo|ali]]"
    );
}

#[test]
fn refresh_adds_updates_and_removes() {
    let (dir, vault) = vault_with(&[("a.md", "um")]);
    let mut index = Index::build(&vault).expect("the index builds");
    let pins = PathList::pins(dir.path());
    write(dir.path(), "b.md", "dois");
    assert_eq!(index.refresh(&vault, "b.md").expect("add"), Refresh::Added);
    write(dir.path(), "a.md", "três");
    assert_eq!(
        index.refresh(&vault, "a.md").expect("update"),
        Refresh::Updated
    );
    assert_eq!(paths(&index.search("tres", None, &pins)), ["a.md"]);
    fs::remove_file(dir.path().join("b.md")).expect("remove");
    assert_eq!(
        index.refresh(&vault, "b.md").expect("remove"),
        Refresh::Removed
    );
    assert_eq!(
        index.refresh(&vault, "Trash/x.md").expect("trash"),
        Refresh::Unchanged
    );
    assert_eq!(
        index.refresh(&vault, "../fora.md"),
        Err(VaultError::NotInVault("../fora.md".to_owned()))
    );
}

#[test]
fn names_over_255_bytes_are_refused() {
    let name = format!("{}.md", "ç".repeat(127));
    assert_eq!(name.len(), 257);
    assert!(matches!(
        check_name(&name),
        Err(VaultError::Refused {
            reason: SkipReason::NameTooLong,
            ..
        })
    ));
    assert!(check_name(&"a".repeat(MAX_NAME_BYTES)).is_ok());
    let (_dir, vault) = vault_with(&[]);
    let mut index = Index::build(&vault).expect("the index builds");
    assert!(matches!(
        index.refresh(&vault, &format!("pasta/{name}")),
        Err(VaultError::Refused {
            reason: SkipReason::NameTooLong,
            ..
        })
    ));
}

#[cfg(unix)]
#[test]
fn a_symlink_loop_ends_and_links_are_not_followed() {
    let (dir, vault) = vault_with(&[("a/nota.md", "x"), ("fora/alvo.md", "x")]);
    std::os::unix::fs::symlink("..", dir.path().join("a/volta")).expect("a loop");
    std::os::unix::fs::symlink(dir.path().join("a"), dir.path().join("a/a2")).expect("a loop");
    std::os::unix::fs::symlink("../fora/alvo.md", dir.path().join("a/ligada.md")).expect("link");
    let mut index = Index::build(&vault).expect("the index builds");
    let mut found: Vec<_> = index.notes().map(|note| note.path.clone()).collect();
    found.sort();
    assert_eq!(found, ["a/nota.md", "fora/alvo.md"]);
    assert_eq!(
        index.refresh(&vault, "a/ligada.md").expect("link"),
        Refresh::Unchanged
    );
    assert_eq!(
        index.refresh(&vault, "a/volta/a/nota.md").expect("loop"),
        Refresh::Unchanged
    );
}

#[test]
fn hidden_trash_and_asset_entries_are_not_notes() {
    let (_dir, vault) = vault_with(&[
        ("nota.md", "x"),
        ("Leia.MARKDOWN", "x"),
        ("lista.txt", "x"),
        (".oculta.md", "x"),
        (".oculta/x.md", "x"),
        ("Trash/apagada.md", "x"),
        ("i/legenda.md", "x"),
        ("pasta/files/anexo.txt", "x"),
        ("pasta/Trash/fica.md", "x"),
        ("dados.json", "{}"),
    ]);
    fs::write(vault.root().join("binaria.md"), [0xff, 0xfe, 0x00]).expect("bytes");
    let index = Index::build(&vault).expect("the index builds");
    let mut found: Vec<_> = index.notes().map(|note| note.path.clone()).collect();
    found.sort();
    assert_eq!(
        found,
        [
            "Leia.MARKDOWN",
            "lista.txt",
            "nota.md",
            "pasta/Trash/fica.md"
        ]
    );
    assert_eq!(
        index.skipped(),
        [Skipped {
            path: "binaria.md".to_owned(),
            reason: SkipReason::NotUtf8
        }]
    );
    let note = index.note("pasta/Trash/fica.md").expect("indexed");
    assert_eq!(
        (note.title.as_str(), note.folder.as_str(), note.size),
        ("fica", "pasta/Trash", 1)
    );
}

#[test]
fn secret_scanner_flags_key_shapes() {
    let text = [
        format!("chave sk-ant-{}", fake(30, false)),
        format!("openai=\"sk-proj-{}\"", fake(24, false)),
        format!("AKIA{}", fake(16, true)),
        format!("veja ghp_{} aqui", fake(36, false)),
        format!("github_pat_{}", fake(30, false)),
        ["-----BEGIN OPENSSH ", "PRIVATE KEY-----"].concat(),
        format!(
            "eyJ{}.eyJ{}.{}",
            fake(16, false),
            fake(20, false),
            fake(24, false)
        ),
        format!("**Senha:** {}", fake(10, false)),
        format!("password = {}", fake(8, false)),
    ]
    .join("\n");
    let kinds: Vec<_> = scan_secrets(&text)
        .into_iter()
        .map(|found| (found.line, found.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            (1, SecretKind::ApiKey),
            (2, SecretKind::ApiKey),
            (3, SecretKind::AwsAccessKey),
            (4, SecretKind::GitHubToken),
            (5, SecretKind::GitHubToken),
            (6, SecretKind::PrivateKey),
            (7, SecretKind::Jwt),
            (8, SecretKind::Credential),
            (9, SecretKind::Credential),
        ]
    );
}

#[test]
fn secret_scanner_leaves_prose_alone() {
    for prose in [
        "token de ônibus",
        "token de ônibus: R$ 4,40",
        "Comprei um token de ônibus na estação.",
        "a senha do wi-fi está no papel",
        "Senha: está no papel da cozinha",
        "task-management e sk-short",
        "password_hint: lembrar",
        "A secretaria: Maria",
    ] {
        assert_eq!(scan_secrets(prose), [], "{prose}");
    }
}

/// R14 on the synthetic 2,300-note vault: the index builds in under 1.5 s and a warm search
/// returns in under 100 ms.
#[test]
fn synthetic_vault_meets_the_budgets() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    write_synthetic_vault(dir.path(), SYNTHETIC_NOTES).expect("the fixture is written");
    let vault = Vault::open(dir.path()).expect("the vault opens");

    let started = Instant::now();
    let index = Index::build(&vault).expect("the index builds");
    let build = started.elapsed();
    assert_eq!(index.notes().count(), SYNTHETIC_NOTES);
    assert!(index.skipped().is_empty());

    let pins = PathList::pins(dir.path());
    assert!(!index.search("acao", None, &pins).is_empty());
    let mut slowest = Duration::ZERO;
    for query in ["acao", "coracao onibus", "nota 1234", "zzz nada", ""] {
        let started = Instant::now();
        let found = index.search(query, None, &pins).len();
        slowest = slowest.max(started.elapsed());
        assert_eq!(found > 0, query != "zzz nada", "{query}");
    }
    assert!(!index.search("acao", Some("Trabalho"), &pins).is_empty());
    let linked = index
        .resolve("nota 0001 REUNIÃO")
        .expect("the link resolves");
    assert!(!index.backlinks(&linked.path).is_empty());
    eprintln!("notes_core budgets: build {build:?}, slowest warm search {slowest:?}");
    assert!(build < Duration::from_millis(1_500), "build took {build:?}");
    assert!(
        slowest < Duration::from_millis(100),
        "a search took {slowest:?}"
    );
}

#[test]
fn note_move_abort_rolls_back_only_newly_added_exclusions() {
    let dir = tempfile::tempdir().expect("dir");
    let vault = dir.path().canonicalize().expect("real");
    std::fs::create_dir(vault.join("Pasta")).expect("folder");
    std::fs::write(vault.join("Segredo.md"), "segredo").expect("secret");
    std::fs::write(vault.join("Pasta/Outra.md"), "outra").expect("other");

    let mut list = PathList::agent_exclude_checked(&vault).expect("list");
    list.set("Segredo.md", true);
    list.set("Pasta", true);
    list.set("JaExcluida.md", true);
    list.save(&vault).expect("save");

    // Covering a new destination adds it, and `abort` removes only that addition.
    let mut moving = crate::NoteMove::begin(&vault, "Segredo.md").expect("begin");
    moving.cover("Novo.md").expect("cover");
    assert!(
        PathList::agent_exclude_checked(&vault)
            .expect("list")
            .contains("Novo.md")
    );
    let after = moving.abort().expect("abort");
    assert!(!after.contains("Novo.md"));
    assert!(after.contains("Segredo.md"));

    // Covering an already-listed path (or one under an excluded folder) leaves it intact on abort.
    let mut moving = crate::NoteMove::begin(&vault, "Segredo.md").expect("begin");
    moving.cover("JaExcluida.md").expect("cover existing");
    let after = moving.abort().expect("abort existing");
    assert!(after.contains("JaExcluida.md"));

    let mut moving = crate::NoteMove::begin(&vault, "Segredo.md").expect("begin");
    moving.cover("Pasta/Nova.md").expect("cover folder");
    let after = moving.abort().expect("abort folder");
    assert!(after.contains("Pasta"));
    assert!(!after.contains("Pasta/Nova.md"));
}

/// EIO, the same on macOS and Linux.
const EIO: std::ffi::c_int = 5;

/// V9-1: an excluded note's move waits for the list that covers its new place to be durable. When
/// the list's folder sync fails, `cover` refuses before the note moves, and takes the entry out
/// again, so a retry saves and confirms the list instead of finding the entry and moving on.
#[test]
fn a_note_move_waits_for_its_exclusion_to_be_durable() {
    let dir = tempfile::tempdir().expect("dir");
    let vault = dir.path().canonicalize().expect("real");
    std::fs::write(vault.join("Segredo.md"), "segredo").expect("secret");
    let mut list = PathList::agent_exclude_checked(&vault).expect("list");
    list.set("Segredo.md", true);
    list.save(&vault).expect("save");

    let mut moving = crate::NoteMove::begin(&vault, "Segredo.md").expect("begin");
    safe_save::fault::fail_next(safe_save::fault::Point::FolderSync, EIO);
    let refused = moving.cover("Novo.md");
    assert!(
        matches!(&refused, Err(MetaError::Unsynced { .. })),
        "the move went on with its exclusion unconfirmed: {refused:?}"
    );
    assert!(
        !PathList::agent_exclude_checked(&vault)
            .expect("list")
            .contains("Novo.md"),
        "the unconfirmed entry stayed, so a retry would skip the save"
    );

    moving
        .cover("Novo.md")
        .expect("the retry confirms the list");
    assert!(
        PathList::agent_exclude_checked(&vault)
            .expect("list")
            .contains("Novo.md")
    );
}

/// A destination the list already covers gains no entry, but the list naming it may be one a
/// plain save wrote and the system never confirmed (a toggle in the library, a take-out after a
/// refused `cover`): the move still waits for the list on disk to be durable.
#[test]
fn a_note_move_into_a_listed_place_waits_for_the_list_to_be_durable() {
    let dir = tempfile::tempdir().expect("dir");
    let vault = dir.path().canonicalize().expect("real");
    std::fs::create_dir(vault.join("Pasta")).expect("folder");
    std::fs::write(vault.join("Pasta/Segredo.md"), "segredo").expect("secret");
    let mut list = PathList::agent_exclude_checked(&vault).expect("list");
    list.set("Pasta", true);
    list.set("Novo.md", true);
    list.save(&vault).expect("save");

    for to in ["Pasta/Novo.md", "Novo.md"] {
        let mut moving = crate::NoteMove::begin(&vault, "Pasta/Segredo.md").expect("begin");
        safe_save::fault::fail_next(safe_save::fault::Point::FolderSync, EIO);
        let refused = moving.cover(to);
        assert!(
            matches!(&refused, Err(MetaError::Unsynced { .. })),
            "a move to {to} went on with the list that covers it unconfirmed: {refused:?}"
        );
        moving.cover(to).expect("the retry confirms the list");
        let after = moving.abort().expect("abort");
        assert!(after.contains("Pasta") && after.contains("Novo.md"));
    }
}

/// V9-2: the first list of a fresh vault is durable only once `.agentnotes` is synced into the
/// vault root. A failed root sync is the list unconfirmed, and a later durable save syncs the root
/// again even though the folder exists by then.
#[test]
fn a_durable_list_save_confirms_its_folder_in_the_vault_root() {
    let dir = tempfile::tempdir().expect("dir");
    let vault = dir.path().canonicalize().expect("real");
    let lock = VaultLock::acquire(&vault).expect("lock");
    let mut list = PathList::agent_exclude_checked(&vault).expect("list");
    list.set("Segredo.md", true);

    safe_save::fault::fail_next(safe_save::fault::Point::ParentSync, EIO);
    let first = list.save_locked_durably(&lock);
    assert!(
        matches!(&first, Err(MetaError::Unsynced { .. })),
        "a new `.agentnotes` was taken as durable without the vault root's sync: {first:?}"
    );
    assert!(vault.join(".agentnotes").is_dir());

    list.set("Outro.md", true);
    safe_save::fault::fail_next(safe_save::fault::Point::ParentSync, EIO);
    let again = list.save_locked_durably(&lock);
    assert!(
        matches!(&again, Err(MetaError::Unsynced { .. })),
        "a retry confirmed the list without syncing the vault root: {again:?}"
    );
    list.save_locked_durably(&lock)
        .expect("a confirmed sync confirms the list");
}
