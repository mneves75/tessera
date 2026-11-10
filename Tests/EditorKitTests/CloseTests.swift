import AppKit
import Foundation
import Testing

@testable import EditorKit

/// Closing a tab, in both views (VIEW-CLOSE-1).
@MainActor
struct CloseTests {
	init() {
		_ = NSApplication.shared
	}

	private func open(_ url: URL, in workspace: Workspace) async throws -> Buffer {
		try #require(await workspace.open(url: url))
	}

	// MARK: - The prompt

	@Test func aDirtyBufferAsksYesNoCancelAndCancelKeepsEverything() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "dirty.txt", in: directory)

		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let buffer = try await open(url, in: workspace)
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		#expect(buffer.isDirty)

		// Cancel aborts the close and nothing changes.
		decisions.saveBeforeCloseAnswer = .cancel
		#expect(await workspace.close(buffer.id, in: .main) == .cancelled)
		#expect(decisions.saveBeforeCloseCalls.count == 1)
		#expect(workspace.tabs(.main).contains(buffer.id))
		#expect(workspace.pane(.main).buffer === buffer)
		#expect(buffer.isDirty)
		#expect(try Data(contentsOf: url) == Data("one\n".utf8))

		// No closes without saving.
		decisions.saveBeforeCloseAnswer = .discard
		#expect(await workspace.close(buffer.id, in: .main) == .closed)
		#expect(!workspace.tabs(.main).contains(buffer.id))
		#expect(workspace.store.buffer(id: buffer.id) == nil)
		#expect(try Data(contentsOf: url) == Data("one\n".utf8))
	}

	@Test func yesSavesFirstAndThenCloses() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "saved.txt", in: directory)

		let decisions = TestDecisions()
		decisions.saveBeforeCloseAnswer = .save
		decisions.savesForReal = true
		let workspace = try TestSupport.workspace(decisions)
		let buffer = try await open(url, in: workspace)
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))

		#expect(await workspace.close(buffer.id, in: .main) == .closed)

		#expect(decisions.saveCalls.count == 1)
		#expect(try Data(contentsOf: url) == Data("edited\n".utf8))
		#expect(!workspace.tabs(.main).contains(buffer.id))
	}

	@Test func anUntitledEmptyBufferClosesSilently() async throws {
		let decisions = TestDecisions()
		decisions.saveBeforeCloseAnswer = .cancel
		let workspace = try TestSupport.workspace(decisions)
		let second = try await workspace.newDocument()
		#expect(second.isUntitled)
		#expect(workspace.tabs(.main).buffers.count == 2)

		#expect(await workspace.close(second.id, in: .main) == .closed)

		#expect(decisions.saveBeforeCloseCalls.isEmpty)
		#expect(workspace.tabs(.main).buffers.count == 1)
		#expect(workspace.store.buffer(id: second.id) == nil)
	}

	// MARK: - The last tab of a view

	@Test func theOnlyCleanUntitledTabOfAViewCannotBeClosed() async throws {
		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let only = try #require(workspace.activeBuffer)
		#expect(only.isUntitled && !only.isDirty)

		#expect(await workspace.close(only.id, in: .main) == .stays)

		#expect(workspace.tabs(.main).buffers == [only.id])
		#expect(workspace.store.buffer(id: only.id) === only)
		#expect(decisions.saveBeforeCloseCalls.isEmpty)
	}

	@Test func closingTheOnlyTabOfAViewInsertsAFreshUntitled() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try TestSupport.write("one\n", to: "only.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let buffer = try await open(url, in: workspace)
		#expect(workspace.tabs(.main).buffers == [buffer.id])

		#expect(await workspace.close(buffer.id, in: .main) == .closed)

		let tabs = workspace.tabs(.main)
		#expect(tabs.buffers.count == 1)
		let activeID = try #require(tabs.activeID)
		let fresh = try #require(workspace.store.buffer(id: activeID))
		#expect(fresh.isUntitled)
		#expect(fresh.name == "new 1")
		#expect(fresh.text.isEmpty)
		#expect(workspace.pane(.main).buffer === fresh)
	}

	@Test func theViewHidesWhenItIsLeftWithOneCleanUntitledTabAndTheOtherViewIsVisible() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let first = try TestSupport.write("a\n", to: "a.txt", in: directory)
		let second = try TestSupport.write("b\n", to: "b.txt", in: directory)

		let workspace = try TestSupport.workspace()
		_ = try await open(first, in: workspace)
		let buffer = try await open(second, in: workspace)
		// Clone it into the sub view so the sub view is visible and holds one tab.
		await workspace.cloneActiveToOtherView()
		#expect(workspace.isSubViewVisible)

		#expect(await workspace.close(buffer.id, in: .sub) == .closed)

		#expect(!workspace.isSubViewVisible)
		#expect(workspace.activeView == .main)
		// The sub view keeps its fresh untitled tab, ready for the next move or clone.
		#expect(workspace.tabs(.sub).buffers.count == 1)
		#expect(workspace.tabs(.sub).activeID != buffer.id)
	}

	// MARK: - Which tab is activated next (step 5)

	@Test func closingTheActiveTabActivatesTheMostRecentlyUsedOneWhenMRUIsOn() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "b.txt", in: directory)
		let c = try TestSupport.write("c\n", to: "c.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let first = try await open(a, in: workspace)
		let second = try await open(b, in: workspace)
		let third = try await open(c, in: workspace)
		#expect(workspace.tabs(.main).buffers == [first.id, second.id, third.id])
		#expect(workspace.usesMRU)

		// Activation order b -> a -> b leaves the first buffer as the most recently used other tab.
		await workspace.activate(first.id, in: .main)
		await workspace.activate(second.id, in: .main)

		#expect(await workspace.close(second.id, in: .main) == .closed)

		#expect(workspace.tabs(.main).activeID == first.id)
	}

	@Test func closingTheActiveTabTakesTheSameIndexWhenMRUIsOff() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "b.txt", in: directory)
		let c = try TestSupport.write("c\n", to: "c.txt", in: directory)

		let workspace = try TestSupport.workspace()
		workspace.usesMRU = false
		let first = try await open(a, in: workspace)
		let second = try await open(b, in: workspace)
		let third = try await open(c, in: workspace)

		await workspace.activate(first.id, in: .main)
		await workspace.activate(second.id, in: .main)

		#expect(await workspace.close(second.id, in: .main) == .closed)

		// The tab now at the closed one's index, not the most recently used one.
		#expect(workspace.tabs(.main).activeID == third.id)
	}

	@Test func closingTheLastTabInTheBarActivatesThePreviousOneWhenMRUIsOff() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "b.txt", in: directory)

		let workspace = try TestSupport.workspace()
		workspace.usesMRU = false
		let first = try await open(a, in: workspace)
		let second = try await open(b, in: workspace)

		await workspace.activate(second.id, in: .main)
		#expect(await workspace.close(second.id, in: .main) == .closed)

		#expect(workspace.tabs(.main).activeID == first.id)
	}

	// MARK: - Close all

	@Test func closeAllLeavesOneFreshUntitledTabPerView() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "b.txt", in: directory)

		let workspace = try TestSupport.workspace()
		_ = try await open(a, in: workspace)
		_ = try await open(b, in: workspace)
		await workspace.cloneActiveToOtherView()

		#expect(await workspace.closeAll())

		#expect(workspace.tabs(.main).buffers.count == 1)
		#expect(workspace.tabs(.sub).buffers.count == 1)
		#expect(workspace.store.buffers.filter { !$0.isUntitled }.isEmpty)
	}

	// MARK: - Close All: ask first, then close (fileCloseAll, NppIO.cpp:1204-1400)

	@Test func closeAllClosesTheTabsOfBothViewsWhenTheMainViewHoldsOnlyNewOne() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let b = try TestSupport.write("b\n", to: "b.txt", in: directory)
		let c = try TestSupport.write("c\n", to: "c.txt", in: directory)

		let workspace = try TestSupport.workspace()
		// Build main = ["new 1"], sub = ["b.txt", "c.txt"]: the untitled tab stays visible because
		// the main view still had another tab when it was left alone.
		let untitled = try #require(workspace.activeBuffer)
		_ = try await workspace.newDocument()
		let bBuffer = try #require(await workspace.open(url: b))
		await workspace.cloneActiveToOtherView()
		#expect(await workspace.close(bBuffer.id, in: .main) == .closed)
		#expect(await workspace.close(try #require(workspace.tabs(.main).buffers.last), in: .main) == .closed)
		#expect(workspace.tabs(.main).buffers == [untitled.id])
		#expect(workspace.isVisible(.main))
		workspace.activate(view: .sub)
		let cBuffer = try #require(await workspace.open(url: c))
		#expect(workspace.tabs(.sub).buffers == [bBuffer.id, cBuffer.id])
		#expect(workspace.tabs(.main).buffers.count == 1)
		let onlyMain = untitled.id
		workspace.activate(view: .main)

		#expect(await workspace.closeAll())

		// The clean untitled tab of the main view stays (it is not a cancel), and every named tab
		// went; the sub view is left with a fresh untitled tab and hides.
		#expect(workspace.tabs(.main).buffers == [onlyMain])
		#expect(workspace.store.buffer(id: bBuffer.id) == nil)
		#expect(workspace.store.buffer(id: cBuffer.id) == nil)
		#expect(workspace.store.buffers.filter { !$0.isUntitled }.isEmpty)
		#expect(!workspace.isSubViewVisible)
	}

	@Test func closeAllAsksAboutEveryDirtyBufferBeforeClosingAny() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "all-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "all-b.txt", in: directory)

		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let first = try #require(await workspace.open(url: a))
		let second = try #require(await workspace.open(url: b))
		try workspace.pane(.main).editor.setText(Data("mine a\n".utf8))
		await workspace.activate(second.id, in: .main)
		try workspace.pane(.main).editor.setText(Data("mine b\n".utf8))

		// A cancel anywhere aborts the whole command, and nothing is closed while the questions are
		// still being asked.
		let cancelling = TestDecisions()
		cancelling.saveBeforeCloseManyAnswer = .cancel
		let cancelWorkspace = try TestSupport.workspace(cancelling)
		let c1 = try #require(await cancelWorkspace.open(url: a))
		let c2 = try #require(await cancelWorkspace.open(url: b))
		try cancelWorkspace.pane(.main).editor.setText(Data("mine a\n".utf8))
		await cancelWorkspace.activate(c2.id, in: .main)
		try cancelWorkspace.pane(.main).editor.setText(Data("mine b\n".utf8))

		#expect(await cancelWorkspace.closeAll() == false)
		#expect(cancelWorkspace.tabs(.main).buffers == [c1.id, c2.id])
		#expect(cancelWorkspace.store.buffer(id: c1.id) === c1)
		#expect(cancelWorkspace.store.buffer(id: c2.id) === c2)
		#expect(cancelling.saveBeforeCloseManyCalls.count == 1)
		#expect(try Data(contentsOf: a) == Data("a\n".utf8))
		#expect(try Data(contentsOf: b) == Data("b\n".utf8))

		// Discard everywhere closes both, without saving either.
		decisions.saveBeforeCloseManyAnswer = .discard
		#expect(await workspace.closeAll())
		#expect(workspace.store.buffer(id: first.id) == nil)
		#expect(workspace.store.buffer(id: second.id) == nil)
		#expect(decisions.saveCalls.isEmpty)
	}

	@Test func closeAllOffersYesToAllAndNoToAll() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "yesall-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "yesall-b.txt", in: directory)

		let decisions = TestDecisions()
		decisions.saveBeforeCloseManyAnswer = .saveAll
		decisions.savesForReal = true
		let workspace = try TestSupport.workspace(decisions)
		let first = try #require(await workspace.open(url: a))
		let second = try #require(await workspace.open(url: b))
		await workspace.activate(first.id, in: .main)
		try workspace.pane(.main).editor.setText(Data("edited a\n".utf8))
		await workspace.activate(second.id, in: .main)
		try workspace.pane(.main).editor.setText(Data("edited b\n".utf8))

		#expect(await workspace.closeAll())

		// *Yes to all* asks once and saves every later buffer without asking again.
		#expect(decisions.saveBeforeCloseManyCalls.count == 1)
		#expect(decisions.saveBeforeCloseManyCalls.first?.isMulti == true)
		#expect(decisions.saveCalls.count == 2)
		#expect(try Data(contentsOf: a) == Data("edited a\n".utf8))
		#expect(try Data(contentsOf: b) == Data("edited b\n".utf8))

		// *No to all* asks once, saves nothing, and closes everything.
		let noAll = TestDecisions()
		noAll.saveBeforeCloseManyAnswer = .discardAll
		let noAllWorkspace = try TestSupport.workspace(noAll)
		let noFirst = try #require(await noAllWorkspace.open(url: a))
		let noSecond = try #require(await noAllWorkspace.open(url: b))
		await noAllWorkspace.activate(noFirst.id, in: .main)
		try noAllWorkspace.pane(.main).editor.setText(Data("dropped a\n".utf8))
		await noAllWorkspace.activate(noSecond.id, in: .main)
		try noAllWorkspace.pane(.main).editor.setText(Data("dropped b\n".utf8))

		#expect(await noAllWorkspace.closeAll())
		#expect(noAll.saveBeforeCloseManyCalls.count == 1)
		#expect(noAll.saveCalls.isEmpty)
		#expect(noAllWorkspace.store.buffers.filter { !$0.isUntitled }.isEmpty)
		#expect(try Data(contentsOf: a) == Data("edited a\n".utf8))
		#expect(try Data(contentsOf: b) == Data("edited b\n".utf8))
	}

	// MARK: - Close All But This

	@Test func closeAllButCurrentAlsoClosesACloneOfTheCurrentBuffer() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "but-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "but-b.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let first = try #require(await workspace.open(url: a))
		await workspace.cloneActiveToOtherView()
		workspace.activate(view: .main)
		let second = try #require(await workspace.open(url: b))
		#expect(workspace.tabs(.main).buffers == [first.id, second.id])
		#expect(workspace.tabs(.sub).buffers == [first.id])

		#expect(await workspace.closeAllButCurrent())

		// `fileCloseAllButCurrent` closes every tab of the non-current view, the current buffer's
		// clone included, and everything but the active tab of the current view (NppIO.cpp:1723-1760).
		#expect(workspace.tabs(.main).buffers == [second.id])
		#expect(!workspace.tabs(.sub).contains(first.id))
		#expect(workspace.store.buffer(id: first.id) == nil)
		#expect(workspace.store.buffer(id: second.id) === second)
	}

	@Test func closeAllButActsOnTheClickedTabAndNotTheActiveOne() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "click-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "click-b.txt", in: directory)
		let c = try TestSupport.write("c\n", to: "click-c.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let first = try #require(await workspace.open(url: a))
		let second = try #require(await workspace.open(url: b))
		let third = try #require(await workspace.open(url: c))
		#expect(workspace.tabs(.main).activeID == third.id)

		#expect(await workspace.closeAllBut(first.id, in: .main))

		// The clicked tab survives; the active one goes with the rest.
		#expect(workspace.tabs(.main).buffers == [first.id])
		#expect(workspace.store.buffer(id: second.id) == nil)
		#expect(workspace.store.buffer(id: third.id) == nil)
	}

	/// VIEW-CLOSE-1 step 1 applied to the whole Close All family: a buffer still shown in its other
	/// view is a clone close, which never asks. Only closing the final retained reference of a dirty
	/// buffer may prompt.
	@Test func closeAllButCurrentDoesNotAskAboutADirtyCloneItKeeps() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "kept-clone-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "kept-clone-b.txt", in: directory)

		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let current = try #require(await workspace.open(url: a))
		await workspace.cloneActiveToOtherView()
		workspace.activate(view: .main)
		let other = try #require(await workspace.open(url: b))
		await workspace.activate(current.id, in: .main)
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		#expect(current.isDirty)

		// Cancel would abort the command if it were asked, which is what proves nothing asked.
		decisions.saveBeforeCloseManyAnswer = .cancel
		#expect(await workspace.closeAllButCurrent())

		#expect(decisions.saveBeforeCloseManyCalls.isEmpty)
		// The other tab and the clone both closed, and the dirty current buffer is untouched.
		#expect(workspace.tabs(.main).buffers == [current.id])
		#expect(!workspace.tabs(.sub).contains(current.id))
		#expect(workspace.store.buffer(id: other.id) == nil)
		#expect(workspace.store.buffer(id: current.id) === current)
		#expect(current.isDirty)
		#expect(current.text == Data("edited\n".utf8))
		#expect(try Data(contentsOf: a) == Data("a\n".utf8))
	}

	@Test func closingAllToTheSideOfATabKeepsADirtyCloneWithoutAsking() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "side-clone-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "side-clone-b.txt", in: directory)

		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let first = try #require(await workspace.open(url: a))
		let second = try #require(await workspace.open(url: b))
		// Both buffers cloned into the sub view, so both tabs there are clones.
		await workspace.activate(first.id, in: .main)
		await workspace.cloneActiveToOtherView()
		await workspace.activate(second.id, in: .main)
		await workspace.cloneActiveToOtherView()
		#expect(workspace.tabs(.sub).buffers == [first.id, second.id])

		// The first buffer is dirty, and closing everything to the left of the second one's clone
		// closes only that clone: the main view still holds it, so nothing is lost and nothing asks.
		await workspace.activate(first.id, in: .main)
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		#expect(first.isDirty)
		decisions.saveBeforeCloseManyAnswer = .cancel
		#expect(await workspace.closeAll(in: .sub, onSide: .left, of: second.id))

		#expect(decisions.saveBeforeCloseManyCalls.isEmpty)
		#expect(workspace.tabs(.sub).buffers == [second.id])
		#expect(workspace.tabs(.main).buffers == [first.id, second.id])
		#expect(workspace.store.buffer(id: first.id) === first)
		#expect(first.isDirty)

		// Closing the last retained reference still asks, and Cancel still aborts everything.
		decisions.saveBeforeCloseManyCalls.removeAll()
		#expect(await workspace.closeAll() == false)
		#expect(decisions.saveBeforeCloseManyCalls.count == 1)
		#expect(decisions.saveBeforeCloseManyCalls.first?.buffer === first)
		#expect(workspace.store.buffer(id: first.id) === first)
		#expect(first.isDirty)
	}

	// MARK: - The view hides (canHideView, Notepad_plus.cpp:4898-4908)

	@Test func theMainViewHidesWhenItIsLeftWithOneCleanUntitledTab() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "hide-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "hide-b.txt", in: directory)

		let workspace = try TestSupport.workspace()
		let first = try #require(await workspace.open(url: a))
		let second = try #require(await workspace.open(url: b))
		await workspace.cloneActiveToOtherView()
		workspace.activate(view: .main)
		#expect(workspace.tabs(.main).buffers == [first.id, second.id])
		#expect(workspace.isSubViewVisible)

		#expect(await workspace.close(first.id, in: .main) == .closed)
		#expect(await workspace.close(second.id, in: .main) == .closed)

		// The main view is left with one clean untitled tab and the sub view is visible, so the main
		// view hides instead of keeping a fresh "new N" beside it.
		#expect(!workspace.isVisible(.main))
		#expect(workspace.isVisible(.sub))
		#expect(workspace.activeView == .sub)
		#expect(workspace.tabs(.main).buffers.count == 1)

		// An untitled buffer only a hidden view holds does not reserve its number
		// (Buffer.cpp:1755-1757).
		let fresh = try await workspace.newDocument()
		#expect(fresh.name == "new 1")
		#expect(workspace.tabs(.sub).activeID == fresh.id)
	}

	// MARK: - A buffer closed while its question is open

	@Test func aBufferClosedUnderAQuestionIsNotTouchedByTheAnswer() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "under-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "under-b.txt", in: directory)

		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let first = try #require(await workspace.open(url: a))
		_ = try #require(await workspace.open(url: b))
		await workspace.activate(first.id, in: .main)
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))
		#expect(first.isDirty)

		// The close that was already in flight releases the buffer while the question is open.
		decisions.whileAsking = { [weak workspace] in
			workspace?.closeWithoutAsking(first.id, in: .main)
		}
		decisions.saveBeforeCloseAnswer = .discard

		#expect(await workspace.close(first.id, in: .main) == .cancelled)

		#expect(decisions.saveBeforeCloseCalls.count == 1)
		#expect(workspace.store.buffer(id: first.id) == nil)
		#expect(!workspace.tabs(.main).contains(first.id))
	}

	@Test func otherCommandsDoNotRunWhileAQuestionIsOpen() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let a = try TestSupport.write("a\n", to: "gate-a.txt", in: directory)
		let b = try TestSupport.write("b\n", to: "gate-b.txt", in: directory)
		let c = try TestSupport.write("c\n", to: "gate-c.txt", in: directory)

		let decisions = TestDecisions()
		let workspace = try TestSupport.workspace(decisions)
		let first = try #require(await workspace.open(url: a))
		let second = try #require(await workspace.open(url: b))
		await workspace.activate(first.id, in: .main)
		try workspace.pane(.main).editor.setText(Data("edited\n".utf8))

		var observed: [String] = []
		decisions.whileAsking = { [weak workspace] in
			guard let workspace else { return }
			observed.append("asking=\(workspace.isAsking)")
			// Every command is refused while the question waits for its answer.
			observed.append("close=\(await workspace.close(second.id, in: .main))")
			observed.append("open=\(await workspace.open(url: c) == nil)")
			observed.append("save=\(await workspace.saveActive())")
			await workspace.moveOrClone(second.id, from: .main, clone: false)
			observed.append("moved=\(workspace.tabs(.sub).contains(second.id))")
			observed.append("new=\((try? await workspace.newDocument()) == nil)")
		}
		decisions.saveBeforeCloseAnswer = .cancel

		#expect(await workspace.close(first.id, in: .main) == .cancelled)

		#expect(
			observed == [
				"asking=true", "close=cancelled", "open=true", "save=false", "moved=false",
				"new=true",
			])
		#expect(workspace.tabs(.main).buffers == [first.id, second.id])
		#expect(!workspace.isAsking)
	}
}
