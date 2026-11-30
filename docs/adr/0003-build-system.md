# ADR 0003 — SwiftPM is the only build system

Status: accepted, 2026-11-09.

**Superseded by [ADR 0011](0011-rust-on-zed.md), 2026-11-15** (Tessera moved to Rust on Zed; the Swift build was in `archive/swift/`, removed in 0.6.0; see tag `v0.5.0`). The behavior requirements it served stay in `docs/spec/`.

## Decision

One `Package.swift` builds everything: `NppEngine` (C++/Objective-C++ target with explicit
sources, defines `SCI_OWNREGEX` and `BOOST_REGEX_STANDALONE`, C++20), `EditorKit` and later
`NppCore` and the app. `build.sh` wraps the release binary into `Tessera.app`, signs it, and
installs it to `~/Applications`. One pinned toolchain (Swift 6.4.2 / Xcode 27.2 at the time of
writing) is the baseline; others are tested separately. An XcodeGen project is added only when
the app needs an extension, widgets or App Intents (milestone M9).

## Why

A single source list and a single dependency graph; Xcode opens `Package.swift` directly.
SwiftPM supports C, C++ and Objective-C++ targets with defines and header paths.

## Rejected: Xcode project + CMake for the native libraries

GPT-6 Astra preferred it, to reuse Nextpad++'s working CMake build. Two build systems need a
bridge step that must track native source changes correctly, and duplicate source lists drift.

## Nextpad++ delta

Nextpad++ builds with CMake (`CMakeLists.txt`, 491 lines). Its build knowledge (defines, Cocoa
sources) is reused as reference, not as a build system.
