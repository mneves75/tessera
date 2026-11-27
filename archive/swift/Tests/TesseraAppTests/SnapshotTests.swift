import AppKit
import Foundation
import SwiftUI
import Testing

@testable import EditorKit
@testable import Tessera

/// Renders the real workspace window offscreen, in light and dark, for a fixed set of states, so a
/// reviewer can read the UI as pixels.
///
/// The window is never ordered in: `AppModel.promptWindow` falls back to any visible window, and a
/// visible one would give other suites' prompts a real sheet to wait on. `cacheDisplay(in:to:)` draws
/// the hosting view, its SwiftUI chrome and Scintilla's engine view into a bitmap built here at 2×,
/// so the scale does not depend on the attached screen.
///
/// The assertions catch a broken render — wrong size, a blank image, an empty tab or status strip, an
/// appearance that did not reach the view — never exact pixels. With `TESSERA_SNAPSHOT_DIR` set, each
/// render is also written as `<dir>/<state>-<light|dark>.png`.
@MainActor
@Suite(.serialized)
struct SnapshotTests {
	init() {
		_ = NSApplication.shared
	}

	enum Look: String, CaseIterable {
		case light, dark

		var appearance: NSAppearance? {
			NSAppearance(named: self == .light ? .aqua : .darkAqua)
		}
	}

	/// One rendered window: its bitmap and where the editor views sit in it, in points.
	struct Snapshot {
		let bitmap: NSBitmapImageRep
		let editorFrames: [CGRect]
	}

	nonisolated static let scale = 2

	/// The repository's pristine copies of Notepad++'s model files, which the app bundle carries
	/// (ADR 0009); the test runner's own bundle has none.
	static let modelsDirectory = URL(fileURLWithPath: #filePath)
		.deletingLastPathComponent()  // TesseraAppTests
		.deletingLastPathComponent()  // Tests
		.deletingLastPathComponent()  // repository root
		.appendingPathComponent("Sources/NppCore/upstream/models", isDirectory: true)
	static let standardSize = CGSize(width: 1100, height: 720)

	// MARK: - States

	@Test func oneTab() async throws {
		let shots = try await render("one-tab") { app, _ in
			let workspace = try #require(app.workspace)
			try #require(workspace.tabs(.main).buffers.count == 1)
		}
		try checkChrome(shots)
	}

	@Test func sixTabs() async throws {
		let shots = try await render("six-tabs") { app, directory in
			let workspace = try #require(app.workspace)
			var buffers: [Buffer] = []
			for (index, name) in ["main.cpp", "notes.txt", "config.h", "readme.md", "locked.txt", "todo.txt"]
				.enumerated()
			{
				let url = try write("\(name) contents\n", to: name, in: directory)
				if index == 4 {
					try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)
				}
				buffers.append(try #require(await workspace.open(url: url)))
			}
			try #require(workspace.tabs(.main).buffers.count == 6)
			// The second tab is edited, the fifth is read-only, the third is active.
			await workspace.activate(buffers[1].id, in: .main)
			try workspace.pane(.main).editor.setText(Data("edited contents\n".utf8))
			try #require(buffers[1].isDirty)
			try #require(buffers[4].isReadOnly)
			await workspace.activate(buffers[2].id, in: .main)
			try #require(workspace.tabs(.main).activeIndex == 2)
		}
		try checkChrome(shots)
		try checkInactiveGlyphContrast(shots)
	}

	@Test func overflow() async throws {
		let shots = try await render("overflow") { app, directory in
			let workspace = try #require(app.workspace)
			for number in 1...30 {
				let name = String(format: "document-%02d.txt", number)
				_ = try #require(await workspace.open(url: try write("\(name)\n", to: name, in: directory)))
			}
			let tabs = workspace.tabs(.main)
			try #require(tabs.buffers.count == 30)
			try #require(tabs.activeIndex == 29)
		}
		try checkChrome(shots)
		// The bar's bottom hairline runs under every tab but the active one, which joins the editor:
		// on the hairline's pixel row the active tab is the one wide (≥ 96 pt, a tab's minimum) run off
		// the hairline colour. With the last tab scrolled out of view there is no such run. (The fill
		// cannot tell: `windowBackgroundColor` and `textBackgroundColor` are the same colour here.)
		let hairlineRow = Int(Chrome.barHeight) * Self.scale - 1
		for (look, shot) in shots {
			let width = shot.bitmap.pixelsWide / Self.scale
			let run = longestNonDominantRun(shot.bitmap, pixelRow: hairlineRow)
			#expect(run >= 96, "\(look): the widest gap in the bar's hairline is \(run) of \(width) points")
		}
	}

	@Test func longName() async throws {
		let shots = try await render("long-name") { app, directory in
			let workspace = try #require(app.workspace)
			let name = "quarterly-revenue-forecast-with-regional-breakdown-final.txt"
			try #require(name.count == 60)
			let buffer = try #require(await workspace.open(url: try write("long name\n", to: name, in: directory)))
			try #require(buffer.name == name)
			try #require(workspace.tabs(.main).buffers.count == 1)
		}
		try checkChrome(shots)
	}

	@Test func twoViews() async throws {
		let shots = try await render("two-views") { app, directory in
			let workspace = try #require(app.workspace)
			_ = try #require(await workspace.open(url: try write("first\n", to: "first.txt", in: directory)))
			let second = try #require(
				await workspace.open(url: try write("second\n", to: "second.txt", in: directory)))
			try #require(workspace.tabs(.main).buffers.count == 2)
			await workspace.activate(second.id, in: .main)
			await workspace.moveActiveToOtherView()
			try #require(workspace.isVisible(.main) && workspace.isVisible(.sub))
			try #require(workspace.tabs(.main).buffers.count == 1)
			try #require(workspace.tabs(.sub).buffers == [second.id])
			try #require(workspace.activeView == .sub)
		}
		try checkChrome(shots)
		for shot in shots.values {
			#expect(shot.editorFrames.count == 2)
		}
	}

