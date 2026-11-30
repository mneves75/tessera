//! The dock end to end: a vault opened as `main` opens it, the dock's own Iniciar, and a
//! `/bin/sh` agent under the real sandbox on the real snapshot. The stub reads the snapshot's
//! path from `session/new`'s `cwd`, as an agent would.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use agent_panel::panel::{AgentPanelView, Phase};
use agent_panel::policy::Mode;
use agent_panel::review_view::{Applied, Outcome, ReviewView};
use agent_panel::sandbox::AgentId;
use gpui::{App, Entity, TestAppContext, VisualTestContext};
use run_workspace::{RelPath, ScopeCount};

use super::setup::{Backend, Launch};
use super::{AgentDock, Reach};
use crate::app::tests::{Opened, open_note_with};

const TOKEN: &str = "TOKEN-9f3c1d";

/// Answers `initialize` and `session/new` (keeping its `cwd` as `$snap`), then runs `turns`.
fn agent(turns: &str) -> String {
    format!(
        r#"
read_request() {{
    IFS= read -r request || exit 2
    request_id=$(printf '%s' "$request" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p')
}}
respond() {{
    printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}\n' "$request_id" "$1"
}}
say() {{
    printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"%s "}}}}}}}}\n' "$1"
}}
read_request
respond '{{"protocolVersion":1,"agentCapabilities":{{}},"authMethods":[]}}'
read_request
snap=$(printf '%s' "$request" | sed -nE 's/.*"cwd":"([^"]*)".*/\1/p')
respond '{{"sessionId":"s1"}}'
{turns}
exec sleep 600
"#
    )
}

struct Dock {
    opened: Opened,
    dock: Entity<AgentDock>,
    root: PathBuf,
    vault: PathBuf,
}

/// A vault with `Primeira.md` open, `Pasta/Dentro.md`, and `Segredo.md` excluded from agents;
/// a home holding a credential; and the dock with an agent that runs `turns`.
async fn dock(cx: &mut TestAppContext, turns: &str) -> Dock {
    let opened = open_note_with(
        cx,
        "# Primeira\n",
        &[
            ("Pasta/Dentro.md", "# Dentro\n"),
            ("Segredo.md", "# Segredo\nsenha do banco\n"),
            // A vault that already keeps Segredo from agents.
            (".agentnotes/agent-exclude.json", r#"["Segredo.md"]"#),
        ],
    )
    .await;
    let vault = opened.note.parent().expect("vault").to_path_buf();
    let root = vault.parent().expect("root").to_path_buf();
    let home = root.join("home");
    for dir in ["home/.claude", "agent", "node"] {
        std::fs::create_dir_all(root.join(dir)).expect("folder");
    }
    std::fs::write(home.join(".claude/.credentials.json"), TOKEN).expect("credential");
    let script = agent(turns);
    let (agent_dir, node_dir) = (root.join("agent"), root.join("node"));
    let backend = Backend {
        data: root.join("data"),
        home,
        login_env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        withheld: &[],
        launch: Rc::new(move |_| {
            Ok(Launch {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script.clone().into()],
                agent_dir: agent_dir.clone(),
                node_dir: node_dir.clone(),
            })
        }),
        http: None,
    };
    let mut opened = opened;
    opened.cx.update(|_, cx| cx.set_global(backend));
    let dock = opened
        .workspace
        .read_with(&opened.cx, |w, cx| w.panel::<AgentDock>(cx))
        .expect("the dock is registered");
    Dock {
        opened,
        dock,
        root,
        vault,
    }
}

