//! A synthetic vault for tests and benchmarks: never real notes.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

/// The size of the vault the performance budgets (R14) are measured on.
pub const SYNTHETIC_NOTES: usize = 2_300;

const FOLDERS: [&str; 12] = [
    "Trabalho",
    "Pessoal",
    "Viagens",
    "Receitas",
    "Leituras",
    "Projetos",
    "Diário",
    "Finanças",
    "Saúde",
    "Música",
    "Estudos",
    "Ideias",
];
const SUBFOLDERS: [&str; 5] = ["2024", "2025", "Arquivo", "Reuniões", "Rascunhos"];
const WORDS: [&str; 24] = [
    "ação",
    "reunião",
    "orçamento",
    "café",
    "viagem",
    "pão",
    "coração",
    "música",
    "lição",
    "caminho",
    "árvore",
    "janela",
    "cidade",
    "relógio",
    "história",
    "maçã",
    "avô",
    "ônibus",
    "projeto",
    "semana",
    "água",
    "correção",
    "atenção",
    "começo",
];

fn title(index: usize) -> String {
    format!("Nota {index:04} {}", WORDS[index % WORDS.len()])
}

fn body(index: usize, notes: usize) -> String {
    let mut text = format!("# {}\n\n", title(index));
    for line in 0..24 {
        for word in 0..12 {
            let pick = (index * 31 + line * 7 + word * 13) % WORDS.len();
            text.push_str(WORDS[pick]);
            text.push(' ');
        }
        text.push('\n');
    }
    let next = (index + 1) % notes;
    let far = (index * 7 + 3) % notes;
    let _ = writeln!(
        text,
        "\nVeja [[{}]], [[{}#Resumo]] e [[{}|esta nota]].",
        title(next),
        title(far),
        title((far + 11) % notes)
    );
    text
}

/// Writes `notes` synthetic notes under `dir`, in nested folders with wikilinks between them and
/// Portuguese words with diacritics, plus a `Trash/` note, a hidden folder and an image folder that
/// are not notes.
pub fn write_synthetic_vault(dir: &Path, notes: usize) -> io::Result<()> {
    for index in 0..notes {
        let folder = if index % 7 == 0 {
            dir.to_path_buf()
        } else {
            dir.join(FOLDERS[index % FOLDERS.len()])
                .join(SUBFOLDERS[(index / FOLDERS.len()) % SUBFOLDERS.len()])
        };
        fs::create_dir_all(&folder)?;
        let extension = match index {
            _ if index % 97 == 0 => "markdown",
            _ if index % 50 == 0 => "txt",
            _ => "md",
        };
        fs::write(
            folder.join(format!("{}.{extension}", title(index))),
            body(index, notes),
        )?;
    }
    for extra in ["Trash", ".agentnotes", ".oculta", "Trabalho/i"] {
        fs::create_dir_all(dir.join(extra))?;
    }
    fs::write(dir.join("Trash/Apagada.md"), "# Apagada\n")?;
    fs::write(dir.join(".oculta/Escondida.md"), "# Escondida\n")?;
    fs::write(dir.join("Trabalho/i/imagem.png"), [0x89, b'P', b'N', b'G'])?;
    Ok(())
}
