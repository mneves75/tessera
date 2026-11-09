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
				// Non-compilable upstream files: documentation, licences, interface definitions and
				// the InfoBar cursor images (this Scintilla looks for .tiff resources; the vendored
				// copies are .png and no Cocoa source reads them).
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
				// Scintilla's Cocoa layer is written for ARC (its Xcode project sets
				// CLANG_ENABLE_OBJC_ARC=YES). Only Objective-C translation units are affected.
				.unsafeFlags(["-fobjc-arc"]),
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
