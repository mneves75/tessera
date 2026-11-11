import AppKit
import EditorKit
import SwiftUI
import UniformTypeIdentifiers

/// What the status bar shows for the active buffer, as values; `StatusPresentation` formats them
/// (`Notepad_plus::updateStatusBar`, Notepad_plus.cpp:4592-4700).
struct StatusLine: Equatable {
	/// A non-empty selection: its characters and the lines it touches
	/// (`ScintillaEditView::getSelectedCharsAndLinesCount`, ScintillaEditView.cpp:4676).
	struct Selection: Equatable {
		var characters: Int
		var lines: Int
	}

	var languageName: String
	/// One-based, as Notepad++ shows them.
	var line: Int
	var column: Int
	/// One-based caret position (`currPos + 1`).
	var position: Int
	var selection: Selection?
	var length: Int
	var lineCount: Int
	var eol: EOLType
	var encoding: EncodingState
	var isReadOnly: Bool
}

/// One accessibility element of the status bar, leading to trailing.
enum StatusElement: CaseIterable {
	case language, lineColumn, selection, position, length, lines, eol, encoding, readOnly
}

/// One field of the status bar as the spec numbers them (field 2 is the flexible space).
enum StatusField: Hashable {
	case language, caret, position, size, eol, encoding, readOnly
}

/// The status bar's pure text decisions: each element's text and VoiceOver label
/// (docs/specs/ui-chrome/spec.md, slice 2c). Which fields fit is `StatusLayout`'s.
enum StatusPresentation {
	/// `commafyInt` (Common.cpp:72-78) imbues the system locale, so the thousands separator follows
	/// it, as in Notepad++.
	static func commafy(_ value: Int, locale: Locale = .current) -> String {
		value.formatted(.number.grouping(.automatic).locale(locale))
	}

	/// The element's text, or nil when it is not shown (no selection, not read-only). `short` is the
	/// form the last give-way steps draw: `CR LF`, `LF` or `CR` for the end of line, and the caret as
	/// `line : column` without its words. Other elements have no short form.
	static func text(
		_ element: StatusElement, of status: StatusLine, short: Bool = false, locale: Locale = .current
	) -> String? {
		let n = { commafy($0, locale: locale) }
		return switch element {
		case .language: status.languageName
		case .lineColumn where short: "\(n(status.line)) : \(n(status.column))"
		case .lineColumn: "Ln \(n(status.line)), Col \(n(status.column))"
		case .selection: status.selection.map { "Sel \(n($0.characters)) | \(n($0.lines))" }
		case .position: "Pos \(n(status.position))"
		case .length: "Length \(n(status.length))"
		case .lines: "Lines \(n(status.lineCount))"
		case .eol where short:
			switch status.eol {
			case .windows: "CR LF"
			case .macintosh: "CR"
			case .unix: "LF"
			case .unknown: status.eol.displayName
			}
		case .eol: status.eol.displayName
		case .encoding: status.encoding.displayName
		case .readOnly: status.isReadOnly ? "Read-Only" : nil
		}
	}

	/// What VoiceOver reads for the element: the words the abbreviations stand for.
	static func accessibilityLabel(
		_ element: StatusElement, of status: StatusLine, locale: Locale = .current
	) -> String? {
		let n = { commafy($0, locale: locale) }
		let counted = { (count: Int, noun: String) in "\(n(count)) \(noun)\(count == 1 ? "" : "s")" }
		return switch element {
		case .language: "Language: \(status.languageName)"
		case .lineColumn: "Line \(n(status.line)), column \(n(status.column))"
		case .selection:
			status.selection.map {
				"Selection \(counted($0.characters, "character")), \(counted($0.lines, "line"))"
			}
		case .position: "Position \(n(status.position))"
		case .length: "Length \(n(status.length))"
		case .lines: "Lines \(n(status.lineCount))"
		case .eol: "End of line: \(status.eol.displayName)"
		case .encoding: "Encoding: \(status.encoding.displayName)"
		case .readOnly: status.isReadOnly ? "Read-only" : nil
		}
	}
}

/// The measured width, in points, of each status element as the bar draws it; zero for one that is
/// not shown (no selection, not read-only).
struct StatusWidths: Equatable {
	var language: CGFloat
	var lineColumn: CGFloat
	var selection: CGFloat
	var position: CGFloat
	var length: CGFloat
	var lines: CGFloat
	var eol: CGFloat
	/// `CR LF`, `LF` or `CR`.
	var shortEOL: CGFloat
	/// `line : column` without the words.
	var bareCaret: CGFloat
	var encoding: CGFloat
	/// The lock glyph, 4 pt and the words.
	var readOnly: CGFloat
	/// The lock glyph alone.
	var lock: CGFloat
}

/// Measures the status elements with the status font, the way the bar draws them.
enum StatusMeasure {
	/// `Chrome.statusFont`: the system font at 11 pt with monospaced digits.
	static let font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular)

	static func widths(of status: StatusLine, locale: Locale = .current) -> StatusWidths {
		func width(_ element: StatusElement, short: Bool = false) -> CGFloat {
			guard let text = StatusPresentation.text(element, of: status, short: short, locale: locale)
			else { return 0 }
			return textWidth(text)
		}
		return StatusWidths(
			language: width(.language), lineColumn: width(.lineColumn), selection: width(.selection),
			position: width(.position), length: width(.length), lines: width(.lines), eol: width(.eol),
			shortEOL: width(.eol, short: true), bareCaret: width(.lineColumn, short: true),
			encoding: width(.encoding),
			readOnly: status.isReadOnly ? lockWidth + 4 + width(.readOnly) : 0,
			lock: status.isReadOnly ? lockWidth : 0)
	}

	static func textWidth(_ text: String) -> CGFloat {
		NSAttributedString(string: text, attributes: [.font: font]).size().width.rounded(.up)
	}

	/// The `lock.fill` glyph at 10 pt, as the Read-Only field draws it.
	static let lockWidth: CGFloat = {
		let configuration = NSImage.SymbolConfiguration(pointSize: 10, weight: .regular)
		let image = NSImage(systemSymbolName: "lock.fill", accessibilityDescription: nil)?
			.withSymbolConfiguration(configuration)
		return (image?.size.width ?? 10).rounded(.up)
	}()
}

