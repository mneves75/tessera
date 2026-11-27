#!/usr/bin/env swift
// Generates Sources/NppCore/compat/codepages/CodePageTables.{h,cpp} from the pinned tables in
// tools/codepages/sources (docs/spec/05-encodings.md, ENC-CP-1).
//
// Run it with `swift tools/gen-codepages.swift`; it is the only writer of the generated files and
// its output is deterministic, so a second run leaves the tree unchanged. Every input's SHA-256 is
// checked against tools/codepages/SOURCES.md before anything is parsed, and a mismatch stops the
// run: the tables are evidence, not editable data.
//
// Input formats (see tools/codepages/SOURCES.md and WindowsBestFit/readme.txt):
//   - Microsoft WindowsBestFit/bestfit<cp>.txt: sections CODEPAGE, CPINFO, MBTABLE, DBCSRANGE +
//     DBCSTABLE per lead byte, WCTABLE, ENDCODEPAGE. Files are in their own code page, so they are
//     read as bytes (latin-1) and everything after ';' is ignored.
//   - unicode.org "Format A": `0xXX<tab>0xUUUU<tab>#name`, with `#UNDEFINED` for unassigned bytes
//     and an absent mapping record for bytes the file does not list.
//   - 51949 is derived from 949 (single bytes 00-7F, lead and trail A1-FE); 28591-28605 name the
//     ISO 8859 file of the same part; 20866/21866 the KOI8 files; 10007 the Apple Cyrillic file.

import CryptoKit
import Foundation

// MARK: - Repository layout

