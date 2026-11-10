import AppKit
import Foundation
import Testing

@testable import EditorKit

/// Move, clone and the buffer references behind them (VIEW-MOVE-1, VIEW-REF-1): one document shared
/// by two views, one reference per view that holds a tab, and per-view caret, scroll and fold state.
@MainActor
struct ViewTests {
	init() {
		_ = NSApplication.shared
	}

	private func open(_ url: URL, in workspace: Workspace) async throws -> Buffer {
		try #require(await workspace.open(url: url))
	}

	// MARK: - Clone shares the document

	@Test func aCloneSharesTextAndUndoWithItsOriginal() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("first\n", to: "shared.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try await open(url, in: workspace)
		await workspace.cloneActiveToOtherView()

		#expect(workspace.tabs(.sub).contains(buffer.id))
		#expect(workspace.pane(.sub).buffer === buffer)

		// One buffer, one Scintilla document, two views: an edit in one is what the other shows.
		let length = workspace.pane(.main).editor.send(Sci.SCI_GETLENGTH)
		workspace.pane(.main).editor.send(Sci.SCI_DELETERANGE, wParam: 0, lParam: length)
		#expect(workspace.pane(.sub).editor.text.isEmpty)
		#expect(buffer.isDirty)

		// The undo history is the document's too, so undoing in the other view undoes the edit.
		workspace.pane(.sub).editor.send(Sci.SCI_UNDO)
		#expect(workspace.pane(.main).editor.text == Data("first\n".utf8))
		#expect(!buffer.isDirty)
	}