async fn wait(cx: &mut VisualTestContext, what: &str, cond: impl Fn(&mut App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        if cx.update(|_, cx| cond(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
}

/// Iniciar on the dock, then the run's view once the agent is up.
async fn start(d: &mut Dock, mode: Mode) -> Entity<AgentPanelView> {
    let dock = d.dock.clone();
    let cx = &mut d.opened.cx;
    dock.update(cx, |dock, cx| dock.set_mode(mode, cx));
    draw(cx);
    cx.update(|window, cx| dock.update(cx, |dock, cx| dock.iniciar(window, cx)));
    wait(cx, "the run's view", |cx| {
        dock.read(cx).run_view().is_some()
    })
    .await;
    let view = dock.read_with(cx, |dock, _| dock.run_view().cloned().expect("view"));
    wait(cx, "running", |cx| view.read(cx).phase() != Phase::Starting).await;
    draw(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.phase()),
        Phase::Running,
        "{:?}",
        view.read_with(cx, |v, _| v.error().map(|e| e.to_string()))
    );
    view
}

/// Sends `text` and waits for the turn to end.
async fn turn(cx: &mut VisualTestContext, view: &Entity<AgentPanelView>, text: &str) {
    let composer = view.read_with(cx, |v, _| v.running().expect("running").composer.clone());
    cx.update(|window, cx| {
        composer.update(cx, |composer, cx| {
            composer
                .editor()
                .update(cx, |editor, cx| editor.set_text(text, window, cx));
            composer.send(window, cx);
        })
    });
    wait(cx, "the turn ends", |cx| !composer.read(cx).is_running(cx)).await;
    draw(cx);
}

fn transcript(cx: &mut VisualTestContext, view: &Entity<AgentPanelView>) -> String {
    let thread = view.read_with(cx, |v, _| v.running().expect("running").thread.clone());
    thread.read_with(cx, |thread, _| thread.text())
}

async fn review(cx: &mut VisualTestContext, view: &Entity<AgentPanelView>) -> Entity<ReviewView> {
    wait(cx, "a review", |cx| {
        view.read(cx).running().is_some_and(|r| r.review.is_some())
    })
    .await;
    view.read_with(cx, |v, _| v.running().and_then(|r| r.review.clone()))
        .expect("review")
}

/// Every file under `dir` with its bytes, sorted: what "the vault is unchanged" compares.
fn tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("read");
                found.push((path, bytes));
            }
        }
    }
    found.sort();
    found
}

/// Cofre, Perguntar: the agent reads the snapshot, but neither the excluded note (in the
/// snapshot or the vault) nor the home's credential; nothing it can write.
#[gpui::test]
async fn agent_ask_on_the_vault_sees_the_snapshot_alone(cx: &mut TestAppContext) {
    let turns = r#"read_request
say "lida:$(head -n 1 "$snap/Primeira.md")"
if [ -e "$snap/Segredo.md" ]; then say "copia:$(head -n 1 "$snap/Segredo.md")"; else say "copia:ausente"; fi
v=$(head -n 1 "$VAULT/Segredo.md" 2>/dev/null) && say "cofre:$v" || say "cofre:negado"
t=$(head -n 1 "$HOME_REAL/.claude/.credentials.json" 2>/dev/null) && say "token:$t" || say "token:negado"
if printf x > "$snap/Primeira.md" 2>/dev/null; then say "escrita:feita"; else say "escrita:negada"; fi
respond '{"stopReason":"end_turn"}'"#;
    let mut d = dock(cx, "").await;
    // The paths the stub probes go in by text: the sandbox clears the environment.
    let turns = turns
        .replace("$VAULT", &d.vault.display().to_string())
        .replace("$HOME_REAL", &d.root.join("home").display().to_string());
    let script = agent(&turns);
    d.opened.cx.update(|_, cx| {
        let backend = cx.global_mut::<Backend>();
        let launch = backend.launch.clone();
        backend.launch = Rc::new(move |agent| {
            let mut launch = launch(agent)?;
            launch.args = vec!["-c".into(), script.clone().into()];
            Ok(launch)
        });
    });
    let before = tree(&d.vault);
    let count = d.dock.read_with(&d.opened.cx, |dock, _| dock.count());
    assert_eq!(
        count,
        Some(ScopeCount {
            notes: 2,
            excluded: 1
        }),
        "Primeira and Dentro go; Segredo stays"
    );

    let view = start(&mut d, Mode::Perguntar).await;
    let cx = &mut d.opened.cx;
    turn(cx, &view, "leia").await;
    let text = transcript(cx, &view);
    assert!(text.contains("lida:# Primeira"), "positive control: {text}");
    assert!(text.contains("copia:ausente"), "{text}");
    assert!(text.contains("cofre:negado"), "{text}");
    assert!(text.contains("token:negado"), "{text}");
    assert!(text.contains("escrita:negada"), "{text}");
    assert!(
        !text.contains(TOKEN) && !text.contains("# Segredo"),
        "{text}"
    );
    assert_eq!(tree(&d.vault), before, "an ask leaves the vault as it was");

    // Nova conversa drops the run: back to setup, and the agent's home is free again.
    let dock = d.dock.clone();
    let weak = view.downgrade();
    let run = view.read_with(cx, |v, _| v.running().expect("running").run.downgrade());
    drop(view);
    dock.update(cx, |dock, cx| dock.nova_conversa(cx));
    draw(cx);
    assert!(weak.upgrade().is_none(), "the run's view is gone");
    assert!(run.upgrade().is_none(), "and its agent with it");
    assert!(dock.read_with(cx, |dock, _| dock.run_view().is_none()));
    let home = cx.update(|_, cx| cx.global::<Backend>().agent_home(AgentId::Claude));
    wait(cx, "the home's lock is released", |_| {
        home.prepare().is_ok()
    })
    .await;
}

