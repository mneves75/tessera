//! Compiles Notepad++'s vendored uchardet (`upstream/`, identical to
//! `PowerEditor/src/uchardet` at v8.9.9 except the `nsSMState` correction in the portability
//! ledger). The `*.tab` files and `README.TXT` are not build
//! inputs: the distribution tables are compiled in through `CharDistribution.h`.

use std::path::PathBuf;

fn main() {
    let upstream = PathBuf::from("upstream");
    println!("cargo:rerun-if-changed=upstream");

    let mut sources: Vec<PathBuf> = std::fs::read_dir(&upstream)
        .expect("upstream/ is readable")
        .map(|entry| entry.expect("upstream/ entry is readable").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "cpp"))
        .collect();
    sources.sort();

    cc::Build::new()
        .cpp(true)
        // The archived build's cxxLanguageStandard (its Package.swift, tag v0.5.0).
        .std("c++20")
        .include(&upstream)
        // `nsCharSetProber.cpp` uses `uintptr_t` without `<cstdint>`, which MSVC and libc++ reach
        // through other headers and libstdc++ (Linux) does not: it comes first, and the vendored
        // bytes stay Notepad++'s.
        .flag("-include")
        .flag("cstdint")
        // Vendored code is compiled as Notepad++ ships it; its warnings are not ours to fix.
        .warnings(false)
        .files(&sources)
        .compile("uchardet");
}