/// The sets of fields the status bar can show, in the order they give way when the window narrows
/// (docs/specs/ui-chrome/spec.md, slice 2c): all fields; without field 5 (length and lines); also
/// without field 4 (position); also without the language; also without the selection; then with
/// Read-Only as its lock glyph alone; then with the end of line short (`CR LF`); and last, with the
/// caret bare (`1,000,001 : 1,000,001`). `Ln, Col`, the end-of-line format, the encoding and
/// Read-Only always show; VoiceOver reads their full labels in every set (A4).
enum StatusLayout: CaseIterable {
	case all, withoutSize, withoutPosition, withoutLanguage, withoutSelection, lockOnly, shortEOL, bareCaret

	var showsSize: Bool { self == .all }
	var showsPosition: Bool { self == .all || self == .withoutSize }
	var showsLanguage: Bool { showsPosition || self == .withoutPosition }
	var showsSelection: Bool { showsLanguage || self == .withoutLanguage }
	/// From `lockOnly` on, Read-Only is its lock glyph alone; VoiceOver still reads "Read-only".
	var showsReadOnlyText: Bool { showsSelection || self == .withoutSelection }
	var showsShortEOL: Bool { self == .shortEOL || self == .bareCaret }
	var showsBareCaret: Bool { self == .bareCaret }

	/// The fields this set shows for a status, leading to trailing.
	func fields(for status: StatusLine) -> [StatusField] {
		var fields: [StatusField] = showsLanguage ? [.language, .caret] : [.caret]
		if showsPosition { fields.append(.position) }
		if showsSize { fields.append(.size) }
		fields += [.eol, .encoding]
		if status.isReadOnly { fields.append(.readOnly) }
		return fields
	}

	/// The width this set needs: the edge insets, the language and the flexible space's 14 pt minimum,
	/// the trailing fields, 14 pt per separator, and 8 pt inside fields 3 and 5.
	func requiredWidth(_ w: StatusWidths) -> CGFloat {
		var trailing = [
			(showsBareCaret ? w.bareCaret : w.lineColumn) + (showsSelection && w.selection > 0 ? 8 + w.selection : 0)
		]
		if showsPosition { trailing.append(w.position) }
		if showsSize { trailing.append(w.length + 8 + w.lines) }
		trailing += [showsShortEOL ? w.shortEOL : w.eol, w.encoding]
		if w.readOnly > 0 { trailing.append(showsReadOnlyText ? w.readOnly : w.lock) }
		let language = showsLanguage ? w.language + 14 : 0
		return 2 * Chrome.edgeInset + language + trailing.reduce(0, +)
			+ StatusLayout.separatorWidth * CGFloat(trailing.count - 1)
	}

	static let separatorWidth: CGFloat = 14

	/// The first set whose measured width fits; the last one when none does, whose encoding and then
	/// end-of-line fields truncate. At 400 pt that fallback needs a line or column of 10 digits or more
	/// (Indian grouping, Burmese digits) or of 11 or more (Western digits grouped in threes).
	static func choose(available: CGFloat, widths: StatusWidths) -> StatusLayout {
		allCases.first { $0.requiredWidth(widths) <= available } ?? .bareCaret
	}
}

/// One item of a status-bar menu: its title, whether it shows a checkmark, and the menu bar's own
/// action for it.
struct StatusMenuItem: Identifiable {
	let title: String
	/// False for an action entry ("Convert to"), which never shows a checkmark.
	let isCheckable: Bool
	let isChecked: Bool
	let run: @MainActor (AppModel) async -> Void

	var id: String { title }
}

/// The items of the status bar's two menus, built from the same entries as the menu bar and running
/// the same `AppModel` actions, so the prompt gate's guards apply unchanged.
enum StatusMenus {
	/// Edit > EOL Conversion's three formats; the buffer's own is checked.
	static func eolItems(current: EOLType) -> [StatusMenuItem] {
		EOLType.conversionChoices.map { eol in
			StatusMenuItem(
				title: eol.displayName, isCheckable: true, isChecked: eol == current,
				run: { app in app.convertActiveEOL(to: eol) })
		}
	}

	/// The Encoding menu's enabled "Encode in" entries, the buffer's mode checked, then its enabled
	/// "Convert to" entries.
	static func encodingItems(current: EncodingState) -> [[StatusMenuItem]] {
		[
			EncodingMenuEntry.encodeIn.map { entry in
				StatusMenuItem(
					title: entry.title, isCheckable: true,
					isChecked: current.codePage == -1 && current.uniMode == entry.mode,
					run: { app in await app.encodeActive(in: entry.mode) })
			},
			EncodingMenuEntry.convertTo.map { entry in
				StatusMenuItem(
					title: entry.title, isCheckable: false, isChecked: false,
					run: { app in app.convertActive(to: entry.mode) })
			},
		]
	}
}