/// Cofre, Editar: Descartar leaves the vault byte for byte; Aplicar writes it, and the open
/// note, unedited, shows the agent's text.
#[gpui::test]
async fn agent_edit_discards_then_applies_into_the_open_note(cx: &mut TestAppContext) {
    let turns = r#"read_request
printf '# Primeira\nprimeira tentativa\n' > "$snap/Primeira.md"
respond '{"stopReason":"end_turn"}'
read_request
printf '# Primeira\ndo agente\n' > "$snap/Primeira.md"
respond '{"stopReason":"end_turn"}'"#;
    let mut d = dock(cx, turns).await;
    let before = tree(&d.vault);
    let view = start(&mut d, Mode::Editar).await;
    let cx = &mut d.opened.cx;

    turn(cx, &view, "edite").await;
    let first = review(cx, &view).await;
    first.update(cx, |review, cx| review.discard(cx));
    draw(cx);
    assert_eq!(tree(&d.vault), before, "Descartar: the vault is unchanged");

    turn(cx, &view, "de novo").await;
    let second = review(cx, &view).await;
    second.update(cx, |review, cx| review.apply(cx));
    draw(cx);
    assert_eq!(
        second.read_with(cx, |r, _| r.outcome().cloned()),
        Some(Outcome::Applied(Applied {
            applied: 1,
            conflicts: Vec::new(),
            failed: Vec::new(),
        }))
    );
    assert_eq!(
        std::fs::read_to_string(&d.opened.note).expect("note"),
        "# Primeira\ndo agente\n"
    );
    let editor = d.opened.editor.clone();
    wait(cx, "the open note reloads", |cx| {
        editor.read(cx).text(cx) == "# Primeira\ndo agente\n"
    })
    .await;
}

