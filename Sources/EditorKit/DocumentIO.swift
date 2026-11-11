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
	/// takes the new-document default (Buffer.cpp:2197-2210).
	public let detectedEOL: EOLType
	public let fileSize: Int64
	public let isReadOnly: Bool
	/// The first load block as read, before any conversion: what the first-line language rules look
	/// at on open (LANG-HEAD-1). Upstream's first `fread` fills one block (Buffer.cpp:2239) and
	/// `detectLanguageFromTextBeginning` gets exactly that block (:2278).
	public let leadingBytes: Data

	/// Upstream's load block, `blockSize = 128 * 1024 + 4` (Buffer.cpp:56).
	public static let firstBlockSize = 128 * 1024 + 4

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
		return try load(data: data, url: url, options: options)
	}

	/// The same load for bytes that did not come from `url` itself: a snapshot payload restored
	/// under the file's own name (VIEW-LAUNCH-1). The buffer's file identity stays `url`'s.
	public static func load(
		data: Data, url: URL, options: NPCLoadOptions = NPCLoadOptions()
	) throws -> LoadedDocument {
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
			isReadOnly: !FileManager.default.isWritableFile(atPath: url.resolvingSymlinksInPath().path),
			leadingBytes: Data(data.prefix(LoadedDocument.firstBlockSize)))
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
	///
	/// `beforeWriting` runs after the temporary file is written and immediately before the target is
	/// replaced or created; an error it throws stops the save with nothing changed (VIEW-EXT-1).
	public static func save(
		documentBytes: Data, uniMode: UniMode, codePage: Int, to url: URL,
		replace: ReplaceOperation? = nil, beforeWriting: (() throws -> Void)? = nil
	) throws {
		let bytes = try fileBytes(documentBytes: documentBytes, uniMode: uniMode, codePage: codePage)
		try writeAtomically(bytes, to: url, replace: replace, beforeWriting: beforeWriting)
	}

	/// What the volume says about free space. `unknown` means it did not answer, and then there is
	/// no check — Buffer.cpp:1546-1557 only refuses when the query itself succeeded.
	public enum FreeSpace: Equatable, Sendable {
		case reported(Int64)
		case unknown
	}

	/// The volume's free space from the two values macOS reports, which a test can supply.
	///
	/// `volumeAvailableCapacityForImportantUsage` is 0 — not nil — on volumes that do not report it
	/// (NFS and autofs mounts), so a 0 there means "no answer" and `volumeAvailableCapacity` decides;
	/// when neither value exists there is no check, exactly as when `getDiskFreeSpaceWithTimeout`
	/// fails in Notepad++ (Buffer.cpp:1540-1560).
	public static func freeSpace(importantUsage: Int64?, plain: Int64?) -> FreeSpace {
		if let importantUsage, importantUsage > 0 {
			return .reported(importantUsage)
		}
		guard let plain else { return .unknown }
		return .reported(plain)
	}

	/// Replaces `url` with `bytes`. `freeSpace` and `replace` exist so both failure paths are
	/// testable; the app leaves them nil and the volume answers.
	public static func writeAtomically(
		_ bytes: Data, to url: URL, freeSpace: FreeSpace? = nil,
		replace: ReplaceOperation? = nil, beforeWriting: (() throws -> Void)? = nil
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
			// The temporary file is written as it is created, through the descriptor that created it:
			// the save path never reopens a path for writing.
			let temporary = try writeTemporaryFile(bytes, in: directory)
			do {
				try beforeWriting?()
			} catch {
				try? fileManager.removeItem(at: temporary)
				throw error
			}
			do {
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
			try beforeWriting?()
			try writeNewFile(bytes, to: target)
		}
	}

	/// The volume's answer for `directory`: the important-usage value when it is positive, otherwise
	/// the plain one, and `unknown` when the volume reports neither.
	private static func volumeFreeSpace(of directory: URL) -> FreeSpace {
		let values = try? directory.resourceValues(forKeys: [
			.volumeAvailableCapacityForImportantUsageKey, .volumeAvailableCapacityKey,
		])
		return freeSpace(
			importantUsage: values?.volumeAvailableCapacityForImportantUsage,
			plain: values?.volumeAvailableCapacity.map(Int64.init))
	}

	/// Creates the target itself with `O_CREAT | O_EXCL` and mode `0666`, which the umask narrows —
	/// what a plain create would do — writes every byte, fsyncs and closes. A failure removes the
	/// partial file: there was no original to keep.
	private static func writeNewFile(_ bytes: Data, to url: URL) throws {
		let descriptor = open(url.path, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC, 0o666)
		guard descriptor >= 0 else {
			let reason = String(cString: strerror(errno))
			if errno == EACCES || errno == EPERM || errno == EROFS {
				throw DocumentIOError.directoryNotWritable(path: url.deletingLastPathComponent().path)
			}
			throw DocumentIOError.writeFailed(path: url.path, reason: reason)
		}

		do {
			try writeAll(bytes, toDescriptor: descriptor, path: url.path)
			guard fsync(descriptor) == 0 else {
				throw DocumentIOError.writeFailed(
					path: url.path, reason: String(cString: strerror(errno)))
			}
		} catch {
			close(descriptor)
			unlink(url.path)
			throw error
		}

		if close(descriptor) != 0 {
			let reason = String(cString: strerror(errno))
			unlink(url.path)
			throw DocumentIOError.writeFailed(path: url.path, reason: reason)
		}
	}


	// MARK: - The temporary file

	/// Creates the file a save writes into and writes it through that same descriptor.
	///
	/// `O_CREAT | O_EXCL` on a name of its own, `O_NOFOLLOW` so a symlink planted at that name cannot
	/// redirect the bytes, `O_CLOEXEC` so a child process cannot inherit it, and mode `0600` with an
	/// empty ACL so nobody else can read the document before it becomes the file. The bytes, `fsync` and `close` all go
	/// through the descriptor that created it; the URL is returned only once the bytes are durable.
	/// Nothing in the save path opens an existing path for writing.
	public static func writeTemporaryFile(_ bytes: Data, in directory: URL) throws -> URL {
		try writeTemporaryFile(bytes, named: ".tessera-\(UUID().uuidString).tmp", in: directory)
	}

	/// The same, for a caller that names the file (and for the tests that prove the mode, `O_EXCL`
	/// and `O_NOFOLLOW`).
	public static func writeTemporaryFile(_ bytes: Data, named name: String, in directory: URL) throws -> URL {
		let url = directory.appendingPathComponent(name)
		let descriptor = open(url.path, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC, 0o600)
		guard descriptor >= 0 else {
			if errno == EEXIST || errno == ELOOP {
				throw DocumentIOError.writeFailed(
					path: url.path, reason: "the temporary file already exists")
			}
			throw DocumentIOError.directoryNotWritable(path: directory.path)
		}

		do {
			try clearInheritedACL(of: descriptor, path: url.path)
			// open() masks the mode with the umask; the file must be exactly 0600.
			guard fchmod(descriptor, 0o600) == 0 else {
				throw DocumentIOError.writeFailed(
					path: url.path, reason: String(cString: strerror(errno)))
			}
			try writeAll(bytes, toDescriptor: descriptor, path: url.path)
			guard fsync(descriptor) == 0 else {
				throw DocumentIOError.writeFailed(
					path: url.path, reason: String(cString: strerror(errno)))
			}
		} catch {
			close(descriptor)
			unlink(url.path)
			throw error
		}

		if close(descriptor) != 0 {
			let reason = String(cString: strerror(errno))
			unlink(url.path)
			throw DocumentIOError.writeFailed(path: url.path, reason: reason)
		}
		return url
	}

	/// A directory's inheritable ACL entries are copied onto every new file, and they grant access
	/// beside the mode: an empty ACL removes them before any byte is written (hardening K2). A volume
	/// without ACLs (FAT, ExFAT) answers ENOTSUP: nothing was inherited, so the save goes on.
	/// `setACL` exists so the test can reach the refusals a local volume never gives.
	static func clearInheritedACL(
		of descriptor: Int32, path: String,
		setACL: (Int32, acl_t) -> Int32 = { acl_set_fd($0, $1) }
	) throws {
		guard let emptyACL = acl_init(0) else {
			throw DocumentIOError.writeFailed(path: path, reason: String(cString: strerror(errno)))
		}
		defer { acl_free(UnsafeMutableRawPointer(emptyACL)) }
		guard setACL(descriptor, emptyACL) == 0 || errno == ENOTSUP else {
			throw DocumentIOError.writeFailed(path: path, reason: String(cString: strerror(errno)))
		}
	}

	/// Writes every byte of `bytes` to `descriptor`, retrying the interrupted writes. A zero or
	/// negative result is a failure: the caller fsyncs, closes and cleans up.
	private static func writeAll(_ bytes: Data, toDescriptor descriptor: Int32, path: String) throws {
		try bytes.withUnsafeBytes { rawBuffer in
			var offset = 0
			while offset < rawBuffer.count {
				let written = write(
					descriptor, rawBuffer.baseAddress!.advanced(by: offset), rawBuffer.count - offset)
				if written < 0 {
					if errno == EINTR {
						continue
					}
					throw DocumentIOError.writeFailed(
						path: path, reason: String(cString: strerror(errno)))
				}
				guard written > 0 else {
					throw DocumentIOError.writeFailed(path: path, reason: "the write returned 0")
				}
				offset += written
			}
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
