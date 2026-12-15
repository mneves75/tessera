//! Command-line subcommands (plan Appendix A & U14):
//!
//! - `agentnotes open [--vault DIR] <nota>` — launches the GUI on that vault and note
//! - `agentnotes new [--vault DIR] [--title T] [--text BODY]` — creates a note via `safe_save`
//! - `agentnotes search [--vault DIR] <query>` — searches the vault index and prints matching paths
//! - `agentnotes cat [--vault DIR] <nota>` — prints a vault note after path-confinement checks
//! - `agentnotes import-apple-notes [--vault DIR] [--dry-run]` — imports Apple Notes (macOS)

use std::{
    ffi::OsString,
    io::Write,
    path::{Component, Path, PathBuf},
};

use notes_core::{Index, Vault};

use crate::{app, ops};

/// Parsed command-line intent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Launch the GUI window with optional vault, notes, and initial `agentnotes://` links.
    Gui {
        vault: Option<PathBuf>,
        notes: Vec<PathBuf>,
        routes: Vec<String>,
    },
    New {
        vault: Option<PathBuf>,
        title: String,
        text: String,
    },
    Search {
        vault: Option<PathBuf>,
        query: String,
    },
    Cat {
        vault: Option<PathBuf>,
        note: PathBuf,
    },
    ImportAppleNotes {
        vault: Option<PathBuf>,
        dry_run: bool,
    },
}

/// macOS LaunchServices passes `-psn_<high>_<low>` as the leading argument when launching a `.app`
/// bundle; never strip it on Linux or after a subcommand.
fn is_macos_psn(arg: &std::ffi::OsStr) -> bool {
    cfg!(target_os = "macos")
        && arg.to_str().is_some_and(|s| {
            let Some(rest) = s.strip_prefix("-psn_") else {
                return false;
            };
            let Some((high, low)) = rest.split_once('_') else {
                return false;
            };
            !high.is_empty()
                && !low.is_empty()
                && high.bytes().all(|b| b.is_ascii_digit())
                && low.bytes().all(|b| b.is_ascii_digit())
        })
}

/// Parses `argv` (excluding `argv[0]`).
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, String> {
    let raw: Vec<OsString> = args.into_iter().collect();
    let leading_psn = raw.iter().take_while(|arg| is_macos_psn(arg)).count();
    let args = &raw[leading_psn..];
    let Some(first) = args.first().and_then(|s| s.to_str()) else {
        return Ok(Command::Gui {
            vault: None,
            notes: Vec::new(),
            routes: Vec::new(),
        });
    };
    match first {
        "open" => parse_open(&args[1..]),
        "new" => parse_new(&args[1..]),
        "search" => parse_search(&args[1..]),
        "cat" => parse_cat(&args[1..]),
        "import-apple-notes" => parse_import(&args[1..]),
        _ => {
            let (flag_vault, rest) = take_vault_flag(args)?;
            let mut routes = Vec::new();
            let mut paths = Vec::new();
            for arg in rest {
                if let Some(s) = arg.to_str()
                    && s.starts_with("agentnotes://")
                {
                    routes.push(s.to_owned());
                } else {
                    paths.push(PathBuf::from(arg));
                }
            }
            let (vault, notes) = if let Some(vault) = flag_vault {
                (Some(vault), paths)
            } else {
                let mut iter = paths.into_iter();
                (iter.next(), iter.collect())
            };
            Ok(Command::Gui {
                vault,
                notes,
                routes,
            })
        }
    }
}

fn take_vault_flag(args: &[OsString]) -> Result<(Option<PathBuf>, Vec<OsString>), String> {
    let mut vault = None;
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--vault" {
            i += 1;
            let val = args
                .get(i)
                .ok_or_else(|| "Falta o caminho depois de --vault.".to_owned())?;
            vault = Some(PathBuf::from(val));
        } else {
            rest.push(args[i].clone());
        }
        i += 1;
    }
    Ok((vault, rest))
}

fn parse_open(args: &[OsString]) -> Result<Command, String> {
    let (vault, rest) = take_vault_flag(args)?;
    let notes: Vec<PathBuf> = rest.into_iter().map(PathBuf::from).collect();
    Ok(Command::Gui {
        vault,
        notes,
        routes: Vec::new(),
    })
}

