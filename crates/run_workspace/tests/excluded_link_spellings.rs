//! F-01: an attachment that only an excluded note references stays out of the agent snapshot,
//! whatever Markdown form or spelling the note uses to name it (KTD5, SECURITY.md residual 27).

use run_workspace::{ExcludeSet, RelPath, RunWorkspace, Scope};
use std::fs;

const ATTACHMENT: &str = "i/relat\u{f3}rio.png";

/// Whether `ATTACHMENT` reaches the agent snapshot when `Segredo.md`, excluded, holds `body`.
fn reaches_the_agent(body: &str) -> bool {
    reaches_the_agent_beside(body, "nada aqui\n")
}

/// The same, with `Aberta.md`, which the snapshot takes, holding `open`.
fn reaches_the_agent_beside(body: &str, open: &str) -> bool {
    attachment_reaches_the_agent(ATTACHMENT, body, open)
}

/// Whether `attachment` reaches the agent snapshot when `Segredo.md`, excluded, holds `body` and
/// `Aberta.md`, which the snapshot takes, holds `open`.
fn attachment_reaches_the_agent(attachment: &str, body: &str, open: &str) -> bool {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("canonical tempdir");
    let (data, vault) = (root.join("data"), root.join("vault"));
    fs::create_dir_all(&data).expect("data folder");
    fs::create_dir_all(vault.join("i")).expect("i/");
    fs::write(vault.join(attachment), b"SECRET-ATTACHMENT").expect("attachment");
    fs::write(vault.join("Segredo.md"), body).expect("excluded note");
    fs::write(vault.join("Aberta.md"), open).expect("open note");
    let exclude = ExcludeSet::new([RelPath::new("Segredo.md").expect("rel path")]);
    let (run, _) =
        RunWorkspace::from_vault(&data, "f01", &vault, &Scope::Vault, &exclude).expect("snapshot");
    let snapshot = run.snapshot_dir();
    assert!(!snapshot.join("Segredo.md").exists());
    assert!(snapshot.join("Aberta.md").is_file());
    snapshot.join(attachment).exists()
}

#[test]
fn an_attachment_only_an_excluded_note_names_stays_out_under_any_form() {
    for body in [
        // Controls, left out before F-01.
        "![](i/relat%C3%B3rio.png)\n",
        "![](i/Relat\u{f3}rio.PNG)\n",
        "![[i/relat\u{f3}rio.png]]\n",
        // Wikilink embeds the preview opens.
        "![[i/relat%C3%B3rio.png]]\n",
        "![[i/relat\u{f3}rio%2Epng]]\n",
        "![[i/relat%C3%B3rio.png|200]]\n",
        "![[i/Relat\u{f3}rio.PNG]]\n",
        // A link only a footnote definition holds.
        "x[^1]\n\n[^1]: [R](i/relat%C3%B3rio.png)\n",
        // HTML, which neither parse reads as a link.
        "<img src=\"i/relat%C3%B3rio.png\">\n",
    ] {
        assert!(!reaches_the_agent(body), "{body:?}");
    }
}

#[test]
fn a_prose_mention_stays_out_in_nfd_or_another_case() {
    for body in [
        "veja i/relato\u{301}rio.png\n",
        "veja RELAT\u{d3}RIO.PNG\n",
        "veja relat%c3%b3rio.png\n",
    ] {
        assert!(!reaches_the_agent(body), "{body:?}");
    }
    // Capital and small sharp s fold alike, either way round.
    for (attachment, body) in [
        ("i/stra\u{df}e.png", "veja STRA\u{1e9e}E.PNG\n"),
        ("i/STRA\u{1e9e}E.png", "veja stra\u{df}e.png\n"),
    ] {
        assert!(
            !attachment_reaches_the_agent(attachment, body, "nada aqui\n"),
            "{attachment:?} {body:?}"
        );
    }
}

/// Wikilinks, footnote labels and math hide these links from the preview's reading; plain
/// CommonMark still finds them, and the union keeps them marked. The backslash escape keeps the
/// prose fallback from naming the file, so only link marking can leave it out.
#[test]
fn a_link_only_plain_commonmark_reads_stays_out() {
    for body in [
        "[[a]](i/relat\u{f3}rio\\.png)\n",
        "[a [[b]] c](i/relat\u{f3}rio\\.png)\n",
        "[^x]: i/relat\u{f3}rio\\.png\n\nsee [^x]\n",
        "$[a](i/relat\u{f3}rio\\.png)$\n",
        "![[i/y.png]](i/relat\u{f3}rio\\.png)\n",
    ] {
        assert!(!reaches_the_agent(body), "{body:?}");
    }
}

/// A note the snapshot takes keeps an attachment in only by a plain CommonMark link, as before
/// F-01: a wikilink embed there does not take back a file an excluded note names.
#[test]
fn an_included_wikilink_does_not_take_back_an_excluded_attachment() {
    let excluded = "![](i/relat%C3%B3rio.png)\n";
    assert!(!reaches_the_agent_beside(
        excluded,
        "![[i/relat\u{f3}rio.png]]\n"
    ));
    assert!(reaches_the_agent_beside(
        excluded,
        "![](i/relat\u{f3}rio.png)\n"
    ));
}
