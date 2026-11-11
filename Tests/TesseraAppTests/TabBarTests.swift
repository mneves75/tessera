import AppKit
import Foundation
import Testing
import UniformTypeIdentifiers

@testable import EditorKit
@testable import Tessera

/// The tab bar's decisions that do not need pixels: what the trailing slot shows, what VoiceOver
/// reads, where the drag insertion line goes, and which view the "+" button creates its document in.
@MainActor
struct TabBarTests {
	init() {
		_ = NSApplication.shared
	}

	// MARK: - Trailing slot

	@Test func trailingSlotShowsCloseOnHoverOrActiveThenDirtyDotThenNothing() {
		for isDirty in [false, true] {
			#expect(TabPresentation.trailingSlot(isHovered: true, isActive: false, isDirty: isDirty) == .close)
			#expect(TabPresentation.trailingSlot(isHovered: false, isActive: true, isDirty: isDirty) == .close)
			#expect(TabPresentation.trailingSlot(isHovered: true, isActive: true, isDirty: isDirty) == .close)
		}
		#expect(TabPresentation.trailingSlot(isHovered: false, isActive: false, isDirty: true) == .dirtyDot)
		#expect(TabPresentation.trailingSlot(isHovered: false, isActive: false, isDirty: false) == .empty)
	}

	// MARK: - Accessibility label