/// What the window's title bar shows for the active buffer (MAC-CHROME-2): its name alone, the file
/// on disk as the represented file (proxy icon and path menu), and unsaved changes as the edited
/// state, which Notepad++ shows as `*` in its title (`Notepad_plus::setTitle`).
struct WindowState: Equatable {
	var title = "Tessera"
	var representedURL: URL?
	var isEdited = false
}

/// Notepad++'s window: two views side by side, each with its own tab bar, and the active view's
/// status bar (VIEW-WIN-1, VIEW-TAB-1).
struct WorkspaceWindow: View {
	@ObservedObject var app: AppModel
	@Environment(\.colorScheme) private var colorScheme

	var body: some View {
		Group {
			if let workspace = app.workspace {
				WorkspaceContent(app: app, workspace: workspace)
					// Every view takes the styles file of the window's appearance (STYLE-APPEAR-1).
					.onChange(of: colorScheme, initial: true) { _, scheme in
						workspace.appearance = Appearance(scheme)
					}
			} else {
				Text("The editing engine could not be created.")
					.foregroundStyle(.secondary)
					.frame(minWidth: 400, minHeight: 200)
			}
		}
	}
}

private struct WorkspaceContent: View {
	@ObservedObject var app: AppModel
	let workspace: Workspace
	/// The tab being dragged, set when its drag starts, so drop targets can tell where it came from
	/// before the drop delivers its payload.
	@State private var draggedTab: DragPayload?

	var body: some View {
		VStack(spacing: 0) {
			// The two views share the window through a divider the user drags; each keeps its 240 pt
			// minimum (MAC-CHROME-2). Either view can be hidden (`canHideView`): the other one then fills
			// the window, with no divider.
			HSplitView {
				if workspace.isVisible(.main) {
					EditorColumn(
					app: app, workspace: workspace, view: .main, draggedTab: $draggedTab)
				}
				if workspace.isVisible(.sub) {
					EditorColumn(
					app: app, workspace: workspace, view: .sub, draggedTab: $draggedTab)
				}
			}
			StatusBar(app: app, status: app.status)
		}
		// Slice 2c: below 400 pt even the status bar's always-shown fields have no honest layout. Two
		// visible views still need 240 pt each.
		.frame(minWidth: 400)
		.background(WindowConfigurator(state: app.windowState))
		// VIEW-EXT-1: check the files on app activation; there is no file-system watcher.
		.onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
			Task { await app.workspace?.checkExternalChanges() }
		}
		.task { await app.flushPendingOpens() }
	}
}

/// One of the two views: its tab bar, its editor, and the drop targets that move or clone a tab
/// into it.
private struct EditorColumn: View {
	@ObservedObject var app: AppModel
	let workspace: Workspace
	let view: EditorViewID
	@Binding var draggedTab: DragPayload?
	@State private var barDropSpot: DropSpot?
	@State private var isEditorTargeted = false

	var body: some View {
		VStack(spacing: 0) {
			TabBar(
				app: app, workspace: workspace, view: view, draggedTab: $draggedTab,
				dropSpot: $barDropSpot)
			EditorPaneView(pane: workspace.pane(view))
				.overlay {
					// A tab from the other view dropped here moves (or with ⌥ clones) into this view.
					if isEditorTargeted, let draggedTab, draggedTab.view != view {
						Color.accentColor.opacity(0.08)
							.allowsHitTesting(false)
					}
				}
				.onTapGesture {
					workspace.activate(view: view)
				}
				.onDrop(
					of: BufferDropTarget.acceptedTypes,
					delegate: BufferDropTarget(
						target: .intoView(view), app: app, workspace: workspace, draggedTab: $draggedTab,
						isTargeted: $isEditorTargeted))
		}
		.frame(minWidth: 240, maxWidth: .infinity, maxHeight: .infinity)
	}
}

/// The tab bar above one view (VIEW-TAB-1): the tabs in order, the active one joined to the editor,
/// a "+" that creates a document in this view, and the insertion line while a tab is dragged.
struct TabBar: View {
	@ObservedObject var app: AppModel
	let workspace: Workspace
	let view: EditorViewID
	@Binding var draggedTab: DragPayload?
	@Binding var dropSpot: DropSpot?
	/// The scroll view's width, so the bar's empty part reaches its trailing edge.
	@State private var visibleWidth: CGFloat = 0
	/// The tabs' own width and the bar's: when the tabs and the "+" do not fit, the "+" is pinned at
	/// the trailing edge outside the scroller, so it stays visible.
	@State private var tabsWidth: CGFloat = 0
	@State private var barWidth: CGFloat = 0
	/// The last tab's trailing edge in the scroller's visible coordinates, so a drag from the other
	/// view can tell whether a line on that tab would be in sight.
	@State private var tabsTrailingEdge: CGFloat = 0
	@Environment(\.colorScheme) private var colorScheme

	private static let scrollerSpace = "TabBar.scroller"

