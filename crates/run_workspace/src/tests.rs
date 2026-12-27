//! Run workspace scenarios (U7) on synthetic vaults in temporary folders.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, SystemTime};

use tempfile::TempDir;

use super::*;

fn rel(path: &str) -> RelPath {
    RelPath::new(path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn temp() -> TempDir {
    tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"))
}

fn write(root: &Path, path: &str, text: &str) {
    let target = root.join(path);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|error| panic!("{path}: {error}"));
    }
    fs::write(&target, text).unwrap_or_else(|error| panic!("{path}: {error}"));
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn ok<T>(result: Result<T, Error>) -> T {
    result.unwrap_or_else(|error| panic!("{error}"))
}

/// Every regular file under `root`, by relative path, hidden ones and `Trash/` included.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(root: &Path, folder: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(folder).unwrap_or_else(|error| panic!("{error}")) {
            let entry = entry.unwrap_or_else(|error| panic!("{error}"));
            let kind = entry.file_type().unwrap_or_else(|error| panic!("{error}"));
            let path = entry.path();
            if kind.is_dir() {
                visit(root, &path, out);
            } else {
                let name = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned();
                out.insert(name, fs::read(&path).unwrap_or_default());
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}

struct Fixture {
    data: TempDir,
    vault: TempDir,
}

impl Fixture {
    fn new(notes: &[(&str, &str)]) -> Fixture {
        let fixture = Fixture {
            data: temp(),
            vault: temp(),
        };
        for (path, text) in notes {
            write(fixture.vault.path(), path, text);
        }
        fixture
    }

    fn run(&self) -> RunWorkspace {
        self.run_excluding(&ExcludeSet::default()).0
    }

    fn run_excluding(&self, exclude: &ExcludeSet) -> (RunWorkspace, SnapshotReport) {
        ok(RunWorkspace::from_vault(
            self.data.path(),
            "r1",
            self.vault.path(),
            &Scope::Vault,
            exclude,
        ))
    }

    fn vault(&self) -> &Path {
        self.vault.path()
    }
}

fn no_unsaved() -> BTreeSet<RelPath> {
    BTreeSet::new()
}

#[test]
fn ae2_discard_leaves_vault_and_resets_snapshot() {
    let fixture = Fixture::new(&[("a.md", "A"), ("b.md", "B"), ("pasta/c.md", "C")]);
    let mut run = fixture.run();
    let before = tree(fixture.vault());
    let snapshot = run.snapshot_dir();
    write(&snapshot, "a.md", "A do agente");
    fs::remove_file(snapshot.join("b.md")).unwrap_or_else(|error| panic!("{error}"));
    write(&snapshot, "pasta/c.md", "C do agente");
    write(&snapshot, "nova/d.md", "D");
    write(&snapshot, ".cache/x", "oculto");
    symlink("/etc/hosts", snapshot.join("link.md")).unwrap_or_else(|error| panic!("{error}"));

    let changeset = ok(run.changeset());
    let kinds: Vec<_> = changeset
        .changes
        .iter()
        .map(|change| (change.path.as_str().to_owned(), change.kind))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("a.md".to_owned(), ChangeKind::Modified),
            ("b.md".to_owned(), ChangeKind::Deleted),
            ("nova/d.md".to_owned(), ChangeKind::Added),
            ("pasta/c.md".to_owned(), ChangeKind::Modified),
        ]
    );
    let a = &changeset.changes[0];
    assert_eq!(a.old.as_deref(), Some(&b"A"[..]));
    assert_eq!(a.new.as_deref(), Some(&b"A do agente"[..]));

    ok(run.discard());
    assert_eq!(tree(fixture.vault()), before, "the vault is untouched");
    assert!(ok(run.changeset()).is_empty());
    assert_eq!(
        tree(&snapshot),
        tree(fixture.vault()),
        "the snapshot is back at the baseline, hidden entries and links gone"
    );
    assert!(fs::symlink_metadata(snapshot.join("link.md")).is_err());
    assert!(!snapshot.join("nova").exists());
}

