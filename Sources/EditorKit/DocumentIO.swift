import Foundation
import NppCore

/// A file as opened: the bytes Scintilla receives plus everything Notepad++ records about it.
public struct LoadedDocument: Sendable {
	public let url: URL
	public let documentBytes: Data
	public let uniMode: UniMode
	public let codePage: Int
	public let hasBOM: Bool
	/// What `getEOLFormatForm` saw; `unknown` when the file has no line break, and the buffer then
	/// takes the new-document default (Buffer.cpp:246-252).
	public let detectedEOL: EOLType
	/// The Scintilla code page: 65001 for a converted document, the ANSI code page for raw bytes.
	public let scintillaCodePage: Int
	public let fileSize: Int64
	public let isReadOnly: Bool

	/// Large-file mode starts here (docs/spec/05-encodings.md, "a file of 200 MB").
	public static let largeFileThreshold: Int64 = 200 * 1024 * 1024

	public var isLargeFile: Bool { fileSize >= Self.largeFileThreshold }
}

/// File-level failures. Every one of them leaves the original file untouched.
public enum DocumentIOError: Error, Equatable, LocalizedError {
	case notReadable(path: String, reason: String)
	case notWritable(path: String)
	case encodingFailed(reason: String)
	case writeFailed(path: String, reason: String)

	public var errorDescription: String? {
		switch self {
		case let .notReadable(path, reason):
			"“\(path)” could not be read: \(reason)"
		case let .notWritable(path):
			"“\(path)” cannot be saved: the file is read-only."
		case let .encodingFailed(reason):
			"The text could not be encoded: \(reason)"
		case let .writeFailed(path, reason):
			"“\(path)” could not be written: \(reason)"
		}
	}
}

/// Reads and writes documents through NppCore, with Notepad++'s encoding decisions and Tessera's
/// safe replacement (docs/spec/05-encodings.md, ENC-LOAD-1 and ENC-SAVE-1).
@MainActor
public enum DocumentIO {
	// MARK: - Load

	/// Reads `url` and turns its bytes into document bytes the way Notepad++ opens a file.
	public static func load(url: URL, options: NPCLoadOptions = NPCLoadOptions()) throws -> LoadedDocument {
		let data: Data
		do {
			data = try Data(contentsOf: url, options: [.mappedIfSafe])
		} catch {
			throw DocumentIOError.notReadable(
				path: url.path, reason: (error as NSError).localizedDescription)
		}

		let result: NPCLoadResult
		do {
			result = try NPCEncoding.loadBytes(data, options: options)
		} catch let failure as DocumentIOError {
			throw failure
		} catch {
			throw DocumentIOError.encodingFailed(reason: (error as NSError).localizedDescription)
		}

		return LoadedDocument(
			url: url,
			documentBytes: result.documentBytes,
			uniMode: UniMode(result.uniMode),
			codePage: result.codePage,
			hasBOM: result.hasBOM,
			detectedEOL: EOLType(result.eol),
			scintillaCodePage: result.scintillaCodePage,
			fileSize: Int64(data.count),
			isReadOnly: !FileManager.default.isWritableFile(atPath: url.resolvingSymlinksInPath().path))
	}

	// MARK: - Save

	/// The exact bytes Notepad++ would write for this document.
	public static func fileBytes(
		documentBytes: Data, uniMode: UniMode, codePage: Int
	) throws -> Data {
		do {
			return try NPCEncoding.fileBytes(
				forDocument: documentBytes, uniMode: uniMode.facadeValue, codePage: codePage)
		} catch let failure as DocumentIOError {
			throw failure
		} catch {
			throw DocumentIOError.encodingFailed(reason: (error as NSError).localizedDescription)
		}
	}

	/// Encodes the document and replaces the file on disk.
	///
	/// Notepad++ truncates and rewrites the file in place. Tessera writes a temporary file beside it
	/// and swaps it in, because a crash mid-write must not destroy the original (05-encodings.md,
	/// "macOS adaptation"). `replaceItemAt` keeps the original's permissions, extended attributes and
	/// creation date; a symlink is resolved so the target is replaced and the link survives.
	public static func save(
		documentBytes: Data, uniMode: UniMode, codePage: Int, to url: URL
	) throws {
		let bytes = try fileBytes(documentBytes: documentBytes, uniMode: uniMode, codePage: codePage)
		try writeAtomically(bytes, to: url)
	}

	public static func writeAtomically(_ bytes: Data, to url: URL) throws {
		let fileManager = FileManager.default
		// The link itself is never written: its target is, so a symlinked file keeps its link.
		let target = url.resolvingSymlinksInPath()
		let directory = target.deletingLastPathComponent()
		let exists = fileManager.fileExists(atPath: target.path)

		guard !exists || fileManager.isWritableFile(atPath: target.path) else {
			throw DocumentIOError.notWritable(path: target.path)
		}

		// A read-only directory cannot receive a temporary file; writing through the file is the
		// only route, and it is safe here because the file itself is writable.
		guard fileManager.isWritableFile(atPath: directory.path) else {
			try writeInPlace(bytes, to: target)
			return
		}

		let temporary = directory.appendingPathComponent(
			".\(target.lastPathComponent).\(UUID().uuidString).tessera")
		do {
			try bytes.write(to: temporary, options: [])
			if exists {
				_ = try fileManager.replaceItemAt(target, withItemAt: temporary)
			} else {
				try fileManager.moveItem(at: temporary, to: target)
			}
		} catch {
			try? fileManager.removeItem(at: temporary)
			throw DocumentIOError.writeFailed(
				path: target.path, reason: (error as NSError).localizedDescription)
		}
	}

	/// Overwrites the file without a temporary file: keeps the inode, so permissions, attributes and
	/// the creation date survive, which is what makes it the fallback for a read-only directory.
	private static func writeInPlace(_ bytes: Data, to target: URL) throws {
		do {
			let handle = try FileHandle(forWritingTo: target)
			defer { try? handle.close() }
			try handle.truncate(atOffset: 0)
			try handle.write(contentsOf: bytes)
		} catch {
			throw DocumentIOError.writeFailed(
				path: target.path, reason: (error as NSError).localizedDescription)
		}
	}

	// MARK: - Conversions for the Encoding menu

	/// Converts raw bytes in a code page into the UTF-8 a document holds.
	public static func documentBytes(fromBytes bytes: Data, codePage: Int) throws -> Data {
		do {
			return try NPCEncoding.documentBytes(fromBytes: bytes, codePage: codePage)
		} catch {
			throw DocumentIOError.encodingFailed(
				reason: (error as NSError).localizedDescription)
		}
	}

	/// Converts a document's UTF-8 into bytes of a code page; unmappable characters become "?".
	public static func bytes(fromDocumentBytes documentBytes: Data, codePage: Int) throws -> Data {
		do {
			return try NPCEncoding.bytes(fromDocumentBytes: documentBytes, codePage: codePage)
		} catch {
			throw DocumentIOError.encodingFailed(
				reason: (error as NSError).localizedDescription)
		}
	}
}