	var body: some View {
		let tabs = workspace.tabs(view)
		let count = tabs.buffers.count
		let isFocusedView = workspace.activeView == view && workspace.isVisible(view)
		// The active tab takes the editor's Default Style background in this bar's own appearance, so
		// it joins the editor (STYLE-TAB-1).
		let activeFill = Color(
			rgb: workspace.store.languageStyles.defaultBackgroundRGB(for: Appearance(colorScheme)))
		let overflows = tabsWidth + NewDocumentButton.width > barWidth
		let gap = dropSpot.flatMap { spot in
			draggedTab.flatMap { dragged in
				TabPresentation.insertionGap(
					dragging: dragged.id, from: dragged.view, over: spot, in: view, tabs: tabs)
			}
		}
		let mark = TabPresentation.insertionMark(
			gap: gap, count: count, fromOtherView: draggedTab.map { $0.view != view } ?? false,
			lastTabTrailingIsVisible: TabPresentation.isTrailingEdgeVisible(
				lastTabMaxX: tabsTrailingEdge, visibleWidth: visibleWidth))
		HStack(spacing: 0) {
			ScrollViewReader { proxy in
				ScrollView(.horizontal, showsIndicators: false) {
					HStack(spacing: 0) {
						HStack(spacing: 0) {
							ForEach(Array(tabs.buffers.enumerated()), id: \.element) { index, id in
								if let buffer = workspace.store.buffer(id: id) {
									TabItem(
										name: buffer.name,
										isDirty: buffer.isDirty,
										isReadOnly: buffer.isReadOnly,
										isActive: tabs.activeIndex == index,
										activeFill: activeFill,
										isFocusedView: isFocusedView,
										showsLeadingSeparator: index > 0 && tabs.activeIndex != index
											&& tabs.activeIndex != index - 1,
										insertionEdge: mark == .beforeTab(index)
											? .leading : (mark == .afterLastTab && index == count - 1 ? .trailing : nil),
										help: buffer.fileURL?.path ?? buffer.name,
										onActivate: {
											Task { await workspace.activate(id, in: view) }
										},
										onClose: {
											Task { await workspace.close(id, in: view) }
										})
										.id(id)
										.contextMenu {
											TabContextMenu(
												workspace: workspace, view: view, id: id,
												index: index, count: count)
										}
										.onDrag {
											let payload = DragPayload(view: view, id: id)
											draggedTab = payload
											return payload.itemProvider()
										}
										.onDrop(
											of: BufferDropTarget.acceptedTypes,
											delegate: BufferDropTarget(
												target: .tab(view, index), app: app, workspace: workspace,
												draggedTab: $draggedTab, isTargeted: isTargeted(.tab(index))))
								}
							}
						}
						.onGeometryChange(for: CGFloat.self) { $0.size.width } action: { tabsWidth = $0 }
						.onGeometryChange(for: CGFloat.self) {
							$0.frame(in: .named(Self.scrollerSpace)).maxX
						} action: {
							tabsTrailingEdge = $0
						}
						if !overflows {
							newDocumentButton
						}
					}
					.frame(minWidth: overflows ? nil : visibleWidth, maxHeight: .infinity, alignment: .leading)
					// The empty part of the bar, behind the tabs, which exists only while they fit: a
					// double-click creates a document, and a tab dropped here goes to the end.
					.background {
						if !overflows {
							Color.clear
								.contentShape(Rectangle())
								.onTapGesture(count: 2) {
									Task { await Self.newDocument(in: view, of: workspace, app: app) }
								}
								.onDrop(
									of: BufferDropTarget.acceptedTypes,
									delegate: BufferDropTarget(
										target: .intoView(view), app: app, workspace: workspace,
										draggedTab: $draggedTab, isTargeted: isTargeted(.end)))
						}
					}
				}
				.coordinateSpace(.named(Self.scrollerSpace))
				.onGeometryChange(for: CGFloat.self) { $0.size.width } action: { visibleWidth = $0 }
				// The end of the visible tab area, just before the pinned "+", while the last tab is out
				// of sight.
				.overlay(alignment: .trailing) {
					if mark == .visibleTrailingEdge {
						Rectangle()
							.fill(Color.accentColor)
							.frame(width: 2)
							.allowsHitTesting(false)
					}
				}
				.onChange(of: tabs.activeID, initial: true) { _, active in
					if let active {
						proxy.scrollTo(active)
					}
				}
			}
			if overflows {
				newDocumentButton
			}
		}
		.onGeometryChange(for: CGFloat.self) { $0.size.width } action: { barWidth = $0 }
		.frame(height: Chrome.barHeight)
		// Behind the tabs, so the active tab's fill covers the hairline and joins the editor.
		.background(alignment: .bottom) {
			ZStack(alignment: .bottom) {
				Chrome.BarFill()
				Chrome.Hairline(axis: .horizontal)
			}
		}
		.accessibilityElement(children: .contain)
		.accessibilityLabel("\(view == .main ? "Main" : "Sub") view tabs")
	}

	private var newDocumentButton: some View {
		NewDocumentButton {
			Task { await Self.newDocument(in: view, of: workspace, app: app) }
		}
	}

	/// The "+" button and a double-click on the empty bar: a new document in this view, which takes
	/// the focus (`IDM_FILE_NEW` from the tab bar, TabBar.cpp:1215-1243).
	static func newDocument(in view: EditorViewID, of workspace: Workspace, app: AppModel) async {
		do {
			try await workspace.newDocument(in: view)
		} catch {
			app.present(error)
		}
	}

	/// One drop spot's share of `dropSpot`: an exit clears it only while it is still this spot, since
	/// the next spot's enter can arrive first.
	private func isTargeted(_ spot: DropSpot) -> Binding<Bool> {
		Binding(
			get: { dropSpot == spot },
			set: { isOn in
				if isOn {
					dropSpot = spot
				} else if dropSpot == spot {
					dropSpot = nil
				}
			})
	}
}

/// The tab bar's pure decisions, kept out of the views so they can be tested.
enum TabPresentation {
	/// What the tab's trailing slot shows: the close glyph under the pointer or on the active tab,
	/// otherwise a dot for unsaved changes, otherwise nothing (the slot keeps its width).
	static func trailingSlot(isHovered: Bool, isActive: Bool, isDirty: Bool) -> TabTrailingSlot {
		if isHovered || isActive { return .close }
		return isDirty ? .dirtyDot : .empty
	}

