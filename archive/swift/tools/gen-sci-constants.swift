#!/usr/bin/env swift
// Generates Sources/EditorKit/SciConstants.swift from the vendored Notepad++ v8.9.9 engine.
//
//   swift tools/gen-sci-constants.swift [--output <path>] [--check]
//
// Notepad++ edits Scintilla's headers directly, so Scintilla.iface is *not* the truth (it lacks
// KEYWORDSET_MAX 30, SCI_GETBOOSTREGEXERRMSG 5000, SCN_FOLDINGSTATECHANGED 2081,
// INDIC_EXPLORERLINK 23, SC_SEARCHRESULT_LINEBUFFERMAXLENGTH 2048, and every SCLEX_* identifier).
// The values therefore come from the preprocessed headers:
//
//   clang++ -x c++ -std=c++20 -dM -E  <header>
//
// run with the same include paths and defines as the NppEngine target, which resolves aliases,
// expressions and tabs exactly as the compiler does. The header text is only used to learn which
// macros the header itself declares (the preprocessor also reports every system macro) and in which
// order to emit them.
//
// Values are emitted as Int: some flags are unsigned bit patterns (SCFIND_REGEXP_EMPTYMATCH_MASK is
// 0xE0000000), which do not fit Int32, and message numbers/find flags are passed on as wParam/lParam.

import Foundation

// MARK: - Paths

