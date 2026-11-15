import AppKit
import Foundation
import Testing

@testable import EditorKit

/// Keyboard focus: the pane that typing edits must be the pane the tab bar, the status bar and the
/// Save command act on (VIEW-TAB-1, VIEW-MOVE-1, VIEW-OPEN-1, VIEW-CLOSE-1).
///
/// These tests use a real `NSWindow` holding the panes' real engine views, because the defect is an
/// AppKit responder one: a cloned or new document was shown in the other view while the old view kept
/// the first responder, so typing edited the wrong buffer. They never edit the expected editor
/// directly — the text arrives through the window's key dispatch.
@MainActor
struct FocusTests {
	init() {
		_ = NSApplication.shared
	}

	/// One window with the given panes' engine views attached, in the order SwiftUI would attach them.
	private final class Window {
		let window: NSWindow
		private let container: NSView

		init() {
			window = NSWindow(
				contentRect: NSRect(x: 0, y: 0, width: 900, height: 600),
				styleMask: [.titled], backing: .buffered, defer: false)
			// The test owns the window: a closed window that releases itself would leave this reference
			// dangling, which crashes the process instead of failing a test.
			window.isReleasedWhenClosed = false
			container = NSView(frame: NSRect(x: 0, y: 0, width: 900, height: 600))
			window.contentView = container
		}

		var contentView: NSView { container }

		func attach(_ view: NSView) {
			view.frame = NSRect(x: 0, y: 0, width: 400, height: 400)
			container.addSubview(view)
		}

		func detach(_ view: NSView) {
			view.removeFromSuperview()
		}

		func close() {
			window.contentView = nil
			window.close()
		}

		/// Whether the keyboard currently lands inside `view`.
		func keyboardIs(in view: NSView) -> Bool {
			guard let responder = window.firstResponder as? NSView else { return false }
			return responder === view || responder.isDescendant(of: view)
		}

		/// Types through the window's own key dispatch, one keystroke at a time.
		func type(_ text: String) {
			for character in text {
				guard
					let event = NSEvent.keyEvent(
						with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
						windowNumber: window.windowNumber, context: nil,
						characters: String(character),
						charactersIgnoringModifiers: String(character).lowercased(),
						isARepeat: false, keyCode: 0)
				else { continue }
				window.sendEvent(event)
			}
		}
	}

	/// The reproduced defect: focus main, clone to the other view, make a new document there, type.
	@Test func typingFollowsACloneIntoTheOtherViewAndTheNewDocumentMadeThere() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("main text\n", to: "focus-main.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let main = try #require(await workspace.open(url: url))
		let mainView = workspace.pane(.main).editor.view
		let subView = workspace.pane(.sub).editor.view

		let ui = Window()
		defer { ui.close() }
		ui.attach(mainView)
		// The main view is the one the user clicked in, so it owns the keyboard.
		workspace.activate(view: .main)
		#expect(ui.keyboardIs(in: mainView))

		// View > Clone to Other View: the sub view is revealed and becomes the active view. SwiftUI
		// adds the revealed pane's view to the window after the model has changed.
		await workspace.cloneActiveToOtherView()
		#expect(workspace.activeView == .sub)
		ui.attach(subView)
		#expect(ui.keyboardIs(in: subView))

		// File > New: a different document, in the active (sub) view.
		let fresh = try await workspace.newDocument()
		#expect(workspace.tabs(.sub).activeID == fresh.id)
		#expect(ui.keyboardIs(in: subView))

		// Typing edits the active document only: the main buffer keeps its text.
		ui.type("PROBE")
		#expect(fresh.text == Data("PROBE".utf8))
		#expect(main.text == Data("main text\n".utf8))
	}

	/// Moving the only tab of the main view into a hidden sub view makes the sub view the active one,
	/// so typing must land there.
	@Test func typingFollowsAMoveIntoTheOtherView() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("moved\n", to: "focus-moved.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let main = try #require(await workspace.open(url: url))
		// A second tab, so the move is not the "only tab into a hidden view" no-op.
		_ = try await workspace.newDocument()
		let mainView = workspace.pane(.main).editor.view
		let subView = workspace.pane(.sub).editor.view

		let ui = Window()
		defer { ui.close() }
		ui.attach(mainView)
		workspace.activate(view: .main)
		#expect(ui.keyboardIs(in: mainView))

		await workspace.activate(main.id, in: .main)
		await workspace.moveActiveToOtherView()
		#expect(workspace.activeView == .sub)
		ui.attach(subView)
		#expect(ui.keyboardIs(in: subView))

		ui.type("MOVED")
		#expect(main.text == Data("MOVEDmoved\n".utf8))
	}

	/// Closing the only tab of the active view hides that view: the keyboard must move to the view
	/// that survives, not stay with a view that left the window.
	@Test func closingTheOnlyTabOfTheActiveViewMovesTheKeyboardToTheSurvivingView() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("kept\n", to: "focus-close.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let main = try #require(await workspace.open(url: url))
		let mainView = workspace.pane(.main).editor.view
		let subView = workspace.pane(.sub).editor.view

		let ui = Window()
		defer { ui.close() }
		ui.attach(mainView)
		workspace.activate(view: .main)

		await workspace.cloneActiveToOtherView()
		ui.attach(subView)
		#expect(workspace.activeView == .sub)
		#expect(ui.keyboardIs(in: subView))

		// The sub view's only tab is a clone, so closing it never asks (VIEW-CLOSE-1 step 1), and
		// the view then hides because it is left with a clean untitled tab (step 7).
		let subID = try #require(workspace.tabs(.sub).activeID)
		#expect(await workspace.close(subID, in: .sub) == .closed)
		#expect(!workspace.isVisible(.sub))
		#expect(workspace.activeView == .main)
		// SwiftUI removes the hidden view from the hierarchy.
		ui.detach(subView)
		#expect(ui.keyboardIs(in: mainView))

		ui.type("KEPT")
		#expect(main.text == Data("KEPTkept\n".utf8))
	}
}