	/// VoiceOver's label for a tab: its name, then "edited" and "read-only" when they apply.
	static func accessibilityLabel(name: String, isDirty: Bool, isReadOnly: Bool) -> String {
		var parts = [name]
		if isDirty { parts.append("edited") }
		if isReadOnly { parts.append("read-only") }
		return parts.joined(separator: ", ")
	}

	/// Where the insertion line goes while tab `id` from `source` is over `spot` in `view`: the gap
	/// before tab `n` (`tabs.buffers.count` is after the last one), or nil when the drop would leave
	/// the order as it is.
	///
	/// In the same view the drop is `ViewTabs.move`, which leaves the tab at the hovered index. From
	/// the other view it is `moveOrClone`, which appends the tab, or only activates it when this view
	/// already holds the buffer.
	static func insertionGap(
		dragging id: Buffer.ID, from source: EditorViewID, over spot: DropSpot, in view: EditorViewID,
		tabs: ViewTabs
	) -> Int? {
		let count = tabs.buffers.count
		guard source == view else {
			return tabs.contains(id) ? nil : count
		}
		guard let current = tabs.index(of: id) else { return nil }
		let landing = min(spot.destination(count: count), count - 1)
		if landing == current { return nil }
		return landing > current ? landing + 1 : landing
	}

	/// Where the insertion line is drawn for `gap` (from `insertionGap`): before a tab, after the last
	/// one, or, for a drag from the other view while the last tab's trailing edge is scrolled out of
	/// sight, at the trailing edge of the visible tab area, so the bar still shows where the tab goes.
	static func insertionMark(
		gap: Int?, count: Int, fromOtherView: Bool, lastTabTrailingIsVisible: Bool
	) -> InsertionMark? {
		guard let gap, count > 0 else { return nil }
		if gap < count { return .beforeTab(gap) }
		return fromOtherView && !lastTabTrailingIsVisible ? .visibleTrailingEdge : .afterLastTab
	}

	/// Whether the last tab's trailing edge, in the scroller's visible coordinates, is in sight.
	static func isTrailingEdgeVisible(lastTabMaxX: CGFloat, visibleWidth: CGFloat) -> Bool {
		lastTabMaxX <= visibleWidth + 0.5
	}
}

enum InsertionMark: Equatable {
	case beforeTab(Int)
	case afterLastTab
	case visibleTrailingEdge
}

enum TabTrailingSlot: Equatable {
	case close
	case dirtyDot
	case empty
}

/// Where a dragged tab is over a tab bar: on one tab, or on the empty part after the last one.
enum DropSpot: Equatable {
	case tab(Int)
	case end

	/// The index `Workspace.moveTab` is given for a drop here.
	func destination(count: Int) -> Int {
		switch self {
		case let .tab(index): index
		case .end: count
		}
	}
}

private struct TabItem: View {
	let name: String
	let isDirty: Bool
	let isReadOnly: Bool
	let isActive: Bool
	let activeFill: Color
	let isFocusedView: Bool
	let showsLeadingSeparator: Bool
	let insertionEdge: HorizontalEdge?
	let help: String
	let onActivate: () -> Void
	let onClose: () -> Void

	@State private var isHovered = false
	@State private var isSlotHovered = false

	/// The active tab of the focused view; the unfocused view's active tab keeps the fill only.
	private var isEmphasized: Bool { isActive && isFocusedView }

	var body: some View {
		ClampedWidth(minimum: 96, maximum: 220) {
			HStack(spacing: 0) {
				if isReadOnly {
					Image(systemName: "lock.fill")
						.font(.system(size: 10))
						.foregroundStyle(Chrome.quietText)
						.padding(.trailing, 4)
				}
				title
				// 6 pt to the slot's visible 16 pt, which sits centred in its 24 pt hit area; the same
				// 4 pt comes off the trailing padding, so the glyph is 10 pt from the edge.
				Spacer(minLength: 2)
				trailingSlot
			}
			.padding(.leading, 10)
			.padding(.trailing, 6)
			.frame(height: Chrome.barHeight)
		}
		.background {
			// The active tab, in either view, takes the editor's own background, so it joins the editor.
			if isActive {
				activeFill
			} else if isHovered {
				Chrome.hoverFill
			}
		}
		.overlay(alignment: .top) {
			// The only mark of which view has the keyboard focus.
			if isEmphasized {
				Rectangle()
					.fill(Color.accentColor)
					.frame(height: 2)
			}
		}
		.overlay(alignment: .leading) {
			if showsLeadingSeparator {
				Chrome.Hairline(axis: .vertical)
			}
		}
		.overlay(alignment: insertionEdge == .trailing ? .trailing : .leading) {
			if insertionEdge != nil {
				Rectangle()
					.fill(Color.accentColor)
					.frame(width: 2)
			}
		}
		.contentShape(Rectangle())
		.onHover { isHovered = $0 }
		.onTapGesture(perform: onActivate)
		.help(help)
		.accessibilityElement(children: .ignore)
		.accessibilityLabel(TabPresentation.accessibilityLabel(name: name, isDirty: isDirty, isReadOnly: isReadOnly))
		.accessibilityAddTraits(isActive ? .isSelected : [])
		.accessibilityAction(.default, onActivate)
		.accessibilityAction(named: "Close", onClose)
	}

