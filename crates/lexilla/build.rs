//! Compiles Notepad++ v8.9.9's Lexilla 5.5.5 from `upstream/lexilla`, with the lexer
//! bounds corrections recorded in `docs/spec/portability-ledger.csv`. The vendored sources
//! include `lexlib` and the lexer files that hold a lexer Notepad++ creates.
//! Tessera's own `src/document.cxx` is
//! the `IDocument`, a port of Scintilla's, and `src/bridge.cxx`, which holds the catalogue, the
//! only C ABI Rust sees. `test/examples` is test data, never compiled.

use std::path::{Path, PathBuf};

fn cxx_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("{} is readable: {error}", dir.display()))
        .map(|entry| entry.expect("directory entry is readable").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "cxx"))
        .collect();
    files.sort();
    files
}

fn main() {
    let lexilla = Path::new("upstream/lexilla");
    println!("cargo:rerun-if-changed=upstream");
    println!("cargo:rerun-if-changed=compat");
    for file in ["src/bridge.cxx", "src/document.cxx", "src/document.h"] {
        println!("cargo:rerun-if-changed={file}");
    }

    let mut sources = cxx_files(&lexilla.join("lexlib"));
    sources.extend(cxx_files(&lexilla.join("lexers")));
    sources.push(PathBuf::from("src/document.cxx"));
    sources.push(PathBuf::from("src/bridge.cxx"));

    cc::Build::new()
        .cpp(true)
        // The archived build's cxxLanguageStandard (its Package.swift, tag v0.5.0).
        .std("c++20")
        // Scintilla's Sci_Position.h uses the global intptr_t without including its header.
        .flags(["-include", "stdint.h"])
        .include("upstream/scintilla/include")
        .include("upstream/scintilla/src")
        .include(lexilla.join("include"))
        .include(lexilla.join("lexlib"))
        // `<windows.h>` for LexUser.cxx's `_itoa` and C string declarations.
        .include("compat")
        // Upstream's release builds define NDEBUG (scintilla/win32/Scintilla.vcxproj:149). An
        // assert abort cannot be caught at the bridge, so every profile compiles them out; the
        // bounds checks that stay (`std::string::at`, `std::vector::at`) throw and are caught.
        .define("NDEBUG", None)
        // Lexing speed must not depend on the Rust profile: the C++ is always optimised, and it
        // carries no debug info (the dev profile's would only grow the shared target folder).
        .opt_level(2)
        .debug(false)
        // Keep the upstream compiler warnings separate from Tessera's Rust diagnostics.
        .warnings(false)
        .files(&sources)
        .compile("lexilla");
}
