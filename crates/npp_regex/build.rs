//! Compiles Notepad++'s Boost regex wrapper (`upstream/boostregex`, Notepad++ v8.9.9 with
//! Tessera's bounded-substitution and thread-local safety patches and Boost.Regex headers) and
//! Scintilla's `UniConversion.cxx` against the stand-in headers in `standin/` and the bridge in
//! `bridge/` (ADR 0013).

fn main() {
    println!("cargo:rerun-if-changed=upstream");
    println!("cargo:rerun-if-changed=standin");
    println!("cargo:rerun-if-changed=bridge");

    cc::Build::new()
        .cpp(true)
        // The archived build's cxxLanguageStandard (its Package.swift, tag v0.5.0).
        .std("c++20")
        .include("standin")
        .include("upstream/scintilla/include")
        .include("upstream/scintilla/src")
        .include("upstream/boostregex")
        // `ScintillaTypes.h` uses `intptr_t` and `uintptr_t` without `<cstdint>`, which MSVC and
        // libc++ reach through other headers and libstdc++ (Linux) does not: it comes first, and
        // the vendored bytes stay Notepad++'s.
        .flag("-include")
        .flag("cstdint")
        // Notepad++'s defines for this code (boostregex/nppSpecifics.mak:18), and NDEBUG as its
        // release builds have it (scintilla/win32/Scintilla.vcxproj:149): PLATFORM_ASSERT and
        // Boost's asserts compile out instead of aborting.
        .define("SCI_OWNREGEX", None)
        .define("BOOST_REGEX_STANDALONE", None)
        // Standalone Regex parses object_cache.hpp before boost/config.hpp.
        // Enable its mutex before the first include, even on threaded hosts.
        .define("BOOST_HAS_THREADS", Some(""))
        .define("NDEBUG", None)
        // Optimized in every profile: Boost's complexity limit counts states, not time, so an
        // unoptimized build takes many times longer to give up on a catastrophic pattern.
        .opt_level(2)
        // Vendored code is compiled as Notepad++ ships it; its warnings are not ours to fix.
        .warnings(false)
        .file("upstream/boostregex/BoostRegExSearch.cxx")
        .file("upstream/boostregex/UTF8DocumentIterator.cxx")
        .file("upstream/scintilla/src/UniConversion.cxx")
        .file("bridge/npp_regex.cpp")
        .compile("npp_regex");
}
