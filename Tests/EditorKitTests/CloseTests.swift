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
		#expect(await workspace.close(buffer.id, in: .main) == false)
		#expect(decisions.saveBeforeCloseCalls.count == 1)
		#expect(workspace.tabs(.main).contains(buffer.id))
		#expect(workspace.pane(.main).buffer === buffer)
		#expect(buffer.isDirty)
		#expect(try Data(contentsOf: url) == Data("one\n".utf8))

		// No closes without saving.
		decisions.saveBeforeCloseAnswer = .discard
		#expect(await workspace.close(buffer.id, in: .main))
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

		#expect(await workspace.close(buffer.id, in: .main))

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

		#expect(await workspace.close(second.id, in: .main))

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

		#expect(await workspace.close(only.id, in: .main) == false)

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

		#expect(await workspace.close(buffer.id, in: .main))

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

		#expect(await workspace.close(buffer.id, in: .sub))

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

		#expect(await workspace.close(second.id, in: .main))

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

		#expect(await workspace.close(second.id, in: .main))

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
		#expect(await workspace.close(second.id, in: .main))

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
}