#[test]
fn ae3_conflict_when_the_vault_changed_on_disk() {
    let fixture = Fixture::new(&[("X.md", "original"), ("Y.md", "y")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "X.md", "versão do agente");
    write(&run.snapshot_dir(), "Y.md", "y do agente");
    write(fixture.vault(), "X.md", "texto do usuário");

    let changeset = ok(run.changeset());
    let report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(
        report.conflicts,
        vec![Conflict {
            path: rel("X.md"),
            cause: ConflictCause::ChangedInVault,
            agent_copy: Some(rel("X (agente).md")),
        }]
    );
    assert_eq!(report.applied, vec![rel("Y.md")]);
    assert!(report.failed.is_empty());
    assert_eq!(read(fixture.vault(), "X.md"), "texto do usuário");
    assert_eq!(read(fixture.vault(), "X (agente).md"), "versão do agente");
    assert_eq!(read(fixture.vault(), "Y.md"), "y do agente");
}

#[test]
fn ae3_conflict_when_the_caller_reports_unsaved_edits() {
    let fixture = Fixture::new(&[("pasta/X.md", "original")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "pasta/X.md", "versão do agente");
    // A copy name already taken gets the next number.
    write(fixture.vault(), "pasta/X (agente).md", "outra cópia");
    set_mode(&fixture.vault().join("pasta/X.md"), 0o600);

    let changeset = ok(run.changeset());
    let unsaved = BTreeSet::from([rel("pasta/X.md")]);
    let report = ok(run.apply(&changeset, fixture.vault(), &unsaved));
    assert_eq!(
        report.conflicts,
        vec![Conflict {
            path: rel("pasta/X.md"),
            cause: ConflictCause::UnsavedEdits,
            agent_copy: Some(rel("pasta/X (agente 2).md")),
        }]
    );
    assert_eq!(read(fixture.vault(), "pasta/X.md"), "original");
    assert_eq!(read(fixture.vault(), "pasta/X (agente).md"), "outra cópia");
    assert_eq!(
        read(fixture.vault(), "pasta/X (agente 2).md"),
        "versão do agente"
    );
    assert_eq!(
        mode_of(&fixture.vault().join("pasta/X (agente 2).md")),
        0o600,
        "the conflict copy kept the private note's permissions"
    );
}

#[test]
fn ae5_excluded_note_and_its_only_attachment_stay_out() {
    let fixture = Fixture::new(&[
        ("S.md", "segredo ![](i/cofre.png) e ![](i/comum.png)"),
        ("aberta.md", "pública ![](i/comum.png)"),
        ("privado/T.md", "anexo: files/extrato.pdf"),
    ]);
    for attachment in [
        "i/cofre.png",
        "i/comum.png",
        "files/extrato.pdf",
        "i/solto.png",
    ] {
        write(fixture.vault(), attachment, "bytes");
    }
    let exclude = ExcludeSet::new([rel("S.md"), rel("privado")]);
    let (run, report) = fixture.run_excluding(&exclude);
    let snapshot: Vec<String> = tree(&run.snapshot_dir()).into_keys().collect();
    assert_eq!(snapshot, vec!["aberta.md", "i/comum.png", "i/solto.png"]);
    assert_eq!(
        report.excluded,
        vec![
            rel("S.md"),
            rel("files/extrato.pdf"),
            rel("i/cofre.png"),
            rel("privado/T.md")
        ]
    );
    assert_eq!(report.files, 3);
}

#[test]
fn second_turn_after_apply_diffs_against_the_new_baseline() {
    let fixture = Fixture::new(&[("a.md", "v0"), ("b.md", "b")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "v1");
    let first = ok(run.changeset());
    let report = ok(run.apply(&first, fixture.vault(), &no_unsaved()));
    assert_eq!(report.applied, vec![rel("a.md")]);
    assert_eq!(read(fixture.vault(), "a.md"), "v1");
    assert!(
        ok(run.changeset()).is_empty(),
        "the applied state is the baseline"
    );

    write(&run.snapshot_dir(), "a.md", "v2");
    let second = ok(run.changeset());
    assert_eq!(second.changes.len(), 1);
    assert_eq!(second.changes[0].old.as_deref(), Some(&b"v1"[..]));
    assert_eq!(second.changes[0].new.as_deref(), Some(&b"v2"[..]));
    ok(run.apply(&second, fixture.vault(), &no_unsaved()));
    assert_eq!(read(fixture.vault(), "a.md"), "v2");

    // The first changeset was made against an older baseline.
    assert!(matches!(
        run.apply(&first, fixture.vault(), &no_unsaved()),
        Err(Error::StaleChangeset(path)) if path == rel("a.md")
    ));
    // The baseline survives a reopen.
    let reopened = ok(RunWorkspace::open(fixture.data.path(), "r1"));
    assert!(ok(reopened.changeset()).is_empty());
}

#[test]
fn deletion_moves_the_note_to_trash() {
    let fixture = Fixture::new(&[("pasta/b.md", "B"), ("Trash/b.md", "lixo antigo")]);
    let mut run = fixture.run();
    fs::remove_file(run.snapshot_dir().join("pasta/b.md"))
        .unwrap_or_else(|error| panic!("{error}"));
    let changeset = ok(run.changeset());
    let report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(report.applied, vec![rel("pasta/b.md")]);
    assert!(!fixture.vault().join("pasta/b.md").exists());
    assert_eq!(read(fixture.vault(), "Trash/b.md"), "lixo antigo");
    assert_eq!(read(fixture.vault(), "Trash/b 2.md"), "B");
}

#[test]
fn symlinks_are_never_followed_into_the_snapshot() {
    let outside = temp();
    write(outside.path(), "canary.md", "CANARY-7f3a");
    write(outside.path(), "dir/inner.md", "CANARY-7f3a");
    let fixture = Fixture::new(&[("a.md", "A")]);
    symlink(
        outside.path().join("canary.md"),
        fixture.vault().join("link.md"),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    symlink(outside.path().join("dir"), fixture.vault().join("pasta"))
        .unwrap_or_else(|error| panic!("{error}"));
    let run = fixture.run();
    let snapshot = tree(&run.snapshot_dir());
    assert_eq!(snapshot.keys().collect::<Vec<_>>(), vec!["a.md"]);
    assert!(
        snapshot
            .values()
            .all(|bytes| !String::from_utf8_lossy(bytes).contains("CANARY"))
    );
}

#[test]
fn hidden_entries_and_trash_stay_out_of_the_snapshot() {
    let fixture = Fixture::new(&[
        ("a.md", "A"),
        (".obsidian/config", "x"),
        ("pasta/.oculta.md", "x"),
        ("Trash/velha.md", "x"),
    ]);
    let run = fixture.run();
    assert_eq!(
        tree(&run.snapshot_dir()).into_keys().collect::<Vec<_>>(),
        vec!["a.md"]
    );
}

#[test]
fn trash_spelled_in_another_case_stays_out_of_snapshot_and_changeset() {
    let fixture = Fixture::new(&[("a.md", "A"), ("trash/velha.md", "lixo")]);
    let run = fixture.run();
    assert_eq!(
        tree(&run.snapshot_dir()).into_keys().collect::<Vec<_>>(),
        vec!["a.md"]
    );
    write(&run.snapshot_dir(), "TRASH/nova.md", "escrita no lixo");
    assert!(ok(run.changeset()).is_empty());
}

#[test]
fn agent_files_with_lookalike_names_are_refused() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let run = fixture.run();
    write(&run.snapshot_dir(), "nota\u{202E}dm.exe", "x");
    assert!(matches!(
        run.changeset(),
        Err(Error::InvalidPath {
            reason: PathError::Disallowed(0x202E),
            ..
        })
    ));
}

#[test]
fn undo_restores_the_vault_when_nothing_changed() {
    let fixture = Fixture::new(&[("a.md", "A"), ("b.md", "B"), ("X.md", "x")]);
    let mut run = fixture.run();
    let before = tree(fixture.vault());
    let snapshot = run.snapshot_dir();
    write(&snapshot, "a.md", "A2");
    fs::remove_file(snapshot.join("b.md")).unwrap_or_else(|error| panic!("{error}"));
    write(&snapshot, "novo/c.md", "C");
    write(&snapshot, "X.md", "x do agente");
    let changeset = ok(run.changeset());
    let unsaved = BTreeSet::from([rel("X.md")]);
    let mut report = ok(run.apply(&changeset, fixture.vault(), &unsaved));
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(read(fixture.vault(), "novo/c.md"), "C");

    ok(run.undo(&mut report.undo));
    let mut after = tree(fixture.vault());
    // Files the apply created go to the Trash, never unlinked.
    let trashed: Vec<String> = after
        .keys()
        .filter(|name| name.starts_with("Trash/"))
        .cloned()
        .collect();
    assert_eq!(trashed, vec!["Trash/X (agente).md", "Trash/c.md"]);
    // The Trash context the moves recorded, including the two just trashed, is vault metadata.
    after.retain(|name, _| !name.starts_with("Trash/") && !name.starts_with(".agentnotes/"));
    assert_eq!(after, before);
    // The baseline and the snapshot are back where they were before the apply.
    assert!(ok(run.changeset()).is_empty());
    assert_eq!(read(&snapshot, "a.md"), "A");
    assert_eq!(read(&snapshot, "b.md"), "B");
}

#[test]
fn undo_is_refused_once_a_file_changed_since_the_apply() {
    let fixture = Fixture::new(&[("a.md", "A"), ("b.md", "B")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "A2");
    fs::remove_file(run.snapshot_dir().join("b.md")).unwrap_or_else(|error| panic!("{error}"));
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    write(fixture.vault(), "a.md", "editado depois");
    write(fixture.vault(), "b.md", "recriado");

    assert!(matches!(
        run.undo(&mut report.undo),
        Err(Error::UndoRefused(paths)) if paths == vec![rel("a.md"), rel("b.md")]
    ));
    assert_eq!(read(fixture.vault(), "a.md"), "editado depois");
    assert_eq!(read(fixture.vault(), "b.md"), "recriado");
}

#[test]
fn plain_copy_fallback_matches_the_vault() {
    let fixture = Fixture::new(&[("a.md", "A"), ("pasta/b.md", "B"), ("i/c.png", "C")]);
    let (run, report) = ok(RunWorkspace::from_vault_with(
        fixture.data.path(),
        "r1",
        fixture.vault(),
        &Scope::Vault,
        &ExcludeSet::default(),
        false,
    ));
    assert_eq!((report.cloned, report.copied), (0, 3));
    assert_eq!(tree(&run.snapshot_dir()), tree(fixture.vault()));
    assert_eq!(tree(&run.baseline_dir()), tree(fixture.vault()));
}

#[cfg(target_os = "macos")]
#[test]
fn apfs_snapshots_are_cloned() {
    let fixture = Fixture::new(&[("a.md", "A"), ("pasta/b.md", "B")]);
    let (run, report) = fixture.run_excluding(&ExcludeSet::default());
    assert_eq!((report.cloned, report.copied), (2, 0));
    assert_eq!(tree(&run.snapshot_dir()), tree(fixture.vault()));
}

#[test]
fn changesets_over_the_caps_are_refused() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let run = fixture.run();
    for index in 0..=MAX_CHANGED_FILES {
        write(&run.snapshot_dir(), &format!("n/{index}.md"), "x");
    }
    assert!(matches!(
        run.changeset(),
        Err(Error::TooManyFiles { count }) if count == MAX_CHANGED_FILES + 1
    ));

    let fixture = Fixture::new(&[("a.md", "A")]);
    let run = fixture.run();
    let big = vec![b'x'; usize::try_from(MAX_CHANGED_BYTES).unwrap_or(usize::MAX)];
    fs::write(run.snapshot_dir().join("grande.md"), &big).unwrap_or_else(|error| panic!("{error}"));
    write(&run.snapshot_dir(), "a.md", "AB");
    assert!(matches!(
        run.changeset(),
        Err(Error::TooLarge { bytes }) if bytes == MAX_CHANGED_BYTES + 1
    ));
}

#[test]
fn sweep_removes_only_old_marked_runs() {
    let data = temp();
    let vault = temp();
    write(vault.path(), "a.md", "A");
    let make = |id: &str| {
        ok(RunWorkspace::from_vault(
            data.path(),
            id,
            vault.path(),
            &Scope::Vault,
            &ExcludeSet::default(),
        ))
        .0
    };
    let mut old = make("velha");
    old.manifest.created_at -= MAX_RUN_AGE.as_secs() + 60;
    ok(old.save_manifest());
    make("nova");
    let foreign = data.path().join("runs/alheia");
    write(&foreign, "x.md", "não é nossa");
    write(&foreign, "run.json", "{\"marker\":\"outra\"}");

    let removed = ok(sweep(data.path(), SystemTime::now()));
    assert_eq!(removed, vec!["velha".to_owned()]);
    assert!(!data.path().join("runs/velha").exists());
    assert!(data.path().join("runs/nova").exists());
    assert!(foreign.join("x.md").exists());

    let later = SystemTime::now() + MAX_RUN_AGE + Duration::from_secs(60);
    assert_eq!(ok(sweep(data.path(), later)), vec!["nova".to_owned()]);
    assert!(foreign.exists());
}

#[test]
fn tessera_documents_get_snapshot_names_and_a_map_back() {
    let data = temp();
    let folder = temp();
    let saved = folder.path().join("notas.txt");
    let other = folder.path().join("sub/notas.txt");
    let documents = [
        Document {
            path: Some(saved.clone()),
            title: "notas.txt".to_owned(),
            text: "texto com edição não salva".to_owned(),
        },
        Document {
            path: Some(other.clone()),
            title: "notas.txt".to_owned(),
            text: "outra".to_owned(),
        },
        Document {
            path: None,
            title: "new 1".to_owned(),
            text: "rascunho".to_owned(),
        },
        Document {
            path: None,
            title: "../../etc".to_owned(),
            text: "esperto".to_owned(),
        },
    ];
    let run = ok(RunWorkspace::from_documents(data.path(), "t1", &documents));
    let expected = BTreeMap::from([
        (rel("notas.txt"), DocumentSource::File(saved.clone())),
        (rel("notas 2.txt"), DocumentSource::File(other.clone())),
        (
            rel("untitled/_.._.._etc"),
            DocumentSource::Untitled("../../etc".to_owned()),
        ),
        (
            rel("untitled/new 1"),
            DocumentSource::Untitled("new 1".to_owned()),
        ),
    ]);
    assert_eq!(run.documents(), &expected);
    for name in run.documents().keys() {
        let snapshot_path = run.snapshot_dir().join(name.as_str());
        assert_ne!(snapshot_path, saved);
        assert_ne!(snapshot_path, other);
    }
    assert_eq!(
        read(&run.snapshot_dir(), "notas.txt"),
        "texto com edição não salva"
    );
    assert_eq!(read(&run.snapshot_dir(), "untitled/new 1"), "rascunho");
    assert!(ok(run.changeset()).is_empty());
    let reopened = ok(RunWorkspace::open(data.path(), "t1"));
    assert_eq!(reopened.documents(), &expected);

    let inside = Document {
        path: Some(data.path().join("runs/t2/snapshot/x.txt")),
        title: "x.txt".to_owned(),
        text: String::new(),
    };
    assert!(matches!(
        RunWorkspace::from_documents(data.path(), "t2", &[inside]),
        Err(Error::RealPathInRun(_))
    ));
}

#[test]
fn run_ids_and_vault_overlap_are_checked() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    for id in ["", "../x", "a/b", ".x"] {
        assert!(matches!(
            RunWorkspace::from_vault(
                fixture.data.path(),
                id,
                fixture.vault(),
                &Scope::Vault,
                &ExcludeSet::default()
            ),
            Err(Error::InvalidRunId(_))
        ));
    }
    let inside = fixture.vault().join("dados");
    fs::create_dir(&inside).unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(
        RunWorkspace::from_vault(
            &inside,
            "r1",
            fixture.vault(),
            &Scope::Vault,
            &ExcludeSet::default()
        ),
        Err(Error::SnapshotInsideVault)
    ));
    fixture.run();
    assert!(matches!(
        RunWorkspace::from_vault(
            fixture.data.path(),
            "r1",
            fixture.vault(),
            &Scope::Vault,
            &ExcludeSet::default()
        ),
        Err(Error::RunExists(_))
    ));
}

// MARK: - The agent swaps entries in the snapshot while the app works on it.

use crate::changeset::{RACE, Race};
use safe_save::SaveError;

/// Runs `hook` at each race point of the snapshot code on this test's thread.
fn on_race(hook: impl FnMut(Race, &Path) + 'static) {
    RACE.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

fn no_race() {
    RACE.with(|slot| *slot.borrow_mut() = None);
}

/// Moves the real folder at `path` to `held` and leaves a link to `target` in its place.
fn swap_for_link(path: &Path, held: &Path, target: &Path) {
    fs::rename(path, held).unwrap_or_else(|error| panic!("mv: {error}"));
    symlink(target, path).unwrap_or_else(|error| panic!("ln -s: {error}"));
}

#[test]
fn changeset_never_reads_through_a_file_swapped_for_a_link_after_the_walk() {
    let fixture = Fixture::new(&[("a.md", "A"), ("b.md", "B")]);
    let run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "A2");
    write(&run.snapshot_dir(), "c.md", "C");
    let outside = temp();
    write(outside.path(), "canary.md", "CANARY");
    let canary = outside.path().join("canary.md");
    on_race(move |point, path| {
        if point == Race::Read {
            fs::remove_file(path).unwrap_or_else(|error| panic!("rm: {error}"));
            symlink(&canary, path).unwrap_or_else(|error| panic!("ln -s: {error}"));
        }
    });
    let changeset = run.changeset();
    no_race();
    let changeset = ok(changeset);
    for change in &changeset.changes {
        assert_ne!(
            change.new.as_deref(),
            Some(b"CANARY".as_slice()),
            "{change:?}"
        );
    }
    let kinds: Vec<(&str, ChangeKind)> = changeset
        .changes
        .iter()
        .map(|change| (change.path.as_str(), change.kind))
        .collect();
    // A link is not a note: the baseline files read as deleted, the new one is not there.
    assert_eq!(
        kinds,
        [("a.md", ChangeKind::Deleted), ("b.md", ChangeKind::Deleted)]
    );
}

#[test]
fn discard_never_follows_a_subfolder_swapped_for_a_link() {
    let fixture = Fixture::new(&[("pasta/a.md", "A"), ("pasta/b.md", "B"), ("c.md", "C")]);
    let mut run = fixture.run();
    let snapshot = run.snapshot_dir();
    write(&snapshot, "pasta/a.md", "A2");
    write(&snapshot, "pasta/novo.md", "novo");
    fs::remove_file(snapshot.join("pasta/b.md")).unwrap_or_else(|error| panic!("{error}"));
    let outside = temp();
    for name in ["a.md", "b.md", "novo.md", "x.md"] {
        write(outside.path(), name, "fora");
    }
    let before = tree(outside.path());
    let held = temp();

    // While pruning: the kept folder becomes a link to a folder of matching names.
    let (target, keep) = (outside.path().to_path_buf(), held.path().join("pasta"));
    on_race(move |point, path| {
        if point == Race::Prune && path.ends_with("pasta") {
            swap_for_link(path, &keep, &target);
        }
    });
    let result = run.discard();
    no_race();
    ok(result);
    assert_eq!(
        tree(outside.path()),
        before,
        "nothing outside deleted or written"
    );
    assert_eq!(tree(&snapshot), tree(fixture.vault()));

    // While restoring: the folder a deleted file goes back into becomes a link.
    fs::remove_file(snapshot.join("pasta/b.md")).unwrap_or_else(|error| panic!("{error}"));
    let other = temp();
    write(other.path(), "x.md", "fora");
    let other_before = tree(other.path());
    let (target, keep) = (other.path().to_path_buf(), held.path().join("pasta 2"));
    let mut swapped = false;
    on_race(move |point, path| {
        if point == Race::Restore && path.ends_with("pasta/b.md") && !swapped {
            swapped = true;
            let folder = path.parent().unwrap_or_else(|| panic!("a parent"));
            swap_for_link(folder, &keep, &target);
        }
    });
    let result = run.discard();
    no_race();
    assert!(result.is_err(), "the write through the link is refused");
    assert_eq!(tree(other.path()), other_before, "nothing written outside");
    ok(run.discard());
    assert_eq!(tree(other.path()), other_before);
    assert_eq!(tree(&snapshot), tree(fixture.vault()));
}

#[test]
fn discard_never_opens_a_subfolder_swapped_for_a_link() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new(&[("pasta/a.md", "A")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "pasta/a.md", "A2");
    // A folder that refuses to be opened: following the link would fail the discard.
    let outside = temp();
    let locked = outside.path().join("locked");
    fs::create_dir(&locked).unwrap_or_else(|error| panic!("{error}"));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))
        .unwrap_or_else(|error| panic!("{error}"));
    let held = temp();
    let (target, keep) = (locked.clone(), held.path().join("pasta"));
    on_race(move |point, path| {
        if point == Race::Prune && path.ends_with("pasta") {
            swap_for_link(path, &keep, &target);
        }
    });
    let result = run.discard();
    no_race();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|error| panic!("{error}"));
    ok(result);
    let pasta = fs::symlink_metadata(run.snapshot_dir().join("pasta"));
    assert!(
        pasta
            .map(|found| !found.file_type().is_symlink())
            .unwrap_or(true),
        "the link is gone"
    );
    assert!(locked.is_dir(), "the link's target is untouched");
}