fn parse_new(args: &[OsString]) -> Result<Command, String> {
    let (vault, rest) = take_vault_flag(args)?;
    let mut title = String::new();
    let mut text = String::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].to_str() {
            Some("--title") => {
                i += 1;
                let val = rest
                    .get(i)
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| "Falta o título depois de --title.".to_owned())?;
                title = val.to_owned();
            }
            Some("--text") => {
                i += 1;
                let val = rest
                    .get(i)
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| "Falta o texto depois de --text.".to_owned())?;
                text = val.to_owned();
            }
            Some(other) if other.starts_with("--") => {
                return Err(format!("Opção desconhecida: {other}"));
            }
            Some(positional) if title.is_empty() => {
                title = positional.to_owned();
            }
            _ => return Err("Argumentos demais para `new`.".to_owned()),
        }
        i += 1;
    }
    Ok(Command::New { vault, title, text })
}

fn parse_search(args: &[OsString]) -> Result<Command, String> {
    let (vault, rest) = take_vault_flag(args)?;
    let parts: Result<Vec<&str>, _> = rest
        .iter()
        .map(|s| s.to_str().ok_or("A busca precisa ser UTF-8."))
        .collect();
    let query = parts?.join(" ");
    if query.trim().is_empty() {
        return Err("Falta o termo de busca.".to_owned());
    }
    Ok(Command::Search { vault, query })
}

fn parse_cat(args: &[OsString]) -> Result<Command, String> {
    let (vault, rest) = take_vault_flag(args)?;
    if rest.len() != 1 {
        return Err("Use: agentnotes cat [--vault PASTA] <caminho-relativo.md>".to_owned());
    }
    Ok(Command::Cat {
        vault,
        note: PathBuf::from(&rest[0]),
    })
}

fn parse_import(args: &[OsString]) -> Result<Command, String> {
    let (vault, rest) = take_vault_flag(args)?;
    let mut dry_run = false;
    for arg in rest {
        if arg == "--dry-run" {
            dry_run = true;
        } else {
            return Err(format!(
                "Opção desconhecida para import-apple-notes: {}",
                arg.to_string_lossy()
            ));
        }
    }
    Ok(Command::ImportAppleNotes { vault, dry_run })
}

/// Resolves `--vault`, falling back to the last opened vault remembered in `data_dir`.
pub fn resolve_vault(explicit: Option<PathBuf>, data_dir: &Path) -> Result<PathBuf, String> {
    let candidate = explicit
        .or_else(|| app::last_vault(data_dir))
        .ok_or_else(|| "Nenhum cofre informado e nenhum cofre anterior encontrado.".to_owned())?;
    let real = candidate
        .canonicalize()
        .map_err(|e| format!("Cofre inválido ({}): {e}", candidate.display()))?;
    if !real.is_dir() {
        return Err(format!("{} não é uma pasta.", real.display()));
    }
    Ok(real)
}

