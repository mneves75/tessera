import Foundation

/// A path that cannot be opened, worded as VIEW-OPEN-1 step 2 words it (NppIO.cpp:364-425).
public enum DocumentOpenError: Error, Equatable, LocalizedError {
	case folderMissing(path: String, folder: String)
	case notReadable(path: String, reason: String)
	/// Save As onto a path another buffer already holds (`fileSaveAs`, NppIO.cpp:2069-2080).
	case alreadyOpen(path: String)

	public var errorDescription: String? {
		switch self {
		case let .folderMissing(path, folder):
			"“\(path)” cannot be opened: Folder “\(folder)” doesn't exist."
		case let .notReadable(path, reason):
			"“\(path)” cannot be opened: \(reason)"
		case .alreadyOpen:
			// Notepad++'s own wording, with the product name it uses (NppIO.cpp:2072).
			"The file is already opened in Tessera."
		}
	}
}

/// Canonical paths for the open and close paths (VIEW-OPEN-1 step 1).
///
/// Notepad++ compares names case-insensitively (`_wcsicmp`, Buffer.cpp:2468-2482) because Windows
/// volumes ignore case. macOS volumes may or may not, so Tessera resolves symlinks for every
/// comparison and folds case only when the volume holding the file ignores it.
public enum DocumentPath {
	public static func canonical(_ url: URL) -> URL {
		url.resolvingSymlinksInPath().standardizedFileURL
	}

	public static func same(_ lhs: URL, _ rhs: URL, caseInsensitive: Bool) -> Bool {
		let left = canonical(lhs)
		let right = canonical(rhs)
		if left == right {
			return true
		}
		guard caseInsensitive else { return false }
		return left.path.lowercased() == right.path.lowercased()
	}

	public static func comparesCaseInsensitively(_ url: URL) -> Bool {
		let values = try? url.deletingLastPathComponent().resourceValues(
			forKeys: [.volumeSupportsCaseSensitiveNamesKey])
		return values?.volumeSupportsCaseSensitiveNames == false
	}
}