#[test]
fn undo_never_writes_into_a_subfolder_swapped_for_a_link() {
    let fixture = Fixture::new(&[("pasta/a.md", "A")]);
    let mut run = fixture.run();
    let snapshot = run.snapshot_dir();
    write(&snapshot, "pasta/a.md", "A2");
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(report.applied, [rel("pasta/a.md")]);
    let outside = temp();
    write(outside.path(), "x.md", "fora");
    let before = tree(outside.path());
    let held = temp();
    let (target, keep) = (outside.path().to_path_buf(), held.path().join("pasta"));
    on_race(move |point, path| {
        if point == Race::Rewrite {
            let folder = path.parent().unwrap_or_else(|| panic!("a parent"));
            swap_for_link(folder, &keep, &target);
        }
    });
    let result = run.undo(&mut report.undo);
    no_race();
    assert!(result.is_err(), "the rewrite through the link is refused");
    assert_eq!(tree(outside.path()), before, "nothing written outside");
    ok(run.discard());
    assert_eq!(tree(outside.path()), before);
    assert_eq!(tree(&snapshot), tree(&run.baseline_dir()));
}

#[test]
fn undo_never_writes_through_a_file_swapped_for_a_link() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "A2");
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(report.applied, [rel("a.md")]);
    let outside = temp();
    write(outside.path(), "canary.md", "CANARY");
    let before = tree(outside.path());
    let canary = outside.path().join("canary.md");
    on_race(move |point, path| {
        if point == Race::Rewrite {
            symlink(&canary, path).unwrap_or_else(|error| panic!("ln -s: {error}"));
        }
    });
    let result = run.undo(&mut report.undo);
    no_race();
    assert!(result.is_err(), "the write at the planted link is refused");
    assert_eq!(
        tree(outside.path()),
        before,
        "the link's target is unchanged"
    );
    assert_eq!(
        read(fixture.vault(), "a.md"),
        "A",
        "the vault itself is undone"
    );
}

