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
				// The bridge's test-only load refusal (#if DEBUG in bridge/NPEEditorView.mm and in
				// include/NppEngineTesting.h) exists in debug builds only.
				.define("DEBUG", .when(configuration: .debug)),
				// Upstream's release builds define NDEBUG (scintilla/win32/Scintilla.vcxproj:149), so
				// the vendored asserts compile out here too; a debug build keeps them.
				.define("NDEBUG", .when(configuration: .release)),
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
				// Scintilla's and Lexilla's asserts compile out in a release build, as upstream's do
				// (scintilla/win32/Scintilla.vcxproj:149).
				.define("NDEBUG", .when(configuration: .release)),
			],
			linkerSettings: [
				.linkedFramework("Cocoa"),
				.linkedFramework("QuartzCore"),
				.linkedFramework("CoreText"),
			]
		),
		// Notepad++'s compatibility logic — encoding, session XML, languages and styles — behind a
		// pure Objective-C façade (ADR 0002, 0007, 0009).
		.target(
			name: "NppCore",
			path: "Sources/NppCore",
			exclude: [
				// uchardet's statistics tables are generator inputs, not runtime data: the character
				// distribution models are compiled in (CharDistribution.h). README.TXT is documentation.
				"upstream/uchardet/Big5Freq.tab",
				"upstream/uchardet/EUCKRFreq.tab",
				"upstream/uchardet/EUCTWFreq.tab",
				"upstream/uchardet/GB2312Freq.tab",
				"upstream/uchardet/JISFreq.tab",
				"upstream/uchardet/README.TXT",
				// pugixml's licence, vendored byte-identical beside its sources (ADR 0007); not a build input.
				"upstream/pugixml/LICENSE.md",
				// Notepad++'s language and style models, vendored byte-identical (ADR 0009). They are
				// data the app bundle carries and Swift hands to the bridge as bytes, not build inputs.
				"upstream/models/langs.model.xml",
				"upstream/models/stylers.model.xml",
				"upstream/models/DarkModeDefault.xml",
				// Notepad++'s resource script, vendored byte-identical as the input of
				// tools/gen-language-menu.swift (M4a T3); the generated LanguageMenuStrings.h is the build input.
				"upstream/Notepad_plus.rc",
			],
			sources: ["upstream", "compat", "bridge", "session", "editview"],
			publicHeadersPath: "include",
			cSettings: [
				.define("NDEBUG", .when(configuration: .release)),
			],
			cxxSettings: [
				.headerSearchPath("upstream"),
				.headerSearchPath("upstream/MISC/Common"),
				.headerSearchPath("upstream/uchardet"),
				// NppXml.h includes <pugixml.hpp>, as upstream's build does (ADR 0007).
				.headerSearchPath("upstream/pugixml"),
				.headerSearchPath("compat"),
				// The session extract: the bridge reads the C++ side through NppSession.h.
				.headerSearchPath("session"),
				// The languages-and-styles extract (ADR 0009): the bridge reads it through
				// NppParameters.h and ScintillaEditView.h.
				.headerSearchPath("editview"),
				// EncodingMapper.cpp includes Scintilla.h for SC_CP_UTF8; the engine target already
				// vendors Scintilla's public header, so read it there instead of copying it.
				.headerSearchPath("../NppEngine/scintilla/include"),
				// The lexer setup names Lexilla's SCE_* style numbers (SciLexer.h), which the engine
				// target vendors too. Headers only: NppCore never links Lexilla (ADR 0008, ADR 0009).
				.headerSearchPath("../NppEngine/lexilla/include"),
				// MSVC's _stricmp is POSIX strcasecmp, which Notepad++ uses to compare charset names
				// (EncodingMapper.cpp:92). Its only include, <string.h>, declares strcasecmp here.
				.define("_stricmp", to: "strcasecmp"),
				// MSVC's _wcsicmp is POSIX wcscasecmp: both fold case code unit by code unit in the C
				// locale, which is what isInList and Buffer::setFileName compare names with
				// (Common.cpp:346, Buffer.cpp:334-343). <wchar.h> declares it.
				.define("_wcsicmp", to: "wcscasecmp"),
				.define("NDEBUG", .when(configuration: .release)),
			],
		),
		// Swift view of the engine: generated Scintilla constants and a typed editor.
		.target(
			name: "EditorKit",
			dependencies: ["NppEngine", "NppCore"],
			path: "Sources/EditorKit"
		),
		.executableTarget(
			name: "Tessera",
			dependencies: ["EditorKit", "NppEngine", "NppCore"],
			path: "Sources/Tessera",
			swiftSettings: [.defaultIsolation(MainActor.self)]
		),
		.testTarget(
			name: "EditorKitTests",
			dependencies: ["EditorKit", "NppEngine", "NppCore"],
			path: "Tests/EditorKitTests"
		),
		.testTarget(
			name: "TesseraAppTests",
			dependencies: ["Tessera", "EditorKit", "NppEngine", "NppCore"],
			path: "Tests/TesseraAppTests"
		),
	],
	swiftLanguageModes: [.v6],
	cxxLanguageStandard: .cxx20
)