let scriptPath = URL(fileURLWithPath: #filePath)
let repository = scriptPath.deletingLastPathComponent().deletingLastPathComponent()
let sourceRoot = repository.appendingPathComponent("tools/codepages/sources")
let sourcesList = repository.appendingPathComponent("tools/codepages/SOURCES.md")
let outputDirectory = repository.appendingPathComponent("Sources/NppCore/compat/codepages")

func fail(_ message: String) -> Never {
	FileHandle.standardError.write(Data("gen-codepages: \(message)\n".utf8))
	exit(1)
}

// MARK: - Source integrity

/// The `path | url | sha256` rows of SOURCES.md: the first backticked cell is the file, and the
/// cell that is 64 hex digits is its hash.
func pinnedHashes() -> [String: String] {
	guard let text = try? String(contentsOf: sourcesList, encoding: .utf8) else {
		fail("cannot read \(sourcesList.path)")
	}
	var hashes: [String: String] = [:]
	for line in text.split(whereSeparator: { $0 == "\n" || $0 == "\r" }) {
		let cells = line.split(separator: "|").map {
			$0.trimmingCharacters(in: .whitespacesAndNewlines)
		}
		guard
			let pathCell = cells.first(where: { $0.hasPrefix("`") && $0.hasSuffix("`") && $0.contains("/") }),
			let hash = cells.map({ $0.trimmingCharacters(in: CharacterSet(charactersIn: "`")) })
				.first(where: { $0.count == 64 && $0.allSatisfy { $0.isHexDigit } })
		else {
			continue
		}
		hashes[String(pathCell.dropFirst().dropLast())] = hash.lowercased()
	}
	guard !hashes.isEmpty else { fail("SOURCES.md lists no files") }
	return hashes
}

let pinned = pinnedHashes()

func verifySources() {
	for (path, expected) in pinned.sorted(by: { $0.key < $1.key }) {
		let url = sourceRoot.appendingPathComponent(path)
		guard let data = try? Data(contentsOf: url) else { fail("missing source \(path)") }
		let actual = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
		guard actual == expected else {
			fail("hash mismatch for \(path): SOURCES.md says \(expected), file is \(actual)")
		}
	}
}

// MARK: - Model

struct CodePage {
	let number: UInt32
	let isDBCS: Bool
	let mbDefault: UInt8
	let wcDefault: UInt16
	/// 256 entries; -1 = unassigned.
	var mb: [Int]
	/// 65536 entries indexed by `lead << 8 | trail`; -1 = unassigned. Empty for single-byte pages.
	var dbcs: [Int]
	/// UTF-16 unit -> 16-bit value (lead<<8|trail, or a single byte when 0x00XX). Sorted by unit.
	var wc: [(unit: UInt16, value: UInt16)]
	/// The bytes the DBCSRANGE records name as lead bytes, sorted. A lead byte stays a lead byte even
	/// when the file assigns no trail to it (ENC-CP-1: "DBCS lead bytes come from the DBCSRANGE
	/// sections"), so this is not derived from `dbcs`.
	var leads: [Int]
}

extension CodePage {
	/// The inverse of the byte tables: WC -> MB, lowest byte wins on a duplicate (Format A has no
	/// best fit, so the reverse direction is exactly this).
	static func inverseWCTable(mb: [Int], dbcs: [Int], isDBCS: Bool) -> [(unit: UInt16, value: UInt16)] {
		var byUnit: [UInt16: UInt16] = [:]
		for byte in 0..<256 where mb[byte] >= 0 {
			let unit = UInt16(mb[byte])
			let value = UInt16(byte)
			if let existing = byUnit[unit], existing <= value { continue }
			byUnit[unit] = value
		}
		if isDBCS {
			for index in 0..<65536 where dbcs[index] >= 0 {
				let unit = UInt16(dbcs[index])
				let value = UInt16(index)
				if let existing = byUnit[unit], existing <= value { continue }
				byUnit[unit] = value
			}
		}
		return byUnit.sorted { $0.key < $1.key }.map { (unit: $0.key, value: $0.value) }
	}
}

// MARK: - WindowsBestFit parser

/// A non-blank line split into fields, with its raw text so a section header's comment is readable.
struct SourceLine {
	let fields: [Substring]
	let raw: String
}

/// Reads a file as bytes: these files are in their own code page and contain bytes that are not
/// valid UTF-8 (a stray NEL, for one). latin-1 maps every byte to exactly one character.
func bestFitLines(_ url: URL) -> [SourceLine] {
	guard let data = try? Data(contentsOf: url) else { fail("cannot read \(url.path)") }
	var lines: [SourceLine] = []
	// Split on the byte 0x0A, not on a Character: "\r\n" is a single grapheme cluster, so splitting
	// a String on "\n" would leave a CRLF file as one line.
	for rawLine in data.split(separator: 0x0A, omittingEmptySubsequences: false) {
		guard let text = String(bytes: rawLine, encoding: .isoLatin1) else {
			fail("cannot decode a line of \(url.path) as bytes")
		}
		let withoutComment = text.split(separator: ";", maxSplits: 1, omittingEmptySubsequences: false)[0]
		let fields = withoutComment.split(whereSeparator: {
			$0 == " " || $0 == "\t" || $0 == "\r" || $0 == "\u{85}"
		})
		if !fields.isEmpty {
			lines.append(SourceLine(fields: fields, raw: text))
		}
	}
	return lines
}

func hex(_ field: Substring) -> UInt32 {
	let text = field.lowercased().hasPrefix("0x") ? field.dropFirst(2) : field
	guard let value = UInt32(text, radix: 16) else { fail("not a hex field: \(field)") }
	return value
}

func decimal(_ field: Substring) -> Int {
	guard let value = Int(field) else { fail("not a decimal field: \(field)") }
	return value
}

func parseBestFit(_ url: URL) -> CodePage {
	let lines = bestFitLines(url)
	let name = url.lastPathComponent
	var codePage: UInt32 = 0
	var isDBCS = false
	var mbDefault: UInt8 = 0x3f
	var wcDefault: UInt16 = 0x003f
	var mb = [Int](repeating: -1, count: 256)
	var dbcs = [Int](repeating: -1, count: 65536)
	var wc: [(unit: UInt16, value: UInt16)] = []
	// Section state: what the next records mean, how many are left, and which lead byte is next.
	var section = ""
	var pending = 0
	var leadRanges: [(low: Int, high: Int)] = []
	var previousLead = -1
	var rangesLeft = 0
	var leadCursor = 0

	for line in lines {
		let fields = line.fields
		switch fields[0] {
		case "CODEPAGE":
			// A decimal number, unlike every other field in these files.
			codePage = UInt32(decimal(fields[1]))
			section = ""
		case "CPINFO":
			isDBCS = fields[1] == "2"
			mbDefault = UInt8(truncatingIfNeeded: hex(fields[2]))
			wcDefault = UInt16(truncatingIfNeeded: hex(fields[3]))
			section = ""
		case "DBCSRANGE":
			// The header names the number of (low, high) lead byte ranges that follow it.
			rangesLeft = decimal(fields[1])
			leadRanges = []
			section = "DBCSRANGE"
			pending = 0
			leadCursor = 0
		case "DBCSTABLE":
			// The lead byte is assigned by ascending order across the ranges, and the comment names
			// it too. They agree except in bestfit932.txt, which declares two lead byte ranges but
			// writes only the first (0x81-0x9f) while its 60 DBCSTABLE comments run on to 0xfc: there
			// the comment is the only complete description, so it is accepted when the declared
			// ranges have run out and it continues the sequence.
			let ordered = orderedLeadByte(at: leadCursor, ranges: leadRanges)
			let commented = commentedLeadByte(line.raw)
			let lead: Int
			switch (ordered, commented) {
			case let (ordered?, commented?):
				guard ordered == commented else {
					fail("\(name): DBCSTABLE comment says lead byte \(String(commented, radix: 16)), the ascending order says \(String(ordered, radix: 16))")
				}
				lead = ordered
			case let (ordered?, nil):
				lead = ordered
			case let (nil, commented?):
				guard commented > previousLead else {
					fail("\(name): DBCSTABLE lead byte \(String(commented, radix: 16)) does not continue the sequence")
				}
				lead = commented
			case (nil, nil):
				fail("\(name): DBCSTABLE without a lead byte range or a comment")
			}
			previousLead = lead
			leadCursor += 1
			pending = decimal(fields[1])
			section = "DBCSTABLE:\(lead)"
		case "MBTABLE":
			pending = decimal(fields[1])
			section = "MBTABLE"
		case "WCTABLE":
			pending = decimal(fields[1])
			section = "WCTABLE"
		case "ENDCODEPAGE":
			section = ""
		default:
			switch section {
			case "MBTABLE":
				guard pending > 0 else { break }
				pending -= 1
				mb[Int(hex(fields[0]))] = Int(hex(fields[1]))
			case "WCTABLE":
				guard pending > 0 else { break }
				pending -= 1
				wc.append((UInt16(truncatingIfNeeded: hex(fields[0])), UInt16(truncatingIfNeeded: hex(fields[1]))))
			case "DBCSRANGE":
				guard rangesLeft > 0 else { break }
				rangesLeft -= 1
				leadRanges.append((Int(hex(fields[0])), Int(hex(fields[1]))))
			case let code where code.hasPrefix("DBCSTABLE:"):
				if pending > 0 {
					pending -= 1
					let lead = Int(code.dropFirst("DBCSTABLE:".count))!
					dbcs[lead << 8 | Int(hex(fields[0]))] = Int(hex(fields[1]))
					break
				}
				// A finished DBCSTABLE section can be followed by the next lead byte range record
				// instead of the DBCSTABLE header that range belongs to: bestfit932.txt writes its
				// second range (0xe0 0xfc) that way, after 0x9f's last trail.
				guard rangesLeft > 0, fields.count == 2,
					fields[0].lowercased().hasPrefix("0x"), fields[1].lowercased().hasPrefix("0x")
				else {
					break
				}
				rangesLeft -= 1
				leadRanges.append((Int(hex(fields[0])), Int(hex(fields[1]))))
			default:
				break
			}
		}
	}

	guard codePage != 0 else { fail("no CODEPAGE record in \(name)") }
	wc.sort { $0.unit < $1.unit }
	guard rangesLeft == 0 else {
		fail("\(name): \(rangesLeft) declared lead byte range(s) are missing")
	}
	var leads: [Int] = []
	for range in leadRanges {
		leads.append(contentsOf: range.low...range.high)
	}
	return CodePage(
		number: codePage, isDBCS: isDBCS, mbDefault: mbDefault, wcDefault: wcDefault, mb: mb,
		dbcs: isDBCS ? dbcs : [], wc: wc, leads: isDBCS ? leads : [])
}

/// The lead byte a DBCSTABLE belongs to by the ascending order across the declared ranges, or nil
/// once those ranges are used up.
private func orderedLeadByte(at offset: Int, ranges: [(low: Int, high: Int)]) -> Int? {
	var remaining = offset
	for range in ranges {
		let count = range.high - range.low + 1
		if remaining < count {
			return range.low + remaining
		}
		remaining -= count
	}
	return nil
}

/// `; LeadByte = 0x81`, when the comment carries it.
private func commentedLeadByte(_ raw: String) -> Int? {
	guard let marker = raw.range(of: "LeadByte") else { return nil }
	guard let prefix = raw[marker.upperBound...].range(of: "0x") else { return nil }
	let digits = raw[prefix.upperBound...].prefix { $0.isHexDigit }
	guard !digits.isEmpty, let value = Int(digits, radix: 16) else { return nil }
	return value
}

// MARK: - Format A parser

func parseFormatA(_ url: URL, codePage: UInt32) -> CodePage {
	guard let data = try? Data(contentsOf: url) else { fail("cannot read \(url.path)") }
	var mb = [Int](repeating: -1, count: 256)
	for rawLine in data.split(separator: 0x0A, omittingEmptySubsequences: false) {
		let line = (String(bytes: rawLine, encoding: .isoLatin1) ?? "")
			.trimmingCharacters(in: .whitespacesAndNewlines)
		guard !line.isEmpty, !line.hasPrefix("#") else { continue }
		let fields = line.split(whereSeparator: { $0 == "\t" || $0 == " " }).map(String.init)
		guard let first = fields.first, first.lowercased().hasPrefix("0x") else { continue }
		let byte = Int(first.dropFirst(2), radix: 16) ?? -1
		guard byte >= 0, byte < 256 else { continue }
		// A record with no second field, or `#UNDEFINED`, is an unassigned byte.
		guard fields.count >= 2, !fields[1].hasPrefix("#"), fields[1].lowercased().hasPrefix("0x") else {
			continue
		}
		mb[byte] = Int(fields[1].dropFirst(2), radix: 16) ?? -1
	}
	return CodePage(
		number: codePage, isDBCS: false, mbDefault: 0x3f, wcDefault: 0x003f, mb: mb, dbcs: [],
		wc: CodePage.inverseWCTable(mb: mb, dbcs: [], isDBCS: false), leads: [])
}

// MARK: - The 46 code pages of Notepad++'s Encoding menu

let bestFitPages: [(codePage: UInt32, file: String)] = [
	(874, "WindowsBestFit/bestfit874.txt"),
	(932, "WindowsBestFit/bestfit932.txt"),
	(936, "WindowsBestFit/bestfit936.txt"),
	(949, "WindowsBestFit/bestfit949.txt"),
	(950, "WindowsBestFit/bestfit950.txt"),
	(1250, "WindowsBestFit/bestfit1250.txt"),
	(1251, "WindowsBestFit/bestfit1251.txt"),
	(1252, "WindowsBestFit/bestfit1252.txt"),
	(1253, "WindowsBestFit/bestfit1253.txt"),
	(1254, "WindowsBestFit/bestfit1254.txt"),
	(1255, "WindowsBestFit/bestfit1255.txt"),
	(1256, "WindowsBestFit/bestfit1256.txt"),
	(1257, "WindowsBestFit/bestfit1257.txt"),
	(1258, "WindowsBestFit/bestfit1258.txt"),
]

let formatAPages: [(codePage: UInt32, file: String)] = [
	(437, "PC/CP437.TXT"), (720, "derived/CP720.TXT"), (737, "PC/CP737.TXT"),
	(775, "PC/CP775.TXT"), (850, "PC/CP850.TXT"), (852, "PC/CP852.TXT"), (855, "PC/CP855.TXT"),
	(857, "PC/CP857.TXT"), (858, "derived/CP858.TXT"), (860, "PC/CP860.TXT"), (861, "PC/CP861.TXT"),
	(862, "PC/CP862.TXT"), (863, "PC/CP863.TXT"), (865, "PC/CP865.TXT"), (866, "PC/CP866.TXT"),
	(869, "PC/CP869.TXT"),
	(28591, "ISO8859/8859-1.TXT"), (28592, "ISO8859/8859-2.TXT"), (28593, "ISO8859/8859-3.TXT"),
	(28594, "ISO8859/8859-4.TXT"), (28595, "ISO8859/8859-5.TXT"), (28596, "ISO8859/8859-6.TXT"),
	(28597, "ISO8859/8859-7.TXT"), (28598, "ISO8859/8859-8.TXT"), (28599, "ISO8859/8859-9.TXT"),
	(28603, "ISO8859/8859-13.TXT"), (28604, "ISO8859/8859-14.TXT"), (28605, "ISO8859/8859-15.TXT"),
	(20866, "MISC/KOI8-R.TXT"), (21866, "MISC/KOI8-U.TXT"), (10007, "APPLE/CYRILLIC.TXT"),
]

// MARK: - Build

verifySources()

var tables: [CodePage] = []
for entry in bestFitPages {
	tables.append(parseBestFit(sourceRoot.appendingPathComponent(entry.file)))
}
for entry in formatAPages {
	tables.append(parseFormatA(sourceRoot.appendingPathComponent(entry.file), codePage: entry.codePage))
}

// Windows 10007 (Mac Cyrillic) maps the control characters 0x00-0x1F and DEL (0x7F) to themselves;
// the Apple file starts at 0x20 and stops at 0x7E.
if let index = tables.firstIndex(where: { $0.number == 10007 }) {
	var table = tables[index]
	for byte in 0x00..<0x20 {
		table.mb[byte] = byte
	}
	table.mb[0x7F] = 0x7F
	let inverse = CodePage.inverseWCTable(mb: table.mb, dbcs: [], isDBCS: false)
	table = CodePage(
		number: table.number, isDBCS: false, mbDefault: table.mbDefault, wcDefault: table.wcDefault,
		mb: table.mb, dbcs: [], wc: inverse, leads: [])
	tables[index] = table
}

// 51949 (EUC-KR): 949's tables restricted to single bytes 00-7F and lead/trail A1-FE, round trip.
if let korean = tables.first(where: { $0.number == 949 }) {
	var mb = [Int](repeating: -1, count: 256)
	for byte in 0x00...0x7F {
		mb[byte] = korean.mb[byte]
	}
	var dbcs = [Int](repeating: -1, count: 65536)
	for lead in 0xA1...0xFE {
		for trail in 0xA1...0xFE where korean.dbcs[lead << 8 | trail] >= 0 {
			dbcs[lead << 8 | trail] = korean.dbcs[lead << 8 | trail]
		}
	}
	tables.append(
		CodePage(
			number: 51949, isDBCS: true, mbDefault: 0x3f, wcDefault: 0x003f, mb: mb, dbcs: dbcs,
			wc: CodePage.inverseWCTable(mb: mb, dbcs: dbcs, isDBCS: true),
			leads: Array(0xA1...0xFE)))
}

tables.sort { $0.number < $1.number }
guard tables.count == 46 else { fail("expected 46 code pages, built \(tables.count)") }

// MARK: - Emit

func hex4(_ value: UInt16) -> String { String(format: "0x%04x", value) }
func hex2(_ value: UInt8) -> String { String(format: "0x%02x", value) }

func emit(_ numbers: [String], perLine: Int, indent: String) -> String {
	var out = ""
	for start in stride(from: 0, to: numbers.count, by: perLine) {
		let end = min(start + perLine, numbers.count)
		out += indent + numbers[start..<end].joined(separator: ", ") + ",\n"
	}
	return out
}

var header = """
	// Generated by tools/gen-codepages.swift from tools/codepages/sources (see SOURCES.md).
	// Do not edit: change the generator or the pinned sources and run it again.
	//
	// One table per Win32 code page, as docs/spec/05-encodings.md (ENC-CP-1) describes them: the
	// CPINFO defaults, the byte -> UTF-16 table, the DBCS lead bytes and lead/trail table, and the
	// UTF-16 -> byte table (Microsoft's WCTABLE for the Windows code pages, which carries best fit;
	// the inverse of the byte table for the unicode.org ones). Units are UTF-16 code units, the
	// same thing Windows' wchar_t holds.

	#pragma once

	#include <cstddef>
	#include <cstdint>

	namespace tessera::codepages
	{
	/// One UTF-16 unit and the bytes it becomes: `value`'s high byte is the lead byte, and 0 means a
	/// single byte in its low byte.
	struct WcMapping
	{
		uint16_t unit;
		uint16_t value;
	};

	struct CodePageTable
	{
		uint32_t codePage;
		/// 1 for a double byte code page (DBCSRANGE present), 0 otherwise.
		uint8_t isDBCS;
		/// The byte written for a code point the code page cannot represent (CPINFO field 2).
		uint8_t mbDefault;
		/// The UTF-16 unit written for an invalid or unassigned byte sequence (CPINFO field 3).
		uint16_t wcDefault;
		/// 32 bytes, bit set = the byte has a MBTABLE record.
		const uint8_t *mbAssigned;
		/// 256 UTF-16 units; index only valid where mbAssigned says so.
		const uint16_t *mb;
		/// 256 flags: 1 when the byte starts a two-byte sequence.
		const uint8_t *leadBytes;
		/// 65,536 entries indexed by lead << 8 | trail, or nullptr. 0 = unassigned; index 0 is never
		/// used because 0x00 is not a lead byte, so the real 0x0000 mapping is unambiguous.
		const uint16_t *dbcs;
		/// UTF-16 -> bytes, ascending by unit.
		const WcMapping *wc;
		size_t wcCount;
	};

	extern const CodePageTable kCodePageTables[];
	extern const size_t kCodePageTableCount;

	/// The table for a Win32 code page, or nullptr when this build has none.
	const CodePageTable *find(uint32_t codePage);
	}

	"""

var body = """
	// Generated by tools/gen-codepages.swift from tools/codepages/sources (see SOURCES.md).
	// Do not edit: change the generator or the pinned sources and run it again.

	#include "CodePageTables.h"

	namespace tessera::codepages
	{
	namespace
	{

	"""

for table in tables {
	let name = "\(table.number)"
	var assigned = [UInt8](repeating: 0, count: 32)
	for byte in 0..<256 where table.mb[byte] >= 0 {
		assigned[byte / 8] |= UInt8(1 << (byte % 8))
	}
	body += "const uint8_t kMbAssigned\(name)[32] = {\n"
	body += emit(assigned.map(hex2), perLine: 8, indent: "\t")
	body += "};\n\n"

	body += "const uint16_t kMb\(name)[256] = {\n"
	body += emit((0..<256).map { table.mb[$0] >= 0 ? hex4(UInt16(table.mb[$0])) : "0x0000" }, perLine: 16, indent: "\t")
	body += "};\n\n"

	var leadFlags = [UInt8](repeating: 0, count: 256)
	for lead in table.leads { leadFlags[lead] = 1 }
	body += "const uint8_t kLeads\(name)[256] = {\n"
	body += emit(leadFlags.map { $0 == 0 ? "0" : "1" }, perLine: 32, indent: "\t")
	body += "};\n\n"

	if table.isDBCS {
		body += "const uint16_t kDbcs\(name)[65536] = {\n"
		body += emit((0..<65536).map { table.dbcs[$0] >= 0 ? hex4(UInt16(table.dbcs[$0])) : "0x0000" }, perLine: 16, indent: "\t")
		body += "};\n\n"
	}

	body += "const WcMapping kWc\(name)[] = {\n"
	body += emit(table.wc.map { "{\(hex4($0.unit)), \(hex4($0.value))}" }, perLine: 8, indent: "\t")
	body += "};\n\n"
}

body += "\t}  // namespace\n\n"

body += "const CodePageTable kCodePageTables[] = {\n"
for table in tables {
	let name = "\(table.number)"
	let dbcs = table.isDBCS ? "kDbcs\(name)" : "nullptr"
	body += "\t{\(table.number)u, \(table.isDBCS ? 1 : 0), \(hex2(table.mbDefault)), \(hex4(table.wcDefault)), kMbAssigned\(name), kMb\(name), kLeads\(name), \(dbcs), kWc\(name), \(table.wc.count)},\n"
}
body += "};\n\n"
body += "const size_t kCodePageTableCount = sizeof(kCodePageTables) / sizeof(kCodePageTables[0]);\n\n"
body += """
	const CodePageTable *find(uint32_t codePage)
	{
		for (size_t i = 0; i < kCodePageTableCount; ++i)
		{
			if (kCodePageTables[i].codePage == codePage)
				return &kCodePageTables[i];
		}
		return nullptr;
	}
	}

	"""

do {
	try FileManager.default.createDirectory(at: outputDirectory, withIntermediateDirectories: true)
	try header.write(
		to: outputDirectory.appendingPathComponent("CodePageTables.h"), atomically: true, encoding: .utf8)
	try body.write(
		to: outputDirectory.appendingPathComponent("CodePageTables.cpp"), atomically: true, encoding: .utf8)
} catch {
	fail("cannot write the generated files: \(error)")
}

// A short summary on stdout, so a run says what it built without being read line by line.
print("gen-codepages: verified \(pinned.count) sources")
for table in tables {
	print("  \(table.number): \(table.isDBCS ? "DBCS" : "SBCS"), \(table.wc.count) wide mappings, \(table.leads.count) lead bytes")
}
print("gen-codepages: wrote \(outputDirectory.path)/CodePageTables.{h,cpp}")
