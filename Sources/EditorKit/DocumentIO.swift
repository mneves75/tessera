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
	public let fileSize: Int64
	public let isReadOnly: Bool

	/// Large-file mode starts here (docs/spec/05-encodings.md, "a file of 200 MB").
	public static let largeFileThreshold: Int64 = 200 * 1024 * 1024

	public var isLargeFile: Bool { fileSize >= Self.largeFileThreshold }
}

/// File-level failures. Every one of them leaves the original file untouched.
public enum DocumentIOError: Error, Equatable, LocalizedError {
	case notReadable(path: String, reason: String)
	/// The file exists and its permissions refuse a write.
	case notWritable(path: String)
	/// `volumeAvailableCapacityForImportantUsage` is below the bytes to write (ENC-SAVE-1).
	case notEnoughRoom(path: String, needed: Int64, available: Int64)
	/// The temporary file could not be created beside the target; the app offers Save As.
	case directoryNotWritable(path: String)
	case encodingFailed(reason: String)
	case writeFailed(path: String, reason: String)

	public var errorDescription: String? {
		switch self {
		case let .notReadable(path, reason):
			"“\(path)” could not be read: \(reason)"
		case let .notWritable(path):
			"“\(path)” cannot be saved: the file is read-only."
		case let .notEnoughRoom(path, needed, available):
			"“\(path)” cannot be saved: \(needed) bytes are needed and \(available) are free."
		case let .directoryNotWritable(path):
			"“\(path)” cannot be saved: the folder does not allow a temporary file."
		case let .encodingFailed(reason):
			"The text could not be encoded: \(reason)"
		case let .writeFailed(path, reason):
			"“\(path)” could not be written: \(reason)"
		}
	}
}