/// Runs headless CLI commands (`New`, `Search`, `Cat`, `ImportAppleNotes`).
pub fn run_headless(command: Command, data_dir: &Path, out: &mut dyn Write) -> Result<(), String> {
    match command {
        Command::Gui { .. } => Ok(()),
        Command::New { vault, title, text } => {
            if (text.len() as u64) > crate::fs::MAX_NOTE_BYTES {
                return Err(format!(
                    "O texto da nota excede o limite de {} MiB.",
                    crate::fs::MAX_NOTE_BYTES / (1024 * 1024)
                ));
            }
            let vault = resolve_vault(vault, data_dir)?;
            let path = ops::create_standalone(&vault, &title, text.as_bytes())?;
            writeln!(out, "{}", path.display()).map_err(|e| e.to_string())
        }
        Command::Search { vault, query } => {
            let vault_path = resolve_vault(vault, data_dir)?;
            let vault = Vault::open(&vault_path).map_err(|e| e.to_string())?;
            let index = Index::build(&vault).map_err(|e| e.to_string())?;
            let pins = notes_core::PathList::pins(&vault_path);
            for note in index.search(&query, None, &pins) {
                writeln!(out, "{}", note.path).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        Command::Cat { vault, note } => {
            let vault_path = resolve_vault(vault, data_dir)?;
            let full = confined_note_path(&vault_path, &note)?;
            let (bytes, _) = safe_save::read_bound_at_most(&full, crate::fs::MAX_NOTE_BYTES)
                .map_err(|e| format!("Não foi possível ler a nota: {e}"))?;
            let text = String::from_utf8(bytes)
                .map_err(|_| "A nota não está em UTF-8 válido.".to_owned())?;
            write!(out, "{text}").map_err(|e| e.to_string())
        }
        Command::ImportAppleNotes { vault, dry_run } => {
            let vault_path = match vault {
                Some(path) => {
                    if !dry_run {
                        std::fs::create_dir_all(&path).map_err(|e| {
                            format!("Não foi possível criar {}: {e}", path.display())
                        })?;
                    }
                    if path.exists() {
                        path.canonicalize().map_err(|e| e.to_string())?
                    } else {
                        path
                    }
                }
                None => {
                    let default = paths::home_dir().join("AgentNotes");
                    if !dry_run {
                        std::fs::create_dir_all(&default).map_err(|e| {
                            format!("Não foi possível criar {}: {e}", default.display())
                        })?;
                    }
                    if default.exists() {
                        default.canonicalize().map_err(|e| e.to_string())?
                    } else {
                        default
                    }
                }
            };
            let vault = if vault_path.exists() {
                Vault::open(&vault_path).map_err(|e| e.to_string())?
            } else {
                // Dry run before the target folder exists: fetch & report without touching disk.
                let raw = notes_core::fetch_apple_notes().map_err(|e| e.to_string())?;
                let probe = std::env::temp_dir().join(format!(
                    "agentnotes-import-dry-{}-{}",
                    std::process::id(),
                    uuid::Uuid::new_v4()
                ));
                run_workspace::create_private_dir(&probe).map_err(|e| e.to_string())?;
                let result = Vault::open(&probe)
                    .map_err(|e| e.to_string())
                    .and_then(|tmp_vault| {
                        notes_core::import_notes(
                            &tmp_vault,
                            &raw,
                            notes_core::ImportOptions { dry_run: true },
                        )
                        .map_err(|e| e.to_string())
                    });
                let _ = std::fs::remove_dir_all(&probe);
                let report = result?;
                return write!(out, "{}", report.summary()).map_err(|e| e.to_string());
            };
            let report =
                notes_core::import_apple_notes(&vault, notes_core::ImportOptions { dry_run })
                    .map_err(|e| e.to_string())?;
            write!(out, "{}", report.summary()).map_err(|e| e.to_string())
        }
    }
}

/// What a GUI launch opens: the vault, the notes named for it, and what could not be opened.
#[derive(Debug, PartialEq, Eq)]
pub struct Startup {
    pub vault: Option<PathBuf>,
    pub notes: Vec<PathBuf>,
    pub problems: Vec<String>,
}

/// The vault a GUI launch opens (`--vault`, else the last one) and the notes named for it. A
/// relative note is the shell's, from `cwd`; each must land inside that vault, checked by
/// [`confined_note_path`]. A note refused, or named with no vault to open it in, is a problem to
/// report, never dropped quietly.
pub fn resolve_startup(
    explicit: Option<PathBuf>,
    last: Option<PathBuf>,
    notes: Vec<PathBuf>,
    cwd: &Path,
) -> Startup {
    let Some(vault) = explicit.or(last) else {
        let problems = notes
            .iter()
            .map(|note| {
                format!(
                    "{}: não há cofre para abrir a nota; use --vault.",
                    note.display()
                )
            })
            .collect();
        return Startup {
            vault: None,
            notes: Vec::new(),
            problems,
        };
    };
    let real_vault = vault.canonicalize().ok();
    let mut opened = Vec::new();
    let mut problems = Vec::new();
    for note in notes {
        let found = real_vault
            .as_deref()
            .ok_or_else(|| "O cofre não abre.".to_owned())
            .and_then(|real_vault| inside_vault(real_vault, &cwd.join(&note)))
            .and_then(|relative| confined_note_path(&vault, &relative));
        match found {
            Ok(path) => opened.push(path),
            Err(problem) => problems.push(format!("{}: {problem}", note.display())),
        }
    }
    Startup {
        vault: Some(vault),
        notes: opened,
        problems,
    }
}

/// `path` relative to `real_vault`, under the rule a URL open follows: the shortest leading part
/// of `path` that is the vault, however it is reached, comes off, and the rest is walked as
/// written, never through a link. A `..` steps back only over a real folder, since past a link
/// it would name the target's parent. `confined_note_path` then checks every step left.
fn inside_vault(real_vault: &Path, path: &Path) -> Result<PathBuf, String> {
    let parts: Vec<Component> = path.components().collect();
    let below_vault = (1..=parts.len())
        .find(|&len| {
            let lead: PathBuf = parts[..len].iter().collect();
            lead.canonicalize().is_ok_and(|real| real == real_vault)
        })
        .ok_or_else(|| "O caminho sai do cofre.".to_owned())?;
    let mut folder = real_vault.to_path_buf();
    let mut relative = PathBuf::new();
    for part in &parts[below_vault..] {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => {
                folder.push(name);
                relative.push(name);
            }
            Component::ParentDir => {
                let meta = folder.symlink_metadata();
                if !relative.pop() {
                    return Err("O caminho sai do cofre.".to_owned());
                }
                match meta {
                    Ok(meta) if meta.is_dir() => {}
                    Ok(meta) if meta.is_symlink() => {
                        return Err("O caminho passa por um link simbólico.".to_owned());
                    }
                    _ => return Err("Pasta não encontrada.".to_owned()),
                }
                folder.pop();
            }
            _ => return Err("O caminho sai do cofre.".to_owned()),
        }
    }
    Ok(relative)
}

/// The note `rel` names inside `vault`: a visible file of its own, reached through visible
/// folders, never through a link, `..` or a hidden name. Returns its real path.
pub fn confined_note_path(vault: &Path, rel: &Path) -> Result<PathBuf, String> {
    let (Some(parent), Some(name)) = (rel.parent(), rel.file_name()) else {
        return Err("O caminho precisa ser relativo dentro do cofre.".to_owned());
    };
    if !rel
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err("O caminho precisa ser relativo dentro do cofre.".to_owned());
    }
    if name.as_encoded_bytes().starts_with(b".") {
        return Err("A nota não pode ser oculta.".to_owned());
    }
    let folder = ops::vault_folder(vault, parent)?;
    let note = folder.path().join(name);
    match note.symlink_metadata() {
        Ok(meta) if meta.file_type().is_file() => Ok(note),
        Ok(meta) if meta.is_symlink() => Err("A nota não pode ser um link simbólico.".to_owned()),
        Ok(_) => Err("O caminho não é uma nota.".to_owned()),
        Err(e) => Err(format!("Nota não encontrada: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_subcommands_and_routes() {
        assert_eq!(
            parse(os(&[
                "new", "--vault", "/tmp/v", "--title", "Ideia", "--text", "olá"
            ])),
            Ok(Command::New {
                vault: Some(PathBuf::from("/tmp/v")),
                title: "Ideia".into(),
                text: "olá".into(),
            })
        );
        assert_eq!(
            parse(os(&["search", "--vault", "/tmp/v", "acao"])),
            Ok(Command::Search {
                vault: Some(PathBuf::from("/tmp/v")),
                query: "acao".into(),
            })
        );
        assert_eq!(
            parse(os(&["cat", "Nota.md"])),
            Ok(Command::Cat {
                vault: None,
                note: PathBuf::from("Nota.md"),
            })
        );
        assert_eq!(
            parse(os(&["import-apple-notes", "--dry-run"])),
            Ok(Command::ImportAppleNotes {
                vault: None,
                dry_run: true,
            })
        );
        assert_eq!(
            parse(os(&["agentnotes://buscar?q=teste"])),
            Ok(Command::Gui {
                vault: None,
                notes: Vec::new(),
                routes: vec!["agentnotes://buscar?q=teste".into()],
            })
        );
    }

    #[test]
    fn a_visible_link_never_reaches_a_hidden_or_outside_folder() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path().canonicalize().expect("real");
        let vault = root.join("vault");
        std::fs::create_dir_all(vault.join(".oculta")).expect("hidden");
        std::fs::create_dir_all(vault.join("Pasta")).expect("folder");
        std::fs::create_dir_all(root.join("fora")).expect("outside");
        std::fs::write(vault.join(".oculta/segredo.md"), "segredo").expect("secret");
        std::fs::write(vault.join("Pasta/Nota.md"), "nota").expect("note");
        std::fs::write(root.join("fora/x.md"), "fora").expect("outside note");
        std::os::unix::fs::symlink(".oculta", vault.join("visivel")).expect("link");
        std::os::unix::fs::symlink(root.join("fora"), vault.join("atalho")).expect("link");

        for refused in [
            "visivel/segredo.md",
            ".oculta/segredo.md",
            "atalho/x.md",
            "Pasta",
        ] {
            assert!(
                confined_note_path(&vault, Path::new(refused)).is_err(),
                "{refused} must be refused"
            );
        }
        assert_eq!(
            confined_note_path(&vault, Path::new("Pasta/Nota.md")),
            Ok(vault.join("Pasta/Nota.md"))
        );
    }

    #[test]
    fn notes_named_at_launch_open_in_the_vault_that_opens() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path().canonicalize().expect("real");
        let vault = root.join("vault");
        std::fs::create_dir_all(vault.join("Pasta")).expect("vault");
        std::fs::write(vault.join("Nota.md"), "um").expect("note");
        std::fs::write(vault.join("Pasta/Outra.md"), "dois").expect("note");
        std::fs::write(root.join("fora.md"), "fora").expect("outside");
        std::fs::write(root.join("Nota.md"), "homônima fora").expect("outside twin");

        // `agentnotes open Nota.md` from inside the last vault, no `--vault`: the notes open.
        let last = resolve_startup(
            None,
            Some(vault.clone()),
            vec!["Nota.md".into(), "Pasta/../Pasta/Outra.md".into()],
            &vault,
        );
        assert_eq!(
            last,
            Startup {
                vault: Some(vault.clone()),
                notes: vec![vault.join("Nota.md"), vault.join("Pasta/Outra.md")],
                problems: Vec::new(),
            }
        );

        // A relative path is the shell's, from the launch folder: `Nota.md` from `root` is
        // `root/Nota.md`, outside the vault, and is reported, not swapped for the vault's own.
        let explicit = resolve_startup(
            Some(vault.clone()),
            Some(root.clone()),
            vec![
                root.join("fora.md"),
                "Nota.md".into(),
                "vault/Nota.md".into(),
                "vault/Falta.md".into(),
            ],
            &root,
        );
        assert_eq!(explicit.vault, Some(vault.clone()));
        assert_eq!(explicit.notes, vec![vault.join("Nota.md")]);
        assert_eq!(explicit.problems.len(), 3, "{:?}", explicit.problems);

        // No vault to open the note in: said, not dropped.
        let none = resolve_startup(None, None, vec!["Nota.md".into()], &root);
        assert_eq!(none.vault, None);
        assert!(none.notes.is_empty());
        assert_eq!(none.problems.len(), 1);
        assert!(
            resolve_startup(None, None, Vec::new(), &root)
                .problems
                .is_empty()
        );
    }

    /// A note named at launch obeys the rule a URL open does: no link anywhere below the vault,
    /// even one onto a visible folder of the same vault.
    #[test]
    fn a_note_named_at_launch_never_passes_through_a_link() {
        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().canonicalize().expect("real").join("vault");
        std::fs::create_dir_all(vault.join("Pasta")).expect("folder");
        std::fs::write(vault.join("Pasta/Nota.md"), "nota").expect("note");
        std::os::unix::fs::symlink("Pasta", vault.join("atalho")).expect("link");

        let startup = resolve_startup(
            Some(vault.clone()),
            None,
            vec![
                "atalho/Nota.md".into(),
                vault.join("atalho/Nota.md"),
                "atalho/../Pasta/Nota.md".into(),
                "Pasta/Nota.md".into(),
            ],
            &vault,
        );
        assert_eq!(startup.notes, vec![vault.join("Pasta/Nota.md")]);
        assert_eq!(startup.problems.len(), 3, "{:?}", startup.problems);
    }

    #[test]
    fn cat_and_search_respect_vault_boundaries() {
        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().join("vault");
        let outside = dir.path().join("segredo.md");
        std::fs::create_dir(&vault).expect("vault");
        std::fs::write(&outside, "secreto").expect("outside");
        std::fs::write(vault.join("Ação.md"), "# Ação\nCorpo da nota.\n").expect("note");
        std::os::unix::fs::symlink(&outside, vault.join("link.md")).expect("link");

        assert!(confined_note_path(&vault, Path::new("../segredo.md")).is_err());
        assert!(confined_note_path(&vault, Path::new("link.md")).is_err());
        assert!(confined_note_path(&vault, Path::new("/etc/passwd")).is_err());

        let mut buf = Vec::new();
        run_headless(
            Command::Search {
                vault: Some(vault.clone()),
                query: "acao".into(),
            },
            dir.path(),
            &mut buf,
        )
        .expect("search");
        assert_eq!(String::from_utf8(buf).expect("utf8").trim(), "Ação.md");

        let mut cat_buf = Vec::new();
        run_headless(
            Command::Cat {
                vault: Some(vault),
                note: PathBuf::from("Ação.md"),
            },
            dir.path(),
            &mut cat_buf,
        )
        .expect("cat");
        assert!(
            String::from_utf8(cat_buf)
                .expect("utf8")
                .contains("Corpo da nota.")
        );
    }

    #[test]
    fn new_command_rejects_oversized_text() {
        let dir = tempfile::tempdir().expect("dir");
        let vault = dir.path().join("vault");
        std::fs::create_dir(&vault).expect("vault");
        let huge = "a".repeat((crate::fs::MAX_NOTE_BYTES as usize) + 1);
        let mut out = Vec::new();
        let err = run_headless(
            Command::New {
                vault: Some(vault),
                title: "Grande".into(),
                text: huge,
            },
            dir.path(),
            &mut out,
        )
        .expect_err("oversized note body must be rejected");
        assert!(err.contains("limite"), "{err}");
    }

    #[test]
    fn ignores_macos_launchservices_psn_and_accepts_top_level_vault_flag() {
        #[cfg(target_os = "macos")]
        {
            assert_eq!(
                parse(os(&["-psn_0_123456"])),
                Ok(Command::Gui {
                    vault: None,
                    notes: Vec::new(),
                    routes: Vec::new(),
                })
            );
            assert_eq!(
                parse(os(&["-psn_0_987654", "agentnotes://buscar?q=oi"])),
                Ok(Command::Gui {
                    vault: None,
                    notes: Vec::new(),
                    routes: vec!["agentnotes://buscar?q=oi".into()],
                })
            );
            // Non-PSN `-psn_*` strings are not stripped.
            assert_eq!(
                parse(os(&["-psn_notes"])),
                Ok(Command::Gui {
                    vault: Some(PathBuf::from("-psn_notes")),
                    notes: Vec::new(),
                    routes: Vec::new(),
                })
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(
                parse(os(&["-psn_0_123456"])),
                Ok(Command::Gui {
                    vault: Some(PathBuf::from("-psn_0_123456")),
                    notes: Vec::new(),
                    routes: Vec::new(),
                })
            );
        }
        // Subcommand arguments matching `-psn_0_<digits>` are always preserved on every OS.
        assert_eq!(
            parse(os(&["search", "-psn_0_123456"])),
            Ok(Command::Search {
                vault: None,
                query: "-psn_0_123456".into(),
            })
        );
        assert_eq!(
            parse(os(&["new", "--title", "Nota", "--text", "-psn_0_123456"])),
            Ok(Command::New {
                vault: None,
                title: "Nota".into(),
                text: "-psn_0_123456".into(),
            })
        );
        assert_eq!(
            parse(os(&["--vault", "/tmp/meu-cofre", "Nota.md"])),
            Ok(Command::Gui {
                vault: Some(PathBuf::from("/tmp/meu-cofre")),
                notes: vec![PathBuf::from("Nota.md")],
                routes: Vec::new(),
            })
        );
    }
}
