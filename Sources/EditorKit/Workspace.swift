import Foundation
import NppCore

/// The application's set of open buffers, and Notepad++'s untitled numbering.
///
/// Notepad++ numbers a new document with `nextUntitledNewNumber` (Buffer.cpp:1747-1795): it collects
/// the numbers of the untitled buffers that are visible, then takes the lowest number from 1 that is
/// not among them, so closing "new 1" while "new 2" stays open makes the next new document "new 1".
/// M2 replaces this with the full BufferStore; the rule is the same.
@MainActor
public final class Workspace {
	public private(set) var buffers: [Buffer] = []

	/// Notepad++'s load settings: auto-detection on, and the default code page the first macOS
	/// preferred language implies (ENC-SYS-1). Preferences override both in M7.
	public var loadOptions: NPCLoadOptions = {
		let options = NPCLoadOptions()
		options.defaultCodePage = DefaultCodePage.current
		return options
	}()

	/// The buffer the frontmost window shows, when the caller supplies it (menus do).
	public static let untitledPrefix = "new "

	public init() {}

	public func add(_ buffer: Buffer) -> Buffer {
		buffers.append(buffer)
		return buffer
	}

	/// Creates and registers a new empty document.
	@discardableResult
	public func newDocument() throws -> Buffer {
		add(try Buffer.untitled(number: nextUntitledNumber()))
	}

	public func close(_ buffer: Buffer) {
		buffers.removeAll { $0 === buffer }
	}

	/// The lowest free number for an untitled document (Buffer.cpp:1747).
	public func nextUntitledNumber() -> Int {
		let used = buffers
			.filter(\.isUntitled)
			.compactMap { buffer -> Int? in
				let name = buffer.name
				guard name.hasPrefix(Self.untitledPrefix) else { return nil }
				return Int(name.dropFirst(Self.untitledPrefix.count))
			}
		var candidate = 1
		while used.contains(candidate) {
			candidate += 1
		}
		return candidate
	}

	/// Opens `url` in a new buffer, or returns the buffer that already holds that file (Notepad++
	/// focuses an already-open file instead of opening a second copy).
	public func open(url: URL) throws -> Buffer {
		let standardized = url.standardizedFileURL
		if let existing = buffers.first(where: { $0.fileURL?.standardizedFileURL == standardized }) {
			return existing
		}
		return add(try Buffer.open(url: standardized, options: loadOptions))
	}
}
