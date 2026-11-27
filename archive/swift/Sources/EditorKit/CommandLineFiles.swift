import Foundation

/// The files named on the command line, as Notepad++ takes them.
///
/// Everything that is not an option is a path: an argument starting with "-" is ignored, and so is
/// the value that follows a `-NS…` or `-Apple…` option (AppKit writes such pairs into the launch
/// arguments). A relative path resolves against the process's current directory.
public enum CommandLineFiles {
	public static func paths(in arguments: [String], currentDirectory: String) -> [URL] {
		var urls: [URL] = []
		var index = 0
		while index < arguments.count {
			let argument = arguments[index]
			defer { index += 1 }

			guard !argument.hasPrefix("-") else {
				// A -NS… / -Apple… option carries its value as the next argument; skip both.
				if isFrameworkOption(argument), index + 1 < arguments.count,
					!arguments[index + 1].hasPrefix("-")
				{
					index += 1
				}
				continue
			}

			let base = URL(fileURLWithPath: currentDirectory, isDirectory: true)
			let url = URL(fileURLWithPath: argument, relativeTo: base)
			urls.append(url.standardizedFileURL)
		}
		return urls
	}

	private static func isFrameworkOption(_ argument: String) -> Bool {
		argument.hasPrefix("-NS") || argument.hasPrefix("-Apple")
	}
}
