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

		#expect(await workspace.close(buffer.id, in: .sub) == .closed)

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

		#expect(await workspace.close(buffer.id, in: .main) == .closed)

		// The document is gone from the store (Buffer.cpp:926-939); a fresh untitled tab took the
		// closed tab's place, so the count is one again and it is not the closed buffer.
		#expect(workspace.store.buffer(id: buffer.id) == nil)
		#expect(workspace.store.buffer(forURL: url) == nil)
		#expect(!workspace.store.buffers.contains { $0 === buffer })
		#expect(workspace.store.buffers.count == 1)
		#expect(workspace.store.buffers.first?.isUntitled == true)
		// The store dropped its Scintilla reference, so the engine can destroy the document
		// (Buffer.cpp:926-939, VIEW-REF-1).
		#expect(buffer.document.isReleased)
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

		// Opening a path the other view holds activates it there and never clones it into the active
		// view (VIEW-OPEN-1 step 1, `switchToFile`, Notepad_plus.cpp:5993-6015).
		let again = try await open(plainURL, in: workspace)
		#expect(again === plain)
		#expect(workspace.tabs(.sub).buffers == [folded.id])
		#expect(workspace.activeView == .main)
		#expect(workspace.tabs(.main).activeID == plain.id)

		await workspace.activate(folded.id, in: .sub)
		#expect(workspace.pane(.sub).editor.send(Sci.SCI_GETCURRENTPOS) == 24)

		// And the main view still has its own, undisturbed by the sub view's switching.
		await workspace.activate(folded.id, in: .main)
		#expect(workspace.pane(.main).editor.send(Sci.SCI_GETCURRENTPOS) == 6)
		#expect(workspace.pane(.main).editor.send(Sci.SCI_GETXOFFSET) == 12)
	}

	// MARK: - Activation state (VIEW-TAB-1)

	@Test func theSelectionModeIsOffAfterAnOpenAndAfterATabSwitch() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let first = try TestSupport.write("one two three\n", to: "sel-a.txt", in: directory)
		let second = try TestSupport.write("four five\n", to: "sel-b.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let a = try await open(first, in: workspace)
		let editor = workspace.pane(.main).editor
		// SCI_SETSELECTIONMODE turns move-extends-selection on; upstream cancels it again in the same
		// step (ScintillaEditView.cpp:2239-2242). Left on, an arrow key extends the selection and the
		// next character typed replaces it.
		#expect(editor.send(Sci.SCI_GETMOVEEXTENDSSELECTION) == 0)
		editor.send(Sci.SCI_SETANCHOR, wParam: 5)
		editor.send(Sci.SCI_SETCURRENTPOS, wParam: 5)
		editor.send(Sci.SCI_CHARLEFT)
		editor.send(Sci.SCI_CHARLEFT)
		#expect(editor.send(Sci.SCI_GETSELECTIONSTART) == editor.send(Sci.SCI_GETSELECTIONEND))

		// And again after a tab switch, which restores the stored state the same way.
		let b = try await open(second, in: workspace)
		await workspace.activate(a.id, in: .main)
		#expect(workspace.pane(.main).editor.send(Sci.SCI_GETMOVEEXTENDSSELECTION) == 0)
		workspace.pane(.main).editor.send(Sci.SCI_CHARRIGHT)
		workspace.pane(.main).editor.send(Sci.SCI_CHARRIGHT)
		#expect(
			workspace.pane(.main).editor.send(Sci.SCI_GETSELECTIONSTART)
				== workspace.pane(.main).editor.send(Sci.SCI_GETSELECTIONEND))
		#expect(b.id != a.id)
	}

	// MARK: - Move and clone into a single clean untitled tab (VIEW-MOVE-1 step 2)

	@Test func aMoveCarriesTheCaretToTheDestinationView() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let first = try TestSupport.write("one two three\n", to: "caret-a.txt", in: directory)
		let other = try TestSupport.write("other\n", to: "caret-b.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let a = try await open(first, in: workspace)
		_ = try await open(other, in: workspace)
		await workspace.activate(a.id, in: .main)
		let editor = workspace.pane(.main).editor
		editor.send(Sci.SCI_SETANCHOR, wParam: 4)
		editor.send(Sci.SCI_SETCURRENTPOS, wParam: 4)

		await workspace.moveActiveToOtherView()

		// `setPosition(buf->getPosition(_pEditView), _pNonEditView)`: the destination view shows the
		// caret the source view had (Notepad_plus.cpp:5216).
		#expect(workspace.pane(.sub).buffer === a)
		#expect(workspace.pane(.sub).editor.send(Sci.SCI_GETCURRENTPOS) == 4)
	}

	@Test func aCloneTakesThePlaceOfTheCleanUntitledTabInAReShownSubView() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "reshown.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try await open(url, in: workspace)
		await workspace.cloneActiveToOtherView()
		#expect(await workspace.close(buffer.id, in: .sub) == .closed)
		#expect(!workspace.isSubViewVisible)
		let freshID = try #require(workspace.tabs(.sub).activeID)

		workspace.activate(view: .main)
		await workspace.cloneActiveToOtherView()

		// The clone takes the fresh tab's place instead of appending beside it
		// (`loadBufferIntoView`, Notepad_plus.cpp:4931-4952).
		#expect(workspace.tabs(.sub).buffers == [buffer.id])
		#expect(workspace.store.buffer(id: freshID) == nil)
		#expect(workspace.isSubViewVisible)
	}

	@Test func aMoveTakesThePlaceOfTheSingleCleanUntitledTabInTheDestination() async throws {
		let workspace = try TestSupport.workspace()
		let untitled = try #require(workspace.activeBuffer)
		#expect(untitled.name == "new 1")
		let moved = try await workspace.newDocument()
		await workspace.cloneActiveToOtherView()
		#expect(await workspace.close(moved.id, in: .main) == .closed)
		#expect(workspace.tabs(.main).buffers == [untitled.id])
		#expect(workspace.isVisible(.main))

		await workspace.moveOrClone(moved.id, from: .sub, clone: false)

		#expect(workspace.tabs(.main).buffers == [moved.id])
		#expect(workspace.store.buffer(id: untitled.id) == nil)
		#expect(workspace.activeView == .main)
	}

	// MARK: - The scroll position (VIEW-TAB-1, ScintillaEditView.cpp:2209-2218)

	@Test func aStoredScrollPositionIsADocumentLineSoAFoldAboveItKeepsItsPlace() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		// A block on the first lines, so collapsing it moves every display line below it.
		let body = (1...40).map { "\tint a\($0) = \($0);\n" }.joined()
		let tail = (1...60).map { "int tail\($0) = \($0);\n" }.joined()
		let foldedURL = try TestSupport.write(
			"int main() {\n" + body + "}\n" + tail, to: "scroll.cpp", in: directory)
		let plainURL = try TestSupport.write("plain\n", to: "scroll.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let folded = try await open(foldedURL, in: workspace)
		let plain = try await open(plainURL, in: workspace)
		await workspace.activate(folded.id, in: .main)
		let editor = workspace.pane(.main).editor
		#expect(editor.send(Sci.SCI_GETFOLDEXPANDED, wParam: 0) == 1)
		editor.send(Sci.SCI_TOGGLEFOLD, wParam: 0)
		#expect(editor.send(Sci.SCI_GETFOLDEXPANDED, wParam: 0) == 0)

		editor.send(Sci.SCI_SETFIRSTVISIBLELINE, wParam: 50)
		let displayLine = editor.send(Sci.SCI_GETFIRSTVISIBLELINE)
		let docLine = editor.send(Sci.SCI_DOCLINEFROMVISIBLE, wParam: displayLine)
		// The fold puts the document line well below the display line, which is what tells the two
		// apart.
		#expect(docLine > displayLine)

		#expect(editor.readViewState().firstVisibleLine == docLine)

		await workspace.activate(plain.id, in: .main)
		await workspace.activate(folded.id, in: .main)

		let restored = workspace.pane(.main).editor
		#expect(restored.send(Sci.SCI_GETFIRSTVISIBLELINE) == displayLine)
		#expect(
			restored.send(
				Sci.SCI_DOCLINEFROMVISIBLE, wParam: restored.send(Sci.SCI_GETFIRSTVISIBLELINE))
				== docLine)
	}

	// MARK: - The tab walk (TaskList.cpp:239-243)

	@Test func nextTabStartsFromTheActiveIndexWhenMRUIsOff() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "walk-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "walk-b.txt", in: directory)
		let c = try TestSupport.write("c\n", to: "walk-c.txt", in: directory)

		let workspace = try TestSupport.workspace()
		workspace.usesMRU = false
		let first = try await open(a, in: workspace)
		let second = try await open(b, in: workspace)
		let third = try await open(c, in: workspace)

		await workspace.activate(first.id, in: .main)
		await workspace.activateNextTab()
		#expect(workspace.tabs(.main).activeID == second.id)

		// Previous starts from the active tab's index too, not from the end of the bar.
		await workspace.activate(second.id, in: .main)
		await workspace.activatePreviousTab()
		#expect(workspace.tabs(.main).activeID == first.id)
		#expect(third.id != first.id)
	}

	@Test func theMRUWalkEndsWhenControlIsReleased() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "mru-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "mru-b.txt", in: directory)
		let c = try TestSupport.write("c\n", to: "mru-c.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let first = try await open(a, in: workspace)
		let second = try await open(b, in: workspace)
		let third = try await open(c, in: workspace)
		#expect(workspace.usesMRU)

		await workspace.activate(second.id, in: .main)
		await workspace.activateNextTab()
		#expect(workspace.tabs(.main).activeID == third.id)

		// Control released: the walk ends, so the next ⌃Tab starts from the tab now active rather
		// than continuing to the next entry of the old walk.
		workspace.endMRUWalk()
		await workspace.activateNextTab()
		#expect(workspace.tabs(.main).activeID == second.id)
		#expect(first.id != second.id)
	}

	// MARK: - Document commands do not swap documents per notification

	@Test func readingTheStatusDoesNotReAttachTheScratchView() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let first = try TestSupport.write("aaa\n", to: "scratch-a.txt", in: directory)
		let second = try TestSupport.write("bbb\n", to: "scratch-b.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let a = try await open(first, in: workspace)
		_ = try await open(second, in: workspace)
		await workspace.activate(a.id, in: .main)
		// The scratch view still holds the other buffer's document.
		#expect(workspace.store.scratch.text == Data("bbb\n".utf8))

		// Reading a shown buffer's state must not swap the scratch view's document: the status bar
		// reads it on every engine notification, so re-attaching there would swap documents on every
		// keystroke (Buffer.cpp:841-847 keeps the scratch view for the commands no view runs).
		_ = a.isDirty
		_ = a.isReadOnly
		#expect(workspace.store.scratch.text == Data("bbb\n".utf8))
	}

	@Test func eachFileOfTheSameLanguageGetsItsOwnLexerKeywordsAndFoldProperty() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let body = "int main() {\n\treturn 0;\n}\n"
		let first = try TestSupport.write(body, to: "same-a.cpp", in: directory)
		let second = try TestSupport.write(body, to: "same-b.cpp", in: directory)

		let workspace = try TestSupport.workspace()
		let a = try await open(first, in: workspace)
		let b = try await open(second, in: workspace)

		// The lexer, its word lists and its properties belong to the document the view shows
		// (`ScintillaBase::DocumentLexState()` returns the document's state, ScintillaBase.cxx:642-647),
		// so a second file of the same language needs the same setup as the first.
		#expect(workspace.tabs(.main).activeID == b.id)
		let editor = workspace.pane(.main).editor
		// `int` is in the cpp language's type words, keyword set 1 (langs.model.xml, setCppLexer).
		#expect(editor.style(at: 0) == Sci.SCE_C_WORD2)
		#expect(
			editor.send(Sci.SCI_GETFOLDLEVEL, wParam: 0) & Sci.SC_FOLDLEVELHEADERFLAG != 0)

		// Each document keeps its own: switching back finds the first one styled and foldable.
		await workspace.activate(a.id, in: .main)
		let back = workspace.pane(.main).editor
		#expect(back.style(at: 0) == Sci.SCE_C_WORD2)
		#expect(
			back.send(Sci.SCI_GETFOLDLEVEL, wParam: 0) & Sci.SC_FOLDLEVELHEADERFLAG != 0)
	}

	@Test func aTabSwitchBackDoesNotReLexTheWholeDocument() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		// Two documents of the same language, long enough that styling all of one is visible.
		let body = (1...400).map { "int v\($0) = \($0);\n" }.joined()
		let first = try TestSupport.write(body, to: "rellex-a.cpp", in: directory)
		let second = try TestSupport.write(body, to: "rellex-b.cpp", in: directory)

		let workspace = try TestSupport.workspace()
		let a = try await open(first, in: workspace)
		let b = try await open(second, in: workspace)
		await workspace.activate(a.id, in: .main)
		let editor = workspace.pane(.main).editor
		// Showing the buffer styled all of it.
		#expect(editor.send(Sci.SCI_GETENDSTYLED) == editor.length)

		// Text added since the last styling is unstyled, so SCI_GETENDSTYLED stops where it was.
		let tail = Data("int tail;\n".utf8)
		tail.withUnsafeBytes { buffer in
			_ = editor.send(
				Sci.SCI_INSERTTEXT, wParam: editor.length,
				lParam: Int(bitPattern: buffer.baseAddress))
		}
		let styled = editor.send(Sci.SCI_GETENDSTYLED)
		#expect(styled == editor.length - tail.count)

		await workspace.activate(b.id, in: .main)
		await workspace.activate(a.id, in: .main)

		// Styling belongs to the document and is kept, so switching back to a buffer of the same
		// language does not run the lexer over the whole document again (bufferUpdated's
		// BufferChangeLexing step, ScintillaEditView.cpp:2462-2469).
		#expect(workspace.pane(.main).editor.send(Sci.SCI_GETENDSTYLED) == styled)
	}
}