#[test]
fn changeset_refuses_a_file_that_grows_past_the_cap_after_the_walk() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let run = fixture.run();
    write(&run.snapshot_dir(), "grande.md", "x");
    let cap = usize::try_from(MAX_CHANGED_BYTES).unwrap_or(usize::MAX);
    on_race(move |point, path| {
        if point == Race::Read && path.ends_with("grande.md") {
            fs::write(path, vec![b'x'; cap + (4 << 20)]).unwrap_or_else(|error| panic!("{error}"));
        }
    });
    let result = run.changeset();
    no_race();
    // The read stopped at the cap: one byte past it is all it counted.
    assert!(
        matches!(result, Err(Error::TooLarge { bytes }) if bytes == MAX_CHANGED_BYTES + 1),
        "{result:?}"
    );
}

#[test]
fn a_snapshot_root_swapped_for_a_link_fails_closed() {
    let fixture = Fixture::new(&[("a.md", "A"), ("pasta/b.md", "B")]);
    let mut run = fixture.run();
    let snapshot = run.snapshot_dir();
    write(&snapshot, "a.md", "A2");
    let changeset = ok(run.changeset());
    let outside = temp();
    for name in ["a.md", "pasta/b.md", "z.md"] {
        write(outside.path(), name, "fora");
    }
    let before = tree(outside.path());
    let held = temp();
    swap_for_link(&snapshot, &held.path().join("snapshot"), outside.path());

    let through = |result: Result<(), Error>| {
        matches!(result, Err(Error::Save(SaveError::ThroughLink { .. })))
    };
    assert!(through(run.changeset().map(drop)), "changeset");
    assert!(through(run.discard()), "discard");
    // Apply and undo never touch the snapshot's files through the link.
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(report.applied, [rel("a.md")]);
    ok(run.undo(&mut report.undo));
    assert_eq!(read(fixture.vault(), "a.md"), "A");
    assert_eq!(
        tree(outside.path()),
        before,
        "nothing outside read into, deleted or written"
    );
}

fn scoped_vault() -> Fixture {
    let fixture = Fixture::new(&[
        ("raiz.md", "raiz ![](i/comum.png)"),
        ("proj/a.md", "a ![](../i/comum.png) ![](../i/proj.png)"),
        ("proj/sub/b.md", "b"),
        ("proj/segredo.md", "s ![](../i/so-segredo.png)"),
        ("outro/c.md", "c ![](../i/outro.png)"),
    ]);
    for attachment in [
        "i/comum.png",
        "i/proj.png",
        "i/so-segredo.png",
        "i/outro.png",
    ] {
        write(fixture.vault(), attachment, "bytes");
    }
    fixture
}

fn scoped(fixture: &Fixture, scope: &Scope, exclude: &ExcludeSet) -> (Vec<String>, SnapshotReport) {
    let (run, report) = ok(RunWorkspace::from_vault(
        fixture.data.path(),
        "r1",
        fixture.vault(),
        scope,
        exclude,
    ));
    (tree(&run.snapshot_dir()).into_keys().collect(), report)
}

#[test]
fn folder_scope_takes_the_folder_and_the_attachments_its_notes_use() {
    let fixture = scoped_vault();
    let exclude = ExcludeSet::new([rel("proj/segredo.md")]);
    let scope = Scope::Folder(rel("proj"));
    let (snapshot, report) = scoped(&fixture, &scope, &exclude);
    assert_eq!(
        snapshot,
        vec!["i/comum.png", "i/proj.png", "proj/a.md", "proj/sub/b.md"]
    );
    assert_eq!(report.excluded, vec![rel("proj/segredo.md")]);
    assert_eq!(
        report.out_of_scope,
        vec![
            rel("i/outro.png"),
            rel("i/so-segredo.png"),
            rel("outro/c.md"),
            rel("raiz.md")
        ]
    );
    assert_eq!(
        ok(count(fixture.vault(), &scope, &exclude)),
        ScopeCount {
            notes: 2,
            excluded: 1
        }
    );
}

#[test]
fn a_scope_carries_only_linked_attachments_that_are_not_notes() {
    let fixture = Fixture::new(&[
        (
            "proj/a.md",
            "a outro.png ![](i/notas.md) ![](../outro/i/ok.png)",
        ),
        ("outro/i/outro.png", "x"),
        ("outro/i/ok.png", "x"),
        ("i/notas.md", "segredo"),
    ]);
    let (snapshot, report) = scoped(
        &fixture,
        &Scope::Folder(rel("proj")),
        &ExcludeSet::default(),
    );
    assert_eq!(snapshot, vec!["outro/i/ok.png", "proj/a.md"]);
    assert_eq!(
        report.out_of_scope,
        vec![rel("i/notas.md"), rel("outro/i/outro.png")]
    );
}

#[test]
fn note_scope_takes_one_note_and_its_attachments() {
    let fixture = scoped_vault();
    let scope = Scope::Note(rel("outro/c.md"));
    let (snapshot, report) = scoped(&fixture, &scope, &ExcludeSet::default());
    assert_eq!(snapshot, vec!["i/outro.png", "outro/c.md"]);
    assert!(report.excluded.is_empty());
    assert_eq!(
        ok(count(fixture.vault(), &scope, &ExcludeSet::default())),
        ScopeCount {
            notes: 1,
            excluded: 0
        }
    );
}

#[test]
fn a_path_in_prose_carries_no_attachment_into_the_scope() {
    let fixture = Fixture::new(&[
        ("proj/a.md", "veja i/outro.png e `i/codigo.png` no texto"),
        ("proj/b.md", "<!-- ![](i/comentado.png) -->"),
    ]);
    for attachment in ["i/outro.png", "i/codigo.png", "i/comentado.png"] {
        write(fixture.vault(), attachment, "bytes");
    }
    let scope = Scope::Folder(rel("proj"));
    let (files, _) = scoped(&fixture, &scope, &ExcludeSet::default());
    assert_eq!(files, vec!["proj/a.md", "proj/b.md"]);
}

#[test]
fn a_name_in_prose_keeps_no_attachment_only_an_excluded_note_links_to() {
    let fixture = Fixture::new(&[
        ("S.md", "segredo ![](i/cofre.png)"),
        ("aberta.md", "o arquivo cofre.png e i/cofre.png são antigos"),
    ]);
    write(fixture.vault(), "i/cofre.png", "bytes");
    let (files, report) = scoped(&fixture, &Scope::Vault, &ExcludeSet::new([rel("S.md")]));
    assert_eq!(files, vec!["aberta.md"]);
    assert_eq!(report.excluded, vec![rel("S.md"), rel("i/cofre.png")]);
}

#[test]
fn markdown_links_resolve_from_the_note_only() {
    let fixture = Fixture::new(&[(
        "proj/sub/b.md",
        "[pdf][r] e ![foto](<../../i/foto 1.png>) e [raiz](/files/raiz.pdf#p2)\n\n\
         [r]: ../../files/rel%20a.pdf",
    )]);
    for attachment in [
        "files/rel a.pdf",
        "i/foto 1.png",
        "files/raiz.pdf",
        "i/fora.png",
    ] {
        write(fixture.vault(), attachment, "bytes");
    }
    let (files, _) = scoped(
        &fixture,
        &Scope::Folder(rel("proj")),
        &ExcludeSet::default(),
    );
    // A `/`-led link names no file, as in the preview.
    assert_eq!(
        files,
        vec!["files/rel a.pdf", "i/foto 1.png", "proj/sub/b.md"]
    );
}

#[test]
fn a_link_carries_only_the_file_the_preview_shows() {
    let fixture = Fixture::new(&[("Pasta/Nota.md", "![](i/Foto.png)")]);
    for attachment in ["Pasta/i/Foto.png", "i/Foto.png"] {
        write(fixture.vault(), attachment, "bytes");
    }
    let scope = Scope::Note(rel("Pasta/Nota.md"));
    let (files, _) = scoped(&fixture, &scope, &ExcludeSet::default());
    assert_eq!(files, vec!["Pasta/Nota.md", "Pasta/i/Foto.png"]);
}

