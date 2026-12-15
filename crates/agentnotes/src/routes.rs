//! `agentnotes://` routes (plan U18, Appendix A): the CLI's `open`, `new` and `search` as links
//! another app can hand the system. A link comes from outside, so every part is checked here,
//! once, and the rest of the app trusts a [`Route`]:
//!
//! - `agentnotes://abrir?nota=Pasta/Nota.md` opens a note by its vault-relative path;
//! - `agentnotes://nova?titulo=Ideia&texto=...` creates a note;
//! - `agentnotes://buscar?q=termo` searches the library.
//!
//! An unknown route, an unknown or repeated parameter, or a path that leaves the vault is refused.

use std::path::{Component, Path, PathBuf};

use gpui::{
    App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, TaskExt as _, WeakEntity,
    Window, px,
};
use theme::ActiveTheme as _;
use ui::{Button, ButtonStyle, Color, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{ModalView, OpenOptions, Workspace};

use crate::fs::NotesFs;

/// The longest text a link may carry into a new note.
const MAX_TEXT: usize = 64 * 1024;
/// The longest search a link may carry.
const MAX_QUERY: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Abrir { nota: PathBuf },
    Nova { titulo: String, texto: String },
    Buscar { q: String },
}

/// Reads `link` as a route, or says in pt-BR why it is refused.
pub fn parse(link: &str) -> Result<Route, String> {
    let url = url::Url::parse(link).map_err(|_| "O link não é um endereço válido.".to_owned())?;
    if url.scheme() != "agentnotes" {
        return Err("O link não é do Agents Notes.".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
        return Err("O link tem partes que o Agents Notes não usa.".to_owned());
    }
    if !matches!(url.path(), "" | "/") || url.fragment().is_some() {
        return Err("O link tem partes que o Agents Notes não usa.".to_owned());
    }
    let route = url.host_str().unwrap_or_default();
    let allowed: &[&str] = match route {
        "abrir" => &["nota"],
        "nova" => &["titulo", "texto"],
        "buscar" => &["q"],
        _ => return Err(format!("O Agents Notes não conhece a rota “{route}”.")),
    };
    let mut params: Vec<(String, String)> = Vec::new();
    for (key, value) in url.query_pairs() {
        if !allowed.contains(&key.as_ref()) {
            return Err(format!("A rota “{route}” não aceita “{key}”."));
        }
        if params.iter().any(|(k, _)| *k == key) {
            return Err(format!("“{key}” aparece mais de uma vez."));
        }
        if value.contains('\0') {
            return Err(format!("“{key}” tem um caractere nulo."));
        }
        params.push((key.into_owned(), value.into_owned()));
    }
    let take = |name: &str| {
        params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    };
    match route {
        "abrir" => {
            let nota = take("nota").ok_or("Falta “nota”.")?;
            Ok(Route::Abrir {
                nota: note_path(&nota)?,
            })
        }
        "nova" => {
            let titulo = take("titulo").unwrap_or_default();
            if !titulo.trim().is_empty() {
                crate::ops::file_name(&titulo)?;
            }
            let texto = take("texto").unwrap_or_default();
            if texto.len() > MAX_TEXT {
                return Err("O texto do link é longo demais.".to_owned());
            }
            Ok(Route::Nova { titulo, texto })
        }
        _ => {
            let q = take("q").ok_or("Falta “q”.")?;
            if q.trim().is_empty() || q.len() > MAX_QUERY {
                return Err("A busca do link está vazia ou longa demais.".to_owned());
            }
            Ok(Route::Buscar { q })
        }
    }
}

/// A vault-relative Markdown path with no way out of the vault.
fn note_path(text: &str) -> Result<PathBuf, String> {
    let path = Path::new(text);
    let inside = path
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    if text.is_empty() || !inside {
        return Err("A nota do link tem de ser um caminho dentro do cofre.".to_owned());
    }
    if path.extension().is_none_or(|e| e != "md") {
        return Err("A nota do link tem de ser um arquivo .md.".to_owned());
    }
    for part in path.components() {
        let name = part.as_os_str().to_string_lossy();
        if name.starts_with('.') {
            return Err("A nota do link não pode estar numa pasta oculta.".to_owned());
        }
        notes_core::check_name(&name).map_err(|_| "Um nome no link é longo demais.".to_owned())?;
    }
    Ok(path.to_path_buf())
}

/// Runs a validated [`Route`] against `workspace`, refusing any path that escapes its vault. A
/// [`Route::Nova`] writes only after the user confirms it in [`NovaView`].
pub fn apply(
    route: Route,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(vault) = workspace
        .panel::<crate::library::Library>(cx)
        .and_then(|lib| lib.read(cx).vault().map(Path::to_path_buf))
    else {
        crate::app::show_notice(
            workspace,
            "Abra um cofre antes de usar links.".to_owned(),
            cx,
        );
        return;
    };
    match route {
        Route::Abrir { nota } => match crate::cli::confined_note_path(&vault, &nota) {
            Ok(target) => {
                workspace
                    .open_abs_path(target, OpenOptions::default(), window, cx)
                    .detach_and_log_err(cx);
            }
            Err(message) => crate::app::show_notice(workspace, message, cx),
        },
        Route::Nova { titulo, texto } => {
            // A link comes from another app or a page: it writes nothing until the user confirms.
            if workspace.active_modal::<NovaView>(cx).is_some() {
                crate::app::show_notice(
                    workspace,
                    "Confirme o link atual antes de abrir outro.".to_owned(),
                    cx,
                );
                return;
            }
            let weak = cx.entity().downgrade();
            workspace.toggle_modal(window, cx, |window, cx| {
                NovaView::new(weak, titulo, texto, window, cx)
            });
        }
        Route::Buscar { q } => {
            workspace.focus_panel::<crate::library::Library>(window, cx);
            if let Some(library) = workspace.panel::<crate::library::Library>(cx) {
                library.update(cx, |library, cx| library.set_query(&q, window, cx));
            }
        }
    }
}

/// Builds an `agentnotes://abrir?nota=...` deep link for a vault-relative Markdown path,
/// returning `None` if `rel_path` would be rejected by [`parse`].
pub fn note_link(rel_path: &str) -> Option<String> {
    note_path(rel_path).ok()?;
    let mut url = url::Url::parse("agentnotes://abrir").ok()?;
    url.query_pairs_mut().append_pair("nota", rel_path);
    let link = url.to_string();
    parse(&link).ok()?;
    Some(link)
}

/// Parses and dispatches a raw `agentnotes://` URL to `workspace`, showing a pt-BR notice on error.
pub fn open_link(
    link: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    match parse(link) {
        Ok(route) => apply(route, workspace, window, cx),
        Err(message) => crate::app::show_notice(workspace, message, cx),
    }
}

/// The window an incoming link goes to, among the windows `with_vault` that have a vault open:
/// the active one, else the frontmost in `front_to_back`, else the only one. With none, or with
/// several and no order to tell them apart, the error says so.
pub fn link_window<W: Copy + PartialEq>(
    active: Option<W>,
    front_to_back: &[W],
    with_vault: &[W],
) -> Result<W, String> {
    if let Some(window) = active.filter(|window| with_vault.contains(window)) {
        return Ok(window);
    }
    if let Some(window) = front_to_back
        .iter()
        .find(|window| with_vault.contains(window))
    {
        return Ok(*window);
    }
    match with_vault {
        [] => Err("Abra um cofre antes de usar links.".to_owned()),
        [only] => Ok(*only),
        _ => {
            Err("Há mais de um cofre aberto: traga à frente a janela do cofre do link.".to_owned())
        }
    }
}

/// A note a link from outside wants to create waits for this click. A page or another app can
/// open `agentnotes://nova` without the user asking, and a vault write must not follow a link.
pub(crate) struct NovaView {
    workspace: WeakEntity<Workspace>,
    titulo: String,
    texto: String,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for NovaView {}

impl Focusable for NovaView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for NovaView {}

impl NovaView {
    fn new(
        workspace: WeakEntity<Workspace>,
        titulo: String,
        texto: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            workspace,
            titulo,
            texto,
            focus: cx.focus_handle(),
        }
    }

    pub(crate) fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let vault = workspace
            .read(cx)
            .panel::<crate::library::Library>(cx)
            .and_then(|library| library.read(cx).vault().map(Path::to_path_buf));
        let Some(vault) = vault else {
            cx.emit(DismissEvent);
            workspace.update(cx, |workspace, cx| {
                crate::app::show_notice(
                    workspace,
                    "Abra um cofre antes de usar links.".to_owned(),
                    cx,
                );
            });
            return;
        };
        let Some(fs) = cx.try_global::<NotesFs>().cloned() else {
            return;
        };
        cx.emit(DismissEvent);
        let (titulo, texto) = (self.titulo.clone(), self.texto.clone());
        let creating = cx.background_executor().spawn(async move {
            crate::ops::create_with_text(&fs, &vault, &titulo, texto.as_bytes())
        });
        let weak = self.workspace.clone();
        cx.spawn_in(window, async move |_this, cx| {
            let result = creating.await;
            let _ = weak.update_in(cx, |workspace, window, cx| match result {
                Ok(created) => {
                    workspace
                        .open_abs_path(created, OpenOptions::default(), window, cx)
                        .detach_and_log_err(cx);
                }
                Err(message) => crate::app::show_notice(workspace, message, cx),
            });
        })
        .detach();
    }
}

