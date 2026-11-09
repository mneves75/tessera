import Foundation
import NppCore

/// One entry of Encoding > Character sets.
public struct CodePageEntry: Sendable, Hashable, Identifiable {
	/// The menu label, exactly as Notepad_plus.rc spells it.
	public let label: String
	/// The Win32 code page the label stands for (EncodingMapper.cpp).
	public let codePage: Int

	public var id: Int { codePage }
}

/// One submenu of Encoding > Character sets.
public struct CodePageGroup: Sendable, Hashable, Identifiable {
	public let name: String
	public let entries: [CodePageEntry]

	public var id: String { name }
}

/// Notepad++'s Encoding menu catalogue.
///
/// The groups, their order and every label come from Notepad_plus.rc:876-995 (v8.9.9). The code
/// page a label maps to comes from Notepad++'s own table in the vendored EncodingMapper.cpp, reached
/// through the façade, never from a second hand-written table: `encoding(for:)` is the only route.
public enum EncodingCatalog {
	public static let groups: [CodePageGroup] = [
		CodePageGroup(name: "Arabic", entries: [
			CodePageEntry(label: "ISO 8859-6", codePage: 28596),
			CodePageEntry(label: "OEM 720", codePage: 720),
			CodePageEntry(label: "Windows-1256", codePage: 1256),
		]),
		CodePageGroup(name: "Baltic", entries: [
			CodePageEntry(label: "ISO 8859-4", codePage: 28594),
			CodePageEntry(label: "ISO 8859-13", codePage: 28603),
			CodePageEntry(label: "OEM 775", codePage: 775),
			CodePageEntry(label: "Windows-1257", codePage: 1257),
		]),
		CodePageGroup(name: "Celtic", entries: [
			CodePageEntry(label: "ISO 8859-14", codePage: 28604)
		]),
		CodePageGroup(name: "Cyrillic", entries: [
			CodePageEntry(label: "ISO 8859-5", codePage: 28595),
			CodePageEntry(label: "KOI8-R", codePage: 20866),
			CodePageEntry(label: "KOI8-U", codePage: 21866),
			CodePageEntry(label: "Macintosh", codePage: 10007),
			CodePageEntry(label: "OEM 855", codePage: 855),
			CodePageEntry(label: "OEM 866", codePage: 866),
			CodePageEntry(label: "Windows-1251", codePage: 1251),
		]),
		CodePageGroup(name: "Central European", entries: [
			CodePageEntry(label: "OEM 852", codePage: 852),
			CodePageEntry(label: "Windows-1250", codePage: 1250),
		]),
		CodePageGroup(name: "Chinese", entries: [
			CodePageEntry(label: "Big5 (Traditional)", codePage: 950),
			CodePageEntry(label: "GB2312 (Simplified)", codePage: 936),
		]),
		CodePageGroup(name: "Eastern European", entries: [
			CodePageEntry(label: "ISO 8859-2", codePage: 28592)
		]),
		CodePageGroup(name: "Greek", entries: [
			CodePageEntry(label: "ISO 8859-7", codePage: 28597),
			CodePageEntry(label: "OEM 737", codePage: 737),
			CodePageEntry(label: "OEM 869", codePage: 869),
			CodePageEntry(label: "Windows-1253", codePage: 1253),
		]),
		CodePageGroup(name: "Hebrew", entries: [
			CodePageEntry(label: "ISO 8859-8", codePage: 28598),
			CodePageEntry(label: "OEM 862", codePage: 862),
			CodePageEntry(label: "Windows-1255", codePage: 1255),
		]),
		CodePageGroup(name: "Japanese", entries: [
			CodePageEntry(label: "Shift-JIS", codePage: 932)
		]),
		CodePageGroup(name: "Korean", entries: [
			CodePageEntry(label: "Windows 949", codePage: 949),
			CodePageEntry(label: "EUC-KR", codePage: 51949),
		]),
		CodePageGroup(name: "North European", entries: [
			CodePageEntry(label: "OEM 861 : Icelandic", codePage: 861),
			CodePageEntry(label: "OEM 865 : Nordic", codePage: 865),
		]),
		CodePageGroup(name: "Thai", entries: [
			CodePageEntry(label: "TIS-620", codePage: 874)
		]),
		CodePageGroup(name: "Turkish", entries: [
			CodePageEntry(label: "ISO 8859-3", codePage: 28593),
			CodePageEntry(label: "ISO 8859-9", codePage: 28599),
			CodePageEntry(label: "OEM 857", codePage: 857),
			CodePageEntry(label: "Windows-1254", codePage: 1254),
		]),
		CodePageGroup(name: "Western European", entries: [
			CodePageEntry(label: "ISO 8859-1", codePage: 28591),
			CodePageEntry(label: "ISO 8859-15", codePage: 28605),
			CodePageEntry(label: "OEM 850", codePage: 850),
			CodePageEntry(label: "OEM 858", codePage: 858),
			CodePageEntry(label: "OEM 860 : Portuguese", codePage: 860),
			CodePageEntry(label: "OEM 863 : French", codePage: 863),
			CodePageEntry(label: "OEM-US : CP437", codePage: 437),
			CodePageEntry(label: "Windows-1252", codePage: 1252),
		]),
		CodePageGroup(name: "Vietnamese", entries: [
			CodePageEntry(label: "Windows-1258", codePage: 1258)
		]),
	]

	public static var allEntries: [CodePageEntry] { groups.flatMap(\.entries) }

	/// The status bar's encoding text (`Notepad_plus::setUniModeText`, Notepad_plus.cpp:3277-3329):
	/// the UniMode's own name when no code page is set, otherwise the menu label of that code page.
	public static func displayName(uniMode: UniMode, codePage: Int) -> String {
		guard codePage == -1 else {
			return allEntries.first { $0.codePage == codePage }?.label ?? "(unknown encoding \(codePage))"
		}
		return switch uniMode {
		case .utf8: "UTF-8-BOM"
		case .utf16BE: "UTF-16 BE BOM"
		case .utf16LE: "UTF-16 LE BOM"
		case .utf16BENoBOM: "UTF-16 Big Endian"
		case .utf16LENoBOM: "UTF-16 Little Endian"
		case .utf8NoBOM: "UTF-8"
		case .ansi, .ascii7Bit: "ANSI"
		}
	}

	/// EncodingMapper::getEncodingFromIndex, through the vendored table.
	public static func encoding(forMenuIndex index: Int) -> Int {
		NPCEncoding.codePage(forMenuIndex: index)
	}

	/// EncodingMapper::getIndexFromEncoding, through the vendored table.
	public static func menuIndex(forCodePage codePage: Int) -> Int {
		NPCEncoding.menuIndex(forCodePage: codePage)
	}

	/// Whether this build can convert through `codePage`. ENC-CP-1 forbids substituting a table for
	/// a code page CoreFoundation cannot map (720, 858), so those menu items are disabled.
	public static func isSupported(codePage: Int) -> Bool {
		NPCEncoding.isCodePageSupported(codePage)
	}
}