	/// The title, sized by its medium-weight width so activating a tab does not move its neighbours.
	private var title: some View {
		ZStack(alignment: .leading) {
			Text(name)
				.fontWeight(.medium)
				.hidden()
			Text(name)
				.fontWeight(isEmphasized ? .medium : .regular)
				.foregroundStyle(isEmphasized ? Color.primary : Chrome.quietText)
		}
		.font(Chrome.titleFont)
		.lineLimit(1)
		.truncationMode(.middle)
	}

	@ViewBuilder private var trailingSlot: some View {
		switch TabPresentation.trailingSlot(isHovered: isHovered, isActive: isActive, isDirty: isDirty) {
		case .close:
			Button(action: onClose) {
				Image(systemName: "xmark")
					.font(.system(size: 9, weight: .semibold))
					.foregroundStyle(Chrome.quietText)
					.frame(width: 16, height: 16)
					.background(
						RoundedRectangle(cornerRadius: 4)
							.fill(isSlotHovered && isHovered ? Chrome.hoverFill : .clear))
					.frame(width: 24, height: 24)
					.contentShape(Rectangle())
			}
			.buttonStyle(.plain)
			.onHover { isSlotHovered = $0 }
			.help("Close")
		case .dirtyDot:
			Circle()
				.fill(Chrome.quietText)
				.frame(width: 7, height: 7)
				.frame(width: 24, height: 24)
		case .empty:
			Color.clear
				.frame(width: 24, height: 24)
		}
	}
}

/// The "+" after the last tab, or pinned at the bar's trailing edge when the tabs overflow: a new
/// document in this view.
private struct NewDocumentButton: View {
	static let width: CGFloat = 24

	let action: () -> Void
	@State private var isHovered = false

	var body: some View {
		Button(action: action) {
			Image(systemName: "plus")
				.font(.system(size: 12))
				.foregroundStyle(Chrome.quietText)
				.frame(width: Self.width, height: 24)
				.background(RoundedRectangle(cornerRadius: 4).fill(isHovered ? Chrome.hoverFill : .clear))
				.contentShape(Rectangle())
		}
		.buttonStyle(.plain)
		.onHover { isHovered = $0 }
		.help("New")
		.accessibilityLabel("New")
	}
}

/// Lays out its one child at the child's ideal width clamped to `minimum...maximum`, so a long title
/// truncates instead of widening the tab, and a short one still gets a tab wide enough to hit.
private struct ClampedWidth: Layout {
	let minimum: CGFloat
	let maximum: CGFloat

	func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
		guard let child = subviews.first else { return .zero }
		let width = min(max(child.sizeThatFits(.unspecified).width, minimum), maximum)
		let height = child.sizeThatFits(ProposedViewSize(width: width, height: proposal.height)).height
		return CGSize(width: width, height: height)
	}

	func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
		subviews.first?.place(at: bounds.origin, anchor: .topLeading, proposal: ProposedViewSize(bounds.size))
	}
}

/// The tab context menu: Close, Close All But This, Move to Other View, Clone to Other View and
/// Close All to the Left / Right (`IDM_FILE_CLOSEALL*`, menuCmdID.h:26-50).
private struct TabContextMenu: View {
	let workspace: Workspace
	let view: EditorViewID
	let id: Buffer.ID
	let index: Int
	let count: Int

	var body: some View {
		Button("Close") {
			Task { await workspace.close(id, in: view) }
		}
		Button("Close All But This") {
			// The clicked tab, not the active one (`fileCloseAllButCurrent` acts on the buffer the
			// command was given).
			Task { await workspace.closeAllBut(id, in: view) }
		}
		Button("Move to Other View") {
			Task { await workspace.moveOrClone(id, from: view, clone: false) }
		}
		Button("Clone to Other View") {
			Task { await workspace.moveOrClone(id, from: view, clone: true) }
		}
		Divider()
		Button("Close All to the Left") {
			Task { await workspace.closeAll(in: view, onSide: .left, of: id) }
		}
		.disabled(index == 0)
		Button("Close All to the Right") {
			Task { await workspace.closeAll(in: view, onSide: .right, of: id) }
		}
		.disabled(index == count - 1)
	}
}

/// The active view's status bar (docs/specs/ui-chrome/spec.md, slice 2c): language, then caret and
/// selection, position, size, and the end-of-line and encoding menus, with the read-only mark last
/// (Notepad_plus.cpp:3258-3329 and 4592-4700).
struct StatusBar: View {
	@ObservedObject var app: AppModel
	let status: StatusLine?
	var locale: Locale = .current

	var body: some View {
		// The bar spans the window, so its width is the window's. The geometry reader takes the width it
		// is offered and never asks for more, so the fields never widen the window they are fitted to.
		GeometryReader { proxy in
			HStack(spacing: 0) {
				if let status {
					let layout = StatusLayout.choose(
						available: proxy.size.width, widths: StatusMeasure.widths(of: status, locale: locale))
					let trailing = layout.fields(for: status).filter { $0 != .language }
					if layout.showsLanguage {
						element(.language, of: status)
							.truncationMode(.tail)
							.layoutPriority(-1)
					}
					Spacer(minLength: layout.showsLanguage ? 14 : 0)
					ForEach(Array(trailing.enumerated()), id: \.element) { index, field in
						if index > 0 {
							StatusSeparator()
						}
						self.field(field, of: status, layout: layout)
					}
				}
			}
			.padding(.horizontal, Chrome.edgeInset)
			.frame(width: proxy.size.width, height: proxy.size.height)
		}
		.font(Chrome.statusFont)
		.foregroundStyle(Chrome.quietText)
		.lineLimit(1)
		.frame(height: Chrome.statusHeight)
		.background(.bar)
		.overlay(alignment: .top) { Chrome.Hairline(axis: .horizontal) }
		.accessibilityElement(children: .contain)
		.accessibilityLabel("Status bar")
	}