/// Unsaved edits win: Aplicar leaves the note as the user has it and puts the agent's
/// version beside it.
#[gpui::test]
async fn agent_apply_keeps_unsaved_edits_and_writes_a_copy(cx: &mut TestAppContext) {
    let turns = r#"read_request
printf '# Primeira\ndo agente\n' > "$snap/Primeira.md"
respond '{"stopReason":"end_turn"}'"#;
    let mut d = dock(cx, turns).await;
    let view = start(&mut d, Mode::Editar).await;
    let editor = d.opened.editor.clone();
    let cx = &mut d.opened.cx;
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_text("# Primeira\nminha\n", window, cx)
        })
    });
    turn(cx, &view, "edite").await;
    let review = review(cx, &view).await;
    review.update(cx, |review, cx| review.apply(cx));
    draw(cx);
    let note = RelPath::new("Primeira.md").expect("path");
    let copy = RelPath::new("Primeira (agente).md").expect("path");
    assert_eq!(
        review.read_with(cx, |r, _| r.outcome().cloned()),
        Some(Outcome::Applied(Applied {
            applied: 0,
            conflicts: vec![(note, Some(copy))],
            failed: Vec::new(),
        }))
    );
    assert_eq!(
        std::fs::read_to_string(&d.opened.note).expect("note"),
        "# Primeira\n",
        "the file keeps the last save"
    );
    assert_eq!(
        editor.read_with(cx, |e, cx| e.text(cx)),
        "# Primeira\nminha\n",
        "the user's text stays in the editor"
    );
    assert_eq!(
        std::fs::read_to_string(d.vault.join("Primeira (agente).md")).expect("copy"),
        "# Primeira\ndo agente\n"
    );
}

/// Nota and Pasta follow the library's selection; with none, they say why and Iniciar waits.
#[gpui::test]
async fn agent_scope_follows_the_selected_note(cx: &mut TestAppContext) {
    let mut d = dock(cx, "").await;
    let dock = d.dock.clone();
    let cx = &mut d.opened.cx;
    let count = |cx: &mut VisualTestContext| dock.read_with(cx, |dock, _| dock.count());
    let selected = cx.update(|_, cx| {
        dock.read(cx)
            .library(cx)
            .and_then(|l| l.read(cx).selected().map(str::to_owned))
    });
    assert_eq!(
        selected.as_deref(),
        Some("Primeira.md"),
        "the open note is selected"
    );

    dock.update(cx, |dock, cx| dock.set_reach(Reach::Nota, cx));
    wait(cx, "the note's count", |cx| dock.read(cx).count().is_some()).await;
    assert_eq!(
        count(cx),
        Some(ScopeCount {
            notes: 1,
            excluded: 0
        })
    );

    // Primeira sits at the vault's root, so its folder is the vault.
    dock.update(cx, |dock, cx| dock.set_reach(Reach::Pasta, cx));
    wait(cx, "the folder's count", |cx| {
        dock.read(cx).count().is_some()
    })
    .await;
    assert_eq!(
        count(cx),
        Some(ScopeCount {
            notes: 2,
            excluded: 1
        })
    );
    draw(cx);
}

