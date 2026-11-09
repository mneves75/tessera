#!/usr/bin/env swift
// Generates Sources/EditorKit/SciConstants.swift from the vendored upstream headers.
//
//   swift tools/gen-sci-constants.swift [--output <path>] [--check]
//
// Sources, in emission order:
//   * Sources/NppEngine/scintilla/include/Scintilla.iface  — messages (fun/get/set → SCI_*),
//     val constants and evt codes (→ SCN_*)
//   * Sources/NppEngine/scintilla/include/BoostRegexSearch.h — Notepad++'s extra SCFIND_* flags
//   * Sources/NppEngine/lexilla/include/SciLexer.h — SCE_* style numbers
//
// The upstream facer turns a feature name into its constant by upper-casing it and adding the
// prefix only ("SetILexer" → SCI_SETILEXER, "SavePointReached" → SCN_SAVEPOINTREACHED); it never
// inserts underscores. That mapping reproduces every SCI_/SCN_ define in Scintilla.h.
//
// Values are emitted as Int: some flags are unsigned bit patterns (SCFIND_REGEXP_EMPTYMATCH_MASK
// is 0xE0000000), which do not fit Int32, and message numbers/find flags are passed on as
// wParam/lParam anyway.

import Foundation

// MARK: - Paths

let currentDirectory = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
let scriptURL = URL(fileURLWithPath: #filePath)
let resolvedScript = scriptURL.path.hasPrefix("/")
	? scriptURL
	: currentDirectory.appendingPathComponent(scriptURL.path)
let packageRoot = resolvedScript.deletingLastPathComponent().deletingLastPathComponent()

let ifacePath = packageRoot.appendingPathComponent("Sources/NppEngine/scintilla/include/Scintilla.iface")
let boostHeaderPath = packageRoot.appendingPathComponent("Sources/NppEngine/scintilla/include/BoostRegexSearch.h")
let sciLexerHeaderPath = packageRoot.appendingPathComponent("Sources/NppEngine/lexilla/include/SciLexer.h")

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

// MARK: - Reading

func readLines(_ url: URL) -> [String] {
	guard let text = try? String(contentsOf: url, encoding: .utf8) else {
		FileHandle.standardError.write(Data("gen-sci-constants: cannot read \(url.path)\n".utf8))
		exit(1)
	}
	return text.components(separatedBy: .newlines)
}

/// Parses a C integer literal: decimal, hexadecimal or negative decimal.
func parseInteger(_ token: String) -> Int? {
	let text = token.trimmingCharacters(in: .whitespaces)
	if text.hasPrefix("0x") || text.hasPrefix("0X") {
		return Int(text.dropFirst(2), radix: 16)
	}
	if text.hasPrefix("-") {
		if let value = parseInteger(String(text.dropFirst())) {
			return -value
		}
		return nil
	}
	return Int(text)
}

func upperCased(_ name: String) -> String {
	name.uppercased()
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

var messages: [Constant] = []
var values: [Constant] = []
var events: [Constant] = []
var boostFlags: [Constant] = []
var styles: [Constant] = []

var seen: [String: Int] = [:]
var duplicates: [Duplicate] = []

func add(_ constant: Constant, into list: inout [Constant]) {
	if let existing = seen[constant.name] {
		if existing != constant.value {
			duplicates.append(Duplicate(name: constant.name, first: existing, second: constant.value))
		}
		return
	}
	seen[constant.name] = constant.value
	list.append(constant)
}

// fun/get/set → SCI_<UPPER>, val → name as written, evt → SCN_<UPPER>.
for line in readLines(ifacePath) {
	if line.hasPrefix("fun ") || line.hasPrefix("get ") || line.hasPrefix("set ") {
		let fields = line.split(separator: " ", maxSplits: 2, omittingEmptySubsequences: true)
		guard fields.count == 3 else { continue }
		let signature = fields[2]
		guard let equals = signature.firstIndex(of: "=") else { continue }
		let featureName = signature[signature.startIndex..<equals].trimmingCharacters(in: .whitespaces)
		let rest = signature[signature.index(after: equals)...]
		let digits = rest.prefix { $0.isNumber || $0 == "-" }
		guard let value = parseInteger(String(digits)) else { continue }
		add(Constant(name: "SCI_" + upperCased(featureName), value: value), into: &messages)
	} else if line.hasPrefix("val ") {
		let definition = line.dropFirst("val ".count)
		guard let equals = definition.firstIndex(of: "=") else { continue }
		let name = definition[definition.startIndex..<equals].trimmingCharacters(in: .whitespaces)
		let rest = definition[definition.index(after: equals)...]
		let token = rest.prefix { !$0.isWhitespace }
		guard let value = parseInteger(String(token)) else { continue }
		add(Constant(name: name, value: value), into: &values)
	} else if line.hasPrefix("evt ") {
		let fields = line.split(separator: " ", maxSplits: 2, omittingEmptySubsequences: true)
		guard fields.count == 3 else { continue }
		let signature = fields[2]
		guard let equals = signature.firstIndex(of: "=") else { continue }
		let featureName = signature[signature.startIndex..<equals].trimmingCharacters(in: .whitespaces)
		let rest = signature[signature.index(after: equals)...]
		let digits = rest.prefix { $0.isNumber || $0 == "-" }
		guard let value = parseInteger(String(digits)) else { continue }
		add(Constant(name: "SCN_" + upperCased(featureName), value: value), into: &events)
	}
}

// #define SCFIND_* from Notepad++'s Boost header.
for line in readLines(boostHeaderPath) where line.hasPrefix("#define") {
	let fields = line.split(separator: " ", omittingEmptySubsequences: true)
	guard fields.count >= 3, fields[1].hasPrefix("SCFIND_") else { continue }
	guard let value = parseInteger(String(fields[2])) else { continue }
	add(Constant(name: String(fields[1]), value: value), into: &boostFlags)
}

// #define SCE_* from Lexilla. A few entries alias another constant, so resolve by name.
var styleDefinitions: [(name: String, expression: String)] = []
for line in readLines(sciLexerHeaderPath) where line.hasPrefix("#define") {
	let fields = line.split(separator: " ", omittingEmptySubsequences: true)
	guard fields.count >= 3, fields[1].hasPrefix("SCE_") else { continue }
	styleDefinitions.append((name: String(fields[1]), expression: String(fields[2])))
}
var styleValues: [String: Int] = [:]
for definition in styleDefinitions where parseInteger(definition.expression) != nil {
	styleValues[definition.name] = parseInteger(definition.expression)
}
for _ in 0..<4 {
	for definition in styleDefinitions where styleValues[definition.name] == nil {
		if let value = styleValues[definition.expression] {
			styleValues[definition.name] = value
		}
	}
}
for definition in styleDefinitions {
	guard let value = styleValues[definition.name] else {
		FileHandle.standardError.write(
			Data("gen-sci-constants: cannot resolve \(definition.name) = \(definition.expression)\n".utf8))
		exit(1)
	}
	add(Constant(name: definition.name, value: value), into: &styles)
}

if let duplicate = duplicates.first {
	FileHandle.standardError.write(Data("gen-sci-constants: \(duplicate)\n".utf8))
	exit(1)
}

// MARK: - Rendering

func render(_ constants: [Constant], comment: String) -> String {
	var text = "    // \(comment)\n"
	for constant in constants {
		text += "    public static let \(constant.name): Int = \(constant.value)\n"
	}
	return text
}

var output = """
// Generated by tools/gen-sci-constants.swift — do not edit.
//
// Every value comes from the vendored Notepad++ v8.9.9 engine:
//   SCI_*, SC_*, SCFIND_*  Sources/NppEngine/scintilla/include/Scintilla.iface
//   SCFIND_REGEXP_*        Sources/NppEngine/scintilla/include/BoostRegexSearch.h
//   SCE_*                  Sources/NppEngine/lexilla/include/SciLexer.h
// Regenerate with `swift tools/gen-sci-constants.swift`.
//
// Values are Int: some flags are unsigned bit patterns that do not fit Int32.

public enum Sci {

"""
output += render(messages, comment: "Messages and properties (Scintilla.iface fun/get/set).\n")
output += "\n"
output += render(values, comment: "Constants (Scintilla.iface val).\n")
output += "\n"
output += render(events, comment: "Notifications (Scintilla.iface evt).\n")
output += "\n"
output += render(boostFlags, comment: "Notepad++ search flags (BoostRegexSearch.h).\n")
output += "\n"
output += render(styles, comment: "Lexer styles (SciLexer.h).\n")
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
print("wrote \(outputPath.path) — \(messages.count) messages, \(values.count) constants, \(events.count) notifications, \(boostFlags.count) search flags, \(styles.count) styles")