	/// One trailing field. Every field keeps its measured width except the end-of-line and encoding
	/// menus: when even the narrowest set does not fit, they truncate, the encoding first (lowest
	/// priority), and `Ln, Col` never does.
	@ViewBuilder
	private func field(_ field: StatusField, of status: StatusLine, layout: StatusLayout) -> some View {
		switch field {
		case .language:
			element(.language, of: status)
		case .caret:
			HStack(spacing: 8) {
				element(.lineColumn, of: status, short: layout.showsBareCaret)
				if layout.showsSelection, status.selection != nil {
					element(.selection, of: status)
				}
			}
			.fixedSize()
		case .position:
			element(.position, of: status)
				.fixedSize()
		case .size:
			HStack(spacing: 8) {
				element(.length, of: status)
				element(.lines, of: status)
			}
			.fixedSize()
		case .eol:
			StatusMenu(
				app: app,
				title: StatusPresentation.text(.eol, of: status, short: layout.showsShortEOL, locale: locale) ?? "",
				label: label(.eol, of: status), groups: [StatusMenus.eolItems(current: status.eol)])
				.layoutPriority(2)
		case .encoding:
			StatusMenu(
				app: app, title: status.encoding.displayName,
				label: label(.encoding, of: status),
				groups: StatusMenus.encodingItems(current: status.encoding))
				.layoutPriority(1)
		case .readOnly:
			HStack(spacing: 4) {
				Image(systemName: "lock.fill")
					.font(.system(size: 10))
				if layout.showsReadOnlyText {
					Text(StatusPresentation.text(.readOnly, of: status, locale: locale) ?? "")
				}
			}
			.fixedSize()
			.accessibilityElement(children: .ignore)
			.accessibilityLabel(label(.readOnly, of: status))
		}
	}

	private func element(_ element: StatusElement, of status: StatusLine, short: Bool = false) -> some View {
		Text(StatusPresentation.text(element, of: status, short: short, locale: locale) ?? "")
			.accessibilityLabel(label(element, of: status))
	}

	private func label(_ element: StatusElement, of status: StatusLine) -> String {
		StatusPresentation.accessibilityLabel(element, of: status, locale: locale) ?? ""
	}
}

/// 14 pt of space between two status fields with a 12 pt hairline centred in it.
private struct StatusSeparator: View {
	var body: some View {
		Chrome.Hairline(axis: .vertical)
			.frame(height: 12)
			.frame(width: 14)
			.accessibilityHidden(true)
	}
}

/// A borderless menu button that reads like the fields beside it, with `hoverFill` under the pointer.
/// Its items are the menu bar's own entries; checkable ones show the current value checked.
private struct StatusMenu: View {
	@ObservedObject var app: AppModel
	let title: String
	let label: String
	let groups: [[StatusMenuItem]]
	@State private var isHovered = false

	var body: some View {
		Menu {
			ForEach(Array(groups.enumerated()), id: \.offset) { index, items in
				if index > 0 {
					Divider()
				}
				ForEach(items) { item in
					if item.isCheckable {
						Toggle(
							item.title,
							isOn: Binding(
								get: { item.isChecked },
								set: { _ in Task { await item.run(app) } }))
					} else {
						Button(item.title) { Task { await item.run(app) } }
					}
				}
			}
		} label: {
			Text(title)
				.truncationMode(.tail)
		}
		.menuStyle(.button)
		.buttonStyle(.plain)
		.menuIndicator(.hidden)
		.fixedSize(horizontal: false, vertical: true)
		.background {
			RoundedRectangle(cornerRadius: 4)
				.fill(isHovered ? Chrome.hoverFill : Color.clear)
				.padding(.horizontal, -4)
				.frame(height: 18)
		}
		.onHover { isHovered = $0 }
		.accessibilityLabel(label)
	}
}

// MARK: - Window bookkeeping

/// Gives the window its title, represented file and edited state, turns macOS window tabbing off, and sends a close attempt to the quit
/// check that Notepad++ runs when its window is closed (VIEW-WIN-1).
///
/// The close button is the hook, not the window delegate: SwiftUI's window controller is the
/// delegate, and taking that role away leaves the scene without a window whenever the app is
/// launched by opening a file.
private struct WindowConfigurator: NSViewRepresentable {
	let state: WindowState

	final class Coordinator {
		var isConfigured = false
		/// The latest state, written by every update. The view is built before it is in a window on a
		/// launch with files, and the closure `makeNSView` captures holds the launch's state, so the
		/// window reads this one when it attaches.
		var state: WindowState
		let closeHandler = CloseHandler()

		init(state: WindowState) {
			self.state = state
		}
	}

	func makeCoordinator() -> Coordinator {
		Coordinator(state: state)
	}

	func makeNSView(context: Context) -> WindowReader {
		let reader = WindowReader()
		let coordinator = context.coordinator
		reader.onWindow = { window in Self.configure(window, coordinator: coordinator) }
		return reader
	}

	func updateNSView(_ nsView: WindowReader, context: Context) {
		context.coordinator.state = state
		if let window = nsView.window {
			Self.apply(state, to: window)
		}
	}

	/// The one place the title is set.
	private static func apply(_ state: WindowState, to window: NSWindow) {
		window.title = state.title
		window.representedURL = state.representedURL
		window.isDocumentEdited = state.isEdited
	}

