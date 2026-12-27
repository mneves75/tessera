//! Native application menu bar for Agents Notes (pt-BR), exposing file, editing, Markdown
//! formatting, text tools, export, view, and window actions.

use editor::actions as editor_actions;
#[cfg(target_os = "macos")]
use gpui::SystemMenuType;
use gpui::{Action, Menu, MenuItem, OsAction};
use workspace::{Save, pane};

#[cfg(target_os = "macos")]
use crate::app::{MostrarTudo, Ocultar, OcultarOutros};
use crate::{
    app::{
        AbrirAjustes, AbrirPasta, AbrirPreVisualizacao, AbrirSlides, AlternarAgente,
        AlternarBiblioteca, AlternarMapa, AlternarTarefa, AmpliarJanela, AspasTipograficas,
        ExportarHtml, ExportarPdf, ExportarPng, FormatarBlocoCodigo, FormatarCitacao,
        FormatarCodigoInline, FormatarItalico, FormatarLink, FormatarNegrito, FormatarRiscado,
        Maiusculas, MinimizarJanela, Minusculas, OrdenarLinhas, RemoverLinhasDuplicadas, Sair,
        VerVersoes,
    },
    library::NovaNota,
};

fn item(name: &'static str, action: Box<dyn Action>, os_action: Option<OsAction>) -> MenuItem {
    MenuItem::Action {
        name: name.into(),
        action,
        os_action,
        checked: false,
        disabled: false,
    }
}

/// Builds the full Agents Notes menu bar in pt-BR.
pub fn app_menus() -> Vec<Menu> {
    let mut app_items = vec![item("Ajustes…", Box::new(AbrirAjustes), None)];
    #[cfg(target_os = "macos")]
    {
        app_items.push(MenuItem::separator());
        app_items.push(MenuItem::os_submenu("Serviços", SystemMenuType::Services));
        app_items.push(MenuItem::separator());
        app_items.push(item("Ocultar Agents Notes", Box::new(Ocultar), None));
        app_items.push(item("Ocultar outros", Box::new(OcultarOutros), None));
        app_items.push(item("Mostrar tudo", Box::new(MostrarTudo), None));
    }
    app_items.push(MenuItem::separator());
    app_items.push(item("Sair do Agents Notes", Box::new(Sair), None));
    vec![
        Menu::new("Agents Notes").items(app_items),
        Menu::new("Arquivo").items([
            item("Nova nota", Box::new(NovaNota), None),
            item("Abrir pasta…", Box::new(AbrirPasta), None),
            MenuItem::separator(),
            item("Salvar", Box::new(Save { save_intent: None }), None),
            item("Histórico de versões…", Box::new(VerVersoes), None),
            MenuItem::separator(),
            MenuItem::submenu(Menu::new("Exportar").items([
                item("HTML", Box::new(ExportarHtml), None),
                item("PDF", Box::new(ExportarPdf), None),
                item("PNG", Box::new(ExportarPng), None),
            ])),
            MenuItem::separator(),
            item(
                "Fechar aba",
                Box::new(pane::CloseActiveItem {
                    save_intent: None,
                    close_pinned: true,
                }),
                None,
            ),
        ]),
        Menu::new("Editar").items([
            item(
                "Desfazer",
                Box::new(editor_actions::Undo),
                Some(OsAction::Undo),
            ),
            item(
                "Refazer",
                Box::new(editor_actions::Redo),
                Some(OsAction::Redo),
            ),
            MenuItem::separator(),
            item(
                "Recortar",
                Box::new(editor_actions::Cut),
                Some(OsAction::Cut),
            ),
            item(
                "Copiar",
                Box::new(editor_actions::Copy),
                Some(OsAction::Copy),
            ),
            item(
                "Colar",
                Box::new(editor_actions::Paste),
                Some(OsAction::Paste),
            ),
            item(
                "Selecionar tudo",
                Box::new(editor_actions::SelectAll),
                Some(OsAction::SelectAll),
            ),
            MenuItem::separator(),
            item(
                "Localizar no cofre",
                Box::new(tessera_features::find::ToggleFind),
                None,
            ),
            item(
                "Histórico de cópias",
                Box::new(tessera_features::clipboard_history::ToggleClipboardHistory),
                None,
            ),
        ]),
        Menu::new("Formatar").items([
            item("Negrito", Box::new(FormatarNegrito), None),
            item("Itálico", Box::new(FormatarItalico), None),
            item("Riscado", Box::new(FormatarRiscado), None),
            item("Código em linha", Box::new(FormatarCodigoInline), None),
            item("Bloco de código", Box::new(FormatarBlocoCodigo), None),
            MenuItem::separator(),
            item("Link", Box::new(FormatarLink), None),
            item("Citação", Box::new(FormatarCitacao), None),
            item("Alternar tarefa", Box::new(AlternarTarefa), None),
        ]),
        Menu::new("Ferramentas").items([
            item("Ordenar linhas", Box::new(OrdenarLinhas), None),
            item(
                "Remover linhas duplicadas",
                Box::new(RemoverLinhasDuplicadas),
                None,
            ),
            MenuItem::separator(),
            item("Maiúsculas", Box::new(Maiusculas), None),
            item("Minúsculas", Box::new(Minusculas), None),
            item("Aspas tipográficas", Box::new(AspasTipograficas), None),
        ]),
        Menu::new("Ver").items([
            item("Pré-visualização", Box::new(AbrirPreVisualizacao), None),
            item("Apresentar slides", Box::new(AbrirSlides), None),
            MenuItem::separator(),
            item("Biblioteca", Box::new(AlternarBiblioteca), None),
            item("Agente", Box::new(AlternarAgente), None),
            item("Mapa do documento", Box::new(AlternarMapa), None),
            item(
                "Sumário",
                Box::new(tessera_features::outline::ToggleOutline),
                None,
            ),
        ]),
        Menu::new("Janela").items([
            item("Minimizar", Box::new(MinimizarJanela), None),
            item("Zoom", Box::new(AmpliarJanela), None),
        ]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_bar_exposes_all_core_and_export_menus() {
        let menus = app_menus();
        let top_level: Vec<&str> = menus.iter().map(|m| m.name.as_ref()).collect();
        assert_eq!(
            top_level,
            [
                "Agents Notes",
                "Arquivo",
                "Editar",
                "Formatar",
                "Ferramentas",
                "Ver",
                "Janela",
            ]
        );
        let arquivo = &menus[1];
        let export = arquivo.items.iter().find_map(|item| match item {
            MenuItem::Submenu(sub) if sub.name.as_ref() == "Exportar" => Some(sub),
            _ => None,
        });
        let export = export.expect("Exportar submenu must exist under Arquivo");
        let export_names: Vec<&str> = export
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(export_names, ["HTML", "PDF", "PNG"]);
    }
}