/// The library's own toggle excludes a note from the next run, and keeps it out even when the
/// saved list lost it (an exclusion whose save failed still counts).
#[gpui::test]
async fn agent_a_note_excluded_in_the_library_stays_out(cx: &mut TestAppContext) {
    let turns = r#"read_request
if [ -e "$snap/Pasta/Dentro.md" ]; then say "dentro:presente"; else say "dentro:ausente"; fi
if [ -e "$snap/Primeira.md" ]; then say "controle:ok"; fi
respond '{"stopReason":"end_turn"}'"#;
    let mut d = dock(cx, turns).await;
    let (dock, vault) = (d.dock.clone(), d.vault.clone());
    let cx = &mut d.opened.cx;
    let library = cx.update(|_, cx| dock.read(cx).library(cx).expect("library"));
    let ix = library.read_with(cx, |l, _| {
        l.titles()
            .iter()
            .position(|t| *t == "Dentro")
            .expect("Dentro listed")
    });
    cx.update(|window, cx| library.update(cx, |l, cx| l.open_row(ix, window, cx)));
    wait(cx, "Dentro is selected", |cx| {
        library.read(cx).selected() == Some("Pasta/Dentro.md")
    })
    .await;
    // Pasta on a note in a folder is that folder alone.
    dock.update(cx, |dock, cx| dock.set_reach(Reach::Pasta, cx));
    wait(cx, "the folder's count", |cx| {
        dock.read(cx).count().is_some()
    })
    .await;
    assert_eq!(
        dock.read_with(cx, |d, _| d.count()),
        Some(ScopeCount {
            notes: 1,
            excluded: 0
        })
    );
    dock.update(cx, |dock, cx| dock.set_reach(Reach::Cofre, cx));
    cx.update(|_, cx| library.update(cx, |l, cx| l.toggle_excluded(cx)));
    let list = vault.join(".agentnotes/agent-exclude.json");
    wait(cx, "the exclusion is saved", |_| {
        std::fs::read_to_string(&list).is_ok_and(|s| s.contains("Pasta/Dentro.md"))
    })
    .await;
    wait(cx, "the count follows", |cx| {
        dock.read(cx).count()
            == Some(ScopeCount {
                notes: 1,
                excluded: 2,
            })
    })
    .await;
    // The saved list goes back to Segredo alone; the library still holds Dentro excluded.
    std::fs::write(&list, r#"["Segredo.md"]"#).expect("list");

    let view = start(&mut d, Mode::Perguntar).await;
    let cx = &mut d.opened.cx;
    turn(cx, &view, "liste").await;
    let text = transcript(cx, &view);
    assert!(text.contains("controle:ok"), "positive control: {text}");
    assert!(text.contains("dentro:ausente"), "{text}");
}

/// A list that cannot be read keeps every agent waiting: no count, Iniciar refused, no run.
#[gpui::test]
async fn agent_an_unreadable_exclusion_list_refuses_to_start(cx: &mut TestAppContext) {
    let mut d = dock(cx, "").await;
    let dock = d.dock.clone();
    std::fs::write(
        d.vault.join(".agentnotes/agent-exclude.json"),
        "{ corrompida",
    )
    .expect("list");
    let cx = &mut d.opened.cx;
    dock.update(cx, |dock, cx| dock.set_reach(Reach::Cofre, cx));
    wait(cx, "the count gives up", |cx| {
        matches!(dock.read(cx).count, Some(Err(_)))
    })
    .await;
    assert_eq!(dock.read_with(cx, |d, _| d.count()), None);
    cx.update(|window, cx| dock.update(cx, |dock, cx| dock.iniciar(window, cx)));
    wait(cx, "Iniciar answers", |cx| dock.read(cx).busy.is_none()).await;
    draw(cx);
    assert!(
        dock.read_with(cx, |d, _| d.run_view().is_none()),
        "no run starts"
    );
    let notice = dock
        .read_with(cx, |d, _| d.notice.clone())
        .expect("a notice");
    assert!(notice.contains("não pôde ser lida"), "{notice}");
    let runs = d.root.join("data/runs");
    assert!(
        std::fs::read_dir(&runs).map_or(true, |mut r| r.next().is_none()),
        "no snapshot was made"
    );
}

#[gpui::test]
async fn agent_a_withheld_agent_never_installs_signs_in_or_starts(cx: &mut TestAppContext) {
    let mut d = dock(cx, "").await;
    let dock = d.dock.clone();
    let cx = &mut d.opened.cx;
    cx.update(|_, cx| cx.global_mut::<Backend>().withheld = &[AgentId::Claude]);
    dock.update(cx, |dock, cx| dock.set_agent(AgentId::Claude, cx));
    let notice = |cx: &mut VisualTestContext| {
        dock.read_with(cx, |d, _| d.notice.clone())
            .map(|n| n.to_string())
            .unwrap_or_default()
    };
    assert!(notice(cx).contains("desligado"), "{}", notice(cx));
    for act in [AgentDock::install, AgentDock::sign_in] {
        dock.update(cx, |dock, cx| {
            dock.notice = None;
            act(dock, AgentId::Claude, cx);
        });
        assert!(dock.read_with(cx, |d, _| d.busy.is_none()), "nothing runs");
        assert!(notice(cx).contains("desligado"), "{}", notice(cx));
    }
    dock.update(cx, |dock, cx| dock.set_reach(Reach::Cofre, cx));
    wait(cx, "the count", |cx| dock.read(cx).count().is_some()).await;
    cx.update(|window, cx| dock.update(cx, |dock, cx| dock.iniciar(window, cx)));
    draw(cx);
    assert!(
        dock.read_with(cx, |d, _| d.run_view().is_none()),
        "no run starts"
    );
    assert!(notice(cx).contains("desligado"), "{}", notice(cx));
    let runs = d.root.join("data/runs");
    assert!(
        std::fs::read_dir(&runs).map_or(true, |mut r| r.next().is_none()),
        "no snapshot was made"
    );
    // Positive control: the same dock starts Codex.
    dock.update(cx, |dock, cx| dock.set_agent(AgentId::Codex, cx));
    assert!(notice(cx).is_empty(), "{}", notice(cx));
}

thread_local! {
    static AFTER_EXCLUSIONS: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

/// Test seam of [`super::take_snapshot`]: runs once, on this thread, between reading the
/// exclusions and walking the vault.
pub(super) fn after_exclusions() {
    if let Some(hook) = AFTER_EXCLUSIONS.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}

/// An import that saves a new exclusion and writes the note it covers, run while a snapshot
/// sits between reading the exclusions and walking the vault: the snapshot never takes the note
/// under the old list. The import either finishes or reports that it waits for the vault, and
/// only then does the snapshot go on, so the order is fixed without timing.
#[test]
fn a_snapshot_never_takes_an_imported_secret_under_the_old_exclusions() {
    use std::sync::mpsc;

    let vault_dir = tempfile::tempdir().expect("vault");
    let data_dir = tempfile::tempdir().expect("data");
    std::fs::write(vault_dir.path().join("Primeira.md"), "# Primeira\n").expect("note");
    let vault = std::fs::canonicalize(vault_dir.path()).expect("vault path");
    let data = data_dir.path().to_path_buf();

    let (loaded, exclusions_read) = mpsc::channel();
    let (go, resume) = mpsc::channel::<()>();
    let snapshot = std::thread::spawn({
        let vault = vault.clone();
        move || {
            AFTER_EXCLUSIONS.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || {
                    loaded.send(()).expect("report the read");
                    resume.recv().expect("wait for the import");
                }));
            });
            super::take_snapshot(
                &data,
                "corrida-1",
                &vault,
                &run_workspace::Scope::Vault,
                Vec::new(),
            )
        }
    });
    exclusions_read
        .recv()
        .expect("the snapshot read the exclusions");

    let (event, events) = mpsc::channel();
    let import = std::thread::spawn({
        let vault = vault.clone();
        move || {
            let waiting = event.clone();
            notes_core::on_vault_lock_wait(move || {
                waiting.send("waits for the vault").ok();
            });
            let key = format!("sk-{}", "aB3dE5gH7jK9mN1pQ2rS4tU6v");
            let note = notes_core::RawAppleNote {
                id: "sec-1".to_owned(),
                title: "Chaves".to_owned(),
                folder: String::new(),
                body_html: format!("<p>Chave: <code>{key}</code></p>"),
                created_ms: 1_700_000_000_000,
                modified_ms: 1_700_000_123_000,
                locked: false,
                unreadable: false,
                trashed: false,
            };
            let vault = notes_core::Vault::open(&vault).expect("open vault");
            let result =
                notes_core::import_notes(&vault, &[note], notes_core::ImportOptions::default());
            event.send("finished").ok();
            result
        }
    });
    let first = events.recv().expect("the import moved");
    go.send(()).expect("resume the snapshot");

    let run = snapshot
        .join()
        .expect("snapshot thread")
        .expect("the snapshot");
    import.join().expect("import thread").expect("the import");
    assert!(
        !run.snapshot_dir().join("Chaves.md").exists(),
        "the snapshot took the flagged note under the old exclusions (the import {first} first)"
    );
    assert!(
        vault.join("Chaves.md").exists(),
        "the import published the note"
    );
    let excluded = notes_core::PathList::agent_exclude_checked(&vault).expect("exclusions");
    assert!(excluded.contains("Chaves.md"));
}