#[test]
fn a_link_to_another_file_keeps_no_attachment_only_an_excluded_note_uses() {
    let fixture = Fixture::new(&[
        ("Pasta/Nota.md", "![](i/Foto.png)"),
        ("Segredo.md", "![](i/Foto.png)"),
    ]);
    for attachment in ["Pasta/i/Foto.png", "i/Foto.png"] {
        write(fixture.vault(), attachment, "bytes");
    }
    let exclude = ExcludeSet::new([rel("Segredo.md")]);
    let (files, report) = scoped(&fixture, &Scope::Vault, &exclude);
    assert_eq!(files, vec!["Pasta/Nota.md", "Pasta/i/Foto.png"]);
    assert_eq!(report.excluded, vec![rel("Segredo.md"), rel("i/Foto.png")]);
}

#[test]
fn an_excluded_note_in_scope_sends_nothing() {
    let fixture = scoped_vault();
    let exclude = ExcludeSet::new([rel("proj/segredo.md")]);
    let scope = Scope::Note(rel("proj/segredo.md"));
    let (snapshot, report) = scoped(&fixture, &scope, &exclude);
    assert!(snapshot.is_empty(), "{snapshot:?}");
    assert_eq!(report.excluded, vec![rel("proj/segredo.md")]);
    assert_eq!(
        ok(count(fixture.vault(), &scope, &exclude)),
        ScopeCount {
            notes: 0,
            excluded: 1
        }
    );
}

#[test]
fn vault_scope_count_matches_the_snapshot() {
    let fixture = scoped_vault();
    let exclude = ExcludeSet::new([rel("proj/segredo.md"), rel("outro")]);
    let (snapshot, report) = scoped(&fixture, &Scope::Vault, &exclude);
    assert!(report.out_of_scope.is_empty());
    assert!(!snapshot.contains(&"i/so-segredo.png".to_owned()));
    assert!(!snapshot.contains(&"i/outro.png".to_owned()));
    let notes = snapshot.iter().filter(|p| p.ends_with(".md")).count();
    assert_eq!(
        ok(count(fixture.vault(), &Scope::Vault, &exclude)),
        ScopeCount { notes, excluded: 2 }
    );
}

#[test]
fn an_exclusion_covers_every_spelling_the_volume_resolves_to_its_entry() {
    let fixture = Fixture::new(&[("Trabalho/Chaves.md", "segredo"), ("Outra.md", "ok")]);
    let alias = "TRABALHO/chaves.md";
    // A case-insensitive volume (the macOS default) opens the same file by either spelling.
    let same_entry = fs::metadata(fixture.vault().join(alias)).is_ok();
    let exclude = ExcludeSet::new([rel(alias)]);

    let (snapshot, report) = scoped(&fixture, &Scope::Vault, &exclude);
    let counted = ok(count(fixture.vault(), &Scope::Vault, &exclude));
    if same_entry {
        assert_eq!(snapshot, vec!["Outra.md"]);
        assert_eq!(report.excluded, vec![rel("Trabalho/Chaves.md")]);
        assert_eq!(
            counted,
            ScopeCount {
                notes: 1,
                excluded: 1
            }
        );
        let folder = ExcludeSet::new([rel("trabalho")]);
        assert_eq!(
            ok(count(fixture.vault(), &Scope::Vault, &folder)),
            ScopeCount {
                notes: 1,
                excluded: 1
            }
        );
    } else {
        assert_eq!(snapshot, vec!["Outra.md", "Trabalho/Chaves.md"]);
        assert_eq!(
            counted,
            ScopeCount {
                notes: 2,
                excluded: 0
            }
        );
    }
}

#[test]
fn an_excluded_note_keeps_its_case_alias_attachment_out() {
    let fixture = Fixture::new(&[
        (
            "Segredo.md",
            "segredo ![](I/segredo.png) [doc](Files/segredo.pdf) [long](sub/File\u{017F}/longs.pdf)",
        ),
        ("Publica.md", "aberta ![](I/visivel.png)"),
    ]);
    for attachment in [
        "I/segredo.png",
        "Files/segredo.pdf",
        "sub/File\u{017F}/longs.pdf",
        "I/visivel.png",
    ] {
        write(fixture.vault(), attachment, "bytes");
    }
    let exclude = ExcludeSet::new([rel("Segredo.md")]);
    let (files, report) = scoped(&fixture, &Scope::Vault, &exclude);
    assert_eq!(files, vec!["I/visivel.png", "Publica.md"]);
    assert_eq!(
        report.excluded,
        vec![
            rel("Files/segredo.pdf"),
            rel("I/segredo.png"),
            rel("Segredo.md"),
            rel("sub/File\u{017F}/longs.pdf"),
        ]
    );
}

#[test]
fn skipped_note_alternate_trash_and_withheld_text_attachment_keep_attachments_out() {
    // N01: a note with a snapshot-ineligible name (bidi override) inside an excluded folder still
    // withholds its exclusive attachment.
    let fixture = Fixture::new(&[("Publica.md", "aberta")]);
    write(
        fixture.vault(),
        "privado/segredo\u{202E}txt.md",
        "![](../i/do-pulado.png)",
    );
    write(fixture.vault(), "i/do-pulado.png", "bytes");

    // N02: an alternate spelling of Trash (`TRASH/`) with an encoded link still withholds its
    // exclusive attachment.
    write(
        fixture.vault(),
        "TRASH/apagada.md",
        "![](i/foto%20lixo.png)",
    );
    write(fixture.vault(), "i/foto lixo.png", "bytes");

    // N03: a withheld text attachment (`i/anexo.md`) cannot authorize another attachment
    // (`i/transitivo.png`) that only it references.
    write(fixture.vault(), "Segredo.md", "[nota](i/anexo.md)");
    write(fixture.vault(), "i/anexo.md", "![](transitivo.png)");
    write(fixture.vault(), "i/transitivo.png", "bytes");

    let exclude = ExcludeSet::new([rel("privado"), rel("Segredo.md")]);
    let (files, report) = scoped(&fixture, &Scope::Vault, &exclude);
    assert_eq!(files, vec!["Publica.md"]);
    assert!(report.excluded.contains(&rel("i/do-pulado.png")));
    assert!(report.excluded.contains(&rel("i/foto lixo.png")));
    assert!(report.excluded.contains(&rel("i/anexo.md")));
    assert!(report.excluded.contains(&rel("i/transitivo.png")));
}

// MARK: - Someone with access to the vault swaps entries while the snapshot is made.

fn snapshot_of(
    fixture: &Fixture,
    exclude: &ExcludeSet,
) -> Result<(RunWorkspace, SnapshotReport), Error> {
    let made = RunWorkspace::from_vault(
        fixture.data.path(),
        "r1",
        fixture.vault(),
        &Scope::Vault,
        exclude,
    );
    no_race();
    made
}

fn leaked(root: &Path, canary: &str) -> bool {
    tree(root)
        .values()
        .any(|bytes| String::from_utf8_lossy(bytes).contains(canary))
}

#[test]
fn snapshot_copy_never_follows_a_folder_swapped_for_a_link_after_the_walk() {
    let fixture = Fixture::new(&[("a.md", "A"), ("pasta/b.md", "B")]);
    let outside = temp();
    write(outside.path(), "b.md", "CANARY-7f3a");
    let held = temp();
    let (target, held_path) = (outside.path().to_path_buf(), held.path().join("pasta"));
    let mut swapped = false;
    on_race(move |point, path| {
        if point == Race::Copy && !swapped && path.ends_with("pasta/b.md") {
            swapped = true;
            if let Some(folder) = path.parent() {
                swap_for_link(folder, &held_path, &target);
            }
        }
    });
    let made = snapshot_of(&fixture, &ExcludeSet::default());
    assert!(
        !leaked(fixture.data.path(), "CANARY"),
        "nothing outside the vault is read"
    );
    let (run, _) = ok(made);
    assert_eq!(
        read(&run.snapshot_dir(), "pasta/b.md"),
        "B",
        "the file the walk found"
    );
}

#[test]
fn a_hard_link_to_a_note_in_an_excluded_folder_stays_out() {
    let fixture = Fixture::new(&[("privado/T.md", "SEGREDO-91c2"), ("a.md", "A")]);
    fs::hard_link(
        fixture.vault().join("privado/T.md"),
        fixture.vault().join("copia.md"),
    )
    .unwrap_or_else(|error| panic!("ln: {error}"));
    let (run, report) = ok(snapshot_of(&fixture, &ExcludeSet::new([rel("privado")])));
    assert_eq!(report.hard_linked, vec![rel("copia.md")]);
    assert_eq!(
        tree(&run.snapshot_dir()).into_keys().collect::<Vec<_>>(),
        vec!["a.md"]
    );
}

#[test]
fn a_note_swapped_for_a_hard_link_after_the_walk_stays_out() {
    let fixture = Fixture::new(&[("S.md", "SEGREDO-91c2"), ("a.md", "A")]);
    on_race(move |point, path| {
        if point == Race::Copy && path.ends_with("a.md") {
            fs::remove_file(path).unwrap_or_else(|error| panic!("rm: {error}"));
            fs::hard_link(path.with_file_name("S.md"), path)
                .unwrap_or_else(|error| panic!("ln: {error}"));
        }
    });
    let made = snapshot_of(&fixture, &ExcludeSet::new([rel("S.md")]));
    assert!(!leaked(fixture.data.path(), "SEGREDO"));
    assert!(
        made.is_err(),
        "a file replaced since the walk fails the snapshot"
    );
}

