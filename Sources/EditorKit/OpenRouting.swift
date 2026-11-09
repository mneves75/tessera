import Foundation

/// A path that cannot be opened, worded as VIEW-OPEN-1 step 2 words it.
public enum DocumentOpenError: Error, Equatable, LocalizedError {
	case folderMissing(path: String, folder: String)
	case notReadable(path: String, reason: String)

	public var errorDescription: String? {
		switch self {
		case let .folderMissing(path, folder):
			"“\(path)” cannot be opened: Folder “\(folder)” doesn't exist."
		case let .notReadable(path, reason):
			"“\(path)” cannot be opened: \(reason)"
		}
	}
}

/// Where an opened path goes, in M1's one-window-per-file model (VIEW-OPEN-1).
public enum OpenPlan: Equatable, Sendable {
	/// The path is already open: activate that window, no second buffer (VIEW-OPEN-1 step 1).
	case focus(URL)
	/// The front window holds one clean untitled buffer: that window takes the file (step 3).
	case replaceFront(URL)
	/// Anything else opens a new window.
	case newWindow(URL)
	/// The file does not exist but its folder does: ask before creating it (step 2).
	case askToCreate(URL)
	/// The folder is missing, or the path cannot be read at all (step 2).
	case failure(DocumentOpenError)
}

/// The routing rule of VIEW-OPEN-1, free of AppKit so every branch is tested.
///
/// Files reach it from File > Open, the Dock and Finder (application(_:open:)), and command-line
/// arguments; all of them must behave the same way.
public enum DocumentOpener {
	public struct Environment: Sendable {
		/// Files already held by a buffer.
		public var openFileURLs: [URL]
		/// Whether the front window's buffer is untitled, unmodified and empty.
		public var frontBufferCanBeReplaced: Bool
		public var fileExists: @Sendable (URL) -> Bool
		public var directoryExists: @Sendable (URL) -> Bool
		/// True when the volume holding the file ignores case, as VIEW-OPEN-1 step 1 requires.
		public var comparesCaseInsensitively: Bool

		public init(
			openFileURLs: [URL],
			frontBufferCanBeReplaced: Bool,
			fileExists: @escaping @Sendable (URL) -> Bool,
			directoryExists: @escaping @Sendable (URL) -> Bool,
			comparesCaseInsensitively: Bool = false
		) {
			self.openFileURLs = openFileURLs
			self.frontBufferCanBeReplaced = frontBufferCanBeReplaced
			self.fileExists = fileExists
			self.directoryExists = directoryExists
			self.comparesCaseInsensitively = comparesCaseInsensitively
		}
	}

	public static func plan(for url: URL, in environment: Environment) -> OpenPlan {
		let requested = url.standardizedFileURL

		if let open = environment.openFileURLs.first(where: {
			samePath($0, requested, caseInsensitive: environment.comparesCaseInsensitively)
		}) {
			return .focus(open)
		}

		if environment.fileExists(requested) {
			return environment.frontBufferCanBeReplaced ? .replaceFront(requested) : .newWindow(requested)
		}

		let folder = requested.deletingLastPathComponent()
		guard environment.directoryExists(folder) else {
			return .failure(.folderMissing(path: requested.path, folder: folder.path))
		}
		return .askToCreate(requested)
	}

	/// Canonical paths: symlinks resolved, then compared (case-insensitively on such a volume).
	public static func samePath(_ lhs: URL, _ rhs: URL, caseInsensitive: Bool) -> Bool {
		if !caseInsensitive {
			return lhs.resolvingSymlinksInPath().standardizedFileURL
				== rhs.resolvingSymlinksInPath().standardizedFileURL
		}
		return lhs.resolvingSymlinksInPath().standardizedFileURL.path.lowercased()
			== rhs.resolvingSymlinksInPath().standardizedFileURL.path.lowercased()
	}
}
