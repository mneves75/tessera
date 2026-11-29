//! Export pipelines for notes and slide decks (plan U17):
//! - self-contained, zero-network HTML ([`html`])
//! - pure-Rust multi-page PDF 1.4 with selectable WinAnsi text layer ([`pdf`])
//! - PNG image rasterization via SVG + `resvg` ([`png`])
//! - atomic file persistence via `safe_save` ([`save_export`])

pub mod html;
pub mod pdf;
pub mod png;

use std::path::Path;

/// Writes exported bytes atomically to `path` via `safe_save::write_atomically`.
pub fn save_export(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let binding = safe_save::FileBinding::destination(path)
        .map_err(|e| format!("Não foi possível preparar a exportação: {e}"))?;
    safe_save::write_atomically(path, bytes, &binding)
        .map_err(|e| format!("Não foi possível gravar a exportação: {e}"))?;
    Ok(())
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

        let pdf_bytes = pdf::export_pdf(&md, "Apresentação de Ação");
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

        let pdf_bytes = pdf::export_slides_pdf(&slides, "Deck");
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
}
