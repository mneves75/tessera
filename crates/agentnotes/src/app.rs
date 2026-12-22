//! The window: Zed's workspace over one vault, the library panel in the left dock, notes as
//! editor items (plan U12).

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::{
    App, AppContext as _, Context, Focusable as _, KeyBinding, PathPromptOptions, TaskExt as _,
    actions,
};
use settings::KeymapFile;
use workspace::{AppState, OpenOptions, Workspace};

use crate::library::{
    DesfazerOperacao, DuplicarNota, FocarBuscaBiblioteca, Library, MoverParaLixo, NovaNota,
    RenomearNota,
};

actions!(
    agentnotes,
    [
        AbrirPasta,
        AbrirAjustes,
        VerVersoes,
        AbrirPreVisualizacao,
        AbrirSlides,
        ExportarHtml,
        ExportarPdf,
        ExportarPng,
        AlternarBiblioteca,
        AlternarAgente,
        NotaAcima,
        NotaAbaixo,
        AlternarMapa,
        OrdenarLinhas,
        RemoverLinhasDuplicadas,
        Maiusculas,
        Minusculas,
        AspasTipograficas,
        FormatarNegrito,
        FormatarItalico,
        FormatarRiscado,
        FormatarCodigoInline,
        FormatarBlocoCodigo,
        FormatarLink,
        FormatarCitacao,
        AlternarTarefa,
        Ocultar,
        OcultarOutros,
        MostrarTudo,
        MinimizarJanela,
        AmpliarJanela,
        Sair
    ]
);

/// Defaults on top of Zed's: nothing reaches the network, and no language server, formatter, git
/// or AI feature starts. `safe_save`'s staging folders never enter the worktree.
pub const SETTINGS: &str = r#"{
  "telemetry": { "diagnostics": false, "metrics": false },
  "auto_update": false,
  "disable_ai": true,
  "enable_language_server": false,
  "show_edit_predictions": false,
  "edit_predictions": { "provider": "none" },
  "git": { "disable_git": true },
  "load_direnv": "disabled",
  "prettier": { "allowed": false },
  "node": { "ignore_system_version": true },
  "format_on_save": "off",
  "autosave": { "after_delay": { "milliseconds": 1000 } },
  "soft_wrap": "editor_width",
  "file_scan_exclusions": ["**/.git", "**/.zed", "**/.vscode", "**/.DS_Store", "**/.tessera-*"]
}"#;

/// What every window needs once `AppState` is set: Zed's editor and workspace, and the panel.
pub fn init(app_state: Arc<AppState>, cx: &mut App) {
    editor::init(cx);
    workspace::init(app_state, cx);
    markdown_preview::init(cx);
    crate::conflict::init(cx);
    // A link in a note from anyone reaches the system only as a web address.
    cx.set_global(gpui::WebLinksOnly);
    // Nothing in a vault runs, so there is nothing to trust: no prompt.
    cx.set_global(workspace::NoTrustPrompt);
    tessera_features::text_tools::init_macros(cx);
    bind_keys(cx);
    cx.set_menus(crate::menus::app_menus());
    agent_panel::panel::init(cx);
    cx.on_action(|_: &Sair, cx| cx.quit());
    cx.on_action(|_: &Ocultar, cx| cx.hide());
    cx.on_action(|_: &OcultarOutros, cx| cx.hide_other_apps());
    cx.on_action(|_: &MostrarTudo, cx| cx.unhide_other_apps());
    cx.on_action(|_: &AbrirPasta, cx| pick_vault(cx));
    // Tessera's Document Map: Zed's minimap on the open note.
    cx.on_action(|_: &AlternarMapa, cx| tessera_features::document_map::toggle(cx));
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else { return };
        // A window opens on its notes, never on Zed's welcome page.
        workspace
            .active_pane()
            .update(cx, |pane, _| pane.set_should_display_welcome_page(false));
        // Every folder the window takes in, from any door, is checked like the vault.
        let project = workspace.project().clone();
        cx.subscribe_in(&project, window, |workspace, project, event, _, cx| {
            let project::Event::WorktreeAdded(id) = event else {
                return;
            };
            let Some(worktree) = project.read(cx).worktree_for_id(*id, cx) else {
                return;
            };
            let path = worktree.read(cx).abs_path().to_path_buf();
            let refused = cx
                .try_global::<crate::fs::NotesFs>()
                .and_then(|fs| fs.check_vault(&path).err());
            if let Some(error) = refused {
                let id = *id;
                project.update(cx, |project, cx| project.remove_worktree(id, cx));
                show_notice(workspace, error.to_string(), cx);
            }
        })
        .detach();
        let library = cx.new(|cx| Library::new(workspace, window, cx));
        workspace.add_panel(library, window, cx);
        workspace.register_action(|workspace, _: &AlternarBiblioteca, window, cx| {
            workspace.toggle_panel_focus::<Library>(window, cx);
        });
        let dock = cx.new(|cx| crate::agent::AgentDock::new(workspace, cx));
        workspace.add_panel(dock, window, cx);
        workspace.register_action(|workspace, _: &AlternarAgente, window, cx| {
            workspace.toggle_panel_focus::<crate::agent::AgentDock>(window, cx);
        });
        tessera_features::outline::register(workspace, window, cx);
        tessera_features::clipboard_history::register(workspace, window, cx);
        tessera_features::find::register(workspace, window, cx);
        workspace.register_action(|workspace, _: &NovaNota, window, cx| {
            let Some(library) = workspace.panel::<Library>(cx) else {
                return;
            };
            if library.read(cx).vault().is_none() {
                show_notice(
                    workspace,
                    "Abra uma pasta de notas primeiro.".to_owned(),
                    cx,
                );
                return;
            }
            // Defer at the App/Window level outside Workspace::update so `Library::create_note`
            // can safely read the workspace without re-entering its active mutable borrow.
            window.defer(cx, move |window, cx| {
                library.update(cx, |library, cx| library.create_note(window, cx));
            });
        });
        workspace.register_action(|_, _: &MinimizarJanela, window, _| {
            window.minimize_window();
        });
        workspace.register_action(|_, _: &AmpliarJanela, window, _| {
            window.zoom_window();
        });
        workspace.register_action(|workspace, _: &AbrirAjustes, window, cx| {
            crate::ajustes::AjustesView::toggle(workspace, paths::data_dir().clone(), window, cx);
        });
        workspace.register_action(|workspace, _: &VerVersoes, window, cx| {
            crate::versions::VersionsView::open_for_active(workspace, window, cx);
        });
        workspace.register_action(|workspace, _: &AbrirPreVisualizacao, window, cx| {
            open_rich_preview(workspace, window, cx);
        });
        workspace.register_action(|workspace, _: &AbrirSlides, window, cx| {
            crate::slides::SlidesView::open_for_active(workspace, window, cx);
        });
        workspace.register_action(|workspace, _: &ExportarHtml, window, cx| {
            export_active_note(workspace, ExportKind::Html, window, cx);
        });
        workspace.register_action(|workspace, _: &ExportarPdf, window, cx| {
            export_active_note(workspace, ExportKind::Pdf, window, cx);
        });
        workspace.register_action(|workspace, _: &ExportarPng, window, cx| {
            export_active_note(workspace, ExportKind::Png, window, cx);
        });
        workspace.register_action(|workspace, _: &OrdenarLinhas, window, cx| {
            run_text_tool(
                workspace,
                tessera_features::text_tools::TextTransform::SortAscending,
                window,
                cx,
            );
        });
        workspace.register_action(|workspace, _: &RemoverLinhasDuplicadas, window, cx| {
            run_text_tool(
                workspace,
                tessera_features::text_tools::TextTransform::RemoveDuplicateLines,
                window,
                cx,
            );
        });
        workspace.register_action(|workspace, _: &Maiusculas, window, cx| {
            run_text_tool(
                workspace,
                tessera_features::text_tools::TextTransform::Uppercase,
                window,
                cx,
            );
        });
        workspace.register_action(|workspace, _: &Minusculas, window, cx| {
            run_text_tool(
                workspace,
                tessera_features::text_tools::TextTransform::Lowercase,
                window,
                cx,
            );
        });
        workspace.register_action(|workspace, _: &AspasTipograficas, window, cx| {
            run_text_tool(
                workspace,
                tessera_features::text_tools::TextTransform::StraightToCurlyQuotes,
                window,
                cx,
            );
        });
        workspace.register_action(|workspace, _: &FormatarNegrito, window, cx| {
            run_markdown_format(workspace, crate::format::MarkdownFormat::Bold, window, cx);
        });
        workspace.register_action(|workspace, _: &FormatarItalico, window, cx| {
            run_markdown_format(workspace, crate::format::MarkdownFormat::Italic, window, cx);
        });
        workspace.register_action(|workspace, _: &FormatarRiscado, window, cx| {
            run_markdown_format(
                workspace,
                crate::format::MarkdownFormat::Strikethrough,
                window,
                cx,
            );
        });
        workspace.register_action(|workspace, _: &FormatarCodigoInline, window, cx| {
            run_markdown_format(
                workspace,
                crate::format::MarkdownFormat::InlineCode,
                window,
                cx,
            );
        });
        workspace.register_action(|workspace, _: &FormatarBlocoCodigo, window, cx| {
            run_markdown_format(
                workspace,
                crate::format::MarkdownFormat::CodeBlock,
                window,
                cx,
            );
        });
        workspace.register_action(|workspace, _: &FormatarLink, window, cx| {
            run_markdown_format(workspace, crate::format::MarkdownFormat::Link, window, cx);
        });
        workspace.register_action(|workspace, _: &FormatarCitacao, window, cx| {
            run_markdown_format(
                workspace,
                crate::format::MarkdownFormat::Blockquote,
                window,
                cx,
            );
        });
        workspace.register_action(|workspace, _: &AlternarTarefa, window, cx| {
            run_markdown_format(
                workspace,
                crate::format::MarkdownFormat::ToggleTask,
                window,
                cx,
            );
        });
    })
    .detach();
}

#[derive(Clone, Copy)]
enum ExportKind {
    Html,
    Pdf,
    Png,
}