// MARK: - Memory a changeset holds.

mod peak {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    /// `System`, counting the bytes each thread holds so a test can bound what one call takes.
    struct Counting;

    thread_local! {
        static LIVE: Cell<usize> = const { Cell::new(0) };
        static PEAK: Cell<usize> = const { Cell::new(0) };
    }

    fn add(size: usize) {
        let _ = LIVE.try_with(|live| {
            let now = live.get().saturating_add(size);
            live.set(now);
            let _ = PEAK.try_with(|peak| peak.set(peak.get().max(now)));
        });
    }

    fn sub(size: usize) {
        let _ = LIVE.try_with(|live| live.set(live.get().saturating_sub(size)));
    }

    // SAFETY: every call goes to `System` unchanged; the counters only look at sizes.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: the caller's contract for `alloc` passes on as is.
            let pointer = unsafe { System.alloc(layout) };
            if !pointer.is_null() {
                add(layout.size());
            }
            pointer
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            // SAFETY: as for `alloc`.
            let pointer = unsafe { System.alloc_zeroed(layout) };
            if !pointer.is_null() {
                add(layout.size());
            }
            pointer
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            sub(layout.size());
            // SAFETY: as for `alloc`.
            unsafe { System.dealloc(pointer, layout) }
        }

        unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            // SAFETY: as for `alloc`.
            let moved = unsafe { System.realloc(pointer, layout, new_size) };
            if !moved.is_null() {
                sub(layout.size());
                add(new_size);
            }
            moved
        }
    }

    #[global_allocator]
    static COUNTING: Counting = Counting;

    /// What `run` returned, and the most bytes this thread held at once meanwhile beyond what it
    /// held before.
    pub(super) fn of<T>(run: impl FnOnce() -> T) -> (T, usize) {
        let before = LIVE.with(Cell::get);
        PEAK.with(|peak| peak.set(before));
        let out = run();
        (out, PEAK.with(Cell::get).saturating_sub(before))
    }
}

#[test]
fn changeset_hashes_a_large_unchanged_file_without_holding_it() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let size = usize::try_from(3 * MAX_CHANGED_BYTES).unwrap_or(usize::MAX);
    fs::write(fixture.vault().join("grande.pdf"), vec![b'x'; size])
        .unwrap_or_else(|error| panic!("{error}"));
    let run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "A2");
    let (changeset, held) = peak::of(|| run.changeset());
    assert_eq!(ok(changeset).changes.len(), 1);
    let cap = usize::try_from(MAX_CHANGED_BYTES).unwrap_or(usize::MAX);
    assert!(held < cap, "the changeset held {held} bytes at once");
}

#[test]
fn a_file_past_both_limits_is_read_no_further_than_them() {
    use crate::changeset::{Scanned, digest};

    /// Zeros without end, counting what is read: a file still growing as it is hashed.
    struct Endless(u64);

    impl std::io::Read for Endless {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            // Stops at 256 MiB so a read that is not cut off ends, failing the bound below.
            let left = (256u64 << 20).saturating_sub(self.0);
            let read = into.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            into[..read].fill(0);
            self.0 += read as u64;
            Ok(read)
        }
    }

    let (old, keep, chunk) = (1u64 << 20, 2u64 << 20, 64u64 << 10);
    let mut source = Endless(0);
    let scanned = digest(&mut source, 0, keep, old, Some(&hash(b"base")));
    assert!(matches!(scanned, Ok(Scanned::Over)), "{scanned:?}");
    assert!(source.0 <= keep + chunk, "read {} bytes", source.0);

    let mut source = Endless(0);
    let scanned = digest(&mut source, 0, keep / 4, old, Some(&hash(b"base")));
    assert!(matches!(scanned, Ok(Scanned::Over)), "{scanned:?}");
    assert!(source.0 <= old + chunk, "read {} bytes", source.0);
}

// MARK: - Aplicar and Desfazer when the disk or the vault gets in the way.

use std::os::unix::fs::PermissionsExt;

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|error| panic!("chmod {}: {error}", path.display()));
}

fn mode_of(path: &Path) -> u32 {
    fs::symlink_metadata(path)
        .unwrap_or_else(|error| panic!("{error}"))
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn a_private_folder_is_created_or_narrowed_and_never_follows_a_link() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let shared = tmp.path().join("dados");
    fs::create_dir_all(&shared).expect("dirs");
    set_mode(&shared, 0o755);

    crate::create_private_dir(&shared).expect("private dir");
    assert_eq!(mode_of(&shared), 0o700);

    let leaf = shared.join("a/b");
    crate::create_private_dir(&leaf).expect("private leaf");
    assert_eq!(mode_of(&leaf), 0o700);

    let target = tmp.path().join("fora");
    fs::create_dir(&target).expect("target");
    set_mode(&target, 0o755);
    let link = shared.join("link");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    assert!(crate::create_private_dir(&link).is_err());
    assert_eq!(mode_of(&target), 0o755, "the link's target was not opened");
}

/// AN-08: a nested note moved to `Trash/` keeps the folder its relative links resolve against,
/// so its exclusive attachment (here named with an encoded character) stays out of later
/// snapshots while an attachment an included note also uses stays in.
#[test]
fn a_nested_trashed_note_keeps_its_exclusive_attachment_out() {
    let fixture = Fixture::new(&[
        ("Pasta/Publica.md", "![](i/comum.png)"),
        (
            "Pasta/Segredo.md",
            "![](i/cofre%C3%A9.png)\n![](i/comum.png)",
        ),
    ]);
    for attachment in ["Pasta/i/cofreé.png", "Pasta/i/comum.png"] {
        write(fixture.vault(), attachment, "bytes");
    }
    // The note is in the snapshot when the run starts; the user may exclude it while the agent
    // runs, and the approved deletion still moves it to the Trash.
    let (mut run, _) = fixture.run_excluding(&ExcludeSet::default());
    fs::remove_file(run.snapshot_dir().join("Pasta/Segredo.md")).expect("delete in the snapshot");
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));

    assert_eq!(
        read(fixture.vault(), "Trash/Segredo.md"),
        "![](i/cofre%C3%A9.png)\n![](i/comum.png)"
    );
    let context = crate::trash_context::load(fixture.vault()).expect("context");
    assert_eq!(context.get("Segredo.md").map(String::as_str), Some("Pasta"));

    let (next, _) = ok(RunWorkspace::from_vault(
        fixture.data.path(),
        "r2",
        fixture.vault(),
        &Scope::Vault,
        &ExcludeSet::default(),
    ));
    let files: std::collections::BTreeSet<String> =
        tree(&next.snapshot_dir()).into_keys().collect();
    assert!(
        !files.contains("Pasta/i/cofreé.png"),
        "the trashed note's exclusive attachment came along: {files:?}"
    );
    assert!(
        files.contains("Pasta/i/comum.png"),
        "an attachment the included note uses was left out: {files:?}"
    );
    assert!(files.contains("Pasta/Publica.md"), "{files:?}");

    ok(run.undo(&mut report.undo));
    assert!(!fixture.vault().join("Trash/Segredo.md").exists());
    let context = crate::trash_context::load(fixture.vault()).expect("context");
    assert!(
        context.is_empty(),
        "the undo kept a stale entry: {context:?}"
    );
}

#[test]
fn a_private_folder_refuses_a_parent_another_user_could_write() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let shared = tmp.path().join("compartilhada");
    fs::create_dir(&shared).expect("shared");
    set_mode(&shared, 0o777);
    assert!(
        crate::create_private_dir(&shared.join("filha")).is_err(),
        "a folder in a non-sticky world-writable parent was accepted"
    );

    // A sticky folder such as /tmp is fine: only the owner can replace an entry there.
    set_mode(&shared, 0o1777);
    crate::create_private_dir(&shared.join("filha")).expect("sticky parent");
}

#[test]
fn the_vault_trash_is_narrowed_before_a_note_lands_in_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let vault = tmp.path().join("cofre");
    fs::create_dir(&vault).expect("vault");
    let trash = vault.join("Trash");
    fs::create_dir(&trash).expect("trash");
    set_mode(&trash, 0o755);

    assert_eq!(crate::private_trash(&vault).expect("trash").0, trash);
    assert_eq!(mode_of(&trash), 0o700);

    let elsewhere = tmp.path().join("fora");
    fs::create_dir(&elsewhere).expect("elsewhere");
    let linked = tmp.path().join("ligado");
    fs::create_dir(&linked).expect("linked");
    std::os::unix::fs::symlink(&elsewhere, linked.join("Trash")).expect("symlink");
    assert!(
        crate::private_trash(&linked).is_err(),
        "a Trash link is refused"
    );
}

