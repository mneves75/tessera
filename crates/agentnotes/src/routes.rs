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

use gpui::{Context, TaskExt as _, Window};
use workspace::{OpenOptions, Workspace};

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

/// Runs a validated [`Route`] against `workspace`, refusing any path that escapes its vault.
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
            let Some(fs) = cx.try_global::<crate::fs::NotesFs>().cloned() else {
                return;
            };
            let creating = cx.background_executor().spawn(async move {
                crate::ops::create_with_text(&fs, &vault, &titulo, texto.as_bytes())
            });
            cx.spawn_in(window, async move |workspace, cx| match creating.await {
                Ok(created) => {
                    let _ = workspace.update_in(cx, |workspace, window, cx| {
                        workspace
                            .open_abs_path(created, OpenOptions::default(), window, cx)
                            .detach_and_log_err(cx);
                    });
                }
                Err(message) => {
                    let _ = workspace.update(cx, |workspace, cx| {
                        crate::app::show_notice(workspace, message, cx);
                    });
                }
            })
            .detach();
        }
        Route::Buscar { q } => {
            workspace.focus_panel::<crate::library::Library>(window, cx);
            if let Some(library) = workspace.panel::<crate::library::Library>(cx) {
                library.update(cx, |library, cx| library.set_query(&q, window, cx));
            }
        }
    }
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
}
