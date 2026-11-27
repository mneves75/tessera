// Prints how many on-screen windows taller than 100 pt the given process owns.
//
//   swift tools/count-windows.swift <pid>
//
// Used by tools/check-launch-window.sh. CoreGraphics lists window bounds without the Screen
// Recording permission; the 100 pt floor leaves out a menu bar's or a status item's window.
import CoreGraphics
import Foundation

guard let pid = CommandLine.arguments.dropFirst().first.flatMap(Int32.init) else {
	FileHandle.standardError.write(Data("usage: count-windows.swift <pid>\n".utf8))
	exit(2)
}
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
let count = windows.filter { window in
	guard (window[kCGWindowOwnerPID as String] as? Int32) == pid,
		let bounds = window[kCGWindowBounds as String] as? [String: Any],
		let height = bounds["Height"] as? Double
	else { return false }
	return height > 100
}.count
print(count)