#[test]
fn apply_keeps_what_it_wrote_and_its_undo_when_bookkeeping_fails() {
    let fixture = Fixture::new(&[("a.md", "A"), ("b.md", "B")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "A2");
    write(&run.snapshot_dir(), "b.md", "B2");
    let changeset = ok(run.changeset());
    let baseline = run.baseline_dir();
    set_mode(&baseline, 0o500);
    let result = run.apply(&changeset, fixture.vault(), &no_unsaved());
    set_mode(&baseline, 0o700);
    let Err(Error::Bookkeeping { report, .. }) = result else {
        panic!("{result:?}");
    };
    let mut report = *report;
    assert_eq!(report.applied, vec![rel("a.md")], "nothing more is tried");
    assert_eq!(read(fixture.vault(), "a.md"), "A2");
    assert_eq!(read(fixture.vault(), "b.md"), "B");
    ok(run.undo(&mut report.undo));
    assert_eq!(read(fixture.vault(), "a.md"), "A");
}

#[test]
fn undo_is_refused_whole_when_a_trashed_note_is_gone_from_the_trash() {
    let fixture = Fixture::new(&[("a.md", "A"), ("b.md", "B")]);
    let mut run = fixture.run();
    fs::remove_file(run.snapshot_dir().join("a.md")).unwrap_or_else(|error| panic!("{error}"));
    write(&run.snapshot_dir(), "b.md", "B2");
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    fs::remove_file(fixture.vault().join("Trash/a.md")).unwrap_or_else(|error| panic!("{error}"));
    let result = run.undo(&mut report.undo);
    assert!(
        matches!(&result, Err(Error::UndoRefused(paths)) if *paths == vec![rel("a.md")]),
        "{result:?}"
    );
    assert_eq!(read(fixture.vault(), "b.md"), "B2", "nothing was put back");
}

#[test]
fn undo_never_writes_over_an_edit_made_after_its_check() {
    let fixture = Fixture::new(&[("a.md", "A"), ("c.md", "C")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "A2");
    write(&run.snapshot_dir(), "c.md", "C2");
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    on_race(|point, path| {
        if point == Race::Undo && path.ends_with("a.md") {
            fs::write(path, "editado").unwrap_or_else(|error| panic!("{error}"));
        }
    });
    let result = run.undo(&mut report.undo);
    no_race();
    assert!(result.is_err(), "{result:?}");
    assert_eq!(read(fixture.vault(), "a.md"), "editado");
    assert_eq!(
        read(fixture.vault(), "c.md"),
        "C",
        "the step before it was put back"
    );
    assert!(!report.undo.is_empty(), "what was not put back is kept");
}

#[test]
fn a_file_that_became_a_folder_is_refused_before_any_write() {
    let fixture = Fixture::new(&[("a.md", "A"), ("b.md", "B")]);
    let mut run = fixture.run();
    let snapshot = run.snapshot_dir();
    write(&snapshot, "b.md", "B2");
    fs::remove_file(snapshot.join("a.md")).unwrap_or_else(|error| panic!("{error}"));
    write(&snapshot, "a.md/x.md", "X");
    let changeset = ok(run.changeset());
    let before = tree(fixture.vault());
    let result = run.apply(&changeset, fixture.vault(), &no_unsaved());
    assert_eq!(tree(fixture.vault()), before, "the vault is untouched");
    assert!(result.is_err(), "{result:?}");
}

#[test]
fn deletions_go_into_an_owner_only_trash() {
    let fixture = Fixture::new(&[("privado/b.md", "B"), ("c.md", "C")]);
    let mut run = fixture.run();
    fs::remove_file(run.snapshot_dir().join("privado/b.md"))
        .unwrap_or_else(|error| panic!("{error}"));
    let changeset = ok(run.changeset());
    ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(
        mode_of(&fixture.vault().join("Trash")),
        0o700,
        "a new Trash"
    );

    let fixture = Fixture::new(&[("c.md", "C"), ("Trash/velha.md", "x")]);
    set_mode(&fixture.vault().join("Trash"), 0o755);
    let mut run = fixture.run();
    fs::remove_file(run.snapshot_dir().join("c.md")).unwrap_or_else(|error| panic!("{error}"));
    let changeset = ok(run.changeset());
    ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(
        mode_of(&fixture.vault().join("Trash")),
        0o700,
        "an open Trash"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn an_acl_on_the_trash_is_dropped_before_a_note_goes_in() {
    use std::process::Command;

    let has_acl = |path: &Path| {
        let listed = Command::new("/bin/ls")
            .arg("-led")
            .arg(path)
            .output()
            .unwrap_or_else(|error| panic!("{error}"));
        String::from_utf8_lossy(&listed.stdout).lines().count() > 1
    };
    let fixture = Fixture::new(&[("c.md", "C"), ("Trash/velha.md", "x")]);
    let trash = fixture.vault().join("Trash");
    set_mode(&trash, 0o700);
    let granted = Command::new("/bin/chmod")
        .arg("+a")
        .arg("everyone allow list,search,readattr")
        .arg(&trash)
        .status()
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(granted.success() && has_acl(&trash));
    let mut run = fixture.run();
    fs::remove_file(run.snapshot_dir().join("c.md")).unwrap_or_else(|error| panic!("{error}"));
    let changeset = ok(run.changeset());
    ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert!(
        !has_acl(&trash),
        "the Trash still grants access through an ACL"
    );
}

// MARK: - A write published but not synced on disk (`Saved::unsynced`) is still a write.

use safe_save::fault::{self, Point};

#[test]
fn apply_keeps_a_write_it_could_not_confirm_on_disk_with_its_undo_and_baseline() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "A2");
    let changeset = ok(run.changeset());
    fault::fail_next(Point::FolderSync, libc::EIO);
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(report.applied, vec![rel("a.md")], "{:?}", report.failed);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(
        report.unconfirmed,
        vec![rel("a.md")],
        "the warning names it"
    );
    assert_eq!(read(fixture.vault(), "a.md"), "A2");
    assert_eq!(run.baseline_hash(&rel("a.md")), Some(&hash(b"A2")));
    assert!(
        ok(run.changeset()).is_empty(),
        "nothing is left to apply again"
    );
    ok(run.undo(&mut report.undo));
    assert_eq!(read(fixture.vault(), "a.md"), "A");
}

#[test]
fn undo_finishes_a_put_back_it_could_not_confirm_on_disk() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "A2");
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    fault::fail_next(Point::FolderSync, libc::EIO);
    let result = run.undo(&mut report.undo);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(ok(result), vec![rel("a.md")], "the warning names it");
    assert!(report.undo.is_empty(), "nothing is left for another try");
    assert_eq!(read(fixture.vault(), "a.md"), "A");
    assert_eq!(run.baseline_hash(&rel("a.md")), Some(&hash(b"A")));
}

// MARK: - Desfazer's bookkeeping: the baselines and the manifest.

#[test]
fn desfazer_stays_offered_until_its_bookkeeping_is_saved() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "A2");
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    let dir = run.dir.clone();
    let mode = mode_of(&dir);
    set_mode(&dir, 0o500);
    let result = run.undo(&mut report.undo);
    set_mode(&dir, mode);
    assert!(
        result.is_err(),
        "the manifest could not be saved: {result:?}"
    );
    assert_eq!(read(fixture.vault(), "a.md"), "A", "the vault was put back");
    assert!(
        !report.undo.is_empty(),
        "Desfazer is still offered for what it has not recorded"
    );
    ok(run.undo(&mut report.undo));
    assert!(report.undo.is_empty());
    let saved = ok(read_manifest(&dir)).and_then(|saved| saved.baseline.get(&rel("a.md")).cloned());
    assert_eq!(
        saved,
        Some(hash(b"A")),
        "the saved manifest has the old baseline"
    );
}

#[test]
fn desfazer_retried_after_a_failed_snapshot_rewrite_puts_the_snapshot_back() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let mut run = fixture.run();
    let snapshot = run.snapshot_dir();
    let before = tree(fixture.vault());
    write(&snapshot, "a.md", "A2");
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    let mode = mode_of(&snapshot);
    on_race(|point, path| {
        if point == Race::Rewrite
            && let Some(folder) = path.parent()
        {
            set_mode(folder, 0o500);
        }
    });
    let result = run.undo(&mut report.undo);
    no_race();
    set_mode(&snapshot, mode);
    assert!(result.is_err(), "the snapshot could not be rewritten");
    assert!(!report.undo.is_empty(), "Desfazer is still offered");

    ok(run.undo(&mut report.undo));
    assert!(report.undo.is_empty());
    assert_eq!(tree(fixture.vault()), before, "the vault is put back");
    assert_eq!(tree(&snapshot), before, "the snapshot is put back");
    let changeset = ok(run.changeset());
    assert!(changeset.is_empty(), "{:?}", changeset.changes);
}

