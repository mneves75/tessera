import AppKit
import Foundation
import SwiftUI
import Testing

@testable import EditorKit
@testable import Tessera

/// MAC-CHROME-2: the window's title is the active buffer's name alone, a file on disk is the
/// window's represented file, and unsaved changes set the window's edited state.
///
/// The window is hosted the way `SnapshotTests` hosts it and never ordered in, so other suites'
/// prompts never find it.
@MainActor
@Suite(.serialized)
struct WindowStateTests {
	init() {
		_ = NSApplication.shared
	}

	struct Seen: Equatable, CustomStringConvertible {
		let title: String
		let representedURL: URL?
		let isEdited: Bool

		var description: String {
			"title \(title.debugDescription), represented \(representedURL?.path ?? "nil"), edited \(isEdited)"
		}
	}

	@Test func titleRepresentedFileAndEditedStateFollowTheActiveBuffer() async throws {
		let directory = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraWindowState-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		defer { try? FileManager.default.removeItem(at: directory) }

		let app = AppModel(decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let window = NSWindow(
			contentRect: NSRect(x: 0, y: 0, width: 900, height: 600),
			styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
		window.isReleasedWhenClosed = false
		window.contentView = NSHostingView(rootView: WorkspaceWindow(app: app))
		defer {
			window.contentView = nil
			window.close()
		}

		// The launch's untitled buffer: its name, no represented file.
		let untitled = try #require(workspace.activeBuffer)
		try #require(untitled.isUntitled)
		await expect(window, Seen(title: untitled.name, representedURL: nil, isEdited: false), "untitled")

		// Open: the file's name and the file itself.
		let firstURL = directory.appendingPathComponent("first.txt").resolvingSymlinksInPath()
		try Data("first\n".utf8).write(to: firstURL)
		let first = try #require(await workspace.open(url: firstURL))
		await expect(window, Seen(title: "first.txt", representedURL: firstURL, isEdited: false), "open")

		// Edit: the edited state, and no asterisk in the title.
		try workspace.pane(workspace.activeView).editor.setText(Data("changed\n".utf8))
		try #require(first.isDirty)
		await expect(window, Seen(title: "first.txt", representedURL: firstURL, isEdited: true), "edit")

		// Save: clean again.
		#expect(try await app.save(first))
		await expect(window, Seen(title: "first.txt", representedURL: firstURL, isEdited: false), "save")

		// Tab switch: a second file, then back to the first.
		let secondURL = directory.appendingPathComponent("second.txt").resolvingSymlinksInPath()
		try Data("second\n".utf8).write(to: secondURL)
		let second = try #require(await workspace.open(url: secondURL))
		try workspace.pane(workspace.activeView).editor.setText(Data("second changed\n".utf8))
		try #require(second.isDirty)
		await expect(window, Seen(title: "second.txt", representedURL: secondURL, isEdited: true), "second, edited")
		await workspace.activate(first.id, in: workspace.activeView)
		await expect(window, Seen(title: "first.txt", representedURL: firstURL, isEdited: false), "switch back")

		// A new untitled document: no represented file.
		let created = try await workspace.newDocument()
		await expect(window, Seen(title: created.name, representedURL: nil, isEdited: false), "new document")
	}

	/// A launch with files: the view is built and the active buffer changes before the hosting view
	/// is in a window. When the window attaches it shows the latest state, not the launch's
	/// untitled buffer.
	@Test func stateChangedBeforeTheWindowAttachesIsShownOnAttach() async throws {
		let directory = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraWindowState-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		defer { try? FileManager.default.removeItem(at: directory) }

		let app = AppModel(decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let hosting = NSHostingView(rootView: WorkspaceWindow(app: app))
		hosting.frame = NSRect(x: 0, y: 0, width: 900, height: 600)
		hosting.layoutSubtreeIfNeeded()

		let url = directory.appendingPathComponent("late.py").resolvingSymlinksInPath()
		try Data("late\n".utf8).write(to: url)
		let opened = try #require(await workspace.open(url: url))
		try workspace.pane(workspace.activeView).editor.setText(Data("changed\n".utf8))
		try #require(opened.isDirty)
		for _ in 0..<10 {
			hosting.layoutSubtreeIfNeeded()
			try? await Task.sleep(for: .milliseconds(10))
		}

		let window = NSWindow(
			contentRect: NSRect(x: 0, y: 0, width: 900, height: 600),
			styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
		window.isReleasedWhenClosed = false
		window.contentView = hosting
		defer {
			window.contentView = nil
			window.close()
		}
		await expect(window, Seen(title: "late.py", representedURL: url, isEdited: true), "attach")
	}

	/// Waits a bounded number of main-queue turns for the window to show `expected`; the machine may
	/// be loaded, so the bound is a count, not a clock.
	private func expect(_ window: NSWindow, _ expected: Seen, _ step: String) async {
		var seen = Self.seen(window)
		for _ in 0..<100 where seen != expected {
			window.contentView?.layoutSubtreeIfNeeded()
			try? await Task.sleep(for: .milliseconds(10))
			seen = Self.seen(window)
		}
		#expect(seen == expected, "\(step): \(seen)")
	}

	private static func seen(_ window: NSWindow) -> Seen {
		Seen(
			title: window.title, representedURL: window.representedURL?.resolvingSymlinksInPath(),
			isEdited: window.isDocumentEdited)
	}
}