impl Render for NovaView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let title = if self.titulo.trim().is_empty() {
            "Sem título".to_owned()
        } else {
            self.titulo.clone()
        };
        // What the click writes, not just its title: a link must not get approval for a body the
        // user never saw.
        let shown: String = self.texto.chars().take(400).collect();
        let remaining = self.texto.chars().count().saturating_sub(400);
        let preview = if self.texto.is_empty() {
            "A nota será criada vazia.".to_owned()
        } else if remaining > 0 {
            format!("{shown}… (+{remaining} caracteres)")
        } else {
            shown.replace('\n', " ")
        };
        v_flex()
            .id("nova-modal")
            .key_context("NovaModal")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .w(px(460.0))
            .p_4()
            .gap_3()
            .bg(colors.elevated_surface_background)
            .border_1()
            .border_color(colors.border)
            .rounded_md()
            .child(Label::new("Criar nota a partir de um link?").size(LabelSize::Large))
            .child(Label::new(title).size(LabelSize::Large))
            .child(
                Label::new("Um link de fora do Agents Notes quer escrever esta nota no cofre.")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                Label::new(preview)
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancelar-nova", "Cancelar")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("criar-nova", "Criar")
                            .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_goes_to_the_vault_window_in_front() {
        // Windows 1 and 2 show vaults; 3 is an empty window.
        assert_eq!(link_window(Some(2), &[2, 1], &[1, 2]), Ok(2));
        assert_eq!(link_window(Some(3), &[3, 2, 1], &[1, 2]), Ok(2));
        assert_eq!(link_window(None, &[2, 3, 1], &[1, 2]), Ok(2));
        assert_eq!(link_window(None, &[], &[2]), Ok(2));
        assert!(
            link_window(None, &[], &[1, 2]).is_err(),
            "with no window in front, two vaults are not guessed between"
        );
        assert!(link_window(Some(3), &[3], &[]).is_err());
    }

    #[test]
    fn the_three_routes_read_their_parameters() {
        assert_eq!(
            parse("agentnotes://abrir?nota=Pasta%20A/Nota%20%C3%A9.md"),
            Ok(Route::Abrir {
                nota: PathBuf::from("Pasta A/Nota é.md")
            })
        );
        assert_eq!(
            parse("agentnotes://nova?titulo=Ideia&texto=linha%201%0Alinha%202"),
            Ok(Route::Nova {
                titulo: "Ideia".into(),
                texto: "linha 1\nlinha 2".into()
            })
        );
        assert_eq!(
            parse("agentnotes://nova"),
            Ok(Route::Nova {
                titulo: String::new(),
                texto: String::new()
            }),
            "an empty title takes the next free “Sem título”"
        );
        assert_eq!(
            parse("agentnotes://buscar?q=reuni%C3%A3o"),
            Ok(Route::Buscar {
                q: "reunião".into()
            })
        );
        assert!(
            parse("agentnotes://abrir/?nota=a.md").is_ok(),
            "a trailing slash is fine"
        );
    }

    #[test]
    fn paths_that_leave_the_vault_are_refused() {
        for nota in [
            "../fora.md",
            "Pasta/../../fora.md",
            "/etc/passwd.md",
            "%2Fetc%2Fhosts.md",
            "./a.md",
            ".git/config.md",
            "Pasta/.oculta.md",
            "nota.txt",
            "Pasta/",
            "",
        ] {
            let link = format!("agentnotes://abrir?nota={nota}");
            assert!(parse(&link).is_err(), "{link} must be refused");
        }
        let long = "a".repeat(300);
        assert!(parse(&format!("agentnotes://abrir?nota={long}.md")).is_err());
    }

    #[test]
    fn unknown_parts_and_bad_values_are_refused() {
        for link in [
            "https://abrir?nota=a.md",
            "agentnotes://apagar?nota=a.md",
            "agentnotes://abrir?nota=a.md&nota=b.md",
            "agentnotes://abrir?nota=a.md&extra=1",
            "agentnotes://abrir",
            "agentnotes://abrir/caminho?nota=a.md",
            "agentnotes://abrir?nota=a.md#frag",
            "agentnotes://user:pw@abrir?nota=a.md",
            "agentnotes://abrir:80?nota=a.md",
            "agentnotes://abrir?nota=a%00.md",
            "agentnotes://nova?titulo=a%2Fb",
            "agentnotes://nova?titulo=.oculto",
            "agentnotes://buscar?q=",
            "agentnotes://buscar?q=%20%20",
            "não é um link",
        ] {
            assert!(parse(link).is_err(), "{link} must be refused");
        }
        let big = "x".repeat(MAX_TEXT + 1);
        assert!(parse(&format!("agentnotes://nova?texto={big}")).is_err());
        let fits = "x".repeat(MAX_TEXT);
        assert!(parse(&format!("agentnotes://nova?texto={fits}")).is_ok());
        let query = "q".repeat(MAX_QUERY + 1);
        assert!(parse(&format!("agentnotes://buscar?q={query}")).is_err());
    }

    #[test]
    fn note_link_round_trips_and_rejects_escapes() {
        let link = note_link("Projetos/Ação 2026.md").expect("valid link");
        assert_eq!(
            parse(&link),
            Ok(Route::Abrir {
                nota: PathBuf::from("Projetos/Ação 2026.md"),
            })
        );
        assert!(note_link("../segredo.md").is_none());
        assert!(note_link(".oculta.md").is_none());
        assert!(note_link("texto.txt").is_none());
    }
}
