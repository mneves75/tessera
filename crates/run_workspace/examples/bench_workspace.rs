//! Frozen release benchmark harness for `run_workspace`.
//!
//! Run with:
//! `cargo run --release --locked --offline -p run_workspace --example bench_workspace`

use std::fmt::Write as _;
use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant};

use run_workspace::{ExcludeSet, RelPath, RunWorkspace, Scope, count};

const RUNS: usize = 10;

fn median_duration(samples: &mut [Duration]) -> Duration {
    samples.sort_unstable();
    let mid = samples.len() / 2;
    if samples.len().is_multiple_of(2) {
        (samples[mid - 1] + samples[mid]) / 2
    } else {
        samples[mid]
    }
}

fn measure<T>(runs: usize, mut op: impl FnMut() -> T) -> (Duration, T) {
    let warmup = op();
    black_box(&warmup);
    let mut samples = Vec::with_capacity(runs);
    let mut last = warmup;
    for _ in 0..runs {
        let started = Instant::now();
        last = op();
        samples.push(started.elapsed());
        black_box(&last);
    }
    (median_duration(&mut samples), last)
}

fn write_file(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)
}

fn build_synthetic_workspace_vault(
    root: &Path,
    note_count: usize,
    attachment_count: usize,
) -> Result<ExcludeSet, Box<dyn std::error::Error>> {
    let folders = [
        "Trabalho", "Pessoal", "Projetos", "Estudos", "Diario", "Ideias", "Leituras", "Musica",
    ];
    for a in 0..attachment_count {
        let folder = folders[a % folders.len()];
        let sub = if a.is_multiple_of(2) { "i" } else { "files" };
        let path = root
            .join(folder)
            .join(sub)
            .join(format!("anexo {a:03}.png"));
        write_file(&path, &format!("payload-{a:03}"))?;
    }

    let mut excluded = Vec::new();
    for i in 0..note_count {
        let folder = folders[i % folders.len()];
        let rel = format!("{folder}/nota_{i:04}.md");
        let mut body = format!("# Nota {i:04}\n\n");
        for l in 0..16 {
            let _ = writeln!(
                body,
                "Paragrafo {l} sobre o projeto {folder} e suas notas de trabalho."
            );
        }
        let att_a = (i * 3) % attachment_count;
        let att_b = (i * 7 + 1) % attachment_count;
        let att_folder_a = folders[att_a % folders.len()];
        let sub_a = if att_a.is_multiple_of(2) {
            "i"
        } else {
            "files"
        };
        let _ = writeln!(
            body,
            "Veja ![img](../{att_folder_a}/{sub_a}/anexo%20{att_a:03}.png) e anexo {att_b:03}."
        );
        if i % 20 == 0 {
            excluded.push(RelPath::new(&rel)?);
        }
        write_file(&root.join(&rel), &body)?;
    }

    // Trashed notes referencing some attachments and mentioning others.
    let trash_count = (note_count / 20).max(2);
    for t in 0..trash_count {
        let att = (t * 5) % attachment_count;
        let att_folder = folders[att % folders.len()];
        let sub = if att.is_multiple_of(2) { "i" } else { "files" };
        let body = format!(
            "# Apagada {t}\n\n![trashed]({att_folder}/{sub}/anexo%20{att:03}.png)\nReferencia anexo {att:03}.png."
        );
        write_file(&root.join(format!("Trash/apagada_{t:03}.md")), &body)?;
    }

    Ok(ExcludeSet::new(excluded))
}

fn run_suite(note_count: usize, attachment_count: usize) -> Result<(), Box<dyn std::error::Error>> {
    let vault = tempfile::tempdir()?;
    let exclude = build_synthetic_workspace_vault(vault.path(), note_count, attachment_count)?;

    let mut errors = 0usize;
    let (count_dur, count_res) = measure(RUNS, || count(vault.path(), &Scope::Vault, &exclude));
    let scope_count = match count_res {
        Ok(c) => c,
        Err(_) => {
            errors += 1;
            Default::default()
        }
    };
    if scope_count.notes == 0 || scope_count.excluded == 0 {
        errors += 1;
    }

    let mut run_seq = 0usize;
    let data = tempfile::tempdir()?;
    let (snap_vault_dur, snap_res) = measure(RUNS, || {
        run_seq += 1;
        let id = format!("bench_{note_count}_{run_seq}");
        RunWorkspace::from_vault(data.path(), &id, vault.path(), &Scope::Vault, &exclude)
    });
    let files_kept = match snap_res {
        Ok((_, ref report)) => report.files,
        Err(_) => {
            errors += 1;
            0
        }
    };

    let folder_scope = Scope::Folder(RelPath::new("Trabalho")?);
    let (snap_folder_dur, folder_res) = measure(RUNS, || {
        run_seq += 1;
        let id = format!("folder_{note_count}_{run_seq}");
        RunWorkspace::from_vault(data.path(), &id, vault.path(), &folder_scope, &exclude)
    });
    if folder_res.is_err() {
        errors += 1;
    }

    // Prepare one run with realistic changes (10 modified, 5 added, 5 deleted) for changeset().
    let (ws, _) = RunWorkspace::from_vault(
        data.path(),
        &format!("cs_{note_count}"),
        vault.path(),
        &Scope::Vault,
        &exclude,
    )?;
    let snap_dir = ws.snapshot_dir();
    let folders = [
        "Trabalho", "Pessoal", "Projetos", "Estudos", "Diario", "Ideias", "Leituras", "Musica",
    ];
    let mut expected_changes = 0usize;
    for i in 1..=10 {
        let rel = format!("{}/nota_{i:04}.md", folders[i % folders.len()]);
        if snap_dir.join(&rel).exists() {
            write_file(
                &snap_dir.join(&rel),
                &format!("# Edited {i}\nnew content\n"),
            )?;
            expected_changes += 1;
        }
    }
    for i in 1..=5 {
        let rel = format!("Trabalho/nova_agente_{i:02}.md");
        write_file(&snap_dir.join(&rel), "# Nova\n")?;
        expected_changes += 1;
    }
    for i in 11..=15 {
        let rel = format!("{}/nota_{i:04}.md", folders[i % folders.len()]);
        if snap_dir.join(&rel).exists() {
            fs::remove_file(snap_dir.join(&rel))?;
            expected_changes += 1;
        }
    }

    let (changeset_dur, cs_res) = measure(RUNS, || ws.changeset());
    match cs_res {
        Ok(cs) if cs.changes.len() == expected_changes => {}
        _ => errors += 1,
    }

    println!(
        "suite=run_workspace notes={note_count} attachments={attachment_count} files_kept={files_kept} errors={errors} count_ms={:.3} snapshot_vault_ms={:.3} snapshot_folder_ms={:.3} changeset_ms={:.3}",
        count_dur.as_secs_f64() * 1_000.0,
        snap_vault_dur.as_secs_f64() * 1_000.0,
        snap_folder_dur.as_secs_f64() * 1_000.0,
        changeset_dur.as_secs_f64() * 1_000.0,
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Sensitivity check: 40 notes / 16 attachments vs 400 notes / 80 attachments.
    run_suite(40, 16)?;
    run_suite(400, 80)?;
    Ok(())
}