	@Test func aCloneAddsATabWithoutClosingTheOriginal() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "clone.txt", in: directory)

		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let buffer = try await open(url, in: workspace)
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))

		await workspace.cloneActiveToOtherView()

		#expect(workspace.tabs(.main).contains(buffer.id))
		#expect(workspace.tabs(.sub).activeID == buffer.id)
		#expect(workspace.isSubViewVisible)
		#expect(decisions.saveBeforeCloseCalls.isEmpty)
	}

	// MARK: - Move

	@Test func aMoveClosesTheSourceTabAndShowsTheOtherView() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "move.txt", in: directory)

		let second = try TestSupport.write("two\n", to: "moved.txt", in: directory)

		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		_ = try await open(url, in: workspace)
		let buffer = try await open(second, in: workspace)

		await workspace.moveActiveToOtherView()

		#expect(!workspace.tabs(.main).contains(buffer.id))
		#expect(workspace.tabs(.sub).activeID == buffer.id)
		#expect(workspace.isSubViewVisible)
		#expect(workspace.activeView == .sub)
		// The destination's reference kept the buffer alive: the move never closed it.
		#expect(workspace.store.buffers.contains { $0 === buffer })
		#expect(decisions.saveBeforeCloseCalls.isEmpty)
		// The source view keeps its other tab; the moved one is gone from it.
		#expect(workspace.tabs(.main).buffers.count == 1)
	}

	@Test func movingTheOnlyTabIntoAHiddenViewDoesNothing() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "stays.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try await open(url, in: workspace)
		#expect(workspace.tabs(.main).buffers.count == 1)

		await workspace.moveActiveToOtherView()

		#expect(!workspace.isSubViewVisible)
		#expect(workspace.tabs(.main).activeID == buffer.id)
		#expect(workspace.tabs(.sub).isEmpty)
	}

	@Test func movingIntoAViewThatAlreadyHoldsTheBufferActivatesItThere() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "both.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try await open(url, in: workspace)

		await workspace.cloneActiveToOtherView()
		workspace.activate(view: .main)
		await workspace.moveActiveToOtherView()

		// Step 2: the destination already shows the buffer, so it is activated there, not added twice.
		#expect(workspace.tabs(.sub).buffers == [buffer.id])
		#expect(workspace.tabs(.sub).activeID == buffer.id)
		#expect(!workspace.tabs(.main).contains(buffer.id))
	}

	// MARK: - References (VIEW-REF-1)

	@Test func closingACloneNeverPromptsAndKeepsTheDocument() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "kept.txt", in: directory)

		let decisions = TestDecisions()
		// Cancel would abort the close if the rules asked; a clone must not ask at all.
		decisions.saveBeforeCloseAnswer = .cancel
		let workspace = try TestSupport.workspace(decisions)
		let buffer = try await open(url, in: workspace)
		await workspace.cloneActiveToOtherView()
		try workspace.pane(.sub).editor.setText(Data("edited\n".utf8))
		#expect(buffer.isDirty)

		#expect(await workspace.close(buffer.id, in: .sub))

		#expect(decisions.saveBeforeCloseCalls.isEmpty)
		#expect(workspace.store.buffer(id: buffer.id) === buffer)
		#expect(workspace.tabs(.main).contains(buffer.id))
		#expect(workspace.pane(.main).editor.text == Data("edited\n".utf8))
	}

	@Test func closingTheLastReferenceReleasesTheDocument() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "released.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try await open(url, in: workspace)
		#expect(workspace.store.buffers.count == 1)

		#expect(await workspace.close(buffer.id, in: .main))

		// The document is gone from the store (Buffer.cpp:926-939); a fresh untitled tab took the
		// closed tab's place, so the count is one again and it is not the closed buffer.
		#expect(workspace.store.buffer(id: buffer.id) == nil)
		#expect(workspace.store.buffer(forURL: url) == nil)
		#expect(!workspace.store.buffers.contains { $0 === buffer })
		#expect(workspace.store.buffers.count == 1)
		#expect(workspace.store.buffers.first?.isUntitled == true)
	}

	// MARK: - Per-view state

	@Test func perViewCaretScrollAndFoldStateSurvivesSwitchingTabsInEachView() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		// A .cpp file so the lexer gives the first line a fold level.
		let foldedURL = try TestSupport.write(
			"int main() {\n\treturn 0;\n}\n\nint other() {\n\treturn 1;\n}\n", to: "folds.cpp",
			in: directory)
		let plainURL = try TestSupport.write("one\ntwo\nthree\n", to: "plain.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let folded = try await open(foldedURL, in: workspace)
		let plain = try await open(plainURL, in: workspace)

		// The main view gives the cpp buffer its own caret, scroll position and folded line.
		await workspace.activate(folded.id, in: .main)
		let mainEditor = workspace.pane(.main).editor
		mainEditor.send(Sci.SCI_SETANCHOR, wParam: 6)
		mainEditor.send(Sci.SCI_SETCURRENTPOS, wParam: 6)
		mainEditor.send(Sci.SCI_SETXOFFSET, wParam: 12)
		#expect(mainEditor.send(Sci.SCI_GETFOLDEXPANDED, wParam: 0) == 1)
		mainEditor.send(Sci.SCI_TOGGLEFOLD, wParam: 0)
		#expect(mainEditor.send(Sci.SCI_GETFOLDEXPANDED, wParam: 0) == 0)

		// Switching tabs stores that state, and switching back restores it.
		await workspace.activate(plain.id, in: .main)
		#expect(workspace.pane(.main).editor.send(Sci.SCI_GETFOLDEXPANDED, wParam: 0) == 1)
		await workspace.activate(folded.id, in: .main)
		let restored = workspace.pane(.main).editor.readViewState()
		#expect(restored.caretPosition == 6)
		#expect(restored.xOffset == 12)
		#expect(restored.foldedHeaderLines == [0])

		// The sub view has its own state for the same buffer: one document, two positions.
		await workspace.cloneActiveToOtherView()
		let subEditor = workspace.pane(.sub).editor
		subEditor.send(Sci.SCI_SETANCHOR, wParam: 24)
		subEditor.send(Sci.SCI_SETCURRENTPOS, wParam: 24)
		let subPlain = try await open(plainURL, in: workspace)
		#expect(workspace.tabs(.sub).buffers == [folded.id, subPlain.id])
		await workspace.activate(folded.id, in: .sub)
		#expect(workspace.pane(.sub).editor.send(Sci.SCI_GETCURRENTPOS) == 24)

		// And the main view still has its own, undisturbed by the sub view's switching.
		await workspace.activate(folded.id, in: .main)
		#expect(workspace.pane(.main).editor.send(Sci.SCI_GETCURRENTPOS) == 6)
		#expect(workspace.pane(.main).editor.send(Sci.SCI_GETXOFFSET) == 12)
	}
}