fn open_rich_preview(
    workspace: &mut Workspace,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
) {
    // Pressing the preview shortcut while focused on a preview toggles it closed and returns
    // focus to its bound editor.
    if let Some(active_preview) = workspace.active_item_as::<crate::preview::NotePreviewView>(cx) {
        let bound_editor = active_preview.read(cx).bound_editor();
        let preview_id = active_preview.entity_id();
        let active_pane = workspace.active_pane().clone();
        active_pane.update(cx, |pane, cx| {
            pane.close_item_by_id(preview_id, workspace::SaveIntent::Skip, window, cx)
                .detach_and_log_err(cx);
        });
        if let Some(editor) = bound_editor {
            let target_pane = workspace.panes().iter().find_map(|pane| {
                let ix = pane.read(cx).index_for_item(&editor)?;
                Some((pane.clone(), ix))
            });
            if let Some((pane, ix)) = target_pane {
                pane.update(cx, |pane, cx| {
                    pane.activate_item(ix, true, true, window, cx);
                });
            } else {
                let handle = editor.focus_handle(cx);
                window.focus(&handle, cx);
            }
        }
        return;
    }
    let Some(editor) = workspace.active_item_as::<editor::Editor>(cx) else {
        show_notice(
            workspace,
            "Abra uma nota para pré-visualizar.".to_owned(),
            cx,
        );
        return;
    };
    // If a preview pane for this exact editor is already open, close it (toggle off) instead of
    // stacking duplicate split panes.
    let editor_id = editor.entity_id();
    let existing: Vec<_> = workspace
        .panes()
        .iter()
        .flat_map(|pane| {
            pane.read(cx)
                .items_of_type::<crate::preview::NotePreviewView>()
                .filter(|view| view.read(cx).is_for_editor(editor_id))
                .map(|view| (pane.clone(), view.entity_id()))
                .collect::<Vec<_>>()
        })
        .collect();
    if !existing.is_empty() {
        for (pane, preview_id) in existing {
            pane.update(cx, |pane, cx| {
                pane.close_item_by_id(preview_id, workspace::SaveIntent::Skip, window, cx)
                    .detach_and_log_err(cx);
            });
        }
        return;
    }
    let vault = workspace
        .panel::<Library>(cx)
        .and_then(|lib| lib.read(cx).vault().map(Path::to_path_buf));
    let note_path = editor
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
        .and_then(|b| b.read(cx).file().and_then(|f| f.as_local()))
        .map(|f| f.abs_path(cx));
    crate::preview::NotePreviewView::open_for_editor(
        workspace, editor, vault, note_path, window, cx,
    );
}

fn export_active_note(
    workspace: &mut Workspace,
    kind: ExportKind,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<editor::Editor>(cx) else {
        show_notice(workspace, "Abra uma nota para exportar.".to_owned(), cx);
        return;
    };
    let markdown = editor.read(cx).text(cx);
    let vault = workspace
        .panel::<Library>(cx)
        .and_then(|lib| lib.read(cx).vault().map(Path::to_path_buf));
    let note_path = editor
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
        .and_then(|b| b.read(cx).file().and_then(|f| f.as_local()))
        .map(|f| f.abs_path(cx));
    let title = note_path
        .as_ref()
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Nota".to_owned());
    let ext = match kind {
        ExportKind::Html => "html",
        ExportKind::Pdf => "pdf",
        ExportKind::Png => "png",
    };
    let Some(vault) = vault else {
        show_notice(
            workspace,
            "Salve a nota em um cofre antes de exportar.".to_owned(),
            cx,
        );
        return;
    };
    let target = note_path
        .as_ref()
        .map(|p| p.with_extension(ext))
        .unwrap_or_else(|| vault.join(format!("{title}.{ext}")));
    let note_dir = note_path
        .as_ref()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf);
    let math = crate::preview::view::shared_math_renderer();
    let task = cx.background_executor().spawn(async move {
        let mut unsupported = Vec::new();
        let bytes = match kind {
            ExportKind::Html => crate::export::html::export_html(
                &markdown,
                &title,
                Some(vault.as_path()),
                note_dir.as_deref(),
                Some(&math),
            )
            .into_bytes(),
            ExportKind::Pdf => {
                let pdf = crate::export::pdf::export_pdf(&markdown, &title);
                unsupported = pdf.unsupported;
                pdf.bytes
            }
            ExportKind::Png => crate::export::png::export_png(&markdown, &title, Some(&math))?,
        };
        let path = crate::export::save_new_export(&vault, &target, &bytes)?;
        Ok::<_, String>((path, unsupported))
    });
    cx.spawn_in(window, async move |workspace, cx| match task.await {
        Ok((path, unsupported)) => {
            let mut notice = format!("Exportado em {}", path.display());
            if !unsupported.is_empty() {
                let shown: String = unsupported.iter().collect();
                notice.push_str(&format!(". Sem suporte no PDF, saiu como “?”: {shown}"));
            }
            let _ = workspace.update(cx, |workspace, cx| {
                show_notice(workspace, notice, cx);
            });
        }
        Err(err) => {
            let _ = workspace.update(cx, |workspace, cx| {
                show_notice(workspace, format!("Falha ao exportar: {err}"), cx);
            });
        }
    })
    .detach();
}

fn run_text_tool(
    workspace: &mut Workspace,
    transform: tessera_features::text_tools::TextTransform,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<editor::Editor>(cx) else {
        show_notice(
            workspace,
            "Abra uma nota para aplicar a ferramenta.".to_owned(),
            cx,
        );
        return;
    };
    let applied = editor.update(cx, |editor, cx| {
        tessera_features::text_tools::apply_to_editor(editor, transform, window, cx)
    });
    if let Err(refused) = applied {
        show_notice(workspace, refused.to_string(), cx);
    }
}

fn run_markdown_format(
    workspace: &mut Workspace,
    kind: crate::format::MarkdownFormat,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<editor::Editor>(cx) else {
        show_notice(workspace, "Abra uma nota para formatar.".to_owned(), cx);
        return;
    };
    if !editor
        .read(cx)
        .focus_handle(cx)
        .contains_focused(window, cx)
    {
        return;
    }
    let applied = editor.update(cx, |editor, cx| {
        crate::format::apply_to_editor(editor, kind, window, cx)
    });
    if !applied {
        show_notice(
            workspace,
            "Esta nota está somente para leitura.".to_owned(),
            cx,
        );
    }
}

/// A notice in the window's corner, in pt-BR, until dismissed.
pub fn show_notice(workspace: &mut Workspace, message: String, cx: &mut Context<Workspace>) {
    let id = workspace::notifications::NotificationId::named("agentnotes-aviso".into());
    workspace.show_toast(workspace::Toast::new(id, message), cx);
}

fn bind_keys(cx: &mut App) {
    // Bindings for actions this binary does not link are skipped.
    match KeymapFile::load_asset_allow_partial_failure(settings::DEFAULT_KEYMAP_PATH, cx) {
        Ok(bindings) => cx.bind_keys(bindings),
        Err(error) => log::error!("keymap: {error:#}"),
    }
    let [
        pasta,
        ajustes,
        versoes,
        preview,
        slides,
        biblioteca,
        agente,
        agente_alt,
        mapa,
        sumario,
        copias,
        localizar,
        sair,
        nova,
        desfazer,
        lixo,
        duplicar,
        buscar_bib,
        negrito,
        italico,
        riscado,
        cod_inline,
        cod_bloco,
        link,
        citacao,
        tarefa,
    ] = if cfg!(target_os = "macos") {
        [
            "cmd-shift-o",
            "cmd-,",
            "cmd-shift-h",
            "cmd-shift-v",
            "cmd-alt-p",
            "cmd-1",
            "cmd-2",
            "cmd-l",
            "cmd-3",
            "cmd-4",
            "cmd-5",
            "cmd-shift-f",
            "cmd-q",
            "cmd-n",
            "cmd-z",
            "cmd-backspace",
            "cmd-d",
            "cmd-f",
            "cmd-b",
            "cmd-i",
            "cmd-shift-x",
            "cmd-e",
            "cmd-alt-c",
            "cmd-k",
            "cmd-shift-9",
            "cmd-shift-t",
        ]
    } else {
        [
            "ctrl-shift-o",
            "ctrl-,",
            "ctrl-shift-h",
            "ctrl-shift-v",
            "ctrl-alt-p",
            "ctrl-1",
            "ctrl-2",
            "ctrl-l",
            "ctrl-3",
            "ctrl-4",
            "ctrl-5",
            "ctrl-shift-f",
            "ctrl-q",
            "ctrl-n",
            "ctrl-z",
            "delete",
            "ctrl-d",
            "ctrl-f",
            "ctrl-b",
            "ctrl-i",
            "ctrl-shift-x",
            "ctrl-e",
            "ctrl-alt-c",
            "ctrl-k",
            "ctrl-shift-9",
            "ctrl-shift-t",
        ]
    };
    let full_editor = Some("Editor && mode == full");
    // Bound after Zed's default keymap so MiaoYan's Markdown shortcuts (plan.md Appendix B:
    // cmd/ctrl-l Agente, cmd/ctrl-k Link, cmd/ctrl-e Inline Code, cmd/ctrl-n NovaNota) take
    // precedence over Zed's code-editor defaults (SelectLine, cmd-k chords, UseSelectionForFind);
    // the library's own keys hold only while it has focus.
    cx.bind_keys([
        KeyBinding::new(pasta, AbrirPasta, None),
        KeyBinding::new(ajustes, AbrirAjustes, None),
        KeyBinding::new(versoes, VerVersoes, None),
        KeyBinding::new(preview, AbrirPreVisualizacao, None),
        KeyBinding::new(slides, AbrirSlides, None),
        KeyBinding::new(biblioteca, AlternarBiblioteca, None),
        KeyBinding::new(agente, AlternarAgente, None),
        KeyBinding::new(agente_alt, AlternarAgente, None),
        KeyBinding::new(mapa, AlternarMapa, None),
        KeyBinding::new(sumario, tessera_features::outline::ToggleOutline, None),
        KeyBinding::new(
            copias,
            tessera_features::clipboard_history::ToggleClipboardHistory,
            None,
        ),
        KeyBinding::new(localizar, tessera_features::find::ToggleFind, None),
        KeyBinding::new(sair, Sair, None),
        KeyBinding::new(nova, NovaNota, Some("Workspace")),
        KeyBinding::new("f2", RenomearNota, Some("Biblioteca")),
        KeyBinding::new("up", NotaAcima, Some("Biblioteca")),
        KeyBinding::new("down", NotaAbaixo, Some("Biblioteca")),
        KeyBinding::new("enter", menu::Confirm, Some("Biblioteca")),
        KeyBinding::new(desfazer, DesfazerOperacao, Some("Biblioteca")),
        KeyBinding::new(lixo, MoverParaLixo, Some("Biblioteca")),
        KeyBinding::new(duplicar, DuplicarNota, Some("Biblioteca")),
        KeyBinding::new(buscar_bib, FocarBuscaBiblioteca, Some("Biblioteca")),
        KeyBinding::new(negrito, FormatarNegrito, full_editor),
        KeyBinding::new(italico, FormatarItalico, full_editor),
        KeyBinding::new(riscado, FormatarRiscado, full_editor),
        KeyBinding::new(cod_inline, FormatarCodigoInline, full_editor),
        KeyBinding::new(cod_bloco, FormatarBlocoCodigo, full_editor),
        KeyBinding::new(link, FormatarLink, full_editor),
        KeyBinding::new(citacao, FormatarCitacao, full_editor),
        KeyBinding::new(tarefa, AlternarTarefa, full_editor),
        KeyBinding::new("right", crate::slides::ProximoSlide, Some("SlidesView")),
        KeyBinding::new("space", crate::slides::ProximoSlide, Some("SlidesView")),
        KeyBinding::new("down", crate::slides::ProximoSlide, Some("SlidesView")),
        KeyBinding::new("left", crate::slides::SlideAnterior, Some("SlidesView")),
        KeyBinding::new("up", crate::slides::SlideAnterior, Some("SlidesView")),
        KeyBinding::new(
            "n",
            crate::slides::AlternarNotasApresentador,
            Some("SlidesView"),
        ),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-h", Ocultar, None),
        KeyBinding::new("cmd-alt-h", OcultarOutros, None),
        KeyBinding::new("cmd-m", MinimizarJanela, None),
    ]);
}