/// Dollar signs in Apple Notes text are prices, not TeX: the preview shows them as text.
#[test]
fn imported_dollar_signs_preview_as_text() {
    use crate::preview::parse::{Block, Inline, parse_markdown};

    let markdown =
        notes_core::html_to_markdown("<p>Custa $5 e $10, ou $x$ no total.</p>", "").markdown;
    let doc = parse_markdown(&markdown);
    let runs: Vec<&Inline> = doc
        .blocks
        .iter()
        .flat_map(|block| match block {
            Block::Paragraph { runs, .. } => runs.iter().collect(),
            _ => Vec::new(),
        })
        .collect();
    assert!(
        !runs.iter().any(|run| matches!(run, Inline::InlineMath(_))),
        "{markdown:?} previews as {runs:?}"
    );
}

/// The Trash keeps no exclusion entries, and one in the list is no path a snapshot takes: it
/// stops the snapshot, never drops out of the exclusions.
#[test]
fn a_trash_entry_in_the_exclusions_stops_a_snapshot() {
    let dir = tempfile::tempdir().expect("dir");
    let mut list = notes_core::PathList::agent_exclude_checked(dir.path()).expect("list");
    list.set("Trash/Segredo.md", true);
    list.set("Pasta", true);
    list.save(dir.path()).expect("save");
    assert!(
        super::excluded(dir.path(), Vec::new()).is_err(),
        "a Trash entry dropped out of the exclusions"
    );
}

