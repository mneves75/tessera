// swift-tools-version: 6.2
// Tessera — Notepad++ v8.9.9's editing engine (Scintilla 5.6.9 Cocoa, Lexilla 5.5.5, Boost.Regex
// search) built by SwiftPM and hosted in SwiftUI.

import PackageDescription

let package = Package(
	name: "Tessera",
	platforms: [.macOS(.v26)],
	products: [
		.executable(name: "Tessera", targets: ["Tessera"]),
		.library(name: "EditorKit", targets: ["EditorKit"]),
	],
	targets: [
		// C++/Objective-C++ engine: pristine upstream Scintilla, Lexilla and Notepad++'s Boost.Regex
		// integration, plus this repository's compat shims and the Objective-C façade.
		.target(
			name: "NppEngine",
			path: "Sources/NppEngine",
			exclude: [
				// Non-compilable upstream files: documentation, licences and interface definitions,
				// plus the PNG art for Scintilla's cursor and InfoBar resources. build.sh converts
				// that art to the TIFF files the Cocoa layer loads from the app bundle at runtime
				// (scintilla/cocoa/ScintillaView.mm:1254 and InfoBar.mm:85), so it is bundle
				// content, not a build input.
				"lexilla/License.txt",
				"lexilla/version.txt",
				"lexilla/include/LexicalStyles.iface",
				"scintilla/License.txt",
				"scintilla/version.txt",
				"scintilla/include/Scintilla.iface",
				"scintilla/src/SciTE.properties",
				"scintilla/cocoa/res",
			],
			sources: [
				"scintilla/src",
				"scintilla/cocoa",
				"lexilla/lexlib",
				"lexilla/lexers",
				"lexilla/src/Lexilla.cxx",
				"boostregex/BoostRegExSearch.cxx",
				"boostregex/UTF8DocumentIterator.cxx",
				"bridge",
			],
			publicHeadersPath: "include",
			// SwiftPM already compiles Objective-C and Objective-C++ sources with ARC, which is what
			// Scintilla's Cocoa layer (CLANG_ENABLE_OBJC_ARC=YES upstream) requires; no flag needed.
			cSettings: [
				.headerSearchPath("compat"),
			],
			cxxSettings: [
				.headerSearchPath("scintilla/include"),
				.headerSearchPath("scintilla/src"),
				.headerSearchPath("scintilla/cocoa"),
				.headerSearchPath("lexilla/include"),
				.headerSearchPath("lexilla/lexlib"),
				.headerSearchPath("boostregex"),
				.headerSearchPath("compat"),
				// Notepad++'s search integration: Scintilla's own regex compiles out in Document.cxx and
				// boostregex/ supplies CreateRegexSearch. Boost.Regex is used header-only.
				.define("SCI_OWNREGEX"),
				.define("BOOST_REGEX_STANDALONE"),
			],
			linkerSettings: [
				.linkedFramework("Cocoa"),
				.linkedFramework("QuartzCore"),
				.linkedFramework("CoreText"),
			]
		),
		// Swift view of the engine: generated Scintilla constants and a typed editor.
		.target(
			name: "EditorKit",
			dependencies: ["NppEngine"],
			path: "Sources/EditorKit"
		),
		.executableTarget(
			name: "Tessera",
			dependencies: ["EditorKit", "NppEngine"],
			path: "Sources/Tessera",
			swiftSettings: [.defaultIsolation(MainActor.self)]
		),
		.testTarget(
			name: "EditorKitTests",
			dependencies: ["EditorKit", "NppEngine"],
			path: "Tests/EditorKitTests"
		),
	],
	swiftLanguageModes: [.v6],
	cxxLanguageStandard: .cxx20
)
