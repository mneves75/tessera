//! Export pipelines for notes and slide decks (plan U17):
//! - self-contained, zero-network HTML ([`html`])
//! - pure-Rust multi-page PDF 1.4 with selectable WinAnsi text layer ([`pdf`])
//! - PNG image rasterization via SVG + `resvg` ([`png`])
//! - atomic file persistence via `safe_save`: [`save_export`] for a destination the user chose,
//!   [`save_new_export`] for the one picked beside the note

pub mod html;
pub mod pdf;
pub mod png;
#[cfg(test)]
mod properties;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use safe_save::SaveError;

/// Writes exported bytes atomically to `path` via `safe_save::write_atomically`.
pub fn save_export(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let binding = safe_save::FileBinding::destination(path)
        .map_err(|e| format!("Não foi possível preparar a exportação: {e}"))?;
    safe_save::write_atomically(path, bytes, &binding)
        .map_err(|e| format!("Não foi possível gravar a exportação: {e}"))?;
    Ok(())
}

/// Writes an export the user did not pick a place for as a new file beside `wanted`, inside
/// `vault`: `Nota.html`, else the first free `Nota 2.html`... Nothing there is replaced or
/// followed, and a folder outside the vault, hidden or reached through a link is refused, as is
/// a volume that cannot create a file without risking replacing one. Returns where it was
/// written, also when the system could not confirm the save on disk: the export is there.
pub fn save_new_export(vault: &Path, wanted: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let root = safe_save::Folder::open(vault)
        .map_err(|e| format!("Não foi possível abrir o cofre: {e}"))?;
    let outside = || "A exportação precisa ficar dentro do cofre.".to_owned();
    let relative = wanted
        .strip_prefix(vault)
        .or_else(|_| wanted.strip_prefix(root.path()))
        .map_err(|_| outside())?;
    let (Some(stem), Some(ext)) = (relative.file_stem(), relative.extension()) else {
        return Err(outside());
    };
    if stem.as_encoded_bytes().starts_with(b".") {
        return Err("O nome da exportação não pode começar com ponto.".to_owned());
    }
    let folder = crate::ops::vault_folder(vault, relative.parent().unwrap_or(Path::new("")))?;
    for attempt in 1..=100 {
        let mut name = OsString::from(stem);
        if attempt > 1 {
            name.push(format!(" {attempt}"));
        }
        name.push(".");
        name.push(ext);
        let path = folder.path().join(&name);
        match folder.create(&name, bytes) {
            Ok(saved) => {
                if let Some(reason) = saved.unsynced {
                    log::warn!(
                        "export: {} was written, but the system did not confirm it on disk: {reason}",
                        path.display()
                    );
                }
                return Ok(path);
            }
            Err(
                SaveError::FileChangedOnDisk { .. }
                | SaveError::NameTaken { .. }
                | SaveError::ThroughLink { .. },
            ) => {}
            Err(SaveError::WriteFailed { reason, .. })
                if reason == safe_save::NO_EXCLUSIVE_CREATE =>
            {
                return Err("Este volume não permite criar a exportação sem arriscar \
                    substituir outro arquivo."
                    .to_owned());
            }
            Err(e) => return Err(format!("Não foi possível gravar a exportação: {e}")),
        }
    }
    Err("Não há nome livre para a exportação.".to_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use super::*;
    use crate::preview::math::MathRenderer;
    use crate::slides::split_slides;

    fn math_renderer() -> &'static MathRenderer {
        static RENDERER: OnceLock<MathRenderer> = OnceLock::new();
        RENDERER.get_or_init(MathRenderer::start)
    }

    #[test]
    fn html_export_has_zero_network_requests_and_embeds_csp_math_and_local_images() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = dir.path().join("vault");
        let images = vault.join("i");
        std::fs::create_dir_all(&images).expect("images dir");

        let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        let local_png = images.join("diagrama.png");
        std::fs::write(&local_png, png_bytes).expect("write png");

        let outside = dir.path().join("segredo.png");
        std::fs::write(&outside, png_bytes).expect("write outside");

        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, images.join("atalho.png")).expect("symlink");

        let md = concat!(
            "# Relatório Técnico\n\n",
            "Fórmula inline $E = mc^2$ e bloco:\n\n",
            "$$\\frac{a}{b}$$\n\n",
            "![Local](i/diagrama.png)\n\n",
            "![Remota](https://evil.example/pixel.png)\n\n",
            "![Escapando](../segredo.png)\n\n",
            "![Symlink](i/atalho.png)\n\n",
            "<script>alert(1)</script>\n\n",
            "[Clique](javascript:alert(2))\n",
        );

        let html = html::export_html(
            md,
            "Relatório <Teste>",
            Some(&vault),
            Some(&vault),
            Some(math_renderer()),
        );

        assert!(
            html.contains(
                "content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:;\""
            ),
            "must include strict zero-network CSP"
        );
        assert!(
            !html.contains("<img src=\"http"),
            "must not emit remote <img>"
        );
        assert!(!html.contains("<script"), "must escape <script>");
        assert!(!html.contains("<link"), "must not emit <link>");
        assert!(!html.contains("@import"), "must not emit @import");
        assert!(
            !html.contains("href=\"javascript:"),
            "must block javascript: links"
        );
        assert!(
            html.contains("[Imagem externa: Remota]"),
            "must replace remote image with static placeholder"
        );

        let expected_data_uri = format!(
            "src=\"data:image/png;base64,{}\"",
            html::encode_base64(png_bytes)
        );
        assert!(
            html.contains(&expected_data_uri),
            "local vault image must be embedded as base64 data URI"
        );

        // Neither the traversal image nor symlink should appear as an <img>.
        assert_eq!(
            html.matches("<img ").count(),
            1,
            "only the verified local vault image should emit <img>"
        );
        assert!(
            html.contains("<svg ") && html.contains("</svg>"),
            "MathJax SVG must be embedded"
        );
        assert!(
            html.contains("Relatório &lt;Teste&gt;"),
            "HTML title must be escaped"
        );
    }

    #[test]
    fn html_export_rejects_hidden_vault_images() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = dir.path().join("vault");
        std::fs::create_dir_all(vault.join(".secret")).expect("mkdir .secret");
        std::fs::create_dir_all(vault.join("media")).expect("mkdir media");

        let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        std::fs::write(vault.join(".secret/privado.png"), png_bytes).expect("write hidden dir img");
        std::fs::write(vault.join(".oculto.png"), png_bytes).expect("write hidden file img");
        std::fs::write(vault.join("media/visivel.png"), png_bytes).expect("write visible img");

        let md = concat!(
            "![Pasta oculta](.secret/privado.png)\n\n",
            "![Arquivo oculto](.oculto.png)\n\n",
            "![Visivel](media/visivel.png)\n",
        );

        let html = html::export_html(md, "Teste", Some(&vault), Some(&vault), None);
        assert_eq!(
            html.matches("<img ").count(),
            1,
            "only the visible image should embed as <img>"
        );
        assert!(html.contains("[Imagem indisponível: Pasta oculta]"));
        assert!(html.contains("[Imagem indisponível: Arquivo oculto]"));
        assert!(html.contains(&format!(
            "src=\"data:image/png;base64,{}\"",
            html::encode_base64(png_bytes)
        )));
    }

    #[test]
    fn html_export_falls_back_cleanly_without_math_renderer() {
        let html = html::export_html("Texto com $x + y$.", "Nota", None, None, None);
        assert!(html.contains("$x + y$"));
        assert!(html.contains("math-fallback"));
    }

    #[test]
    fn pdf_export_is_multipage_with_selectable_ptbr_text_layer() {
        let mut md = String::from("# Apresentação de Ação\n\n");
        for i in 1..=95 {
            md.push_str(&format!(
                "Parágrafo {i}: conteúdo em português com acentuação (áéíóú, âêô, ãõ, ç, ÁÉÍÓÚ) e travessão — verificação contínua.\n\n"
            ));
        }

        let pdf_bytes = pdf::export_pdf(&md, "Apresentação de Ação").bytes;
        assert!(pdf_bytes.starts_with(b"%PDF-1.4\n"));
        let tail = String::from_utf8_lossy(&pdf_bytes[pdf_bytes.len().saturating_sub(32)..]);
        assert!(tail.contains("%%EOF"), "PDF must end with %%EOF: {tail:?}");

        let pages = pdf::page_count(&pdf_bytes).expect("page count");
        assert!(pages >= 2, "expected multi-page PDF, got {pages}");

        let text = pdf::extract_text_layer(&pdf_bytes);
        assert!(
            text.contains("Apresentação de Ação"),
            "missing title: {text}"
        );
        assert!(text.contains("acentuação"), "missing pt-BR word");
        assert!(text.contains("verificação"), "missing pt-BR word");
        assert!(text.contains("1 / "), "missing page footer");
    }

    #[test]
    fn slides_pdf_matches_slide_count_and_preserves_text() {
        let md = "# Primeiro Slide\n\nPonto único\n\n---\n\n# Segundo Slide\n\nConclusão final\n";
        let slides = split_slides(md);
        assert_eq!(slides.len(), 2);

        let pdf_bytes = pdf::export_slides_pdf(&slides, "Deck").bytes;
        assert!(pdf_bytes.starts_with(b"%PDF-1.4\n"));
        assert_eq!(pdf::page_count(&pdf_bytes), Some(2));

        let text = pdf::extract_text_layer(&pdf_bytes);
        assert!(text.contains("Primeiro Slide"));
        assert!(text.contains("Segundo Slide"));
        assert!(text.contains("Conclusão final"));
        assert!(text.contains("1 / 2"));
        assert!(text.contains("2 / 2"));
    }

    #[test]
    fn png_export_produces_valid_non_blank_png() {
        let md = concat!(
            "# Nota Visual\n\n",
            "Texto de exemplo com `código` e fórmula $a^2 + b^2 = c^2$.\n\n",
            "```rust\nfn ola() { println!(\"olá\"); }\n```\n\n",
            "- Item um\n- [x] Concluído\n",
        );
        let bytes =
            png::export_png(md, "Nota Visual", Some(math_renderer())).expect("png export succeeds");
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        let pixmap = resvg::tiny_skia::Pixmap::decode_png(&bytes).expect("valid PNG");
        assert!(pixmap.width() >= 800);
        assert!(pixmap.height() >= 200);

        // Count pixels that are neither pure white nor the outer canvas background (#f3f4f6).
        let inked = pixmap
            .pixels()
            .iter()
            .filter(|p| {
                let is_white = p.red() == 255 && p.green() == 255 && p.blue() == 255;
                let is_canvas = p.red() == 243 && p.green() == 244 && p.blue() == 246;
                !is_white && !is_canvas
            })
            .count();
        assert!(inked > 100, "PNG looks blank: only {inked} inked pixels");
    }

    #[cfg(unix)]
    #[test]
    fn an_implicit_export_never_follows_or_replaces_what_is_there() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("real path");
        let vault = root.join("vault");
        std::fs::create_dir_all(vault.join("Pasta")).expect("folder");
        std::fs::create_dir_all(vault.join(".oculta")).expect("hidden folder");
        std::fs::write(vault.join("Pasta/Nota.md"), "# Nota\n").expect("note");
        let wanted = vault.join("Pasta/Nota.html");
        let outside = root.join("alvo.txt");
        std::fs::write(&outside, "intocado").expect("outside");
        std::os::unix::fs::symlink(&outside, &wanted).expect("link");

        let first = save_new_export(&vault, &wanted, b"<html>um</html>").expect("exported");
        assert_eq!(
            std::fs::read_to_string(&outside).expect("outside"),
            "intocado",
            "a link at the implicit name is never followed"
        );
        assert_eq!(first, vault.join("Pasta/Nota 2.html"));
        assert_eq!(std::fs::read(&first).expect("first"), b"<html>um</html>");

        let second = save_new_export(&vault, &wanted, b"<html>dois</html>").expect("again");
        assert_eq!(second, vault.join("Pasta/Nota 3.html"));
        assert_eq!(
            std::fs::read(&first).expect("first"),
            b"<html>um</html>",
            "an existing export is never replaced implicitly"
        );

        let unsaved = save_new_export(&vault, &vault.join("Nota.pdf"), b"%PDF").expect("unsaved");
        assert_eq!(unsaved, vault.join("Nota.pdf"));

        std::os::unix::fs::symlink(vault.join(".oculta"), vault.join("visivel")).expect("link");
        for refused in [
            root.join("fora.html"),
            vault.join(".oculta/Nota.html"),
            vault.join("visivel/Nota.html"),
        ] {
            assert!(
                save_new_export(&vault, &refused, b"x").is_err(),
                "{} must be refused",
                refused.display()
            );
        }
        assert!(!root.join("fora.html").exists());
        assert!(!vault.join(".oculta/Nota.html").exists());
    }

    /// A save the system could not confirm on disk is still the export, in place: a retry would
    /// make a numbered copy of it.
    #[cfg(unix)]
    #[test]
    fn an_implicit_export_not_confirmed_on_disk_is_still_written() {
        use safe_save::fault::{self, Point};
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = dir.path().canonicalize().expect("real path");
        let wanted = vault.join("Nota.html");

        fault::fail_next(Point::FolderSync, libc::EIO);
        let written = save_new_export(&vault, &wanted, b"<html>um</html>").expect("written");

        assert_eq!(written, wanted);
        assert_eq!(std::fs::read(&wanted).expect("export"), b"<html>um</html>");
    }

    /// On a volume without an exclusive rename, the name checked free could be taken before the
    /// export lands on it: the export is refused rather than replace what took it.
    #[cfg(unix)]
    #[test]
    fn an_implicit_export_is_refused_where_it_cannot_be_created_exclusively() {
        use safe_save::fault::{self, Point};
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = dir.path().canonicalize().expect("real path");
        let wanted = vault.join("Nota.html");

        fault::fail_next(Point::Publish, libc::ENOTSUP);
        let result = save_new_export(&vault, &wanted, b"<html>um</html>");

        assert!(
            matches!(&result, Err(message) if message.contains("volume")),
            "{result:?}"
        );
        assert!(!wanted.exists(), "nothing was written");
    }

    #[test]
    fn a_note_taller_than_the_png_limit_is_refused_not_cut() {
        let md: String = (1..=400)
            .map(|i| format!("Parágrafo {i} de uma nota longa.\n\n"))
            .collect();
        let result = png::export_png(&md, "Longa", None);
        assert!(
            result.is_err(),
            "a PNG that would drop the end of the note must be refused"
        );
        assert!(png::export_png("Curta.\n", "Curta", None).is_ok());
    }

    #[test]
    fn pdf_export_composes_decomposed_accents_and_reports_the_rest() {
        let md = "Ac\u{327}a\u{303}o e emoji \u{1F600} e seta \u{2192} e \u{1F600}\n";
        let exported = pdf::export_pdf(md, "Nota");
        let text = pdf::extract_text_layer(&exported.bytes);
        assert!(text.contains("Ação"), "decomposed accents compose: {text}");
        assert_eq!(exported.unsupported, vec!['\u{1F600}', '\u{2192}']);

        let deck = pdf::export_slides_pdf(&split_slides("# Te\u{301}cnica\n\nfim \u{2603}\n"), "D");
        assert!(pdf::extract_text_layer(&deck.bytes).contains("Técnica"));
        assert_eq!(deck.unsupported, vec!['\u{2603}']);
    }

    #[test]
    fn save_export_writes_atomically() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("saida.html");
        save_export(&target, b"<html>ok</html>").expect("save_export");
        assert_eq!(
            std::fs::read(&target).expect("read back"),
            b"<html>ok</html>"
        );
    }

    #[test]
    fn math_mglyph_never_reads_or_embeds_local_file_in_render_or_png_export() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secret_png = dir.path().join("secret.png");
        let mut pixmap = resvg::tiny_skia::Pixmap::new(20, 20).expect("pixmap");
        pixmap.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 255, 255));
        std::fs::write(&secret_png, pixmap.encode_png().expect("encode")).expect("write png");

        let tex = format!(
            r#"\mmlToken{{mglyph}}[src="{}",width="20px",height="20px"]{{}}"#,
            secret_png.display()
        );
        let math = math_renderer();
        let rendered = math.render(&tex, false);
        assert!(
            rendered.is_err(),
            "MathRenderer::render must reject mglyph SVG with <image/href: {rendered:?}"
        );

        let md = format!("${tex}$");
        let png_bytes = png::export_png(&md, "Teste mglyph", Some(math)).expect("png export");
        let decoded = resvg::tiny_skia::Pixmap::decode_png(&png_bytes).expect("decode png");
        let leaked_magenta = decoded
            .pixels()
            .iter()
            .any(|p| p.red() > 200 && p.green() < 50 && p.blue() > 200);
        assert!(
            !leaked_magenta,
            "export_png read and embedded local PNG outside vault"
        );
    }

    #[test]
    fn html_export_with_math_never_emits_href_javascript_or_data_links() {
        let math = math_renderer();
        assert!(
            math.render(r"\href{javascript:alert(1)}{click}", false)
                .is_err(),
            "MathRenderer must reject \\href"
        );
        assert!(
            math.render(r"\href{data:text/html,hi}{click}", false)
                .is_err(),
            "MathRenderer must reject \\href data: URI"
        );

        let md =
            "Clique $\\href{javascript:alert(1)}{click}$ e $\\href{data:text/html,hi}{click}$.\n";
        let html = html::export_html(md, "Teste href", None, None, Some(math));
        let lower = html.to_ascii_lowercase();
        assert!(!lower.contains("<a "), "must never emit <a : {html}");
        assert!(!lower.contains("<svg"), "must never emit <svg : {html}");
        assert!(!lower.contains("href="), "must never emit href= : {html}");
        assert!(
            !lower.contains("xlink:href"),
            "must never emit xlink:href : {html}"
        );
        assert!(
            html.contains("<code class=\"math-fallback\">"),
            "must render safe fallback code element: {html}"
        );
    }

    #[test]
    #[ignore = "empirical Hillclimb micro-benchmark; run with --release -- --ignored --nocapture"]
    fn perf_hillclimb_agentnotes_export_and_math() {
        use std::time::Instant;

        fn median_ms(mut f: impl FnMut()) -> f64 {
            f(); // warmup
            let mut times = Vec::with_capacity(7);
            for _ in 0..7 {
                let t0 = Instant::now();
                f();
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
            times.sort_by(|a, b| a.total_cmp(b));
            times[3]
        }

        // Workload 1 (H-AN2): PNG export of a rich note (5 repeated exports)
        let rich_note = concat!(
            "# Relatório de Arquitetura\n\n",
            "Texto com **negrito**, *itálico*, `código` e acentuação (ação, coração, café).\n\n",
            "| Coluna A | Coluna B | Valor |\n|---|---|---|\n",
            "| Alpha | Beta | 123 |\n| Gama | Delta | 456 |\n\n",
            "```rust\nfn main() {\n    println!(\"olá mundo\");\n}\n```\n\n",
            "- [x] Item concluído\n- [ ] Item pendente\n\n",
            "Fórmula inline $E = mc^2$ e bloco:\n\n$$\\int_0^1 x^2 \\, dx = \\frac{1}{3}$$\n",
        );
        let math = math_renderer();
        let _ = math.render("E = mc^2", false);
        let png_ms = median_ms(|| {
            for _ in 0..3 {
                let bytes = png::export_png(rich_note, "Relatório", Some(math)).expect("png");
                assert!(bytes.starts_with(b"\x89PNG"));
            }
        });

        // Workload 2 (H-AN3): 10 formulas rendered 5 times each (simulating re-renders / slides / exports)
        let formulas = [
            ("E = mc^2", false),
            (r"\frac{a+b}{c+d}", false),
            (r"\sum_{i=1}^n i = \frac{n(n+1)}{2}", true),
            (r"\int_0^\infty e^{-x^2} dx = \frac{\sqrt{\pi}}{2}", true),
            (r"\alpha + \beta = \gamma", false),
            (r"x_{1,2} = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}", true),
            (
                r"\nabla \cdot \mathbf{E} = \frac{\rho}{\varepsilon_0}",
                true,
            ),
            (r"\det(A - \lambda I) = 0", false),
            (r"f'(x) = \lim_{h \to 0} \frac{f(x+h)-f(x)}{h}", true),
            (r"\forall x \in \mathbb{R}, x^2 \ge 0", false),
        ];
        let math_ms = median_ms(|| {
            for _ in 0..5 {
                for &(tex, display) in &formulas {
                    let rendered = math.render(tex, display).expect("math");
                    assert!(rendered.svg.contains("<svg"));
                }
            }
        });

        // Workload 3 (H-AN4): Large 400-section ASCII + pt-BR note PDF export
        let mut big_ascii = String::with_capacity(120_000);
        for i in 0..400 {
            big_ascii.push_str(&format!(
                "## Section {i}\n\nParagraph {i} with **bold text**, *italic text*, and `inline_code({i})` for realistic layout wrapping across multiple lines in the PDF export.\n\n- First bullet point for item {i}\n- Second bullet point for item {i}\n\n```rust\nlet value_{i} = {i} * 2;\n```\n\n"
            ));
        }
        let pdf_ascii_ms = median_ms(|| {
            let out = pdf::export_pdf(&big_ascii, "Big ASCII Report");
            assert!(out.bytes.starts_with(b"%PDF-1.4"));
        });

        let mut big_pt = String::with_capacity(120_000);
        for i in 0..400 {
            big_pt.push_str(&format!(
                "## Seção {i} — Ação e Coração\n\nParágrafo {i} com **negrito**, *itálico*, `código_{i}` e revisão técnica de documentação em português.\n\n- Primeiro item da seção {i}\n- Segundo item com observação {i}\n\n"
            ));
        }
        let pdf_pt_ms = median_ms(|| {
            let out = pdf::export_pdf(&big_pt, "Relatório Português");
            assert!(out.bytes.starts_with(b"%PDF-1.4"));
        });

        println!(
            "HILLCLIMB_AGENTNOTES png_3x_ms={png_ms:.3} math_50x_ms={math_ms:.3} pdf_ascii_ms={pdf_ascii_ms:.3} pdf_pt_ms={pdf_pt_ms:.3}"
        );
    }
}
