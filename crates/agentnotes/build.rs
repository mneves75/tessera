//! Embeds the vendored MathJax files listed in `vendor/mathjax/MANIFEST.sha256`
//! (`tools/vendor_mathjax.py`), as a table of (path, source) for `preview::math`.

use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let vendor = root.join("vendor/mathjax");
    let manifest = vendor.join("MANIFEST.sha256");
    println!("cargo:rerun-if-changed={}", manifest.display());
    let listed = std::fs::read_to_string(&manifest)
        .unwrap_or_else(|e| panic!("{}: {e}; run tools/vendor_mathjax.py", manifest.display()));
    let mut table = String::from("static MATHJAX_FILES: &[(&str, &str)] = &[\n");
    for line in listed
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let (_, path) = line.split_once("  ").expect("sha  path");
        if !path.ends_with(".js") {
            continue;
        }
        let file = vendor.join(path);
        println!("cargo:rerun-if-changed={}", file.display());
        table.push_str(&format!(
            "    ({path:?}, include_str!({:?})),\n",
            file.display().to_string()
        ));
    }
    table.push_str("];\n");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("out dir")).join("mathjax_files.rs");
    std::fs::write(out, table).expect("write the table");
}