	@Test func accessibilityLabelIsTheNameWithEditedAndReadOnly() {
		#expect(TabPresentation.accessibilityLabel(name: "notes.txt", isDirty: false, isReadOnly: false) == "notes.txt")
		#expect(
			TabPresentation.accessibilityLabel(name: "notes.txt", isDirty: true, isReadOnly: false)
				== "notes.txt, edited")
		#expect(
			TabPresentation.accessibilityLabel(name: "notes.txt", isDirty: false, isReadOnly: true)
				== "notes.txt, read-only")
		#expect(
			TabPresentation.accessibilityLabel(name: "notes.txt", isDirty: true, isReadOnly: true)
				== "notes.txt, edited, read-only")
	}

	// MARK: - Insertion line

	/// For every source tab and every drop spot in one view, the line's gap is exactly where
	/// `ViewTabs.move` puts the tab: removing the dragged tab and inserting it at the gap (adjusted for
	/// the removal) gives the same order as the drop does. A drop that changes nothing shows no line.
	@Test func insertionLineInTheSameViewMarksWhereTheDropLands() {
		let ids: [Buffer.ID] = [10, 11, 12, 13, 14]
		var tabs = ViewTabs()
		for id in ids { tabs.append(id) }
		tabs.select(0)

		let spots: [DropSpot] = ids.indices.map { .tab($0) } + [.end]
		for (source, id) in ids.enumerated() {
			for spot in spots {
				let gap = TabPresentation.insertionGap(
					dragging: id, from: .main, over: spot, in: .main, tabs: tabs)

				var dropped = tabs
				dropped.move(id, to: spot.destination(count: ids.count))

				if dropped.buffers == ids {
					#expect(gap == nil, "source \(source), \(spot): a no-op drop shows a line at \(String(describing: gap))")
					continue
				}
				guard let gap else {
					Issue.record("source \(source), \(spot): the drop moves the tab but no line is shown")
					continue
				}
				#expect((0...ids.count).contains(gap))
				var expected = ids
				expected.remove(at: source)
				expected.insert(id, at: gap > source ? gap - 1 : gap)
				#expect(dropped.buffers == expected, "source \(source), \(spot), gap \(gap)")
			}
		}
	}

	/// From the other view, a drop appends the tab (`addTab`), so the line sits after the last tab;
	/// a buffer the view already holds is only activated, so there is no line.
	@Test func insertionLineFromTheOtherViewMarksTheEnd() {
		var tabs = ViewTabs()
		for id in [20, 21, 22] { tabs.append(id) }
		tabs.select(1)
		for spot in [DropSpot.tab(0), .tab(2), .end] {
			#expect(TabPresentation.insertionGap(dragging: 99, from: .main, over: spot, in: .sub, tabs: tabs) == 3)
			#expect(TabPresentation.insertionGap(dragging: 21, from: .main, over: spot, in: .sub, tabs: tabs) == nil)
		}
	}

	/// Slice 2b's review finding: from the other view the line marks the end, and when the bar's tabs
	/// overflow with the last one scrolled out of sight, a line on that tab would be invisible, so it
	/// goes to the trailing edge of the visible tab area instead.
	@Test func insertionLineFromTheOtherViewStaysVisibleWhenTheTabsOverflow() {
		let count = 30
		#expect(
			TabPresentation.insertionMark(gap: count, count: count, fromOtherView: true, lastTabTrailingIsVisible: false)
				== .visibleTrailingEdge)
		#expect(
			TabPresentation.insertionMark(gap: count, count: count, fromOtherView: true, lastTabTrailingIsVisible: true)
				== .afterLastTab)
		// In the same view the hovered tab is the one under the pointer, so it is in sight.
		#expect(
			TabPresentation.insertionMark(gap: count, count: count, fromOtherView: false, lastTabTrailingIsVisible: false)
				== .afterLastTab)
		#expect(
			TabPresentation.insertionMark(gap: 4, count: count, fromOtherView: false, lastTabTrailingIsVisible: false)
				== .beforeTab(4))
		#expect(
			TabPresentation.insertionMark(gap: nil, count: count, fromOtherView: true, lastTabTrailingIsVisible: false)
				== nil)
	}

	/// The last tab's trailing edge, in the scroller's visible coordinates, is in sight when it does not
	/// pass the scroller's width (half a point of rounding allowed).
	@Test func lastTabTrailingEdgeVisibility() {
		#expect(TabPresentation.isTrailingEdgeVisible(lastTabMaxX: 400, visibleWidth: 800))
		#expect(TabPresentation.isTrailingEdgeVisible(lastTabMaxX: 800.4, visibleWidth: 800))
		#expect(!TabPresentation.isTrailingEdgeVisible(lastTabMaxX: 3_000, visibleWidth: 800))
	}

	// MARK: - Drag pasteboard type

	/// A dragged tab travels as `com.mneves.tessera.tab` only, and the drop target reads it back.
	@Test func dragPayloadRoundTripsThroughTheTabType() async throws {
		let payload = DragPayload(view: .sub, id: 42)
		let provider = payload.itemProvider()
		#expect(provider.registeredTypeIdentifiers == ["com.mneves.tessera.tab"])
		#expect(!provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier))
		#expect(BufferDropTarget.accepts([provider]))
		#expect(await BufferDropTarget.payload(from: [provider]) == payload)
	}

	/// Plain text belongs to Scintilla: even text spelled like a tab payload is not a tab drop.
	@Test func plainTextIsNotAcceptedByTheTabDropTarget() async throws {
		let provider = NSItemProvider(object: DragPayload(view: .main, id: 1).encoded as NSString)
		#expect(!BufferDropTarget.accepts([provider]))
		#expect(await BufferDropTarget.payload(from: [provider]) == nil)
	}

	/// The app bundle exports the type, conforming to `public.data`, as the drop targets ask for it.
	@Test func infoPlistExportsTheTabType() throws {
		let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
			.deletingLastPathComponent().deletingLastPathComponent()
		let data = try Data(contentsOf: root.appendingPathComponent("Info.plist.in"))
		let plist = try #require(
			try PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any])
		let exported = try #require(plist["UTExportedTypeDeclarations"] as? [[String: Any]])
		let tab = try #require(exported.first { $0["UTTypeIdentifier"] as? String == "com.mneves.tessera.tab" })
		#expect(tab["UTTypeConformsTo"] as? [String] == ["public.data"])
		#expect(BufferDropTarget.acceptedTypes.map(\.identifier) == ["com.mneves.tessera.tab"])
	}

	// MARK: - New document in that view

	/// The "+" button and a double-click on the empty bar of the sub view create the document in the
	/// sub view, even while the main view has focus, and focus moves to the sub view.
	@Test func newDocumentFromTheSubViewBarLandsInTheSubView() async throws {
		let directory = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraTabBarTests-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		defer { try? FileManager.default.removeItem(at: directory) }
		let app = AppModel(decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		var opened: [Buffer] = []
		for name in ["first.txt", "second.txt"] {
			let url = directory.appendingPathComponent(name)
			try Data("\(name)\n".utf8).write(to: url)
			opened.append(try #require(await workspace.open(url: url)))
		}
		await workspace.activate(opened[1].id, in: .main)
		await workspace.moveActiveToOtherView()
		try #require(workspace.isVisible(.main) && workspace.isVisible(.sub))
		workspace.activate(view: .main)
		try #require(workspace.activeView == .main)
		let mainBefore = workspace.tabs(.main).buffers
		let subBefore = workspace.tabs(.sub).buffers

		await TabBar.newDocument(in: .sub, of: workspace, app: app)

		#expect(workspace.tabs(.main).buffers == mainBefore)
		let sub = workspace.tabs(.sub)
		#expect(sub.buffers.count == subBefore.count + 1)
		let created = try #require(sub.buffers.last)
		#expect(!subBefore.contains(created))
		#expect(sub.activeID == created)
		#expect(workspace.activeView == .sub)
	}

	/// A hidden view has no bar; asking it for a document is refused, not sent to the other view.
	@Test func newDocumentInAHiddenViewIsRefused() async throws {
		let workspace = try #require(Workspace(modelsDirectory: SnapshotTests.modelsDirectory))
		try #require(!workspace.isVisible(.sub))
		let mainBefore = workspace.tabs(.main).buffers
		await #expect(throws: WorkspaceError.viewHidden) {
			try await workspace.newDocument(in: .sub)
		}
		#expect(workspace.tabs(.main).buffers == mainBefore)
		#expect(workspace.tabs(.sub).isEmpty)
	}
}