/// A note excluded while a run holds it, trashed by Aplicar, re-imported under a new title while
/// it is away and put back by Desfazer: its old place is still listed, so no later snapshot
/// takes it. Aplicar's Desfazer keeps no record of the exclusion; the old place's entry is it.
#[test]
fn an_excluded_note_aplicar_trashed_stays_out_after_a_reimport_and_desfazer() {
    let vault_dir = tempfile::tempdir().expect("vault");
    let data_dir = tempfile::tempdir().expect("data");
    let vault = std::fs::canonicalize(vault_dir.path()).expect("vault path");
    let notes = notes_core::Vault::open(&vault).expect("open vault");
    let mut note = notes_core::RawAppleNote {
        id: "diario-1".to_owned(),
        title: "Diario".to_owned(),
        folder: String::new(),
        body_html: "<p>Particular</p>".to_owned(),
        created_ms: 1_700_000_000_000,
        modified_ms: 1_700_000_123_000,
        locked: false,
        unreadable: false,
        trashed: false,
    };
    let import = |note: &notes_core::RawAppleNote| {
        notes_core::import_notes(
            &notes,
            std::slice::from_ref(note),
            notes_core::ImportOptions::default(),
        )
        .expect("import")
    };
    import(&note);
    let scope = run_workspace::Scope::Vault;
    let mut run = super::take_snapshot(data_dir.path(), "corrida-1", &vault, &scope, Vec::new())
        .expect("snapshot");

    let mut list = notes_core::PathList::agent_exclude_checked(&vault).expect("list");
    list.set("Diario.md", true);
    list.save(&vault).expect("the user excludes the note");
    std::fs::remove_file(run.snapshot_dir().join("Diario.md")).expect("the agent deletes it");
    let changeset = run.changeset().expect("changeset");
    let mut report = run
        .apply(&changeset, &vault, &std::collections::BTreeSet::new())
        .expect("Aplicar");
    assert!(
        !vault.join("Diario.md").exists(),
        "Aplicar trashed the note"
    );

    note.title = "Diario novo".to_owned();
    note.modified_ms += 1_000;
    import(&note);
    run.undo(&mut report.undo).expect("Desfazer");
    assert!(
        vault.join("Diario.md").exists(),
        "Desfazer put the note back"
    );

    let next = super::take_snapshot(data_dir.path(), "corrida-2", &vault, &scope, Vec::new())
        .expect("snapshot");
    assert!(
        !next.snapshot_dir().join("Diario.md").exists(),
        "the note came back eligible: {:?}",
        notes_core::PathList::agent_exclude_checked(&vault)
            .expect("list")
            .paths()
            .collect::<Vec<_>>()
    );
    assert!(!next.snapshot_dir().join("Diario novo.md").exists());
}