	/// MAC-CHROME-2: at the narrow width both views keep their 240 pt minimum.
	@Test func twoViewsNarrow() async throws {
		let size = CGSize(width: 540, height: 400)
		let shots = try await render("two-views-narrow", size: size) { app, directory in
			let workspace = try #require(app.workspace)
			_ = try #require(await workspace.open(url: try write("first\n", to: "first.txt", in: directory)))
			let second = try #require(
				await workspace.open(url: try write("second\n", to: "second.txt", in: directory)))
			await workspace.activate(second.id, in: .main)
			await workspace.moveActiveToOtherView()
			try #require(workspace.isVisible(.main) && workspace.isVisible(.sub))
		}
		try checkChrome(shots)
		for (look, shot) in shots {
			#expect(shot.editorFrames.count == 2, "\(look)")
			for frame in shot.editorFrames {
				#expect(frame.width >= 240, "\(look): an editor is \(frame.width) pt wide")
			}
			#expect(shot.editorFrames.map(\.width).reduce(0, +) <= size.width, "\(look): \(shot.editorFrames)")
		}
	}

	/// When the sub view's last tab goes back to the main view, the sub view hides and the main view
	/// takes the whole width: no divider, no space kept for the hidden view.
	@Test func twoViewsBackToOne() async throws {
		let shots = try await render("two-views-back-to-one") { app, directory in
			let workspace = try #require(app.workspace)
			_ = try #require(await workspace.open(url: try write("first\n", to: "first.txt", in: directory)))
			let second = try #require(
				await workspace.open(url: try write("second\n", to: "second.txt", in: directory)))
			await workspace.activate(second.id, in: .main)
			await workspace.moveActiveToOtherView()
			try #require(workspace.isVisible(.sub))
			// Let the split lay out with both views before one goes away.
			for _ in 0..<5 { try? await Task.sleep(for: .milliseconds(10)) }
			await workspace.moveActiveToOtherView()
			try #require(workspace.isVisible(.main) && !workspace.isVisible(.sub))
		}
		try checkChrome(shots)
		for (look, shot) in shots {
			#expect(shot.editorFrames.count == 1, "\(look)")
			let frame = try #require(shot.editorFrames.first)
			#expect(frame.minX <= 0.5 && frame.width >= Self.standardSize.width - 0.5, "\(look): \(frame)")
		}
	}

	/// Slice 2b's review finding, in pixels: a tab from the other view over a bar whose last tab is
	/// scrolled out of sight draws its insertion line at the end of the visible tab area, just before
	/// the pinned "+". Without the drag, that column is plain bar.
	@Test func dragFromTheOtherViewOverAnOverflowingBar() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let app = AppModel(decisions: Self.decliningDecisions, prompts: Self.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		var first: Buffer?
		for number in 1...30 {
			let name = String(format: "document-%02d.txt", number)
			let buffer = try #require(await workspace.open(url: try write("\(name)\n", to: name, in: directory)))
			first = first ?? buffer
		}
		// The first tab active keeps the scroller at its start, so the last tab is out of sight.
		await workspace.activate(try #require(first).id, in: .main)
		try #require(workspace.tabs(.main).activeIndex == 0)

		let width: CGFloat = 800
		var columns: [Bool: Double] = [:]
		for dragging in [false, true] {
			let bar = TabBar(
				app: app, workspace: workspace, view: .main,
				draggedTab: .constant(dragging ? DragPayload(view: .sub, id: 9_999) : nil),
				dropSpot: .constant(dragging ? .tab(0) : nil))
			let host = NSHostingView(rootView: bar.frame(width: width))
			host.frame = NSRect(x: 0, y: 0, width: width, height: Chrome.barHeight)
			host.appearance = Look.light.appearance
			let bitmap = await settle(host)
			try writeIfAsked(bitmap, name: "drag-overflow-\(dragging ? "dragging" : "idle")")
			// The 2 pt line ends where the pinned "+" begins; sample its inner point column at mid-height.
			let x = Int((width - 24 - 1) * CGFloat(Self.scale))
			let colour = try #require(bitmap.colorAt(x: x, y: Int(Chrome.barHeight) * Self.scale / 2)?
				.usingColorSpace(.sRGB))
			columns[dragging] = colour.blueComponent - colour.redComponent
		}
		#expect((columns[true] ?? 0) > 0.3, "dragging: blue minus red is \(columns[true] ?? 0)")
		#expect((columns[false] ?? 1) < 0.1, "idle: blue minus red is \(columns[false] ?? 1)")
	}

	@Test func cppFile() async throws {
		let shots = try await render("cpp-file") { app, directory in
			let workspace = try #require(app.workspace)
			let buffer = try #require(
				await workspace.open(url: try write(Self.cppSource, to: "inventory.cpp", in: directory)))
			try #require(buffer.languageName == "cpp")
			// Select "std::vector<Item> items" on the `class` body's first member line.
			let editor = workspace.pane(.main).editor
			let text = String(decoding: editor.text, as: UTF8.self)
			let range = try #require(text.range(of: "std::vector<Item> items"))
			let start = text.utf8.distance(from: text.startIndex, to: range.lowerBound)
			let end = text.utf8.distance(from: text.startIndex, to: range.upperBound)
			editor.send(Sci.SCI_SETSEL, wParam: start, lParam: end)
			app.refresh()
		}
		try checkChrome(shots)
		try checkColouredEditor(shots)
		checkActiveTabJoinsTheEditor(shots)
	}

	/// The other languages of M4a's exit check, each coloured from Notepad++'s model files
	/// (ADR 0009): about thirty lines with keywords, strings, comments and numbers.
	@Test(arguments: [
		("python-file", "inventory.py", "python"), ("json-file", "inventory.json", "json"),
		("xml-file", "inventory.xml", "xml"), ("bash-file", "inventory.sh", "bash"),
		("sql-file", "inventory.sql", "sql"),
	])
	func languageFile(state: String, name: String, language: String) async throws {
		let source = try #require(Self.languageSources[name])
		let shots = try await render(state) { app, directory in
			let workspace = try #require(app.workspace)
			let buffer = try #require(await workspace.open(url: try write(source, to: name, in: directory)))
			try #require(buffer.languageName == language)
			app.refresh()
		}
		try checkChrome(shots)
		try checkColouredEditor(shots)
		checkActiveTabJoinsTheEditor(shots)
	}

	/// Slice 2d: the line-number margin fits the last visible line's digits — three for a 5-line file,
	/// five at the end of a 12,000-line one.
	@Test(arguments: [("cpp-5-lines", 5, 3), ("cpp-12000-lines", 12_000, 5)])
	func lineNumberMargin(state: String, lines: Int, digits: Int) async throws {
		var editor: Editor?
		let shots = try await render(state) { app, directory in
			let workspace = try #require(app.workspace)
			let text = (1...lines).map { "int value\($0) = \($0); // line \($0)" }.joined(separator: "\n") + "\n"
			_ = try #require(await workspace.open(url: try write(text, to: "lines.cpp", in: directory)))
			let pane = workspace.pane(.main).editor
			editor = pane
			// Scintilla scrolls to the caret only once SwiftUI has given the view its size; wait for that
			// by a bounded count, not a clock.
			for _ in 0..<40 where pane.send(Sci.SCI_LINESONSCREEN) == 0 {
				pane.view.window?.contentView?.layoutSubtreeIfNeeded()
				try? await Task.sleep(for: .milliseconds(10))
			}
			try #require(pane.send(Sci.SCI_LINESONSCREEN) > 0)
			pane.send(Sci.SCI_DOCUMENTEND)
		}
		try checkChrome(shots)
		let view = try #require(editor)
		let eight = "8".withCString { pointer in
			view.send(Sci.SCI_TEXTWIDTH, wParam: Sci.STYLE_LINENUMBER, lParam: Int(bitPattern: pointer))
		}
		#expect(view.send(Sci.SCI_GETMARGINWIDTHN, wParam: 0) == 8 + digits * eight)
	}

	@Test func narrow() async throws {
		let shots = try await render("narrow", size: CGSize(width: 540, height: 400)) { app, _ in
			let workspace = try #require(app.workspace)
			try #require(workspace.tabs(.main).buffers.count == 1)
		}
		try checkChrome(shots)
	}

	/// The window's content is at least 400 pt wide (slice 2c): asked for 240 pt, the window keeps 400.
	/// Below that, even the always-shown status fields have no honest layout.
	@Test func windowContentIsAtLeast400Wide() async throws {
		let app = AppModel(
			decisions: Self.decliningDecisions, prompts: Self.decliningPrompts,
			modelsDirectory: Self.modelsDirectory)
		let window = NSWindow(
			contentRect: NSRect(origin: .zero, size: Self.standardSize),
			styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
		window.isReleasedWhenClosed = false
		let host = NSHostingView(rootView: WorkspaceWindow(app: app))
		window.contentView = host
		defer {
			window.contentView = nil
			window.close()
		}
		window.setContentSize(CGSize(width: 240, height: 400))
		_ = await settle(host)
		#expect(host.frame.width >= 400, "content is \(host.frame.width) pt wide")
		#expect(host.fittingSize.width >= 400, "fitting width is \(host.fittingSize.width) pt")
	}

	/// The status bar from 1,100 pt down to the window's 400 pt minimum (slice 2c), each plain and in
	/// its widest state: a selection, read-only, and the longest end-of-line and encoding names (CR LF,
	/// UTF-16 LE BOM). The fields give way by measured fit, so the widths straddle its steps.
	@Test(arguments: [1_100, 700, 610, 560, 540, 400], [false, true])
	func statusBar(width: Int, busy: Bool) async throws {
		let name = "status-\(width)-\(busy ? "selection-read-only" : "plain")"
		let size = CGSize(width: CGFloat(width), height: 400)
		let shots = try await render(name, size: size) { app, directory in
			let workspace = try #require(app.workspace)
			guard busy else {
				_ = try #require(
					await workspace.open(url: try write(Self.cppSource, to: "plain.cpp", in: directory)))
				return
			}
			// The widest values: "Normal text", UTF-16 LE with a BOM, CR LF breaks, five-digit line and
			// position numbers and a selection of thousands of characters over thousands of lines.
			let lines = (1...12_000).map { "Line \($0) of a long plain-text document." }
			let text = lines.joined(separator: "\r\n") + "\r\n"
			let url = directory.appendingPathComponent("locked.txt")
			try (Data([0xFF, 0xFE]) + text.data(using: .utf16LittleEndian)!).write(to: url)
			try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)
			let buffer = try #require(await workspace.open(url: url))
			try #require(buffer.isReadOnly && buffer.eol == .windows && buffer.encoding.uniMode == .utf16LE)
			try #require(buffer.languageName == "normal")
			let editor = workspace.pane(.main).editor
			let start = editor.send(Sci.SCI_POSITIONFROMLINE, wParam: 99)
			let end = editor.send(Sci.SCI_POSITIONFROMLINE, wParam: 10_998) + 17
			editor.send(Sci.SCI_SETSEL, wParam: start, lParam: end)
			app.refresh()
			try #require(app.status?.selection != nil)
		}
		try checkChrome(shots)
	}

	// MARK: - Assertions

	/// What every state must show: a non-blank image, a tab strip and a status strip with something
	/// drawn in them, and a dark render that is darker than the light one.
	private func checkChrome(_ shots: [Look: Snapshot]) throws {
		for (look, shot) in shots {
			let bitmap = shot.bitmap
			let height = CGFloat(bitmap.pixelsHigh / Self.scale)
			let width = CGFloat(bitmap.pixelsWide / Self.scale)
			let whole = Stats(bitmap, rect: CGRect(x: 0, y: 0, width: width, height: height), scale: Self.scale)
			#expect(whole.distinctColours > 16, "\(look): \(whole.distinctColours) colours overall")
				// Top-left origin: the tab bar is the top `Chrome.barHeight` points, the status bar the
			// bottom `Chrome.statusHeight`.
			let tabs = Stats(
				bitmap, rect: CGRect(x: 0, y: 0, width: width, height: Chrome.barHeight), scale: Self.scale)
			let status = Stats(
				bitmap, rect: CGRect(x: 0, y: height - Chrome.statusHeight, width: width, height: Chrome.statusHeight),
				scale: Self.scale)
			#expect(tabs.distinctColours > 4, "\(look): tab strip has \(tabs.distinctColours) colours")
			#expect(status.distinctColours > 4, "\(look): status strip has \(status.distinctColours) colours")
			// The status bar is exactly `Chrome.statusHeight` tall, with its hairline on the top pixel row:
			// that row differs from the bar's fill one pixel below it.
			let top = Int(height - Chrome.statusHeight) * Self.scale
			#expect(
				dominantColour(bitmap, pixelRow: top) != dominantColour(bitmap, pixelRow: top + 2),
				"\(look): no hairline at the top of a \(Chrome.statusHeight) pt status bar")
		}
		let light = try #require(shots[.light])
		let dark = try #require(shots[.dark])
		let lightLuminance = Stats(light.bitmap).meanLuminance
		let darkLuminance = Stats(dark.bitmap).meanLuminance
		#expect(darkLuminance + 0.2 < lightLuminance, "dark \(darkLuminance) vs light \(lightLuminance)")
	}

	/// STYLE-TAB-1: the active (first) tab is filled with the editor's Default Style background, the
	/// same bytes as the editor's empty area at the window's right edge.
	private func checkActiveTabJoinsTheEditor(_ shots: [Look: Snapshot]) {
		for (look, shot) in shots {
			let bitmap = shot.bitmap
			let tab = rawPixel(bitmap, x: 40 * Self.scale, y: 8 * Self.scale)
			let editor = rawPixel(
				bitmap, x: bitmap.pixelsWide - 20 * Self.scale, y: Int(Chrome.barHeight + 300) * Self.scale)
			#expect(tab == editor, "\(look): active tab \(String(tab, radix: 16)) vs editor \(String(editor, radix: 16))")
		}
	}

	/// MAC-CHROME-1: inactive titles and glyphs keep at least 4.5:1 against the bar in both
	/// appearances. The inactive tab's dirty dot is a solid 7 pt fill, so it is measured without
	/// text antialiasing: on the bar's middle row, runs of 10 to 18 identical pixels that are not the
	/// bar's colour are the dot and solid glyph strokes, all in `Chrome.quietText`.
	private func checkInactiveGlyphContrast(_ shots: [Look: Snapshot]) throws {
		for (look, shot) in shots {
			let bitmap = shot.bitmap
			let row = Int(Chrome.barHeight) * Self.scale / 2
			let bar = try #require(dominantColour(bitmap, pixelRow: row))
			var runs: [(x: Int, length: Int, colour: UInt32)] = []
			var start = 0
			for x in 1...bitmap.pixelsWide {
				let ended = x == bitmap.pixelsWide
					|| rawPixel(bitmap, x: x, y: row) != rawPixel(bitmap, x: start, y: row)
				guard ended else { continue }
				let colour = rawPixel(bitmap, x: start, y: row)
				if colour != bar, (10...18).contains(x - start) {
					runs.append((start, x - start, colour))
				}
				start = x
			}
			// The dot and solid glyph strokes share the quiet colour, the colour most runs have.
			var counts: [UInt32: Int] = [:]
			for run in runs { counts[run.colour, default: 0] += 1 }
			let quiet = try #require(counts.max { $0.value < $1.value }?.key, "\(look): no solid run")
			let dot = try #require(runs.first { $0.colour == quiet }, "\(look): solid runs \(runs)")
			let ratio = try contrast(
				bitmap, x: dot.x + dot.length / 2, y: row,
				against: (0..<bitmap.pixelsWide).first { rawPixel(bitmap, x: $0, y: row) == bar }!)
			#expect(ratio >= 4.5, "\(look): dirty dot contrast \(ratio)")
		}
	}

	/// WCAG relative-luminance contrast of two pixels on one row, in sRGB.
	private func contrast(_ bitmap: NSBitmapImageRep, x: Int, y: Int, against other: Int) throws -> Double {
		func luminance(_ px: Int) throws -> Double {
			let c = try #require(bitmap.colorAt(x: px, y: y)?.usingColorSpace(.sRGB))
			func linear(_ v: CGFloat) -> Double {
				let v = Double(v)
				return v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4)
			}
			return 0.2126 * linear(c.redComponent) + 0.7152 * linear(c.greenComponent)
				+ 0.0722 * linear(c.blueComponent)
		}
		let a = try luminance(x)
		let b = try luminance(other)
		return (max(a, b) + 0.05) / (min(a, b) + 0.05)
	}

	/// One pixel's stored bytes (top-left origin), with no colour conversion.
	private func rawPixel(_ bitmap: NSBitmapImageRep, x: Int, y: Int) -> UInt32 {
		let p = bitmap.bitmapData! + y * bitmap.bytesPerRow + x * (bitmap.bitsPerPixel / 8)
		return UInt32(p[0]) << 24 | UInt32(p[1]) << 16 | UInt32(p[2]) << 8 | UInt32(p[3])
	}

	/// Syntax-coloured text on the editor background: many colours, and a real share of pixels that
	/// are not the region's background (its most common colour).
	private func checkColouredEditor(_ shots: [Look: Snapshot]) throws {
		for (look, shot) in shots {
			let frame = try #require(shot.editorFrames.first, "\(look): no editor view")
			let region = Stats(shot.bitmap, rect: frame, scale: Self.scale)
			#expect(region.distinctColours > 16, "\(look): editor region has \(region.distinctColours) colours")
			#expect(
				region.nonDominantFraction > 0.02,
				"\(look): editor region is \(region.nonDominantFraction) non-background")
		}
	}

	// MARK: - Rendering

	/// Builds the state once per appearance in a fresh model and window, renders it, checks its size
	/// and writes the PNG when asked to.
	private func render(
		_ state: String, size: CGSize = standardSize,
		build: (AppModel, URL) async throws -> Void
	) async throws -> [Look: Snapshot] {
		var shots: [Look: Snapshot] = [:]
		for look in Look.allCases {
			let directory = try temporaryDirectory()
			defer { try? FileManager.default.removeItem(at: directory) }

			let app = AppModel(decisions: Self.decliningDecisions, prompts: Self.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
			let window = NSWindow(
				contentRect: NSRect(origin: .zero, size: size),
				styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered,
				defer: false)
			// The test owns the window; one that releases itself on close would leave this dangling.
			window.isReleasedWhenClosed = false
			window.appearance = look.appearance
			let host = NSHostingView(rootView: WorkspaceWindow(app: app))
			window.contentView = host
			window.setContentSize(size)
			defer {
				window.contentView = nil
				window.close()
			}

			try await build(app, directory)
			let bitmap = await settle(host)

			#expect(bitmap.pixelsWide == Int(size.width) * Self.scale, "\(state)-\(look) width")
			#expect(bitmap.pixelsHigh == Int(size.height) * Self.scale, "\(state)-\(look) height")

			let editors = app.workspace.map { workspace in
				EditorViewID.allCases.filter { workspace.isVisible($0) }.map { workspace.pane($0).editor.view }
			} ?? []
			let frames = editors.filter { $0.window === window }.map { view in
				topLeftFrame(of: view, in: host)
			}
			shots[look] = Snapshot(bitmap: bitmap, editorFrames: frames)
			try writeIfAsked(bitmap, name: "\(state)-\(look.rawValue)")
		}
		return shots
	}

	/// Lays out and draws until two consecutive captures are identical, bounded by a count rather than
	/// a clock: the machine may be loaded, and nothing here asserts on time.
	private func settle(_ host: NSView) async -> NSBitmapImageRep {
		var previous: Data?
		var bitmap = capture(host)
		for _ in 0..<40 {
			host.layoutSubtreeIfNeeded()
			host.displayIfNeeded()
			CATransaction.flush()
			// A short suspension lets the main queue run SwiftUI's pending updates and Scintilla's idle
			// work before the next capture.
			try? await Task.sleep(for: .milliseconds(10))
			bitmap = capture(host)
			let data = Data(bytes: bitmap.bitmapData!, count: bitmap.bytesPerRow * bitmap.pixelsHigh)
			if data == previous {
				break
			}
			previous = data
		}
		return bitmap
	}

	/// Draws the view into a bitmap of exactly `scale` pixels per point.
	private func capture(_ view: NSView) -> NSBitmapImageRep {
		let bounds = view.bounds
		let bitmap = NSBitmapImageRep(
			bitmapDataPlanes: nil, pixelsWide: Int(bounds.width) * Self.scale,
			pixelsHigh: Int(bounds.height) * Self.scale, bitsPerSample: 8, samplesPerPixel: 4,
			hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 32)!
		bitmap.size = bounds.size
		view.cacheDisplay(in: bounds, to: bitmap)
		return bitmap
	}

	/// The view's frame in the host, with the origin at the top left as the bitmap's rows run.
	private func topLeftFrame(of view: NSView, in host: NSView) -> CGRect {
		let frame = host.convert(view.bounds, from: view)
		return host.isFlipped
			? frame
			: CGRect(x: frame.minX, y: host.bounds.height - frame.maxY, width: frame.width, height: frame.height)
	}

	private func writeIfAsked(_ bitmap: NSBitmapImageRep, name: String) throws {
		guard let path = ProcessInfo.processInfo.environment["TESSERA_SNAPSHOT_DIR"], !path.isEmpty else {
			return
		}
		let directory = URL(fileURLWithPath: path, isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		let png = try #require(bitmap.representation(using: .png, properties: [:]))
		try png.write(to: directory.appendingPathComponent("\(name).png"))
	}

	// MARK: - Pixels

	/// The longest horizontal run, in points, of pixels that differ from the row's most common colour,
	/// on one pixel row (top-left origin).
	private func longestNonDominantRun(_ bitmap: NSBitmapImageRep, pixelRow: Int) -> Int {
		let data = bitmap.bitmapData!
		let bytesPerPixel = bitmap.bitsPerPixel / 8
		let line = data + pixelRow * bitmap.bytesPerRow
		let colours = (0..<bitmap.pixelsWide).map { x -> UInt32 in
			let p = line + x * bytesPerPixel
			return UInt32(p[0]) << 24 | UInt32(p[1]) << 16 | UInt32(p[2]) << 8 | UInt32(p[3])
		}
		var counts: [UInt32: Int] = [:]
		for colour in colours { counts[colour, default: 0] += 1 }
		guard let dominant = counts.max(by: { $0.value < $1.value })?.key else { return 0 }
		var longest = 0
		var current = 0
		for colour in colours {
			current = colour == dominant ? 0 : current + 1
			longest = max(longest, current)
		}
		return longest / Self.scale
	}

	/// The most common colour on one pixel row (top-left origin).
	private func dominantColour(_ bitmap: NSBitmapImageRep, pixelRow: Int) -> UInt32? {
		let data = bitmap.bitmapData!
		let bytesPerPixel = bitmap.bitsPerPixel / 8
		let line = data + pixelRow * bitmap.bytesPerRow
		var counts: [UInt32: Int] = [:]
		for x in 0..<bitmap.pixelsWide {
			let p = line + x * bytesPerPixel
			counts[UInt32(p[0]) << 24 | UInt32(p[1]) << 16 | UInt32(p[2]) << 8 | UInt32(p[3]), default: 0] += 1
		}
		return counts.max(by: { $0.value < $1.value })?.key
	}

	/// Colour statistics over a rectangle of the bitmap, given in top-left points.
	struct Stats {
		let distinctColours: Int
		let nonDominantFraction: Double
		let meanLuminance: Double

		init(_ bitmap: NSBitmapImageRep, rect: CGRect? = nil, scale: Int = SnapshotTests.scale) {
			let full = CGRect(x: 0, y: 0, width: bitmap.pixelsWide, height: bitmap.pixelsHigh)
			let pixels = rect.map {
				CGRect(
					x: $0.minX * CGFloat(scale), y: $0.minY * CGFloat(scale),
					width: $0.width * CGFloat(scale), height: $0.height * CGFloat(scale))
			}?.intersection(full).integral ?? full
			let data = bitmap.bitmapData!
			let bytesPerRow = bitmap.bytesPerRow
			let bytesPerPixel = bitmap.bitsPerPixel / 8
			var counts: [UInt32: Int] = [:]
			var luminance = 0.0
			for y in Int(pixels.minY)..<Int(pixels.maxY) {
				let row = data + y * bytesPerRow
				for x in Int(pixels.minX)..<Int(pixels.maxX) {
					let p = row + x * bytesPerPixel
					let r = UInt32(p[0])
					let g = UInt32(p[1])
					let b = UInt32(p[2])
					let a = UInt32(p[3])
					counts[r << 24 | g << 16 | b << 8 | a, default: 0] += 1
					luminance += (0.2126 * Double(r) + 0.7152 * Double(g) + 0.0722 * Double(b)) / 255
				}
			}
			let total = max(1, Int(pixels.width) * Int(pixels.height))
			distinctColours = counts.count
			nonDominantFraction = 1 - Double(counts.values.max() ?? 0) / Double(total)
			meanLuminance = luminance / Double(total)
		}
	}

	// MARK: - Fixtures

	private func temporaryDirectory() throws -> URL {
		let directory = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraSnapshots-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		return directory
	}

	private func write(_ text: String, to name: String, in directory: URL) throws -> URL {
		let url = directory.appendingPathComponent(name)
		try Data(text.utf8).write(to: url)
		return url
	}

	/// Nothing is saved, nothing is created, nothing asks: no AppKit dialog appears in a test.
	static let decliningDecisions = WorkspaceDecisions(
		saveBeforeClose: { _ in .discard },
		saveBeforeCloseMany: { _, _ in .discard },
		save: { _ in true },
		reloadModified: { _ in false },
		keepDeletedFile: { _ in true },
		createMissingFile: { _ in false },
		reportError: { _ in })

	static let decliningPrompts = BufferPrompts(
		saveCurrentModification: { false }, loseUndoAbility: { false },
		reloadLosingChanges: { false }, save: { _ in false })

	/// About forty lines of C++ with every token class the lexer colours.
	static let cppSource = """
		#include <iostream>
		#include <string>
		#include <vector>

		// An inventory of items, each with a name, a count and a unit price.
		namespace shop {

		struct Item {
			std::string name;
			int count = 0;
			double price = 0.0;
		};

		/* Totals are computed on demand,
		   never cached. */
		class Inventory {
		public:
			std::vector<Item> items;

			void add(const std::string& name, int count, double price) {
				items.push_back({name, count, price});
			}

			double total() const {
				double sum = 0.0;
				for (const auto& item : items) {
					sum += item.count * item.price;
				}
				return sum;
			}
		};

		}  // namespace shop

		int main() {
			shop::Inventory inventory;
			inventory.add("widget", 12, 2.50);
			inventory.add("gadget", 3, 19.99);
			std::cout << "Total: " << inventory.total() << '\\n';
			return 0x00;
		}

		"""

	static let languageSources: [String: String] = [
		"inventory.py": """
			#!/usr/bin/env python3
			# An inventory of items, each with a name, a count and a unit price.
			from dataclasses import dataclass


			@dataclass
			class Item:
			    name: str
			    count: int
			    price: float


			class Inventory:
			    \"\"\"Items in stock; the total is computed on demand.\"\"\"

			    def __init__(self):
			        self.items = []

			    def add(self, name, count, price):
			        self.items.append(Item(name, count, price))

			    def total(self):
			        return sum(item.count * item.price for item in self.items)


			if __name__ == "__main__":
			    inventory = Inventory()
			    inventory.add("widget", 12, 2.50)
			    inventory.add("gadget", 3, 19.99)
			    print(f"Total: {inventory.total():.2f}")

			""",
		"inventory.json": """
			{
			  "shop": "tessera",
			  "currency": "EUR",
			  "open": true,
			  "rating": null,
			  "items": [
			    {
			      "name": "widget",
			      "count": 12,
			      "price": 2.50,
			      "tags": ["metal", "small"]
			    },
			    {
			      "name": "gadget",
			      "count": 3,
			      "price": 19.99,
			      "tags": ["plastic"]
			    },
			    {
			      "name": "sprocket",
			      "count": 140,
			      "price": 0.35,
			      "tags": []
			    }
			  ],
			  "location": {
			    "city": "Lisbon",
			    "latitude": 38.7223,
			    "longitude": -9.1393
			  }
			}

			""",
		"inventory.xml": """
			<?xml version="1.0" encoding="UTF-8"?>
			<!-- An inventory of items, each with a name, a count and a unit price. -->
			<inventory shop="tessera" currency="EUR">
			    <item id="1">
			        <name>widget</name>
			        <count>12</count>
			        <price>2.50</price>
			    </item>
			    <item id="2">
			        <name>gadget</name>
			        <count>3</count>
			        <price>19.99</price>
			    </item>
			    <item id="3" discontinued="true">
			        <name>sprocket</name>
			        <count>140</count>
			        <price>0.35</price>
			    </item>
			    <notes><![CDATA[Prices exclude VAT & shipping.]]></notes>
			    <location city="Lisbon">
			        <latitude>38.7223</latitude>
			        <longitude>-9.1393</longitude>
			    </location>
			</inventory>

			""",
		"inventory.sh": """
			#!/bin/bash
			# Prints an inventory's total from a file of "name count price" lines.
			set -euo pipefail

			file="${1:-inventory.txt}"
			total=0

			if [[ ! -f "$file" ]]; then
			    echo "No inventory at $file" >&2
			    exit 1
			fi

			while read -r name count price; do
			    case "$name" in
			        ""|"#"*) continue ;;
			    esac
			    line=$(echo "$count * $price" | bc)
			    total=$(echo "$total + $line" | bc)
			    printf '%-10s %4d x %6.2f\\n' "$name" "$count" "$price"
			done < "$file"

			for unit in EUR USD; do
			    echo "Total ($unit): $total"
			done

			function cleanup() {
			    rm -f /tmp/inventory.$$
			}
			trap cleanup EXIT

			""",
		"inventory.sql": """
			-- An inventory of items, each with a name, a count and a unit price.
			CREATE TABLE item (
			    id      INTEGER PRIMARY KEY,
			    name    VARCHAR(64) NOT NULL UNIQUE,
			    count   INTEGER NOT NULL DEFAULT 0,
			    price   DECIMAL(10, 2) NOT NULL
			);

			INSERT INTO item (name, count, price) VALUES
			    ('widget', 12, 2.50),
			    ('gadget', 3, 19.99),
			    ('sprocket', 140, 0.35);

			/* Items worth restocking: few left, or cheap and popular. */
			SELECT name,
			       count,
			       price,
			       count * price AS value
			FROM item
			WHERE count < 10
			   OR (price < 1.00 AND count > 100)
			ORDER BY value DESC;

			UPDATE item SET count = count - 1 WHERE name = 'widget';

			DELETE FROM item WHERE count = 0;

			SELECT SUM(count * price) AS total FROM item;

			""",
	]
}
