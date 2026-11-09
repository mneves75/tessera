import Foundation
import NppCore

/// Notepad++'s per-buffer encoding mode (MISC/Common/NppConstants.h:178). The raw values are
/// Notepad++'s, so they can cross the façade unchanged.
public enum UniMode: Int, Sendable, CaseIterable {
	/// "ANSI": the bytes are kept as they are, in the ANSI code page.
	case ansi = 0
	/// UTF-8 with a BOM written on save.
	case utf8 = 1
	case utf16BE = 2
	case utf16LE = 3
	/// UTF-8 without a BOM; also the mode of every document converted from a code page.
	case utf8NoBOM = 4
	/// Pure ASCII, treated as ANSI (Utf8_16.cpp:45-135).
	case ascii7Bit = 5
	case utf16BENoBOM = 6
	case utf16LENoBOM = 7

	/// The BOM `Utf8_16_Write` emits for this mode (Utf8_16.cpp:341-372).
	public var writesBOM: Bool {
		switch self {
		case .utf8, .utf16BE, .utf16LE: true
		default: false
		}
	}

	public var isUTF16: Bool {
		switch self {
		case .utf16BE, .utf16LE, .utf16BENoBOM, .utf16LENoBOM: true
		default: false
		}
	}

	init(_ mode: NPCUniMode) {
		self = UniMode(rawValue: mode.rawValue) ?? .ansi
	}

	var facadeValue: NPCUniMode {
		NPCUniMode(rawValue: rawValue) ?? .ansi
	}
}

/// Notepad++'s EolType (NppConstants.h:167) and the status-bar text `setDisplayFormat` shows
/// (Notepad_plus.cpp:3258-3272).
public enum EOLType: Int, Sendable, CaseIterable {
	case windows = 0
	case macintosh = 1
	case unix = 2
	case unknown = 3

	public var displayName: String {
		switch self {
		case .windows: "Windows (CR LF)"
		case .macintosh: "Macintosh (CR)"
		case .unix: "Unix (LF)"
		case .unknown: "Unknown"
		}
	}

	/// The bytes an EOL conversion writes for one line break (Edit > EOL Conversion).
	public var lineBreak: String {
		switch self {
		case .windows: "\r\n"
		case .macintosh: "\r"
		case .unix, .unknown: "\n"
		}
	}

	/// Scintilla's EOL mode for `SCI_CONVERTEOLS`: SC_EOL_CRLF, SC_EOL_CR, SC_EOL_LF.
	public var scintillaEOLMode: Int {
		switch self {
		case .windows: 0
		case .macintosh: 1
		case .unix, .unknown: 2
		}
	}

	init(_ eol: NPCEolType) {
		self = EOLType(rawValue: eol.rawValue) ?? .unknown
	}
}

/// The encoding facts a buffer tracks, as one value for SwiftUI to observe.
public struct EncodingState: Sendable, Equatable {
	public var uniMode: UniMode
	/// -1 means none (Notepad++ stores UTF-8 as a UniMode, not as a code page).
	public var codePage: Int
	public var hasBOM: Bool

	public init(uniMode: UniMode, codePage: Int, hasBOM: Bool) {
		self.uniMode = uniMode
		self.codePage = codePage
		self.hasBOM = hasBOM
	}

	/// The status bar's encoding text (`Notepad_plus::setUniModeText`, Notepad_plus.cpp:3277-3329).
	public var displayName: String {
		EncodingCatalog.displayName(uniMode: uniMode, codePage: codePage)
	}
}