/// Reads and writes documents through NppCore, with Notepad++'s encoding decisions and Tessera's
/// atomic replacement (docs/spec/05-encodings.md, ENC-LOAD-1, ENC-SAVE-1 and ENC-EX-3).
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

	/// How the finished temporary file replaces the original. The default is
	/// `FileManager.replaceItemAt`; a test injects a failing one to reach that error path.
	public typealias ReplaceOperation = (URL, URL) throws -> Void

	/// Encodes the document and replaces the file on disk.
	///
	/// Notepad++ truncates and rewrites the target. Tessera never does (ENC-EX-3): it checks the
	/// volume's free space without crediting the existing file, writes a `0600` temporary file beside
	/// the target with `O_CREAT | O_EXCL`, fsyncs it, and only then swaps it in with
	/// `replaceItemAt`, which keeps the original's permissions, extended attributes and creation
	/// date. A symlink is resolved so the target is replaced and the link survives.
	public static func save(
		documentBytes: Data, uniMode: UniMode, codePage: Int, to url: URL,
		replace: ReplaceOperation? = nil
	) throws {
		let bytes = try fileBytes(documentBytes: documentBytes, uniMode: uniMode, codePage: codePage)
		try writeAtomically(bytes, to: url, replace: replace)
	}

	/// What the volume says about free space. `unknown` means it did not answer, and then there is
	/// no check — Buffer.cpp:1547 only refuses when the query itself succeeded.
	public enum FreeSpace: Equatable, Sendable {
		case reported(Int64)
		case unknown
	}

	/// Replaces `url` with `bytes`. `freeSpace` and `replace` exist so both failure paths are
	/// testable; the app leaves them nil and the volume answers.
	public static func writeAtomically(
		_ bytes: Data, to url: URL, freeSpace: FreeSpace? = nil,
		replace: ReplaceOperation? = nil
	) throws {
		let fileManager = FileManager.default
		// The link itself is never written: its target is, so a symlinked file keeps its link.
		let target = url.resolvingSymlinksInPath()
		let directory = target.deletingLastPathComponent()
		let exists = fileManager.fileExists(atPath: target.path)

		guard !exists || fileManager.isWritableFile(atPath: target.path) else {
			throw DocumentIOError.notWritable(path: target.path)
		}
		var isDirectory: ObjCBool = false
		if exists, FileManager.default.fileExists(atPath: target.path, isDirectory: &isDirectory),
			isDirectory.boolValue
		{
			// replaceItemAt would swap an (empty) directory for the file and lose it.
			throw DocumentIOError.notWritable(path: target.path)
		}

		if case let .reported(available) = freeSpace ?? volumeFreeSpace(of: directory),
			available < Int64(bytes.count)
		{
			throw DocumentIOError.notEnoughRoom(
				path: target.path, needed: Int64(bytes.count), available: available)
		}

		// An existing file is replaced through a temporary file; a new one is created outright, so
		// the umask applies exactly as it would to `open(path, O_CREAT, 0666)` and nothing has to
		// read or change the process umask.
		if exists {
			let temporary = try createTemporaryFile(in: directory)
			do {
				try writeAll(bytes, to: temporary)
				if let replace {
					try replace(target, temporary)
				} else {
					_ = try fileManager.replaceItemAt(target, withItemAt: temporary)
				}
			} catch {
				try? fileManager.removeItem(at: temporary)
				if error is DocumentIOError {
					throw error
				}
				throw DocumentIOError.writeFailed(
					path: target.path, reason: (error as NSError).localizedDescription)
			}
		} else {
			try writeNewFile(bytes, to: target)
		}
	}

	/// `volumeAvailableCapacityForImportantUsage`, or `unknown` when the volume does not report it.
	private static func volumeFreeSpace(of directory: URL) -> FreeSpace {
		let values = try? directory.resourceValues(
			forKeys: [.volumeAvailableCapacityForImportantUsageKey])
		guard let available = values?.volumeAvailableCapacityForImportantUsage else {
			return .unknown
		}
		return .reported(Int64(available))
	}

	/// Creates the target itself with `O_CREAT | O_EXCL` and mode `0666`, which the umask narrows —
	/// what a plain create would do — writes every byte, fsyncs and closes. A failure removes the
	/// partial file: there was no original to keep.
	private static func writeNewFile(_ bytes: Data, to url: URL) throws {
		let descriptor = open(url.path, O_CREAT | O_EXCL | O_WRONLY, 0o666)
		guard descriptor >= 0 else {
			let reason = String(cString: strerror(errno))
			if errno == EACCES || errno == EPERM || errno == EROFS {
				throw DocumentIOError.directoryNotWritable(path: url.deletingLastPathComponent().path)
			}
			throw DocumentIOError.writeFailed(path: url.path, reason: reason)
		}

		var failure: DocumentIOError?
		bytes.withUnsafeBytes { rawBuffer in
			var offset = 0
			while offset < rawBuffer.count {
				let written = write(
					descriptor, rawBuffer.baseAddress!.advanced(by: offset), rawBuffer.count - offset)
				if written <= 0 {
					failure = DocumentIOError.writeFailed(
						path: url.path, reason: String(cString: strerror(errno)))
					break
				}
				offset += written
			}
		}
		if failure == nil, fsync(descriptor) != 0 {
			failure = DocumentIOError.writeFailed(
				path: url.path, reason: String(cString: strerror(errno)))
		}
		close(descriptor)
		if let failure {
			unlink(url.path)
			throw failure
		}
	}

	// MARK: - The temporary file

	/// Creates the file a save writes into, with mode `0600` and `O_CREAT | O_EXCL`, so the bytes are
	/// unreadable to anyone else until the replace makes them the document (ENC-EX-3).
	public static func createTemporaryFile(in directory: URL) throws -> URL {
		try createTemporaryFile(named: ".tessera-\(UUID().uuidString).tmp", in: directory)
	}

	/// The same, for a caller that names the file (and for the test that proves `O_EXCL` refuses an
	/// existing name).
	public static func createTemporaryFile(named name: String, in directory: URL) throws -> URL {
		let url = directory.appendingPathComponent(name)
		let descriptor = open(url.path, O_CREAT | O_EXCL | O_WRONLY, 0o600)
		guard descriptor >= 0 else {
			if errno == EEXIST {
				throw DocumentIOError.writeFailed(
					path: url.path, reason: "the temporary file already exists")
			}
			throw DocumentIOError.directoryNotWritable(path: directory.path)
		}
		// open() masks the mode with the umask; the file must be exactly 0600.
		_ = fchmod(descriptor, 0o600)
		close(descriptor)
		return url
	}

	/// Writes every byte, then fsyncs and closes, so a crash cannot leave a short file behind.
	public static func writeAll(_ bytes: Data, to url: URL) throws {
		let descriptor = open(url.path, O_WRONLY | O_TRUNC)
		guard descriptor >= 0 else {
			throw DocumentIOError.writeFailed(path: url.path, reason: String(cString: strerror(errno)))
		}

		var failure: DocumentIOError?
		bytes.withUnsafeBytes { rawBuffer in
			var offset = 0
			while offset < rawBuffer.count {
				let written = write(descriptor, rawBuffer.baseAddress!.advanced(by: offset), rawBuffer.count - offset)
				if written <= 0 {
					failure = DocumentIOError.writeFailed(
						path: url.path, reason: String(cString: strerror(errno)))
					break
				}
				offset += written
			}
		}
		if fsync(descriptor) != 0, failure == nil {
			failure = DocumentIOError.writeFailed(
				path: url.path, reason: String(cString: strerror(errno)))
		}
		close(descriptor)
		if let failure {
			throw failure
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