	private static func configure(_ window: NSWindow, coordinator: Coordinator) {
		guard !coordinator.isConfigured else { return }
		coordinator.isConfigured = true
		// The tabs are Notepad++'s two tab bars, not macOS window tabs.
		window.tabbingMode = .disallowed
		// Tessera restores its own workspace (M2b), never AppKit's copy of this window.
		window.isRestorable = false
		apply(coordinator.state, to: window)
		window.identifier = NSUserInterfaceItemIdentifier("tessera-workspace")
		// Closing the workspace window quits, as closing Notepad++'s window exits it.
		if let closeButton = window.standardWindowButton(.closeButton) {
			closeButton.target = coordinator.closeHandler
			closeButton.action = #selector(CloseHandler.closeWorkspace(_:))
		}
	}
}

/// Runs the quit sequence when the window's close button is pressed: `NSApp.terminate` asks
/// `applicationShouldTerminate`, which puts the *Save* question to every dirty buffer, and a
/// cancelled answer leaves the app and its window running.
@MainActor
private final class CloseHandler: NSObject {
	@objc func closeWorkspace(_ sender: Any?) {
		NSApp.terminate(nil)
	}
}

private final class WindowReader: NSView {
	var onWindow: ((NSWindow) -> Void)?

	override func viewDidMoveToWindow() {
		super.viewDidMoveToWindow()
		if let window {
			onWindow?(window)
		}
	}
}

// MARK: - Drag and drop

extension UTType {
	/// A dragged tab, exported in `Info.plist.in`. Its own type keeps tab drops apart from text drops,
	/// which Scintilla handles itself.
	static let tesseraTab = UTType(exportedAs: "com.mneves.tessera.tab", conformingTo: .data)
}

/// What a dragged tab carries: which view it came from and which buffer it is.
struct DragPayload: Equatable {
	let view: EditorViewID
	let id: Buffer.ID

	var encoded: String { "tessera-tab:\(view.rawValue):\(id)" }

	init(view: EditorViewID, id: Buffer.ID) {
		self.view = view
		self.id = id
	}

	init?(_ text: String) {
		let parts = text.split(separator: ":")
		guard parts.count == 3, parts[0] == "tessera-tab",
			let raw = Int(parts[1]), let view = EditorViewID(rawValue: raw), let id = Int(parts[2])
		else {
			return nil
		}
		self.view = view
		self.id = id
	}

	/// The drag's item: the payload as UTF-8 data under `UTType.tesseraTab` only, visible to this
	/// process alone.
	func itemProvider() -> NSItemProvider {
		let data = Data(encoded.utf8)
		let provider = NSItemProvider()
		provider.registerDataRepresentation(forTypeIdentifier: UTType.tesseraTab.identifier, visibility: .ownProcess) {
			completion in
			completion(data, nil)
			return nil
		}
		return provider
	}
}

/// Where a dragged tab is dropped: onto one tab of a view (reorder, or move/clone when it comes from
/// the other view) or into a view's editor area (move/clone to the end).
struct BufferDropTarget: DropDelegate {
	enum Target {
		case tab(EditorViewID, Int)
		case intoView(EditorViewID)
	}

	/// The only type a tab drop target takes.
	static let acceptedTypes: [UTType] = [.tesseraTab]

	let target: Target
	let app: AppModel
	let workspace: Workspace
	let draggedTab: Binding<DragPayload?>
	let isTargeted: Binding<Bool>

	/// Whether a drag carries a tab; plain text never does, whatever it spells.
	static func accepts(_ providers: [NSItemProvider]) -> Bool {
		providers.contains { $0.hasItemConformingToTypeIdentifier(UTType.tesseraTab.identifier) }
	}

	/// The tab a drag carries, read from its `UTType.tesseraTab` data; nil for anything else.
	static func payload(from providers: [NSItemProvider]) async -> DragPayload? {
		guard let provider = providers.first(where: { accepts([$0]) }) else { return nil }
		let data: Data? = await withCheckedContinuation { continuation in
			_ = provider.loadDataRepresentation(forTypeIdentifier: UTType.tesseraTab.identifier) { data, _ in
				continuation.resume(returning: data)
			}
		}
		return data.flatMap { DragPayload(String(decoding: $0, as: UTF8.self)) }
	}

	func validateDrop(info: DropInfo) -> Bool {
		info.hasItemsConforming(to: Self.acceptedTypes)
	}

	func dropEntered(info: DropInfo) {
		isTargeted.wrappedValue = true
	}

	func dropExited(info: DropInfo) {
		isTargeted.wrappedValue = false
	}

	func performDrop(info: DropInfo) -> Bool {
		isTargeted.wrappedValue = false
		draggedTab.wrappedValue = nil
		let providers = info.itemProviders(for: Self.acceptedTypes)
		guard Self.accepts(providers) else { return false }

		// Dropping with ⌥ clones instead of moving, as Ctrl does in Notepad++ (NppNotification.cpp:797).
		let clones = NSEvent.modifierFlags.contains(.option)

		Task { @MainActor in
			guard let payload = await Self.payload(from: providers) else { return }
			switch target {
			case let .tab(view, index):
				if payload.view == view {
					workspace.moveTab(payload.id, in: view, to: index)
				} else {
					await workspace.moveOrClone(payload.id, from: payload.view, clone: clones)
				}
			case let .intoView(view):
				if payload.view == view {
					workspace.moveTab(payload.id, in: view, to: workspace.tabs(view).buffers.count)
				} else {
					await workspace.moveOrClone(payload.id, from: payload.view, clone: clones)
				}
			}
			app.refresh()
		}
		return true
	}
}
