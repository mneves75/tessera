#!/usr/bin/env swift
// Generates Sources/NppCore/editview/LanguageMenuStrings.h from Notepad++'s English Language menu
// (Sources/NppCore/upstream/Notepad_plus.rc, vendored byte-identical; M4a T3, 02-formats/langs.md
// "Names of a language").
//
// `swift tools/gen-language-menu.swift` writes the header; `--check` writes nothing and exits 1 when
// the checked-in header is not exactly what this run would write. The generator is the header's only
// writer and its output is deterministic. The input's SHA-256 is checked against its row in
// upstream.lock before anything is parsed, and a mismatch stops the run.
//
// What is read: every `MENUITEM "<text>", IDM_LANG_<name>` line. Notepad++ answers a menu text with
// GetMenuString(MF_BYCOMMAND) (Notepad_plus.cpp:7360-7404), which returns the item's text as the
// resource wrote it, so the text is copied as is. The file has two Language menus (the flat one and
// the one grouped by letter); a command whose text differs between them stops the run. Any other line
// that names an IDM_LANG_ command, a text with a character outside printable ASCII, or a backslash
// escape also stops it: the header would otherwise hold something this reader did not understand.

import CryptoKit
import Foundation

let scriptPath = URL(fileURLWithPath: #filePath)
let repository = scriptPath.deletingLastPathComponent().deletingLastPathComponent()
let inputRelativePath = "Notepad_plus.rc"
let input = repository.appendingPathComponent("Sources/NppCore/upstream/\(inputRelativePath)")
let lockFile = repository.appendingPathComponent("upstream.lock")
let output = repository.appendingPathComponent("Sources/NppCore/editview/LanguageMenuStrings.h")

func fail(_ message: String) -> Never {
	FileHandle.standardError.write(Data("gen-language-menu: \(message)\n".utf8))
	exit(1)
}

let arguments = Array(CommandLine.arguments.dropFirst())
guard arguments.isEmpty || arguments == ["--check"] else {
	fail("usage: swift tools/gen-language-menu.swift [--check]")
}
let checkOnly = arguments == ["--check"]

// MARK: - Input integrity

/// The hash upstream.lock records for `./Notepad_plus.rc` in its Sources/NppCore/upstream section.
func pinnedHash() -> String {
	guard let text = try? String(contentsOf: lockFile, encoding: .utf8) else {
		fail("cannot read \(lockFile.path)")
	}
	var inSection = false
	for line in text.split(separator: "\n") {
		if line.hasPrefix("#") {
			inSection = line.hasPrefix("# Sources/NppCore/upstream")
			continue
		}
		let fields = line.split(separator: " ", omittingEmptySubsequences: true)
		if inSection, fields.count == 2, fields[1] == "./\(inputRelativePath)" {
			return String(fields[0]).lowercased()
		}
	}
	fail("upstream.lock has no row for ./\(inputRelativePath) in its Sources/NppCore/upstream section")
}

let expectedHash = pinnedHash()
guard let rcData = try? Data(contentsOf: input) else { fail("cannot read \(input.path)") }
let actualHash = SHA256.hash(data: rcData).map { String(format: "%02x", $0) }.joined()
guard actualHash == expectedHash else {
	fail("hash mismatch for \(inputRelativePath): upstream.lock says \(expectedHash), file is \(actualHash)")
}

// MARK: - Parsing

struct Item {
	let command: String
	let text: String
	let line: Int
}

/// `MENUITEM "<text>", IDM_LANG_<NAME>`, with the resource compiler's `""` for a quote inside the text.
let itemPattern = try! NSRegularExpression(
	pattern: #"^\s*MENUITEM\s+"((?:[^"]|"")*)"\s*,\s*(IDM_LANG_[A-Z0-9_]+)\s*$"#)

var items: [Item] = []
var textByCommand: [String: Item] = [:]
// Split on the byte 0x0A, not on a Character: "\r\n" is one grapheme cluster in Swift.
for (index, rawLine) in rcData.split(separator: 0x0A, omittingEmptySubsequences: false).enumerated() {
	let lineNumber = index + 1
	guard var line = String(data: Data(rawLine), encoding: .utf8) else {
		fail("\(inputRelativePath):\(lineNumber) is not UTF-8")
	}
	if line.hasSuffix("\r") { line.removeLast() }
	guard line.contains("IDM_LANG_") else { continue }

	let range = NSRange(line.startIndex..., in: line)
	guard let match = itemPattern.firstMatch(in: line, range: range),
		let textRange = Range(match.range(at: 1), in: line),
		let commandRange = Range(match.range(at: 2), in: line)
	else {
		fail("\(inputRelativePath):\(lineNumber) names an IDM_LANG_ command in a form this generator does not read: \(line)")
	}
	let text = line[textRange].replacingOccurrences(of: "\"\"", with: "\"")
	let command = String(line[commandRange])
	guard text.unicodeScalars.allSatisfy({ $0.value >= 0x20 && $0.value < 0x7F }), !text.contains("\\") else {
		fail("\(inputRelativePath):\(lineNumber): the text of \(command) is not plain printable ASCII: \(text)")
	}

	if let earlier = textByCommand[command] {
		guard earlier.text == text else {
			fail("\(command) reads \"\(earlier.text)\" at line \(earlier.line) and \"\(text)\" at line \(lineNumber)")
		}
		continue
	}
	let item = Item(command: command, text: text, line: lineNumber)
	textByCommand[command] = item
	items.append(item)
}
guard textByCommand["IDM_LANG_TEXT"] != nil else { fail("no IDM_LANG_TEXT item: this is not the Language menu") }

// MARK: - Output

func cString(_ text: String) -> String {
	text.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
}

var header = """
	// Generated by tools/gen-language-menu.swift from Sources/NppCore/upstream/Notepad_plus.rc
	// (sha256 \(expectedHash)). Do not edit: change the generator and run it again.
	//
	// The English text of every Language menu command, in the order the file first names it: what
	// GetMenuString(MF_BYCOMMAND) answers for that command in Notepad++ v8.9.9 (Notepad_plus.cpp:7360-7404).

	#pragma once

	#include "menuCmdID.h"

	struct LanguageMenuItem
	{
		int commandID;
		const wchar_t* text;
	};

	inline constexpr LanguageMenuItem languageMenuItems[] = {

	"""
for item in items {
	header += "\t{ \(item.command), L\"\(cString(item.text))\" },  // Notepad_plus.rc:\(item.line)\n"
}
header += "};\n"
let generated = Data(header.utf8)

if checkOnly {
	guard let current = try? Data(contentsOf: output) else { fail("\(output.path) is missing") }
	guard current == generated else {
		fail("\(output.path) is not the generator's output; run swift tools/gen-language-menu.swift")
	}
	print("gen-language-menu: \(items.count) commands, header is current")
} else {
	do {
		try generated.write(to: output, options: .atomic)
	} catch {
		fail("cannot write \(output.path): \(error.localizedDescription)")
	}
	print("gen-language-menu: wrote \(items.count) commands to \(output.path)")
}