let currentDirectory = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
let scriptURL = URL(fileURLWithPath: #filePath)
let resolvedScript = scriptURL.path.hasPrefix("/")
	? scriptURL
	: currentDirectory.appendingPathComponent(scriptURL.path)
let packageRoot = resolvedScript.deletingLastPathComponent().deletingLastPathComponent()

let engineRoot = packageRoot.appendingPathComponent("Sources/NppEngine")

/// Include paths and defines mirror the NppEngine target in Package.swift.
let includePaths = [
	"scintilla/include", "scintilla/src", "scintilla/cocoa", "lexilla/include", "lexilla/lexlib",
	"boostregex", "compat",
]
let defines = ["SCI_OWNREGEX", "BOOST_REGEX_STANDALONE"]

struct Header {
	let relativePath: String
	let comment: String
}

let headers = [
	Header(
		relativePath: "scintilla/include/Scintilla.h",
		comment: "Messages, constants and notifications (Scintilla.h, as Notepad++ patches it).\n"),
	Header(
		relativePath: "lexilla/include/SciLexer.h",
		comment: "Lexer identifiers and style numbers (SciLexer.h).\n"),
	Header(
		relativePath: "scintilla/include/BoostRegexSearch.h",
		comment: "Notepad++'s extra search flags (BoostRegexSearch.h).\n"),
]

// MARK: - Arguments

var outputPath = packageRoot.appendingPathComponent("Sources/EditorKit/SciConstants.swift")
var checkOnly = false

var arguments = Array(CommandLine.arguments.dropFirst())
while let argument = arguments.first {
	arguments.removeFirst()
	switch argument {
	case "--output", "-o":
		guard let value = arguments.first else {
			FileHandle.standardError.write(Data("gen-sci-constants: --output needs a path\n".utf8))
			exit(2)
		}
		arguments.removeFirst()
		outputPath = URL(fileURLWithPath: value)
	case "--check":
		checkOnly = true
	default:
		FileHandle.standardError.write(Data("gen-sci-constants: unknown argument \(argument)\n".utf8))
		exit(2)
	}
}

// MARK: - Helpers

func fail(_ message: String) -> Never {
	FileHandle.standardError.write(Data("gen-sci-constants: \(message)\n".utf8))
	exit(1)
}

func readText(_ url: URL) -> String {
	guard let text = try? String(contentsOf: url, encoding: .utf8) else {
		fail("cannot read \(url.path)")
	}
	return text
}

/// Names an object-like macro declared by `header`, in file order. Function-like macros (no space
/// between the name and '(') are not constants and are skipped, as are guards with no value.
func declaredNames(in header: String) -> [String] {
	var names: [String] = []
	var seen = Set<String>()
	for line in header.components(separatedBy: .newlines) {
		let trimmed = line.drop { $0 == " " || $0 == "\t" }
		guard trimmed.hasPrefix("#") else { continue }
		var rest = trimmed.dropFirst().drop { $0 == " " || $0 == "\t" }
		guard rest.hasPrefix("define") else { continue }
		rest = rest.dropFirst("define".count)
		guard rest.first == " " || rest.first == "\t" else { continue }
		rest = rest.drop { $0 == " " || $0 == "\t" }
		let name = String(rest.prefix { $0.isLetter || $0.isNumber || $0 == "_" })
		guard !name.isEmpty, name.first!.isLetter || name.first! == "_" else { continue }
		// A value must follow, separated by whitespace: `#define NAME value`, not `#define NAME(x)`.
		let afterName = rest.dropFirst(name.count)
		guard let firstAfterName = afterName.first, firstAfterName == " " || firstAfterName == "\t"
		else { continue }
		if seen.insert(name).inserted {
			names.append(name)
		}
	}
	return names
}

/// Runs the preprocessor over `header` and returns every macro it ends up with.
func preprocessedDefines(for header: URL) -> [String: String] {
	let process = Process()
	process.executableURL = URL(fileURLWithPath: "/usr/bin/xcrun")
	var clangArguments = [
		"--sdk", "macosx", "clang++", "-x", "c++", "-std=c++20", "-dM", "-E",
	]
	for define in defines {
		clangArguments.append("-D\(define)")
	}
	for includePath in includePaths {
		clangArguments.append("-I\(engineRoot.appendingPathComponent(includePath).path)")
	}
	clangArguments.append(header.path)
	process.arguments = clangArguments

	let output = Pipe()
	let errors = Pipe()
	process.standardOutput = output
	process.standardError = errors
	do {
		try process.run()
	} catch {
		fail("cannot run xcrun clang++: \(error)")
	}
	let data = output.fileHandleForReading.readDataToEndOfFile()
	let errorText = String(decoding: errors.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
	process.waitUntilExit()
	guard process.terminationStatus == 0 else {
		fail("clang++ failed for \(header.lastPathComponent):\n\(errorText)")
	}

	var result: [String: String] = [:]
	for line in String(decoding: data, as: UTF8.self).components(separatedBy: .newlines) {
		guard line.hasPrefix("#define ") else { continue }
		let body = line.dropFirst("#define ".count)
		let name = String(body.prefix { $0.isLetter || $0.isNumber || $0 == "_" })
		guard !name.isEmpty else { continue }
		let value = body.dropFirst(name.count).trimmingCharacters(in: .whitespaces)
		result[name] = value
	}
	return result
}

/// Parses a C integer literal, including hex and u/l suffixes.
func parseInteger(_ token: String) -> Int? {
	var text = token.trimmingCharacters(in: .whitespaces)
	while let last = text.last, "uUlL".contains(last) {
		text.removeLast()
	}
	guard !text.isEmpty else { return nil }
	if text.hasPrefix("0x") || text.hasPrefix("0X") {
		return Int(text.dropFirst(2), radix: 16)
	}
	return Int(text, radix: 10)
}

// MARK: - Collecting

struct Constant {
	let name: String
	let value: Int
}

struct Duplicate: Error, CustomStringConvertible {
	let name: String
	let first: Int
	let second: Int
	var description: String {
		"constant \(name) is defined twice with different values (\(first) and \(second))"
	}
}

var groups: [(comment: String, constants: [Constant])] = []
var seen: [String: Int] = [:]
var duplicates: [Duplicate] = []
var skipped: [String] = []

for header in headers {
	let url = engineRoot.appendingPathComponent(header.relativePath)
	let names = declaredNames(in: readText(url))
	let macros = preprocessedDefines(for: url)

	var constants: [Constant] = []
	for name in names {
		guard let raw = macros[name] else {
			skipped.append("\(name) (not defined by the preprocessor)")
			continue
		}
		// Aliases (`SCE_USER_STYLE_TOTAL_STYLES SCE_USER_STYLE_IDENTIFIER`) reference an earlier
		// constant; -dM reports definitions unexpanded, so resolve them by name.
		var value = parseInteger(raw)
		if value == nil {
			let referenced = raw.trimmingCharacters(in: .whitespaces)
			value = parseInteger(macros[referenced] ?? "") ?? seen[referenced]
		}
		guard let resolved = value else {
			skipped.append("\(name) = \(raw)")
			continue
		}
		if let existing = seen[name] {
			if existing != resolved {
				duplicates.append(Duplicate(name: name, first: existing, second: resolved))
			}
			continue
		}
		seen[name] = resolved
		constants.append(Constant(name: name, value: resolved))
	}
	groups.append((header.comment, constants))
}

if let duplicate = duplicates.first {
	fail("\(duplicate)")
}
if !skipped.isEmpty {
	FileHandle.standardError.write(
		Data("gen-sci-constants: skipped \(skipped.count) non-integer macro(s): \(skipped.joined(separator: ", "))\n".utf8))
}

// MARK: - Rendering

var output = """
// Generated by tools/gen-sci-constants.swift — do not edit.
//
// Values come from the preprocessed vendored Notepad++ v8.9.9 headers (clang++ -dM -E over
// Scintilla.h, SciLexer.h and BoostRegexSearch.h with the NppEngine include paths and
// -DSCI_OWNREGEX -DBOOST_REGEX_STANDALONE), not from Scintilla.iface: Notepad++ patches the headers,
// and the interface definition lacks KEYWORDSET_MAX 30, SCI_GETBOOSTREGEXERRMSG 5000,
// SCN_FOLDINGSTATECHANGED 2081, INDIC_EXPLORERLINK 23, SC_SEARCHRESULT_LINEBUFFERMAXLENGTH 2048
// and the SCLEX_* identifiers.
// Regenerate with `swift tools/gen-sci-constants.swift`.
//
// Values are Int: some flags are unsigned bit patterns that do not fit Int32.

public enum Sci {

"""
for (index, group) in groups.enumerated() {
	output += "    // \(group.comment)"
	for constant in group.constants {
		output += "    public static let \(constant.name): Int = \(constant.value)\n"
	}
	if index != groups.count - 1 {
		output += "\n"
	}
}
output += "}\n"

let outputData = Data(output.utf8)

if checkOnly {
	let existing = (try? Data(contentsOf: outputPath)) ?? Data()
	if existing == outputData {
		print("\(outputPath.lastPathComponent) is up to date")
		exit(0)
	}
	FileHandle.standardError.write(Data("gen-sci-constants: \(outputPath.path) is out of date\n".utf8))
	exit(1)
}

try! FileManager.default.createDirectory(
	at: outputPath.deletingLastPathComponent(), withIntermediateDirectories: true)
try! outputData.write(to: outputPath)
let total = groups.reduce(0) { $0 + $1.constants.count }
print("wrote \(outputPath.path) — \(total) constants from \(headers.count) headers")