#[test]
fn desfazer_retried_after_a_failed_baseline_rewrite_keeps_a_later_snapshot_write() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let mut run = fixture.run();
    let snapshot = run.snapshot_dir();
    write(&snapshot, "a.md", "A2");
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    let baseline = run.baseline_dir();
    let mode = mode_of(&baseline);
    on_race(|point, path| {
        if point == Race::Baseline
            && let Some(folder) = path.parent()
        {
            set_mode(folder, 0o500);
        }
    });
    let result = run.undo(&mut report.undo);
    no_race();
    set_mode(&baseline, mode);
    assert!(result.is_err(), "the baseline could not be rewritten");
    assert_eq!(read(&snapshot, "a.md"), "A", "the snapshot was put back");

    write(&snapshot, "a.md", "A2");
    ok(run.undo(&mut report.undo));
    assert!(report.undo.is_empty());
    assert_eq!(
        read(&snapshot, "a.md"),
        "A2",
        "the agent's later write stays"
    );
    assert_eq!(run.baseline_hash(&rel("a.md")), Some(&hash(b"A")));
    assert_eq!(read(fixture.vault(), "a.md"), "A");
}

#[test]
fn a_baseline_that_cannot_be_rewritten_keeps_the_bytes_its_hash_names() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "a.md", "A2");
    let changeset = ok(run.changeset());
    let baseline = run.baseline_dir();
    let mode = mode_of(&baseline);
    on_race(|point, path| {
        if point == Race::Baseline
            && let Some(folder) = path.parent()
        {
            set_mode(folder, 0o500);
        }
    });
    let result = run.apply(&changeset, fixture.vault(), &no_unsaved());
    no_race();
    set_mode(&baseline, mode);
    assert!(
        matches!(result, Err(Error::Bookkeeping { .. })),
        "{result:?}"
    );
    let kept = fs::read(baseline.join("a.md")).ok();
    assert_eq!(
        kept.as_deref().map(hash).as_ref(),
        run.baseline_hash(&rel("a.md")),
        "the baseline file holds what its hash names"
    );
}

#[test]
fn trashed_note_keeps_its_exclusive_attachment_out_of_vault_snapshot() {
    let fixture = Fixture::new(&[("Publica.md", "![](i/publica.png)\n![](i/comum.png)")]);
    write(
        fixture.vault(),
        "Trash/Segredo.md",
        "![](i/segredo.png)\n![](i/comum.png)",
    );
    for attachment in ["i/publica.png", "i/comum.png", "i/segredo.png"] {
        write(fixture.vault(), attachment, "bytes");
    }
    let (files, report) = scoped(&fixture, &Scope::Vault, &ExcludeSet::default());
    assert_eq!(files, vec!["Publica.md", "i/comum.png", "i/publica.png"]);
    assert_eq!(report.excluded, vec![rel("i/segredo.png")]);
}

#[test]
fn deleting_an_already_absent_file_keeps_undo_when_manifest_save_fails() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let mut run = fixture.run();
    fs::remove_file(run.snapshot_dir().join("a.md")).unwrap_or_else(|error| panic!("{error}"));
    fs::remove_file(fixture.vault().join("a.md")).unwrap_or_else(|error| panic!("{error}"));
    let changeset = ok(run.changeset());

    let dir = run.dir.clone();
    let mode = mode_of(&dir);
    set_mode(&dir, 0o500);
    let result = run.apply(&changeset, fixture.vault(), &no_unsaved());
    set_mode(&dir, mode);

    let Err(Error::Bookkeeping { report, .. }) = result else {
        panic!("expected Bookkeeping error, got {result:?}");
    };
    let mut report = *report;
    assert!(
        !report.undo.is_empty(),
        "Desfazer must stay offered while baseline/manifest bookkeeping is ahead of run.json"
    );

    ok(run.undo(&mut report.undo));
    assert!(report.undo.is_empty());
    assert_eq!(read(&run.snapshot_dir(), "a.md"), "A");
    assert_eq!(run.baseline_hash(&rel("a.md")), Some(&hash(b"A")));
    let saved = ok(read_manifest(&dir)).and_then(|saved| saved.baseline.get(&rel("a.md")).cloned());
    assert_eq!(saved, Some(hash(b"A")));
}

/// EIO, the same on macOS and Linux.
const EIO: libc::c_int = 5;

/// V9-3: a move to the Trash and a restore from it whose folder sync fails are done all the same,
/// and Aplicar and Desfazer name the note as unconfirmed, as they do a write.
#[test]
fn aplicar_and_desfazer_report_trash_moves_the_system_did_not_confirm() {
    let fixture = Fixture::new(&[("pasta/b.md", "B")]);
    let mut run = fixture.run();
    fs::remove_file(run.snapshot_dir().join("pasta/b.md"))
        .unwrap_or_else(|error| panic!("{error}"));
    let changeset = ok(run.changeset());

    safe_save::fault::fail_next(safe_save::fault::Point::FolderSync, EIO);
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(report.applied, vec![rel("pasta/b.md")]);
    assert_eq!(read(fixture.vault(), "Trash/b.md"), "B");
    assert_eq!(report.unconfirmed, vec![rel("pasta/b.md")]);

    safe_save::fault::fail_next(safe_save::fault::Point::FolderSync, EIO);
    let unconfirmed = ok(run.undo(&mut report.undo));
    assert_eq!(read(fixture.vault(), "pasta/b.md"), "B");
    assert_eq!(unconfirmed, vec![rel("pasta/b.md")]);
}

/// A deleted note's folder is recorded for the Trash before the note moves, and the note moves
/// only once that record is confirmed on disk: otherwise a power cut could leave it in the Trash
/// with nothing to resolve its relative attachments from, and those would reach later snapshots.
#[test]
fn a_deletion_waits_for_its_trash_context_to_be_durable() {
    let fixture = Fixture::new(&[("pasta/b.md", "B")]);
    let mut run = fixture.run();
    fs::remove_file(run.snapshot_dir().join("pasta/b.md"))
        .unwrap_or_else(|error| panic!("{error}"));
    let changeset = ok(run.changeset());

    // The vault folder's sync for `Trash/`, then both syncs of the record's folders.
    safe_save::fault::fail_next_times(safe_save::fault::Point::ParentSync, EIO, 3);
    let refused = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    safe_save::fault::fail_next_times(safe_save::fault::Point::ParentSync, EIO, 0);
    assert!(
        refused.applied.is_empty() && refused.failed.len() == 1,
        "the note went to the Trash with its folder unconfirmed: {refused:?}"
    );
    assert_eq!(read(fixture.vault(), "pasta/b.md"), "B");
    assert!(!fixture.vault().join("Trash/b.md").exists());

    let report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(report.applied, vec![rel("pasta/b.md")]);
    let context = crate::trash_context::load(fixture.vault()).expect("context");
    assert_eq!(context.get("b.md").map(String::as_str), Some("pasta"));
}

/// Ticket 08 re-review: Desfazer of a deletion whose move back is unconfirmed keeps the note's
/// folder record, since a power cut could put the note back in the Trash.
#[test]
fn desfazer_keeps_the_trash_context_of_an_unconfirmed_restore() {
    let fixture = Fixture::new(&[("pasta/b.md", "B")]);
    let mut run = fixture.run();
    fs::remove_file(run.snapshot_dir().join("pasta/b.md"))
        .unwrap_or_else(|error| panic!("{error}"));
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(report.applied, vec![rel("pasta/b.md")]);

    safe_save::fault::fail_next(safe_save::fault::Point::FolderSync, EIO);
    let unconfirmed = ok(run.undo(&mut report.undo));
    assert_eq!(read(fixture.vault(), "pasta/b.md"), "B");
    assert_eq!(unconfirmed, vec![rel("pasta/b.md")]);
    let context = crate::trash_context::load(fixture.vault()).expect("context");
    assert_eq!(context.get("b.md").map(String::as_str), Some("pasta"));
}

/// V9-3: Desfazer of a file Aplicar created moves it to the Trash; an unconfirmed move is named.
#[test]
fn desfazer_reports_a_created_file_it_trashed_without_confirmation() {
    let fixture = Fixture::new(&[("a.md", "A")]);
    let mut run = fixture.run();
    write(&run.snapshot_dir(), "novo.md", "N");
    let changeset = ok(run.changeset());
    let mut report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert!(report.unconfirmed.is_empty());

    safe_save::fault::fail_next(safe_save::fault::Point::FolderSync, EIO);
    let unconfirmed = ok(run.undo(&mut report.undo));
    assert_eq!(read(fixture.vault(), "Trash/novo.md"), "N");
    assert_eq!(unconfirmed, vec![rel("novo.md")]);
}

/// V9-2: a `Trash/` Aplicar makes is synced into the vault folder; when that sync fails the note
/// moved into it is named unconfirmed.
#[test]
fn a_trash_folder_the_system_did_not_confirm_makes_its_note_unconfirmed() {
    let fixture = Fixture::new(&[("b.md", "B")]);
    let mut run = fixture.run();
    fs::remove_file(run.snapshot_dir().join("b.md")).unwrap_or_else(|error| panic!("{error}"));
    let changeset = ok(run.changeset());

    safe_save::fault::fail_next(safe_save::fault::Point::ParentSync, EIO);
    let report = ok(run.apply(&changeset, fixture.vault(), &no_unsaved()));
    assert_eq!(read(fixture.vault(), "Trash/b.md"), "B");
    assert_eq!(report.unconfirmed, vec![rel("b.md")]);
}