/// Opens `vault` as the window's one folder, and `notes` in it as editor items.
pub fn open_vault(
    vault: PathBuf,
    notes: Vec<PathBuf>,
    app_state: Arc<AppState>,
    cx: &mut App,
) -> gpui::Task<anyhow::Result<workspace::OpenResult>> {
    if let Some(Err(error)) = cx
        .try_global::<crate::fs::NotesFs>()
        .map(|fs| fs.admit_vault(&vault))
    {
        return gpui::Task::ready(Err(error));
    }
    let mut paths = vec![vault.clone()];
    paths.extend(notes);
    let opening = workspace::open_paths(&paths, app_state, OpenOptions::default(), cx);
    cx.spawn(async move |cx| {
        let opened = opening.await?;
        // Only a vault whose window opened is reopened at the next launch.
        let data = paths::data_dir().clone();
        cx.background_spawn(async move { remember_vault(&data, &vault) })
            .await;
        Ok(opened)
    })
}

/// The file in the data folder naming the vault to reopen at launch.
const LAST_VAULT: &str = "ultimo-cofre";

/// The vault the last window opened, if it is still a folder.
pub fn last_vault(data: &Path) -> Option<PathBuf> {
    let (bytes, _) = safe_save::read_bound_at_most(&data.join(LAST_VAULT), 64 * 1024).ok()?;
    let vault = PathBuf::from(String::from_utf8(bytes).ok()?.trim_end_matches('\n'));
    (vault.is_absolute() && vault.is_dir()).then_some(vault)
}

fn remember_vault(data: &Path, vault: &Path) {
    let file = data.join(LAST_VAULT);
    let written = safe_save::FileBinding::destination(&file).and_then(|binding| {
        let text = format!("{}\n", vault.display());
        safe_save::write_atomically(&file, text.as_bytes(), &binding)
    });
    if let Err(error) = written {
        log::warn!("o cofre aberto não pôde ser lembrado: {error}");
    }
}

/// An empty window, for a start with no vault: the library offers to open one.
pub fn open_empty(app_state: Arc<AppState>, cx: &mut App) -> gpui::Task<anyhow::Result<()>> {
    workspace::open_new(OpenOptions::default(), app_state, cx, |_, window, _| {
        window.set_window_title("Agents Notes");
    })
}