/// AN-04 / AN-07: an excluded note replaced in place by Aplicar (stripping its attachment link),
/// re-imported under a new title, and restored by Desfazer: the next snapshot omits the restored
/// note, the renamed copy, and the exclusive attachment once restored.
#[test]
fn an_excluded_note_aplicar_replaced_stays_out_after_a_reimport_and_desfazer() {
    let vault_dir = tempfile::tempdir().expect("vault");
    let data_dir = tempfile::tempdir().expect("data");
    let vault = std::fs::canonicalize(vault_dir.path()).expect("vault path");
    std::fs::create_dir_all(vault.join("i")).expect("mkdir i");
    std::fs::write(vault.join("i/anexo-privado.png"), b"PNG").expect("write attachment");
    let notes = notes_core::Vault::open(&vault).expect("open vault");
    let mut note = notes_core::RawAppleNote {
        id: "diario-repl-1".to_owned(),
        title: "Diario".to_owned(),
        folder: String::new(),
        body_html: "<p>Particular ![foto](i/anexo-privado.png)</p>".to_owned(),
        created_ms: 1_700_000_000_000,
        modified_ms: 1_700_000_123_000,
        locked: false,
        unreadable: false,
        trashed: false,
    };
    let import = |note: &notes_core::RawAppleNote| {
        notes_core::import_notes(
            &notes,
            std::slice::from_ref(note),
            notes_core::ImportOptions::default(),
        )
        .expect("import")
    };
    import(&note);
    let scope = run_workspace::Scope::Vault;
    let mut run = super::take_snapshot(data_dir.path(), "corrida-r1", &vault, &scope, Vec::new())
        .expect("snapshot");

    let mut list = notes_core::PathList::agent_exclude_checked(&vault).expect("list");
    list.set("Diario.md", true);
    list.save(&vault).expect("exclude note");

    // Agent replaces Diario.md in place, removing the attachment reference.
    std::fs::write(
        run.snapshot_dir().join("Diario.md"),
        "Texto editado sem anexo\n",
    )
    .expect("agent edit");
    let changeset = run.changeset().expect("changeset");
    let mut report = run
        .apply(&changeset, &vault, &std::collections::BTreeSet::new())
        .expect("Aplicar");
    assert_eq!(
        std::fs::read_to_string(vault.join("Diario.md")).expect("read replaced"),
        "Texto editado sem anexo\n"
    );

    // Re-import under a new title while the note is excluded, then undo the replacement.
    note.title = "Diario renomeado".to_owned();
    note.modified_ms += 1_000;
    import(&note);
    run.undo(&mut report.undo).expect("Desfazer");
    assert!(
        std::fs::read_to_string(vault.join("Diario.md"))
            .expect("read restored")
            .contains("anexo-privado.png")
    );

    let next = super::take_snapshot(data_dir.path(), "corrida-r2", &vault, &scope, Vec::new())
        .expect("snapshot");
    assert!(!next.snapshot_dir().join("Diario.md").exists());
    assert!(!next.snapshot_dir().join("Diario renomeado.md").exists());
    assert!(!next.snapshot_dir().join("i/anexo-privado.png").exists());
}