/// Asks the platform's picker (an open panel on macOS, xdg-desktop-portal on Linux) for a vault.
fn pick_vault(cx: &mut App) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Abrir".into()),
    });
    cx.spawn(async move |cx| {
        let vault = match picked.await {
            Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
            Ok(Ok(_)) | Err(_) => return,
            Ok(Err(error)) => {
                log::error!("o seletor de pastas falhou: {error:#}");
                cx.update(|cx| {
                    if let Some(window) = cx
                        .active_window()
                        .or_else(|| cx.windows().into_iter().next())
                        .and_then(|w| w.downcast::<workspace::MultiWorkspace>())
                    {
                        let _ = window.update(cx, |multi, _, cx| {
                            multi.workspace().clone().update(cx, |workspace, cx| {
                                show_notice(
                                    workspace,
                                    format!("Não foi possível abrir o seletor de pastas: {error}"),
                                    cx,
                                );
                            });
                        });
                    }
                });
                return;
            }
        };
        let opening = cx.update(|cx| {
            AppState::try_global(cx).map(|app_state| open_vault(vault, Vec::new(), app_state, cx))
        });
        if let Some(opening) = opening
            && let Err(error) = opening.await
        {
            log::error!("abrindo a pasta: {error:#}");
            cx.update(|cx| {
                if let Some(window) = cx
                    .active_window()
                    .or_else(|| cx.windows().into_iter().next())
                    .and_then(|w| w.downcast::<workspace::MultiWorkspace>())
                {
                    let _ = window.update(cx, |multi, _, cx| {
                        multi.workspace().clone().update(cx, |workspace, cx| {
                            show_notice(
                                workspace,
                                format!("Não foi possível abrir a pasta: {error}"),
                                cx,
                            );
                        });
                    });
                }
            });
        }
    })
    .detach();
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fs::NotesFs;
    use editor::Editor;
    use gpui::BorrowAppContext as _;
    use gpui::{Entity, TestAppContext};
    use notes_core::PathList;

    #[gpui::test]
    fn formatting_requires_a_full_editor(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().expect("data");
        let _state = app_state(cx, data.path());
        cx.update(|cx| {
            let keys = cx.key_bindings();
            let keys = keys.borrow();
            let actions: [&dyn gpui::Action; 8] = [
                &FormatarNegrito,
                &FormatarItalico,
                &FormatarRiscado,
                &FormatarCodigoInline,
                &FormatarBlocoCodigo,
                &FormatarLink,
                &FormatarCitacao,
                &AlternarTarefa,
            ];
            for action in actions {
                let mut bindings = keys.bindings_for_action(action).peekable();
                assert!(bindings.peek().is_some());
                for binding in bindings {
                    let predicate = binding.predicate().expect("scoped binding");
                    for (context, expected) in [
                        ("Editor mode = full", true),
                        ("Editor mode = single_line", false),
                        ("Editor", false),
                        ("Biblioteca mode = full", false),
                    ] {
                        let target = gpui::KeyContext::parse(context).expect("context");
                        assert_eq!(predicate.eval(&[target]), expected, "{context}");
                    }
                }
            }
        });
    }

    #[test]
    fn the_last_vault_is_reopened_while_it_is_a_folder() {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault) = (root.join("data"), root.join("Notas e ideias"));
        std::fs::create_dir_all(&data).expect("data");
        assert_eq!(last_vault(&data), None);
        std::fs::create_dir_all(&vault).expect("vault");
        remember_vault(&data, &vault);
        assert_eq!(last_vault(&data), Some(vault.clone()));
        remember_vault(&data, &root);
        assert_eq!(last_vault(&data), Some(root.clone()));
        std::fs::remove_dir(&vault).expect("vault gone");
        remember_vault(&data, &vault);
        assert_eq!(
            last_vault(&data),
            None,
            "a vault moved away is not reopened"
        );
        std::fs::write(data.join(LAST_VAULT), "relativa/pasta\n").expect("hand-edited");
        assert_eq!(last_vault(&data), None);
    }

    /// The app state `main` builds, on `NotesFs` over the real file system.
    pub(crate) fn app_state(cx: &mut TestAppContext, data: &Path) -> Arc<AppState> {
        // Zed's folders, once per process: never the user's own (the paths guard panics first).
        static ZED_FOLDERS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        let zed = ZED_FOLDERS.get_or_init(|| {
            let folder = tempfile::tempdir().expect("temporary folder").keep();
            paths::set_custom_data_dir(&folder.to_string_lossy());
            folder
        });
        cx.executor().allow_parking();
        cx.update(|cx| {
            let test = AppState::test(cx);
            languages::init(
                test.languages.clone(),
                test.fs.clone(),
                test.managed_resources.clone(),
                cx,
            );
            cx.update_global::<settings::SettingsStore, _>(|store, cx| {
                let result = store.set_global_settings(SETTINGS, cx);
                assert!(result.parse_error().is_none(), "the settings parse");
            });
            let real = ::fs::RealFs::new(None, cx.background_executor().clone());
            let notes_fs = NotesFs::new(real, [data.to_path_buf(), zed.clone()]).with_versions(
                notes_core::Versions::new(data.join(crate::fs::VERSIONS), notes_core::DEFAULT_CAP),
            );
            notes_fs.install(cx);
            let app_state = Arc::new(AppState {
                fs: Arc::new(notes_fs),
                languages: test.languages.clone(),
                client: test.client.clone(),
                user_store: test.user_store.clone(),
                workspace_store: test.workspace_store.clone(),
                build_window_options: test.build_window_options,
                managed_resources: test.managed_resources.clone(),
                session: test.session.clone(),
            });
            AppState::set_global(app_state.clone(), cx);
            project::trusted_worktrees::init(Default::default(), cx);
            cx.set_global(project::git_store::NoRepositories);
            init(app_state.clone(), cx);
            app_state
        })
    }

    pub(crate) struct Opened {
        pub(crate) _scratch: tempfile::TempDir,
        pub(crate) note: PathBuf,
        pub(crate) workspace: Entity<Workspace>,
        pub(crate) editor: Entity<Editor>,
        pub(crate) cx: gpui::VisualTestContext,
    }

    /// A synthetic vault with one note, opened as `main` opens a vault given on the command line.
    async fn open_one_note(cx: &mut TestAppContext, text: &str) -> Opened {
        open_note_with(cx, text, &[]).await
    }

    /// [`open_one_note`], with `files` (vault-relative path, text) written in the vault first.
    pub(crate) async fn open_note_with(
        cx: &mut TestAppContext,
        text: &str,
        files: &[(&str, &str)],
    ) -> Opened {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault) = (root.join("data"), root.join("vault"));
        std::fs::create_dir_all(&data).expect("data");
        std::fs::create_dir_all(&vault).expect("vault");
        let note = vault.join("Primeira.md");
        std::fs::write(&note, text).expect("note");
        for (path, text) in files {
            let path = vault.join(path);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
            std::fs::write(path, text).expect("file");
        }
        let app_state = app_state(cx, &data);
        let opened = cx
            .update(|cx| open_vault(vault.clone(), vec![note.clone()], app_state, cx))
            .await
            .expect("the vault opens");
        let workspace = opened.workspace.clone();
        let mut editor = None;
        for _ in 0..200 {
            cx.run_until_parked();
            editor = workspace.read_with(cx, |w, cx| w.active_item_as::<Editor>(cx));
            if editor.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let editor = editor.expect("the note is open");
        let cx = gpui::VisualTestContext::from_window(opened.window.into(), cx);
        Opened {
            _scratch: scratch,
            note,
            workspace,
            editor,
            cx,
        }
    }

    async fn save(opened: &mut Opened) -> anyhow::Result<()> {
        let saving = opened
            .workspace
            .update_in(&mut opened.cx, |workspace, window, cx| {
                workspace.save_active_item(workspace::SaveIntent::Save, window, cx)
            });
        let result = saving.await;
        opened.cx.run_until_parked();
        result
    }

    /// The tracer: a vault opens as one window, with the library in the left dock and the note
    /// as an editor item; an edit saves through `NotesFs` to the note's bytes on disk.
    /// AE1: given note X with unsaved edits, when another program replaces X, then both versions
    /// survive (the outside one in X, the edits in a conflict copy) and the window says so.
    #[gpui::test]
    async fn an_outside_change_to_an_edited_note_keeps_both_versions(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "original\n").await;
        opened
            .editor
            .update_in(&mut opened.cx, |editor, window, cx| {
                editor.insert("minha edição ", window, cx);
            });
        std::thread::sleep(std::time::Duration::from_millis(20));
        let other = opened.note.with_file_name("outro.tmp");
        std::fs::write(&other, "de fora\n").expect("other");
        std::fs::rename(&other, &opened.note).expect("replace");
        let copy = opened.note.with_file_name("Primeira (conflito).md");
        for _ in 0..500 {
            // The worktree's scanner waits on the test executor's clock between batches.
            opened
                .cx
                .executor()
                .advance_clock(std::time::Duration::from_millis(100));
            opened.cx.run_until_parked();
            let reloaded = opened
                .editor
                .read_with(&opened.cx, |editor, cx| editor.text(cx) == "de fora\n");
            if copy.exists() && reloaded {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            std::fs::read_to_string(&copy).expect("the edits are kept"),
            "minha edição original\n"
        );
        assert_eq!(
            std::fs::read_to_string(&opened.note).expect("note"),
            "de fora\n"
        );
        let (text, dirty) = opened.editor.read_with(&opened.cx, |editor, cx| {
            (editor.text(cx), editor.buffer().read(cx).is_dirty(cx))
        });
        assert_eq!(text, "de fora\n", "the outside version is open");
        assert!(!dirty, "nothing is left to save over it");
        let notices = opened
            .workspace
            .read_with(&opened.cx, |workspace, _| workspace.notification_ids());
        assert_eq!(notices.len(), 1, "the window says so");
    }

    /// The window's keys work from a note: the first shows the library, the second the agent,
    /// the third Tessera's Document Map (Zed's minimap) on the note, and again hides it.
    #[gpui::test]
    async fn the_window_keys_reach_the_library_the_agent_and_the_map(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, &"linha\n".repeat(400)).await;
        let key = |n: u8| {
            format!(
                "{}-{n}",
                if cfg!(target_os = "macos") {
                    "cmd"
                } else {
                    "ctrl"
                }
            )
        };
        let focused_in = |opened: &mut Opened, panel: gpui::FocusHandle| {
            opened
                .cx
                .update(|window, cx| panel.contains_focused(window, cx))
        };
        let (library, dock) = opened.workspace.read_with(&opened.cx, |w, cx| {
            let library = w.panel::<Library>(cx).expect("library");
            let dock = w.panel::<crate::agent::AgentDock>(cx).expect("agent");
            (library.focus_handle(cx), dock.focus_handle(cx))
        });
        use gpui::Focusable as _;
        let note = opened
            .editor
            .read_with(&opened.cx, |e, cx| e.focus_handle(cx));
        opened.cx.update(|window, cx| window.focus(&note, cx));

        opened.cx.simulate_keystrokes(&key(1));
        assert!(
            focused_in(&mut opened, library.clone()),
            "the first key opens the library"
        );
        opened.cx.update(|window, cx| window.focus(&note, cx));
        opened.cx.simulate_keystrokes(&key(2));
        assert!(
            focused_in(&mut opened, dock),
            "the second key opens the agent"
        );

        opened.cx.update(|window, cx| window.focus(&note, cx));
        assert!(
            !opened
                .cx
                .update(|_, cx| tessera_features::document_map::is_shown(cx))
        );
        assert!(
            opened
                .editor
                .read_with(&opened.cx, |e, _| e.minimap().is_none())
        );
        opened.cx.simulate_keystrokes(&key(3));
        opened.cx.run_until_parked();
        assert!(
            opened
                .editor
                .read_with(&opened.cx, |e, _| e.minimap().is_some()),
            "the map shows"
        );
        opened.cx.simulate_keystrokes(&key(3));
        opened.cx.run_until_parked();
        assert!(
            opened
                .editor
                .read_with(&opened.cx, |e, _| e.minimap().is_none()),
            "and hides"
        );
    }

    /// A link in a note reaches the system only as an `http` or `https` address: another
    /// scheme, or a path that opens nothing in the app, is never handed to the system's launcher.
    #[gpui::test]
    async fn only_web_links_reach_the_system(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "# Primeira\n").await;
        for link in [
            "vscode://file/etc/hosts",
            "mailto:alguem@example.com",
            "x-apple.systempreferences:com.apple.preference.security",
            "nada/por/aqui.app",
        ] {
            opened
                .workspace
                .update_in(&mut opened.cx, |workspace, window, cx| {
                    workspace.open_url_or_file(link, None, window, cx);
                });
            opened.cx.run_until_parked();
            assert_eq!(opened.cx.opened_url(), None, "{link} reached the system");
        }
        // The launcher gets the raw string, which the URL parser would have cleaned first.
        for link in [" http://x/nota.html", "ht\ttp://x/", "\u{1}https://x/"] {
            opened.cx.update(|_, cx| cx.open_url(link));
            assert_eq!(opened.cx.opened_url(), None, "{link:?} reached the system");
        }
        opened
            .workspace
            .update_in(&mut opened.cx, |workspace, window, cx| {
                workspace.open_url_or_file("https://example.com/", None, window, cx);
            });
        opened.cx.run_until_parked();
        assert_eq!(
            opened.cx.opened_url().as_deref(),
            Some("https://example.com/")
        );
    }

    /// The same from the note's own text: the link under the cursor, opened from the editor.
    #[gpui::test]
    async fn only_web_links_in_a_note_reach_the_system(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "# Primeira\n").await;
        let open_link = |opened: &mut Opened, text: &str| {
            opened
                .editor
                .update_in(&mut opened.cx, |editor, window, cx| {
                    editor.set_text(text, window, cx);
                    editor.move_to_beginning(&editor::actions::MoveToBeginning, window, cx);
                    editor.open_url(&editor::actions::OpenUrl, window, cx);
                });
            opened.cx.run_until_parked();
        };
        open_link(&mut opened, "vscode://file/etc/hosts");
        assert_eq!(
            opened.cx.opened_url(),
            None,
            "a vscode link reached the system"
        );
        open_link(&mut opened, "https://example.com/nota");
        assert_eq!(
            opened.cx.opened_url().as_deref(),
            Some("https://example.com/nota")
        );
    }

    /// A save lands in the data folder only at a path spelled down from it: a `..` back out to
    /// a vault folder that links into it is no way in.
    #[gpui::test]
    async fn a_data_folder_spelling_with_dots_is_refused(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault) = (root.join("data"), root.join("vault"));
        std::fs::create_dir_all(&data).expect("data");
        std::fs::create_dir_all(&vault).expect("vault");
        std::os::unix::fs::symlink(&data, vault.join("Dados")).expect("the folder link");
        let fs = NotesFs::new(::fs::RealFs::new(None, cx.executor()), [data.clone()]);
        fs.admit_vault(&vault).expect("the vault");
        assert!(fs.check_save_place(&data.join("nota.md")).is_ok());
        assert!(fs.check_save_place(&vault.join("nota.md")).is_ok());
        assert!(
            fs.check_save_place(&vault.join("Dados").join("nota.md"))
                .is_err()
        );
        let dotted = data.join("..").join("vault").join("Dados").join("nota.md");
        assert!(
            fs.check_save_place(&dotted).is_err(),
            "{}",
            dotted.display()
        );
    }

    /// A folder in the vault that links into the app's own data folder is no way into it: a
    /// save through it is refused and the data file keeps its text.
    #[gpui::test]
    async fn a_save_does_not_reach_the_data_folder_through_a_link(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "# Primeira\n").await;
        let vault = opened.note.parent().expect("the vault").to_path_buf();
        let data = vault.parent().expect("the scratch").join("data");
        let kept = data.join("anotacao.md");
        std::fs::write(&kept, "intacto\n").expect("a data file");
        std::os::unix::fs::symlink(&data, vault.join("Dados")).expect("the folder link");
        let opening = opened
            .workspace
            .update_in(&mut opened.cx, |workspace, window, cx| {
                workspace.open_abs_path(
                    vault.join("Dados").join("anotacao.md"),
                    OpenOptions::default(),
                    window,
                    cx,
                )
            });
        let item = opening.await.expect("the file opens");
        let editor = item.downcast::<Editor>().expect("an editor");
        editor.update_in(&mut opened.cx, |editor, window, cx| {
            editor.insert("mudado ", window, cx);
        });
        assert!(
            save(&mut opened).await.is_err(),
            "the save through the link is refused"
        );
        assert_eq!(std::fs::read_to_string(&kept).expect("read"), "intacto\n");
    }

    /// AE1 behind a folder that links outside the vault: the edits are not copied there (the
    /// copy would land outside the vault); they stay in the editor and the window says so.
    #[gpui::test]
    async fn a_conflict_copy_stays_in_the_vault(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "# Primeira\n").await;
        let vault = opened.note.parent().expect("the vault").to_path_buf();
        let outside = tempfile::tempdir().expect("an outside folder");
        let outside_path = outside.path().canonicalize().expect("real");
        let target = outside_path.join("alvo.md");
        std::fs::write(&target, "intacto\n").expect("the target");
        std::os::unix::fs::symlink(&outside_path, vault.join("Pasta")).expect("the folder link");
        let opening = opened
            .workspace
            .update_in(&mut opened.cx, |workspace, window, cx| {
                workspace.open_abs_path(
                    vault.join("Pasta").join("alvo.md"),
                    OpenOptions::default(),
                    window,
                    cx,
                )
            });
        let item = opening.await.expect("the note opens");
        let editor = item.downcast::<Editor>().expect("an editor");
        editor.update_in(&mut opened.cx, |editor, window, cx| {
            editor.insert("minha edição ", window, cx);
        });
        std::thread::sleep(std::time::Duration::from_millis(20));
        let other = outside_path.join("outro.tmp");
        std::fs::write(&other, "de fora\n").expect("other");
        std::fs::rename(&other, &target).expect("replace");
        let workspace = opened.workspace.clone();
        let told = wait_until(&mut opened.cx, |cx| {
            !workspace
                .read_with(cx, |workspace, _| workspace.notification_ids())
                .is_empty()
        });
        assert!(told, "the window says the edits could not be copied");
        let names: Vec<String> = std::fs::read_dir(&outside_path)
            .expect("list")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["alvo.md"], "nothing lands outside the vault");
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "de fora\n");
        let dirty = editor.read_with(&opened.cx, |editor, cx| {
            editor.buffer().read(cx).is_dirty(cx)
        });
        assert!(dirty, "the edits stay in the editor");
    }

    /// Runs the window until `done`, advancing the clock the worktree's scanner waits on.
    fn wait_until(
        cx: &mut gpui::VisualTestContext,
        mut done: impl FnMut(&mut gpui::VisualTestContext) -> bool,
    ) -> bool {
        for _ in 0..500 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(100));
            cx.run_until_parked();
            if done(cx) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    /// The library shows the Trash on request, and a click on a trashed note puts it back at the
    /// vault's top and opens it.
    #[gpui::test]
    async fn the_library_shows_the_trash_and_restores_a_note(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault) = (root.join("data"), root.join("vault"));
        std::fs::create_dir_all(&data).expect("data");
        std::fs::create_dir_all(vault.join("Trash")).expect("trash");
        std::fs::write(vault.join("Fica.md"), "fica\n").expect("note");
        std::fs::write(vault.join("Trash/Volta.md"), "volta\n").expect("trashed");
        std::fs::write(vault.join("Trash/.oculta.md"), "x").expect("hidden");
        let app_state = app_state(cx, &data);
        let opened = cx
            .update(|cx| open_vault(vault.clone(), Vec::new(), app_state, cx))
            .await
            .expect("the vault opens");
        let workspace = opened.workspace.clone();
        let mut cx = gpui::VisualTestContext::from_window(opened.window.into(), cx);
        let library = workspace
            .read_with(&cx, |w, cx| w.panel::<Library>(cx))
            .expect("the library is docked");
        let titles = |cx: &mut gpui::VisualTestContext| {
            library.read_with(cx, |library, _| {
                library
                    .titles()
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
        };
        assert!(wait_until(&mut cx, |cx| library
            .read_with(cx, |library, _| library.is_loaded())));
        assert_eq!(
            titles(&mut cx),
            ["Fica"],
            "trashed notes stay out of the list"
        );

        library.update(&mut cx, |library, cx| library.toggle_trash(cx));
        assert!(library.read_with(&cx, |library, _| library.is_showing_trash()));
        assert_eq!(titles(&mut cx), ["Volta"], "only notes, never hidden files");

        library.update_in(&mut cx, |library, window, cx| {
            library.open_row(0, window, cx)
        });
        let back = vault.join("Volta.md");
        assert!(wait_until(&mut cx, |cx| back.exists()
            && workspace.read_with(cx, |w, cx| w
                .active_item_as::<Editor>(cx)
                .is_some_and(
                    |editor| editor.read(cx).text(cx) == "volta\n"
                ))));
        assert!(!vault.join("Trash/Volta.md").exists());
        assert!(!library.read_with(&cx, |library, _| library.is_showing_trash()));
        assert!(wait_until(&mut cx, |cx| titles(cx).contains(&"Volta".to_owned())));

        library.update(&mut cx, |library, cx| library.toggle_trash(cx));
        assert!(titles(&mut cx).is_empty(), "the Trash is empty now");
    }

    /// The library lists the vault's notes, the most recently changed first; the search ignores
    /// case and accents; a click opens the note; a note another program adds shows up.
    #[gpui::test]
    async fn the_library_lists_searches_and_opens_notes(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault) = (root.join("data"), root.join("vault"));
        std::fs::create_dir_all(&data).expect("data");
        std::fs::create_dir_all(vault.join("Receitas")).expect("vault");
        for (path, text) in [
            ("Primeira.md", "# Primeira\n\nolá\n"),
            ("Receitas/Bolo.md", "farinha\n"),
            ("Ideias.md", "Café com leite\n"),
        ] {
            std::fs::write(vault.join(path), text).expect("note");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let app_state = app_state(cx, &data);
        let opened = cx
            .update(|cx| open_vault(vault.clone(), Vec::new(), app_state, cx))
            .await
            .expect("the vault opens");
        let workspace = opened.workspace.clone();
        let mut cx = gpui::VisualTestContext::from_window(opened.window.into(), cx);
        let library = workspace
            .read_with(&cx, |w, cx| w.panel::<Library>(cx))
            .expect("the library is docked");
        let titles = |cx: &mut gpui::VisualTestContext| {
            library.read_with(cx, |library, _| {
                library
                    .titles()
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
        };
        assert!(wait_until(&mut cx, |cx| library
            .read_with(cx, |library, _| library.is_loaded())));
        assert_eq!(titles(&mut cx), ["Ideias", "Bolo", "Primeira"]);

        library.update_in(&mut cx, |library, window, cx| {
            library.set_query("CAFE", window, cx);
        });
        cx.run_until_parked();
        assert_eq!(titles(&mut cx), ["Ideias"]);

        library.update_in(&mut cx, |library, window, cx| {
            library.open_row(0, window, cx)
        });
        assert!(wait_until(&mut cx, |cx| workspace.read_with(
            cx,
            |w, cx| {
                w.active_item_as::<Editor>(cx)
                    .is_some_and(|editor| editor.read(cx).text(cx) == "Café com leite\n")
            }
        )));

        library.update_in(&mut cx, |library, window, cx| {
            library.set_query("", window, cx)
        });
        std::fs::write(vault.join("Nova.md"), "de fora\n").expect("outside note");
        assert!(wait_until(&mut cx, |cx| titles(cx)
            .first()
            .map(String::as_str)
            == Some("Nova")));
        assert_eq!(titles(&mut cx).len(), 4);
    }

    /// The library's operations, each undone: a note made from the search, a dirty open note
    /// moved to the Trash with its edits (its tab closes), a rename from the title field, a
    /// refused name, and a pin.
    #[gpui::test]
    async fn the_library_creates_renames_pins_and_trashes_with_undo(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault) = (root.join("data"), root.join("vault"));
        std::fs::create_dir_all(&data).expect("data");
        std::fs::create_dir_all(&vault).expect("vault");
        std::fs::write(vault.join("Ideias.md"), "texto\n").expect("note");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(vault.join("Antiga.md"), "antiga\n").expect("note");
        let app_state = app_state(cx, &data);
        let opened = cx
            .update(|cx| open_vault(vault.clone(), Vec::new(), app_state, cx))
            .await
            .expect("the vault opens");
        let workspace = opened.workspace.clone();
        let mut cx = gpui::VisualTestContext::from_window(opened.window.into(), cx);
        let library = workspace
            .read_with(&cx, |w, cx| w.panel::<Library>(cx))
            .expect("the library is docked");
        let titles = |cx: &mut gpui::VisualTestContext| {
            library.read_with(cx, |library, _| {
                library
                    .titles()
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
        };
        let active = |cx: &mut gpui::VisualTestContext| {
            workspace.read_with(cx, |w, cx| {
                let editor = w.active_item_as::<Editor>(cx)?;
                let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
                Some((path, editor.read(cx).text(cx)))
            })
        };
        let open_on = |cx: &mut gpui::VisualTestContext, path: &Path| {
            workspace.read_with(cx, |w, cx| {
                w.panes()
                    .iter()
                    .flat_map(|pane| pane.read(cx).items_of_type::<Editor>().collect::<Vec<_>>())
                    .filter(|editor| {
                        editor
                            .read(cx)
                            .buffer()
                            .read(cx)
                            .as_singleton()
                            .and_then(|buffer| buffer.read(cx).file().cloned())
                            .and_then(|file| file.as_local().map(|file| file.abs_path(cx)))
                            .is_some_and(|open| open.starts_with(path))
                    })
                    .count()
            })
        };
        let select = |cx: &mut gpui::VisualTestContext, title: &str| {
            let ix = titles(cx).iter().position(|t| t == title).expect("listed");
            library.update_in(cx, |library, window, cx| library.open_row(ix, window, cx));
        };
        assert!(wait_until(&mut cx, |cx| library
            .read_with(cx, |library, _| library.is_loaded())));

        // A note named after the search, opened at once.
        library.update_in(&mut cx, |library, window, cx| {
            library.set_query("Compras", window, cx);
            library.create_note(window, cx);
        });
        let compras = vault.join("Compras.md");
        assert!(wait_until(&mut cx, |cx| active(cx)
            .is_some_and(|(path, _)| path == compras)));
        assert!(wait_until(&mut cx, |cx| titles(cx).contains(&"Compras".to_owned())));

        // A dirty open note goes to the Trash with its edits, and its tab closes.
        let ideias = vault.join("Ideias.md");
        select(&mut cx, "Ideias");
        assert!(wait_until(&mut cx, |cx| {
            active(cx).is_some_and(|(path, text)| path == ideias && text == "texto\n")
        }));
        workspace.update_in(&mut cx, |w, window, cx| {
            let editor = w.active_item_as::<Editor>(cx).expect("editor");
            editor.update(cx, |editor, cx| editor.insert("minha ", window, cx));
        });
        library.update_in(&mut cx, |library, window, cx| {
            library.trash_selected(window, cx)
        });
        let trash = vault.join("Trash");
        assert!(wait_until(&mut cx, |cx| !ideias.exists()
            && open_on(cx, &ideias) == 0
            && open_on(cx, &trash) == 0
            && !titles(cx).contains(&"Ideias".to_owned())));
        let in_trash: Vec<String> = std::fs::read_dir(vault.join("Trash"))
            .expect("the Trash folder")
            .map(|entry| std::fs::read_to_string(entry.expect("entry").path()).expect("trashed"))
            .collect();
        assert_eq!(in_trash, ["minha texto\n"]);

        // Undo puts it back, edits and all, and reopens it.
        library.update_in(&mut cx, |library, window, cx| library.undo_last(window, cx));
        assert!(wait_until(&mut cx, |cx| active(cx).is_some_and(
            |(path, text)| path == ideias && text == "minha texto\n"
        )));
        assert!(wait_until(&mut cx, |cx| titles(cx).contains(&"Ideias".to_owned())));

        // A name that starts with a dot is refused; the note stays.
        library.update_in(&mut cx, |library, window, cx| {
            library.start_rename(window, cx)
        });
        cx.simulate_input(".oculta");
        cx.dispatch_action(menu::Confirm);
        cx.run_until_parked();
        assert!(ideias.exists());
        assert!(!vault.join(".oculta.md").exists());

        // Renamed from the title field; the open tab follows; undo renames it back.
        library.update_in(&mut cx, |library, window, cx| {
            library.start_rename(window, cx)
        });
        cx.simulate_input("Planos");
        cx.dispatch_action(menu::Confirm);
        let planos = vault.join("Planos.md");
        assert!(wait_until(&mut cx, |cx| planos.exists()
            && !ideias.exists()
            && active(cx).is_some_and(|(path, _)| path == planos)
            && open_on(cx, &ideias) == 0));
        assert_eq!(
            std::fs::read_to_string(&planos).expect("renamed"),
            "minha texto\n"
        );
        library.update_in(&mut cx, |library, window, cx| library.undo_last(window, cx));
        assert!(wait_until(&mut cx, |cx| ideias.exists()
            && !planos.exists()
            && active(cx).is_some_and(|(path, _)| path == ideias)));

        // A pin lifts the oldest note to the top and is kept on disk; undo drops it.
        select(&mut cx, "Antiga");
        library.update(&mut cx, |library, cx| library.toggle_pin(cx));
        assert!(wait_until(&mut cx, |cx| titles(cx)
            .first()
            .map(String::as_str)
            == Some("Antiga")));
        assert!(wait_until(&mut cx, |_| PathList::pins(&vault).contains("Antiga.md")));
        library.update_in(&mut cx, |library, window, cx| library.undo_last(window, cx));
        assert!(wait_until(&mut cx, |cx| titles(cx)
            .first()
            .map(String::as_str)
            != Some("Antiga")));
        assert!(wait_until(&mut cx, |_| !PathList::pins(&vault).contains("Antiga.md")));

        // A note kept from agents carries its lock through a rename, on disk too; undo frees it.
        select(&mut cx, "Antiga");
        library.update(&mut cx, |library, cx| library.toggle_excluded(cx));
        assert!(wait_until(&mut cx, |_| PathList::agent_exclude(&vault)
            .contains("Antiga.md")));
        library.update_in(&mut cx, |library, window, cx| {
            library.start_rename(window, cx)
        });
        cx.simulate_input("Velha");
        cx.dispatch_action(menu::Confirm);
        assert!(wait_until(&mut cx, |cx| {
            let excluded = PathList::agent_exclude(&vault);
            excluded.contains("Velha.md")
                && !excluded.contains("Antiga.md")
                && library.read_with(cx, |library, _| {
                    library.is_excluded("Velha.md") && !library.is_pinned("Velha.md")
                })
        }));
        library.update_in(&mut cx, |library, window, cx| library.undo_last(window, cx));
        assert!(wait_until(&mut cx, |_| vault.join("Antiga.md").exists()
            && PathList::agent_exclude(&vault).contains("Antiga.md")));
        library.update_in(&mut cx, |library, window, cx| library.undo_last(window, cx));
        assert!(wait_until(&mut cx, |cx| !PathList::agent_exclude(&vault)
            .contains("Antiga.md")
            && !library.read_with(cx, |library, _| library
                .is_excluded("Antiga.md"))));

        // An exclusion that cannot be saved is not shown: agents would not honor it.
        let meta = vault.join(".agentnotes");
        let aside = vault.join(".agentnotes-aside");
        std::fs::rename(&meta, &aside).expect("move the meta folder aside");
        std::fs::write(&meta, "not a folder").expect("block the meta folder");
        select(&mut cx, "Antiga");
        library.update(&mut cx, |library, cx| library.toggle_excluded(cx));
        cx.run_until_parked();
        assert!(!library.read_with(&cx, |library, _| library.is_excluded("Antiga.md")));
        std::fs::remove_file(&meta).expect("unblock");
        std::fs::rename(&aside, &meta).expect("restore the meta folder");
        assert!(!PathList::agent_exclude(&vault).contains("Antiga.md"));

        // Undoing the first operation sends the new note to the Trash, never away.
        library.update_in(&mut cx, |library, window, cx| library.undo_last(window, cx));
        assert!(wait_until(&mut cx, |cx| !compras.exists()
            && open_on(cx, &compras) == 0
            && open_on(cx, &trash) == 0
            && !titles(cx).contains(&"Compras".to_owned())));
        assert_eq!(
            std::fs::read_dir(vault.join("Trash"))
                .expect("Trash")
                .count(),
            1
        );
    }

    /// A note opens as Markdown, and its preview opens beside it, bound to its editor.
    #[gpui::test]
    async fn a_note_previews_beside_its_editor(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "# Título\n\n- item\n").await;
        let editor = opened.editor.clone();
        assert!(wait_until(&mut opened.cx, |cx| cx.read(|cx| {
            markdown_preview::markdown_preview_view::MarkdownPreviewView::is_markdown_file(
                &editor, cx,
            )
        })));
        opened
            .cx
            .dispatch_action(markdown_preview::OpenPreviewToTheSide);
        let workspace = opened.workspace.clone();
        assert!(wait_until(&mut opened.cx, |cx| {
            workspace.read_with(cx, |w, cx| {
            w.panes().len() == 2
                && w.panes().iter().any(|pane| {
                    pane.read(cx)
                        .items_of_type::<markdown_preview::markdown_preview_view::MarkdownPreviewView>()
                        .any(|preview| {
                            workspace::Item::tab_content_text(preview.read(cx), 0, cx)
                                == "Preview Primeira.md"
                        })
                })
        })
        }));
    }

    /// Saves the active note as `abs_path`, as Zed's Save As does once the path is picked.
    async fn save_as(opened: &mut Opened, abs_path: &Path) -> anyhow::Result<()> {
        let project = opened
            .workspace
            .read_with(&opened.cx, |workspace, _| workspace.project().clone());
        let (worktree, path) = project
            .update(&mut opened.cx, |project, cx| {
                project.find_or_create_worktree(abs_path, true, cx)
            })
            .await?;
        let worktree_id = worktree.read_with(&opened.cx, |worktree, _| worktree.id());
        let buffer = opened.editor.read_with(&opened.cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().expect("one buffer")
        });
        let saving = project.update(&mut opened.cx, |project, cx| {
            project.save_buffer_as(buffer, project::ProjectPath { worktree_id, path }, cx)
        });
        let result = saving.await;
        opened.cx.run_until_parked();
        result
    }

    /// A save lands only in the vault the window opened, however the path is spelled: a `..`
    /// that climbs out and back in, through a folder that links outside, is refused, and so is
    /// Save As outside the vault. Save As to a new note inside the vault works.
    #[gpui::test]
    async fn a_save_stays_in_the_vault(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "# Primeira\n").await;
        let vault = opened.note.parent().expect("the vault").to_path_buf();
        let outside = tempfile::tempdir().expect("an outside folder");
        let target = outside.path().join("alvo.md");
        std::fs::write(&target, "intacto\n").expect("the target");
        std::os::unix::fs::symlink(outside.path(), vault.join("Pasta")).expect("the folder link");
        let name = vault.file_name().expect("a name");
        let spelled = vault.join("..").join(name).join("Pasta").join("alvo.md");
        let opening = opened
            .workspace
            .update_in(&mut opened.cx, |workspace, window, cx| {
                workspace.open_abs_path(spelled, OpenOptions::default(), window, cx)
            });
        let item = opening.await.expect("the note opens");
        let editor = item.downcast::<Editor>().expect("an editor");
        editor.update_in(&mut opened.cx, |editor, window, cx| {
            editor.move_to_end(&Default::default(), window, cx);
            editor.insert("mudado\n", window, cx);
        });
        assert!(
            save(&mut opened).await.is_err(),
            "the climbing save is refused"
        );
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "intacto\n");

        let elsewhere = outside.path().join("copia.md");
        let refused = save_as(&mut opened, &elsewhere).await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.to_string().contains("fora do cofre")),
            "{refused:?}"
        );
        assert!(!elsewhere.exists());

        let inside = vault.join("Copia.md");
        save_as(&mut opened, &inside)
            .await
            .expect("Save As in the vault");
        assert_eq!(
            std::fs::read_to_string(&inside).expect("read"),
            "# Primeira\n"
        );
    }

    /// A note that is a link, opened from a link in another note, is never saved through: the
    /// file it names, outside the vault, keeps its text.
    #[gpui::test]
    async fn a_note_that_is_a_link_is_not_saved_through(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "# Primeira\n").await;
        let outside = tempfile::tempdir().expect("an outside folder");
        let target = outside.path().join("alvo.md");
        std::fs::write(&target, "intacto\n").expect("the target");
        let link = opened.note.with_file_name("Ligada.md");
        std::os::unix::fs::symlink(&target, &link).expect("the link");
        let opening = opened
            .workspace
            .update_in(&mut opened.cx, |workspace, window, cx| {
                workspace.open_abs_path(link.clone(), OpenOptions::default(), window, cx)
            });
        let item = opening.await.expect("the linked note opens");
        let editor = item.downcast::<Editor>().expect("an editor");
        editor.update_in(&mut opened.cx, |editor, window, cx| {
            editor.move_to_end(&Default::default(), window, cx);
            editor.insert("mudado\n", window, cx);
        });
        assert!(save(&mut opened).await.is_err(), "the save is refused");
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "intacto\n");
        assert!(link.symlink_metadata().expect("lstat").is_symlink());

        // A link at a folder inside the vault is refused the same way.
        let folder = opened.note.with_file_name("Pasta");
        std::os::unix::fs::symlink(outside.path(), &folder).expect("the folder link");
        let opening = opened
            .workspace
            .update_in(&mut opened.cx, |workspace, window, cx| {
                workspace.open_abs_path(folder.join("alvo.md"), OpenOptions::default(), window, cx)
            });
        let item = opening
            .await
            .expect("the note behind the folder link opens");
        let editor = item.downcast::<Editor>().expect("an editor");
        editor.update_in(&mut opened.cx, |editor, window, cx| {
            editor.move_to_end(&Default::default(), window, cx);
            editor.insert("mudado\n", window, cx);
        });
        assert!(
            save(&mut opened).await.is_err(),
            "the save through the folder is refused"
        );
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "intacto\n");

        // The vault's own note still saves: the check refuses links, not notes.
        opened
            .editor
            .update_in(&mut opened.cx, |editor, window, cx| {
                editor.insert("ok\n", window, cx);
            });
        let editor = opened.editor.clone();
        opened
            .workspace
            .update_in(&mut opened.cx, |workspace, window, cx| {
                workspace.activate_item(&editor, true, true, window, cx)
            });
        save(&mut opened).await.expect("the vault's note saves");
        assert!(
            std::fs::read_to_string(&opened.note)
                .expect("read")
                .contains("ok")
        );
    }

    /// Opening a vault asks nothing: no trust prompt, since nothing in a vault is run.
    #[gpui::test]
    async fn opening_a_vault_asks_nothing(cx: &mut TestAppContext) {
        let opened = open_one_note(cx, "# Primeira\n").await;
        let cx = opened.cx;
        cx.run_until_parked();
        let asked = opened.workspace.read_with(&cx, |workspace, cx| {
            workspace
                .active_modal::<workspace::security_modal::SecurityModal>(cx)
                .is_some()
        });
        assert!(!asked, "a trust prompt was shown on open");
    }

    /// A vault can come from anyone: its own `.zed/` and `.vscode/` (settings that name a
    /// formatter or a language server, tasks, launch files), at any depth, are never scanned, so
    /// none of it reaches Zed.
    #[gpui::test]
    async fn a_vaults_own_zed_settings_are_never_read(cx: &mut TestAppContext) {
        let opened = open_note_with(
            cx,
            "# Primeira\n",
            &[
                (
                    ".zed/settings.json",
                    r#"{ "format_on_save": "on", "tab_size": 7 }"#,
                ),
                (".zed/tasks.json", "[]"),
                ("Pasta/.zed/settings.json", "{}"),
                (
                    ".vscode/tasks.json",
                    r#"{ "version": "2.0.0", "tasks": [] }"#,
                ),
                ("Pasta/.vscode/launch.json", "{}"),
                ("Pasta/Segunda.md", "# Segunda\n"),
            ],
        )
        .await;
        let cx = opened.cx;
        let worktree = opened
            .workspace
            .read_with(&cx, |w, cx| w.project().read(cx).worktrees(cx).next())
            .expect("the vault's worktree");
        let scanned = worktree.read_with(&cx, |worktree, _| {
            worktree
                .as_local()
                .expect("a local worktree")
                .scan_complete()
        });
        scanned.await;
        cx.run_until_parked();
        let paths: Vec<String> = worktree.read_with(&cx, |worktree, _| {
            worktree
                .entries(true, 0)
                .map(|entry| entry.path.as_unix_str().to_owned())
                .collect()
        });
        assert!(
            paths.iter().any(|path| path == "Pasta/Segunda.md"),
            "{paths:?}"
        );
        assert!(
            !paths
                .iter()
                .any(|path| path.contains(".zed") || path.contains(".vscode")),
            "{paths:?}"
        );
    }

    /// R14 in the window, on the synthetic 2,300-note vault: the note list is up within 1.5 s
    /// of a cold open, and a search on the warm index takes under 100 ms. The budgets bind a
    /// release build (`cargo test --release -p agentnotes perf_`); a debug build reports only.
    #[gpui::test]
    async fn perf_a_cold_vault_lists_and_searches_within_budget(cx: &mut TestAppContext) {
        use notes_core::fixtures::{SYNTHETIC_NOTES, write_synthetic_vault};
        use std::time::{Duration, Instant};
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault) = (root.join("data"), root.join("vault"));
        std::fs::create_dir_all(&data).expect("data");
        write_synthetic_vault(&vault, SYNTHETIC_NOTES).expect("the fixture is written");
        let app_state = app_state(cx, &data);

        let started = Instant::now();
        let opened = cx
            .update(|cx| open_vault(vault.clone(), Vec::new(), app_state, cx))
            .await
            .expect("the vault opens");
        let workspace = opened.workspace.clone();
        let mut cx = gpui::VisualTestContext::from_window(opened.window.into(), cx);
        let library = workspace
            .read_with(&cx, |w, cx| w.panel::<Library>(cx))
            .expect("the library is docked");
        assert!(wait_until(&mut cx, |cx| library
            .read_with(cx, |library, _| library.titles().len()
                == SYNTHETIC_NOTES)));
        let listed = started.elapsed();

        let mut slowest = Duration::ZERO;
        for query in ["acao", "coracao onibus", "nota 1234", "zzz nada", ""] {
            let started = Instant::now();
            // The rows follow the search editor's edit event, delivered once this update ends.
            library.update_in(&mut cx, |library, window, cx| {
                library.set_query(query, window, cx)
            });
            let found = library.read_with(&cx, |library, _| library.titles().len());
            slowest = slowest.max(started.elapsed());
            assert_eq!(found > 0, query != "zzz nada", "{query}");
        }
        eprintln!("R14: note list in {listed:?}, slowest warm search {slowest:?}");
        if !cfg!(debug_assertions) {
            assert!(
                listed < Duration::from_millis(1500),
                "note list in {listed:?}"
            );
            assert!(
                slowest < Duration::from_millis(100),
                "search in {slowest:?}"
            );
        }
    }

    /// Typing saves by itself about a second later, through `safe_save` (R2).
    #[gpui::test]
    async fn typing_autosaves_the_note(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "olá\n").await;
        opened
            .editor
            .update_in(&mut opened.cx, |editor, window, cx| {
                editor.insert("mundo ", window, cx);
            });
        opened.cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(&opened.note).expect("note"),
            "olá\n"
        );
        let note = opened.note.clone();
        assert!(wait_until(&mut opened.cx, |_| std::fs::read_to_string(
            &note
        )
        .is_ok_and(|text| text == "mundo olá\n")));
    }

    /// A tool that rewrites the note in place keeps its identity; the bound revision still
    /// catches it, and the save is refused.
    #[gpui::test]
    async fn a_note_rewritten_in_place_is_not_overwritten(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "original\n").await;
        // A later modification time than the read's, as any real edit would have.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&opened.note, "de fora\n").expect("rewrite in place");
        opened
            .editor
            .update_in(&mut opened.cx, |editor, window, cx| {
                editor.insert("minha ", window, cx);
            });
        let saved = save(&mut opened).await;
        assert!(saved.is_err(), "the save is refused");
        assert_eq!(
            std::fs::read_to_string(&opened.note).expect("note"),
            "de fora\n"
        );
    }

    /// A vault that holds the data folder, or sits inside it, would let Zed change notes
    /// without `safe_save`: it is refused before any window opens.
    #[gpui::test]
    async fn a_vault_overlapping_the_data_folder_is_refused(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let data = root.join("data");
        std::fs::create_dir_all(data.join("inner")).expect("data");
        let app_state = app_state(cx, &data);
        for vault in [root.clone(), data.clone(), data.join("inner")] {
            let opening =
                cx.update(|cx| open_vault(vault.clone(), Vec::new(), app_state.clone(), cx));
            let error = opening.await.err().expect("the vault is refused");
            assert!(error.to_string().contains("pasta de dados"), "{error:#}");
        }
        assert!(cx.windows().is_empty(), "no window opened");
    }

    #[gpui::test]
    async fn a_vault_opens_with_its_library_and_saves_a_note(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "# Primeira\n\nolá\n").await;
        let vault = opened.note.parent().expect("vault").to_path_buf();
        let library = opened
            .workspace
            .read_with(&opened.cx, |w, cx| w.panel::<Library>(cx))
            .expect("the library is docked");
        library.read_with(&opened.cx, |library, _| {
            assert_eq!(library.vault(), Some(vault.as_path()));
        });
        let open_left = opened
            .workspace
            .read_with(&opened.cx, |w, cx| w.left_dock().read(cx).is_open());
        assert!(open_left, "the library starts open");

        opened
            .editor
            .update_in(&mut opened.cx, |editor, window, cx| {
                editor.move_to_end(&Default::default(), window, cx);
                editor.insert("ação ✓\n", window, cx);
            });
        save(&mut opened).await.expect("the save succeeds");
        assert_eq!(
            std::fs::read_to_string(&opened.note).expect("read back"),
            "# Primeira\n\nolá\nação ✓\n"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&vault)
            .expect("list")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(leftovers, ["Primeira.md"], "no staging folder is left");

        // U18: the save left one version, holding the saved bytes, in the data folder.
        let data = vault.parent().expect("scratch").join("data");
        let versions =
            notes_core::Versions::new(data.join(crate::fs::VERSIONS), notes_core::DEFAULT_CAP);
        let kept = versions
            .list(&opened.note.to_string_lossy())
            .expect("versions");
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(
            versions.read(&kept[0]).expect("the version reads"),
            "# Primeira\n\nolá\nação ✓\n".as_bytes()
        );
    }

    /// The save binds to the file the open read: a note another program replaced since is
    /// refused, and the replacement survives.
    #[gpui::test]
    async fn a_note_replaced_on_disk_is_not_overwritten(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "original\n").await;
        let other = opened.note.with_file_name("outro.tmp");
        std::fs::write(&other, "de outro programa\n").expect("other");
        std::fs::rename(&other, &opened.note).expect("replace");
        opened
            .editor
            .update_in(&mut opened.cx, |editor, window, cx| {
                editor.insert("x", window, cx);
            });
        // Zed may first ask whether to overwrite; any outcome but a write over the file is fine.
        let _ = save(&mut opened).await;
        assert_eq!(
            std::fs::read_to_string(&opened.note).expect("read back"),
            "de outro programa\n"
        );
    }

    /// U18: Ajustes modal updates theme and font size, persists `ajustes.json` and updates Zed.
    #[gpui::test]
    async fn ajustes_modal_persists_and_applies(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "# Nota\n").await;
        let data = opened
            .note
            .parent()
            .expect("vault")
            .parent()
            .expect("root")
            .join("data");
        opened.cx.update(|window, cx| {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            opened.workspace.update(cx, |ws, cx| {
                crate::ajustes::AjustesView::toggle(ws, data.clone(), window, cx);
            });
        });
        let modal = opened
            .workspace
            .read_with(&opened.cx, |ws, cx| {
                ws.active_modal::<crate::ajustes::AjustesView>(cx)
            })
            .expect("ajustes modal open");
        modal.update(&mut opened.cx, |view, cx| {
            view.cycle_theme(cx);
            view.bump_size(2.0, cx);
        });
        let saved = crate::ajustes::Ajustes::load(&data).expect("saved");
        assert_eq!(saved.tema, crate::ajustes::Tema::Claro);
        assert_eq!(saved.tamanho, 17.0);
    }

    /// U18: Versions modal lists saved snapshots and restores one atomically.
    #[gpui::test]
    async fn versions_modal_lists_and_restores_saved_note(cx: &mut TestAppContext) {
        let mut opened = open_one_note(cx, "versão um\n").await;
        opened
            .editor
            .update_in(&mut opened.cx, |editor, window, cx| {
                editor.set_text("versão dois\n", window, cx);
            });
        save(&mut opened).await.expect("save v2");

        // Write a newer text directly via editor + save? Within 5 min interval no second version
        // is recorded, so edit the buffer to v3 and restore v2 from the modal.
        opened
            .editor
            .update_in(&mut opened.cx, |editor, window, cx| {
                editor.set_text("versão tres\n", window, cx);
            });
        save(&mut opened).await.expect("save v3");
        assert_eq!(
            std::fs::read_to_string(&opened.note).expect("disk"),
            "versão tres\n"
        );

        opened.cx.update(|window, cx| {
            opened.workspace.update(cx, |ws, cx| {
                crate::versions::VersionsView::open_for_active(ws, window, cx);
            });
        });
        let modal = opened
            .workspace
            .read_with(&opened.cx, |ws, cx| {
                ws.active_modal::<crate::versions::VersionsView>(cx)
            })
            .expect("versions modal open");
        assert!(wait_until(&mut opened.cx, |cx| {
            modal.read_with(cx, |v, _| v.entries().is_some_and(|e| e.len() == 1))
        }));
        let version = modal.read_with(&opened.cx, |v, _| v.entries().expect("entries")[0].clone());
        modal.update_in(&mut opened.cx, |v, window, cx| {
            v.restore(version, window, cx);
        });
        let note = opened.note.clone();
        assert!(wait_until(&mut opened.cx, |_| {
            std::fs::read_to_string(&note).ok().as_deref() == Some("versão dois\n")
        }));
    }

    /// A restored version reaches the open editor as a reload would: the note's BOM stays the
    /// file's, never a character of the text, so the next save writes one BOM, not two.
    #[gpui::test]
    async fn restoring_a_version_of_a_bom_note_keeps_one_bom(cx: &mut TestAppContext) {
        const BOM: &str = "\u{FEFF}";
        let mut opened = open_one_note(cx, &format!("{BOM}versão um\n")).await;
        for text in ["versão dois\n", "versão tres\n"] {
            opened
                .editor
                .update_in(&mut opened.cx, |editor, window, cx| {
                    editor.set_text(text, window, cx);
                });
            save(&mut opened).await.expect("save");
        }
        assert_eq!(
            std::fs::read_to_string(&opened.note).expect("disk"),
            format!("{BOM}versão tres\n")
        );

        opened.cx.update(|window, cx| {
            opened.workspace.update(cx, |ws, cx| {
                crate::versions::VersionsView::open_for_active(ws, window, cx);
            });
        });
        let modal = opened
            .workspace
            .read_with(&opened.cx, |ws, cx| {
                ws.active_modal::<crate::versions::VersionsView>(cx)
            })
            .expect("versions modal open");
        assert!(wait_until(&mut opened.cx, |cx| {
            modal.read_with(cx, |v, _| v.entries().is_some_and(|e| e.len() == 1))
        }));
        let version = modal.read_with(&opened.cx, |v, _| v.entries().expect("entries")[0].clone());
        modal.update_in(&mut opened.cx, |v, window, cx| {
            v.restore(version, window, cx);
        });
        let editor = opened.editor.clone();
        assert!(
            wait_until(&mut opened.cx, |cx| {
                editor.read_with(cx, |e, cx| e.text(cx)) == "versão dois\n"
            }),
            "the editor shows the restored text, its BOM not part of it: {:?}",
            editor.read_with(&opened.cx, |e, cx| e.text(cx))
        );
        assert_eq!(
            std::fs::read_to_string(&opened.note).expect("disk"),
            format!("{BOM}versão dois\n")
        );

        let buffer = opened.editor.read_with(&opened.cx, |e, cx| {
            e.buffer().read(cx).as_singleton().expect("one buffer")
        });
        // The worktree scanner runs on the test clock: edit only once the buffer has adopted the
        // restored file's mtime, or the save rightly sees a conflict and asks.
        let restored = std::fs::metadata(&opened.note)
            .and_then(|meta| meta.modified())
            .expect("mtime");
        assert!(
            wait_until(&mut opened.cx, |cx| {
                buffer.read_with(cx, |b, _| {
                    b.saved_mtime().map(|mtime| mtime.timestamp_for_user()) == Some(restored)
                })
            }),
            "the buffer adopts the restored file"
        );
        buffer.update(&mut opened.cx, |b, cx| {
            let end = b.len();
            b.edit([(end..end, "fim\n")], None, cx);
        });
        assert!(
            !buffer.read_with(&opened.cx, |b, _| b.has_conflict()),
            "a conflict would leave the save waiting on a prompt"
        );
        save(&mut opened).await.expect("save after restore");
        assert_eq!(
            std::fs::read_to_string(&opened.note).expect("disk"),
            format!("{BOM}versão dois\nfim\n"),
            "one BOM after the next save"
        );
    }

    /// U18: `agentnotes://` routes open, create and search inside the active vault.
    #[gpui::test]
    async fn routes_abrir_nova_and_buscar_act_on_the_vault(cx: &mut TestAppContext) {
        let mut opened = open_note_with(cx, "# Primeira\n", &[("Segunda.md", "# Segunda\n")]).await;
        let vault = opened.note.parent().expect("vault").to_path_buf();

        opened.cx.update(|window, cx| {
            opened.workspace.update(cx, |ws, cx| {
                crate::routes::open_link("agentnotes://buscar?q=Segunda", ws, window, cx);
            });
        });
        let library = opened
            .workspace
            .read_with(&opened.cx, |ws, cx| ws.panel::<Library>(cx))
            .expect("library");
        assert!(wait_until(&mut opened.cx, |cx| {
            library.read_with(cx, |lib, _| lib.titles() == ["Segunda"])
        }));

        opened.cx.update(|window, cx| {
            opened.workspace.update(cx, |ws, cx| {
                crate::routes::open_link(
                    "agentnotes://nova?titulo=ViaLink&texto=conteudo%20do%20link",
                    ws,
                    window,
                    cx,
                );
            });
        });
        let created = vault.join("ViaLink.md");
        // The link asks first: nothing is written until the user confirms.
        assert!(!created.exists(), "a link created a note without asking");
        let modal = opened
            .workspace
            .read_with(&opened.cx, |ws, cx| {
                ws.active_modal::<crate::routes::NovaView>(cx)
            })
            .expect("the link opened its confirmation");
        // A second link does not replace the pending confirmation, so the title cannot change
        // between reading it and clicking.
        let modal_id = modal.entity_id();
        opened.cx.update(|window, cx| {
            opened.workspace.update(cx, |ws, cx| {
                crate::routes::open_link(
                    "agentnotes://nova?titulo=Intruso&texto=nada",
                    ws,
                    window,
                    cx,
                );
            });
        });
        let pending = opened
            .workspace
            .read_with(&opened.cx, |ws, cx| {
                ws.active_modal::<crate::routes::NovaView>(cx)
            })
            .expect("the first confirmation is still open");
        assert_eq!(
            pending.entity_id(),
            modal_id,
            "a second link replaced the pending confirmation"
        );
        opened
            .cx
            .update(|window, cx| pending.update(cx, |view, cx| view.create(window, cx)));
        assert!(!vault.join("Intruso.md").exists());
        assert!(wait_until(&mut opened.cx, |_| created.exists()));
        assert_eq!(
            std::fs::read_to_string(&created).expect("created"),
            "conteudo do link"
        );

        opened.cx.update(|window, cx| {
            opened.workspace.update(cx, |ws, cx| {
                crate::routes::open_link("agentnotes://abrir?nota=Segunda.md", ws, window, cx);
            });
        });
        let segunda = vault.join("Segunda.md");
        assert!(wait_until(&mut opened.cx, |cx| {
            opened.workspace.read_with(cx, |ws, cx| {
                ws.active_item_as::<Editor>(cx)
                    .and_then(|e| e.read(cx).buffer().read(cx).as_singleton())
                    .and_then(|b| b.read(cx).file().and_then(|f| f.as_local()))
                    .is_some_and(|f| f.abs_path(cx) == segunda)
            })
        }));
    }

    /// Dispatching `NovaNota` through the workspace (as `⌘N` / `Ctrl+N` does) creates and opens a
    /// note without re-entering `Workspace::update`.
    #[gpui::test]
    async fn nova_nota_action_creates_and_opens_note_without_reentrant_panic(
        cx: &mut TestAppContext,
    ) {
        let mut opened = open_one_note(cx, "# Primeira\n").await;
        let vault = opened.note.parent().expect("vault").to_path_buf();
        opened.cx.dispatch_action(NovaNota);
        let created = vault.join("Sem título.md");
        assert!(
            wait_until(&mut opened.cx, |_| created.exists()),
            "NovaNota should create Sem título.md"
        );
        assert!(wait_until(&mut opened.cx, |cx| {
            opened.workspace.read_with(cx, |ws, cx| {
                ws.active_item_as::<Editor>(cx)
                    .and_then(|e| e.read(cx).buffer().read(cx).as_singleton())
                    .and_then(|b| b.read(cx).file().and_then(|f| f.as_local()))
                    .is_some_and(|f| f.abs_path(cx) == created)
            })
        }));
    }

    /// Dispatching `AbrirPreVisualizacao` opens a split preview beside the editor and toggles it
    /// closed on a second dispatch instead of duplicating panes or showing a missing-note notice,
    /// reactivating and focusing the bound editor even when another tab became active in the
    /// source pane.
    #[gpui::test]
    async fn preview_action_toggles_rich_preview_without_duplicating_panes(
        cx: &mut TestAppContext,
    ) {
        let mut opened = open_note_with(
            cx,
            "# Título\n\nTexto $E = mc^2$.\n",
            &[("Segunda.md", "# Segunda\n")],
        )
        .await;
        let bound_id = opened.editor.entity_id();
        let vault = opened.note.parent().expect("vault").to_path_buf();
        let segunda = vault.join("Segunda.md");

        opened.cx.dispatch_action(AbrirPreVisualizacao);
        assert!(wait_until(&mut opened.cx, |cx| {
            opened.workspace.read_with(cx, |ws, cx| {
                ws.panes().len() == 2
                    && ws.panes().iter().any(|pane| {
                        pane.read(cx)
                            .items_of_type::<crate::preview::NotePreviewView>()
                            .next()
                            .is_some()
                    })
            })
        }));

        // Switch the source pane to a different note (`Segunda.md`), then refocus the preview pane
        // so closing via `AbrirPreVisualizacao` proves bound-editor tab restoration rather than
        // generic pane fallback.
        let source_pane = opened.workspace.read_with(&opened.cx, |ws, cx| {
            ws.panes()
                .iter()
                .find(|pane| pane.read(cx).index_for_item(&opened.editor).is_some())
                .cloned()
                .expect("source pane")
        });
        let preview_pane = opened.workspace.read_with(&opened.cx, |ws, cx| {
            ws.panes()
                .iter()
                .find(|pane| {
                    pane.read(cx)
                        .items_of_type::<crate::preview::NotePreviewView>()
                        .next()
                        .is_some()
                })
                .cloned()
                .expect("preview pane")
        });
        let open_second = opened.cx.update(|window, cx| {
            source_pane.update(cx, |pane, cx| pane.focus_active_item(window, cx));
            opened.workspace.update(cx, |ws, cx| {
                ws.open_abs_path(segunda.clone(), OpenOptions::default(), window, cx)
            })
        });
        open_second.await.expect("open Segunda.md");
        opened.cx.run_until_parked();
        assert_ne!(
            source_pane.read_with(&opened.cx, |pane, _cx| {
                pane.active_item()
                    .and_then(|item| item.downcast::<Editor>())
                    .map(|ed| ed.entity_id())
            }),
            Some(bound_id),
            "Segunda.md should now be active in the source pane"
        );
        opened.cx.update(|window, cx| {
            preview_pane.update(cx, |pane, cx| pane.focus_active_item(window, cx));
        });
        opened.cx.run_until_parked();

        // Dispatching again while preview is active toggles it closed, keeps one pane, and
        // reactivates and focuses the bound editor (`Primeira.md`, not `Segunda.md`).
        opened.cx.dispatch_action(AbrirPreVisualizacao);
        assert!(wait_until(&mut opened.cx, |cx| {
            opened.workspace.read_with(cx, |ws, cx| {
                ws.panes().len() == 1
                    && ws.panes().iter().all(|pane| {
                        pane.read(cx)
                            .items_of_type::<crate::preview::NotePreviewView>()
                            .next()
                            .is_none()
                    })
                    && ws
                        .active_item_as::<Editor>(cx)
                        .is_some_and(|ed| ed.entity_id() == bound_id)
            })
        }));
        let editor_focused = opened.cx.update(|window, cx| {
            opened
                .editor
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        });
        assert!(
            editor_focused,
            "bound editor should be focused after closing preview"
        );
    }
}
