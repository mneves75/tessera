import AppKit
import Foundation
import SwiftUI
import Testing

@testable import EditorKit
@testable import Tessera

/// The status bar's decisions that do not need pixels (docs/specs/ui-chrome/spec.md, slice 2c): the
/// text and VoiceOver label of each field, which fields fit a width, the values `refreshStatus`
/// reads from the editor, and the two menus, whose items run the menu bar's own actions.
@MainActor
struct StatusBarTests {
	init() {
		_ = NSApplication.shared
	}

	static let english = Locale(identifier: "en_US")

	static let sample = StatusLine(
		languageName: "C++", line: 12, column: 8, position: 1_204,
		selection: StatusLine.Selection(characters: 120, lines: 3), length: 5_310, lineCount: 87,
		eol: .unix, encoding: EncodingState(uniMode: .utf8NoBOM, codePage: -1, hasBOM: false),
		isReadOnly: true)

	// MARK: - Field text

	@Test func eachFieldIsFormattedWithThousandsSeparators() {
		let s = Self.sample
		func text(_ element: StatusElement) -> String? {
			StatusPresentation.text(element, of: s, locale: Self.english)
		}
		#expect(text(.language) == "C++")
		#expect(text(.lineColumn) == "Ln 12, Col 8")
		#expect(text(.selection) == "Sel 120 | 3")
		#expect(text(.position) == "Pos 1,204")
		#expect(text(.length) == "Length 5,310")
		#expect(text(.lines) == "Lines 87")
		#expect(text(.eol) == "Unix (LF)")
		#expect(text(.encoding) == "UTF-8")
		#expect(text(.readOnly) == "Read-Only")
	}

	/// The short forms the last two sets draw (A4); the other elements have none.
	@Test func shortFormsDropTheWords() {
		var s = Self.sample
		s.line = 1_000_001
		s.column = 1_000_001
		func short(_ element: StatusElement) -> String? {
			StatusPresentation.text(element, of: s, short: true, locale: Self.english)
		}
		#expect(short(.lineColumn) == "1,000,001 : 1,000,001")
		let eols: [EOLType: String] = [.windows: "CR LF", .unix: "LF", .macintosh: "CR"]
		for (eol, expected) in eols {
			s.eol = eol
			#expect(short(.eol) == expected)
		}
		#expect(short(.encoding) == "UTF-8")
		#expect(short(.language) == "C++")
	}

	@Test func selectionAndReadOnlyShowOnlyWhenPresent() {
		var s = Self.sample
		s.selection = nil
		s.isReadOnly = false
		#expect(StatusPresentation.text(.selection, of: s, locale: Self.english) == nil)
		#expect(StatusPresentation.text(.readOnly, of: s, locale: Self.english) == nil)
		#expect(StatusPresentation.accessibilityLabel(.selection, of: s, locale: Self.english) == nil)
		#expect(StatusPresentation.accessibilityLabel(.readOnly, of: s, locale: Self.english) == nil)
	}

	/// `commafyInt` imbues the system locale (Common.cpp:72-78), so the separator follows it.
	@Test func thousandsSeparatorFollowsTheLocaleAsNotepadPlusPlusDoes() {
		#expect(StatusPresentation.commafy(1_204, locale: Self.english) == "1,204")
		#expect(StatusPresentation.commafy(1_234_567, locale: Self.english) == "1,234,567")
		#expect(StatusPresentation.commafy(1_204, locale: Locale(identifier: "pt_BR")) == "1.204")
		#expect(StatusPresentation.commafy(87, locale: Self.english) == "87")
	}

	// MARK: - Accessibility labels

	@Test func eachFieldHasAFullAccessibilityLabel() {
		let s = Self.sample
		func label(_ element: StatusElement) -> String? {
			StatusPresentation.accessibilityLabel(element, of: s, locale: Self.english)
		}
		#expect(label(.language) == "Language: C++")
		#expect(label(.lineColumn) == "Line 12, column 8")
		#expect(label(.selection) == "Selection 120 characters, 3 lines")
		#expect(label(.position) == "Position 1,204")
		#expect(label(.length) == "Length 5,310")
		#expect(label(.lines) == "Lines 87")
		#expect(label(.eol) == "End of line: Unix (LF)")
		#expect(label(.encoding) == "Encoding: UTF-8")
		#expect(label(.readOnly) == "Read-only")
	}

	@Test func singularCountsReadNaturally() {
		var s = Self.sample
		s.selection = StatusLine.Selection(characters: 1, lines: 1)
		#expect(
			StatusPresentation.accessibilityLabel(.selection, of: s, locale: Self.english)
				== "Selection 1 character, 1 line")
	}

	// MARK: - Width

	/// The widest values a status bar shows: a read-only UTF-16 LE BOM file with CR LF breaks, 12,000
	/// lines, the caret deep in it and a selection of hundreds of thousands of characters.
	static let widest = StatusLine(
		languageName: "Normal text", line: 10_999, column: 18, position: 461_826,
		selection: StatusLine.Selection(characters: 457_874, lines: 10_900), length: 504_894,
		lineCount: 12_001, eol: .windows,
		encoding: EncodingState(uniMode: .utf16LE, codePage: -1, hasBOM: true), isReadOnly: true)

	/// The shortest: a one-letter language, an empty document, no selection, writable.
	static let shortest = StatusLine(
		languageName: "C", line: 1, column: 1, position: 1, selection: nil, length: 0, lineCount: 1,
		eol: .unix, encoding: EncodingState(uniMode: .utf8NoBOM, codePage: -1, hasBOM: false),
		isReadOnly: false)

	/// The sets, from all fields down to the always-shown ones in their shortest forms, in the order
	/// they give way.
	@Test func setsGiveWayInTheSpecsOrder() {
		#expect(
			StatusLayout.allCases
				== [
					.all, .withoutSize, .withoutPosition, .withoutLanguage, .withoutSelection, .lockOnly, .shortEOL,
					.bareCaret,
				])
		let s = Self.widest
		#expect(StatusLayout.all.fields(for: s) == [.language, .caret, .position, .size, .eol, .encoding, .readOnly])
		#expect(StatusLayout.withoutSize.fields(for: s) == [.language, .caret, .position, .eol, .encoding, .readOnly])
		#expect(StatusLayout.withoutPosition.fields(for: s) == [.language, .caret, .eol, .encoding, .readOnly])
		#expect(StatusLayout.withoutLanguage.fields(for: s) == [.caret, .eol, .encoding, .readOnly])
		#expect(StatusLayout.withoutSelection.fields(for: s) == [.caret, .eol, .encoding, .readOnly])
		#expect(StatusLayout.lockOnly.fields(for: s) == [.caret, .eol, .encoding, .readOnly])
		#expect(StatusLayout.shortEOL.fields(for: s) == [.caret, .eol, .encoding, .readOnly])
		#expect(StatusLayout.bareCaret.fields(for: s) == [.caret, .eol, .encoding, .readOnly])
		#expect(StatusLayout.withoutLanguage.showsSelection && !StatusLayout.withoutSelection.showsSelection)
		#expect(StatusLayout.allCases.filter(\.showsSelection) == [.all, .withoutSize, .withoutPosition, .withoutLanguage])
		// From the sixth set on, Read-Only is its lock glyph alone.
		#expect(StatusLayout.allCases.filter { !$0.showsReadOnlyText } == [.lockOnly, .shortEOL, .bareCaret])
		// The last two sets draw the end of line short, and the last the caret bare.
		#expect(StatusLayout.allCases.filter(\.showsShortEOL) == [.shortEOL, .bareCaret])
		#expect(StatusLayout.allCases.filter(\.showsBareCaret) == [.bareCaret])
		// Read-Only shows only for a read-only buffer, in every set.
		#expect(!StatusLayout.all.fields(for: Self.shortest).contains(.readOnly))
	}

	/// A set's width is the two edge insets, the language and its 14 pt flexible-space minimum, every
	/// trailing field, 14 pt per separator, and 8 pt inside fields 3 and 5.
	@Test func requiredWidthAddsTheFieldsSeparatorsAndInsets() {
		let w = StatusWidths(
			language: 50, lineColumn: 60, selection: 70, position: 40, length: 45, lines: 35, eol: 55,
			shortEOL: 25, bareCaret: 44, encoding: 65, readOnly: 66, lock: 10)
		// all: 24 + (50 + 14) + (60 + 8 + 70) + 40 + (45 + 8 + 35) + 55 + 65 + 66 + 5 × 14.
		#expect(StatusLayout.all.requiredWidth(w) == 610)
		#expect(StatusLayout.withoutSize.requiredWidth(w) == 508)
		#expect(StatusLayout.withoutPosition.requiredWidth(w) == 454)
		// No language: no flexible-space minimum either.
		#expect(StatusLayout.withoutLanguage.requiredWidth(w) == 390)
		#expect(StatusLayout.withoutSelection.requiredWidth(w) == 312)
		// The lock glyph alone in place of the 66 pt glyph and words.
		#expect(StatusLayout.lockOnly.requiredWidth(w) == 256)
		// The short end of line in place of the full one: 30 pt less; then the bare caret: 16 pt less.
		#expect(StatusLayout.shortEOL.requiredWidth(w) == 226)
		#expect(StatusLayout.bareCaret.requiredWidth(w) == 210)
		// No selection and not read-only: those widths are zero and take no separator.
		let plain = StatusWidths(
			language: 50, lineColumn: 60, selection: 0, position: 40, length: 45, lines: 35, eol: 55,
			shortEOL: 25, bareCaret: 44, encoding: 65, readOnly: 0, lock: 0)
		#expect(StatusLayout.withoutLanguage.requiredWidth(plain) == 232)
	}

	/// Just at each set's measured width it shows; half a point below, the next set does. With the
	/// widest values the steps are far above the old fixed 720/560 pt thresholds.
	@Test(arguments: [true, false])
	func eachStepGivesWayByMeasuredFit(widestValues: Bool) {
		let status = widestValues ? Self.widest : Self.shortest
		let widths = StatusMeasure.widths(of: status, locale: Self.english)
		let required = StatusLayout.allCases.map { $0.requiredWidth(widths) }
		for (index, layout) in StatusLayout.allCases.enumerated() {
			// A set that is no narrower than the one before it (no selection to drop) is never chosen.
			if index > 0, required[index] >= required[index - 1] { continue }
			#expect(
				StatusLayout.choose(available: required[index], widths: widths) == layout,
				"at \(required[index]) pt: required \(required)")
			// Half a point below, the next narrower set shows; below the last one, the last one stays.
			let below = required[index] - 0.5
			let next = StatusLayout.allCases.indices.first { $0 > index && required[$0] <= below }
			#expect(
				StatusLayout.choose(available: below, widths: widths)
					== next.map { StatusLayout.allCases[$0] } ?? .bareCaret,
				"at \(below) pt: required \(required)")
		}
		if widestValues {
			// Every set is strictly narrower than the one before it.
			#expect(zip(required, required.dropFirst()).allSatisfy { $0 > $1 }, "\(required)")
		} else {
			// No selection: dropping it changes nothing.
			#expect(required[3] == required[4], "\(required)")
			// Not read-only: the glyph-only set changes nothing either.
			#expect(required[4] == required[5], "\(required)")
			// The short end of line and the bare caret are each narrower.
			#expect(required[5] > required[6] && required[6] > required[7], "\(required)")
		}
		#expect(StatusLayout.choose(available: 2_000, widths: widths) == .all)
		// Below the narrowest set, the always-shown fields stay and truncate.
		#expect(StatusLayout.choose(available: 100, widths: widths) == .bareCaret)
	}

	/// The widest values need more than the old 720 pt for every field and more than 560 pt without
	/// the size: the review's finding, measured with the status font.
	@Test func widestValuesNeedMoreThanTheOldThresholds() {
		let widths = StatusMeasure.widths(of: Self.widest, locale: Self.english)
		#expect(StatusLayout.all.requiredWidth(widths) > 720)
		#expect(StatusLayout.withoutSize.requiredWidth(widths) > 560)
		#expect(StatusLayout.choose(available: 720, widths: widths) != .all)
		#expect(StatusLayout.choose(available: 560, widths: widths) != .withoutSize)
	}

	/// At the window's 400 pt minimum, the widest fixture values fit whole once Read-Only is its lock
	/// glyph alone; where the fifth set fits, it is still chosen.
	@Test func lockGlyphAloneFitsTheWidestValuesAt400() {
		let widths = StatusMeasure.widths(of: Self.widest, locale: Self.english)
		#expect(StatusLayout.withoutSelection.requiredWidth(widths) > 400)
		#expect(StatusLayout.lockOnly.requiredWidth(widths) <= 400, "\(StatusLayout.lockOnly.requiredWidth(widths))")
		#expect(StatusLayout.choose(available: 400, widths: widths) == .lockOnly)
		let fifth = StatusLayout.withoutSelection.requiredWidth(widths)
		#expect(StatusLayout.choose(available: fifth, widths: widths) == .withoutSelection)
	}

	/// The rendered bar at 400 pt with the widest values lays out at its full measured width: the
	/// leading ink sits where the chosen set's measured width puts it (the bar is trailing-aligned with
	/// no language), so no field was compressed and the encoding is drawn whole. A truncated field would
	/// pull the content out to the 12 pt leading inset instead.
	@Test func renderedBarAt400DrawsTheWidestValuesWhole() async throws {
		let widths = StatusMeasure.widths(of: Self.widest, locale: Self.english)
		let required = StatusLayout.lockOnly.requiredWidth(widths)
		let ink = try await Self.renderedInk(of: Self.widest, width: 400)
		let slack = 400 - required
		#expect(slack >= 2, "required \(required)")
		#expect(ink.leading >= 12 + slack - 1, "leading ink \(ink.leading) pt; required \(required) pt")
		#expect(ink.trailing >= 12, "trailing inset \(ink.trailing) pt")
	}

	/// Values past the 10-digit design target (13-digit line and column, a document of terabytes) do not
	/// fit even in the last set: the bar keeps both insets, so the encoding truncates rather than running
	/// past the window, and the bare caret keeps its measured width (it is never compressed).
	@Test func valuesBeyondTheFixtureTruncateTheEncodingNotTheCaret() async throws {
		var status = Self.widest
		status.line = 1_234_567_890_123
		status.column = 1_234_567_890_123
		let widths = StatusMeasure.widths(of: status, locale: Self.english)
		try #require(StatusLayout.bareCaret.requiredWidth(widths) > 400, "\(StatusLayout.bareCaret.requiredWidth(widths))")
		#expect(StatusLayout.choose(available: 400, widths: widths) == .bareCaret)
		let ink = try await Self.renderedInk(of: status, width: 400)
		// Both insets hold, and the drawn content is narrower than its measured width: a field was
		// compressed. Only the end-of-line and encoding menus can be (every other field is fixed-size).
		#expect(ink.leading >= 12, "leading ink \(ink.leading) pt")
		#expect(ink.trailing >= 12, "trailing inset \(ink.trailing) pt")
		let drawn = 400 - ink.leading - ink.trailing
		let measured = StatusLayout.bareCaret.requiredWidth(widths) - 2 * Chrome.edgeInset
		#expect(drawn < measured - 1, "drawn \(drawn) pt of \(measured) pt measured")
		// The caret is drawn at its measured width: its ink starts at the leading inset and ends no
		// earlier than its measured width allows (side bearings under 1.5 pt).
		let caretEnd = try await Self.firstGapAfterLeadingInk(of: status, width: 400)
		#expect(caretEnd >= 12 + widths.bareCaret - 1.5, "caret ink ends at \(caretEnd) pt; measured \(widths.bareCaret) pt")
	}

	// MARK: - Values past the fixture (A4)

	/// Verification round 4's values: the widest fixture with the caret at line and column 1,000,001.
	static let roundFour: StatusLine = {
		var status = widest
		status.line = 1_000_001
		status.column = 1_000_001
		return status
	}()

	/// The design target: 10-digit line and column, read-only, CR LF, and the widest encoding name the
	/// status bar can show (every catalog label and every UniMode name, measured with the status font).
	static let tenDigitTarget: StatusLine = {
		var status = widest
		status.line = 9_999_999_999
		status.column = 9_999_999_999
		status.eol = .windows
		let candidates =
			EncodingCatalog.allEntries.map { EncodingState(uniMode: .utf8NoBOM, codePage: $0.codePage, hasBOM: false) }
			+ UniMode.allCases.map { EncodingState(uniMode: $0, codePage: -1, hasBOM: false) }
		status.encoding = candidates.max {
			StatusMeasure.textWidth($0.displayName) < StatusMeasure.textWidth($1.displayName)
		}!
		return status
	}()

	/// After the lock glyph, the end of line gives way to its short form, then `Ln, Col` to the bare
	/// caret: the last two sets, in that order.
	@Test func shortEndOfLineThenBareCaretGiveWayLast() {
		#expect(StatusLayout.allCases.suffix(3).map { "\($0)" } == ["lockOnly", "shortEOL", "bareCaret"])
	}

	/// Round 4's values at 400 pt: the chosen set fits, and the bar draws it at its measured width with
	/// both insets, so no field is compressed (the method of `renderedBarAt400DrawsTheWidestValuesWhole`).
	@Test func roundFourValuesRenderWholeAt400() async throws {
		try await Self.expectWholeAt400(Self.roundFour)
	}

	/// The 10-digit design target with the widest encoding name renders whole at 400 pt.
	@Test func tenDigitTargetRendersWholeAt400() async throws {
		#expect(Self.tenDigitTarget.encoding.displayName == "OEM 860 : Portuguese")
		try await Self.expectWholeAt400(Self.tenDigitTarget)
	}

	/// The guarantee for every locale: 9-digit line and column, read-only, CR LF and the widest
	/// encoding name fit whole at 400 pt in the last set. Indian grouping (`9,99,99,99,999`) and
	/// Burmese digits are why 10 digits are not guaranteed everywhere.
	@Test(arguments: ["en_US", "pt_BR", "en_IN", "de_CH", "fr_FR", "ar_EG", "my_MM"])
	func nineDigitTargetFitsAt400InEveryLocale(identifier: String) {
		var status = Self.tenDigitTarget
		status.line = 999_999_999
		status.column = 999_999_999
		let widths = StatusMeasure.widths(of: status, locale: Locale(identifier: identifier))
		let required = StatusLayout.bareCaret.requiredWidth(widths)
		#expect(required <= 400, "\(identifier): bare caret set needs \(required) pt")
		#expect(StatusLayout.choose(available: 400, widths: widths) == .bareCaret, "\(identifier)")
	}

	/// 10 digits fit at 400 pt for Western digits grouped in threes (rendered in en_US above).
	@Test(arguments: ["pt_BR", "de_CH", "fr_FR"])
	func tenDigitTargetFitsAt400WithWesternGrouping(identifier: String) {
		let widths = StatusMeasure.widths(of: Self.tenDigitTarget, locale: Locale(identifier: identifier))
		let required = StatusLayout.bareCaret.requiredWidth(widths)
		#expect(required <= 400, "\(identifier): bare caret set needs \(required) pt")
		#expect(StatusLayout.choose(available: 400, widths: widths) == .bareCaret, "\(identifier)")
	}

	private static func expectWholeAt400(_ status: StatusLine) async throws {
		let widths = StatusMeasure.widths(of: status, locale: english)
		let layout = StatusLayout.choose(available: 400, widths: widths)
		let required = layout.requiredWidth(widths)
		#expect(required <= 400, "\(layout): required \(required) pt")
		let ink = try await renderedInk(of: status, width: 400)
		let slack = 400 - required
		#expect(ink.leading >= 12 + slack - 1, "\(layout): leading ink \(ink.leading) pt; required \(required) pt")
		#expect(ink.trailing >= 12, "\(layout): trailing inset \(ink.trailing) pt")
	}

	/// The short end of line and the bare caret are drawn only: VoiceOver still reads "Line …, column …"
	/// and "End of line: Windows (CR LF)" in both steps, read from the hosted bar.
	@Test(arguments: [("shortEOL", false), ("bareCaret", true)])
	func voiceOverLabelsStayFullInTheShortSteps(step: String, tenDigits: Bool) async throws {
		let status = tenDigits ? Self.tenDigitTarget : Self.roundFour
		let layout = StatusLayout.choose(available: 400, widths: StatusMeasure.widths(of: status, locale: Self.english))
		#expect("\(layout)" == step)
		let app = AppModel(
			decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts,
			modelsDirectory: SnapshotTests.modelsDirectory)
		let window = NSWindow(
			contentRect: NSRect(x: 0, y: 0, width: 400, height: Chrome.statusHeight),
			styleMask: [.titled], backing: .buffered, defer: false)
		window.isReleasedWhenClosed = false
		let host = NSHostingView(
			rootView: StatusBar(app: app, status: status, locale: Self.english)
				.frame(width: 400, height: Chrome.statusHeight))
		window.contentView = host
		defer {
			window.contentView = nil
			window.close()
		}
		// As in `TabBarTests.theHostedBarExposesEachTabsLabelAndTheNewButton`: SwiftUI publishes its
		// accessibility tree only for the enhanced interface, level by level on later passes.
		let enhanced = NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface")
		NSApplication.shared.accessibilitySetValue(true, forAttribute: enhanced)
		defer { NSApplication.shared.accessibilitySetValue(false, forAttribute: enhanced) }
		var spoken: [String] = []
		for _ in 0..<25 {
			host.layoutSubtreeIfNeeded()
			spoken = Self.spokenStrings(under: host)
			try? await Task.sleep(for: .milliseconds(20))
		}
		let n = { StatusPresentation.commafy($0, locale: Self.english) }
		#expect(spoken.contains("Line \(n(status.line)), column \(n(status.column))"), "\(spoken)")
		#expect(spoken.contains("End of line: Windows (CR LF)"), "\(spoken)")
		#expect(spoken.contains("Encoding: \(status.encoding.displayName)"), "\(spoken)")
		#expect(spoken.contains("Read-only"), "\(spoken)")
		// The drawn short forms never reach VoiceOver.
		#expect(!spoken.contains("CR LF"), "\(spoken)")
		#expect(!spoken.contains { $0.contains(" : ") && !$0.hasPrefix("Encoding: ") }, "\(spoken)")
	}

	/// Every non-empty string the hosted tree hands VoiceOver, depth first: each element's label, value
	/// and title. SwiftUI puts a `Text`'s label in its value and a `Menu`'s in its (attributed) title.
	private static func spokenStrings(under root: Any) -> [String] {
		var found: [String] = []
		func visit(_ node: Any, depth: Int) {
			guard depth < 40, let element = node as? NSObject,
				element.responds(to: #selector(NSAccessibilityProtocol.accessibilityChildren))
			else { return }
			for key in ["accessibilityLabel", "accessibilityValue", "accessibilityTitle"]
			where element.responds(to: NSSelectorFromString(key)) {
				switch element.value(forKey: key) {
				case let text as String where !text.isEmpty: found.append(text)
				case let text as NSAttributedString where text.length > 0: found.append(text.string)
				default: break
				}
			}
			for child in element.value(forKey: "accessibilityChildren") as? [Any] ?? [] {
				visit(child, depth: depth + 1)
			}
		}
		visit(root, depth: 0)
		return found
	}

	/// The rendered bar, with the widest values, at half a point above and below every step and at the
	/// window's 400 pt minimum: the outermost ink keeps the 12 pt inset on both sides, so nothing runs
	/// past the window or is clipped. This is what proves the measurement matches what SwiftUI draws.
	@Test func renderedBarKeepsItsInsetsAtEveryStep() async throws {
		let app = AppModel(
			decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts,
			modelsDirectory: SnapshotTests.modelsDirectory)
		let widths = StatusMeasure.widths(of: Self.widest, locale: Self.english)
		var probes: [CGFloat] = [1_100, 400]
		for layout in StatusLayout.allCases {
			let required = layout.requiredWidth(widths).rounded(.up)
			probes += [required + 0.5, required - 0.5].map { $0.rounded(.down) }
		}
		for width in probes where width >= 400 {
			let ink = try await Self.renderedInk(of: Self.widest, width: width, app: app)
			#expect(ink.leading >= 12, "\(width) pt: leading ink at \(ink.leading) pt")
			#expect(ink.trailing >= 12, "\(width) pt: trailing inset \(ink.trailing) pt")
		}
	}

	/// Hosts the bar alone at a width, light appearance, and lays it out.
	private static func renderedHost(of status: StatusLine, width: CGFloat, app: AppModel? = nil) async -> NSView {
		let model = app ?? AppModel(
			decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts,
			modelsDirectory: SnapshotTests.modelsDirectory)
		let bar = StatusBar(app: model, status: status, locale: english)
		let host = NSHostingView(rootView: bar.frame(width: width, height: Chrome.statusHeight))
		host.frame = NSRect(x: 0, y: 0, width: width, height: Chrome.statusHeight)
		host.appearance = NSAppearance(named: .aqua)
		for _ in 0..<5 {
			host.layoutSubtreeIfNeeded()
			try? await Task.sleep(for: .milliseconds(10))
		}
		return host
	}

	private static func renderedInk(of status: StatusLine, width: CGFloat, app: AppModel? = nil) async throws
		-> (leading: CGFloat, trailing: CGFloat)
	{
		let host = await renderedHost(of: status, width: width, app: app)
		let ink = try #require(inkExtent(of: host), "\(width) pt: nothing drawn")
		return (ink.leading, ink.trailing)
	}

	/// Where the first run of ink from the leading edge ends: the first blank stretch of at least 5 pt
	/// after the leading ink, in points. Inside `1,234,567,890,123 : 1,234,567,890,123` no gap is that wide.
	private static func firstGapAfterLeadingInk(of status: StatusLine, width: CGFloat) async throws -> CGFloat {
		let host = await renderedHost(of: status, width: width)
		let columns = try #require(inkColumns(of: host))
		guard let first = columns.firstIndex(of: true) else { return 0 }
		var x = first
		var blank = 0
		while x < columns.count {
			blank = columns[x] ? 0 : blank + 1
			if blank >= 10 { return CGFloat(x - blank + 1) / 2 }
			x += 1
		}
		return CGFloat(columns.count) / 2
	}

	/// The first and last columns, in points, that differ from the bar's fill below the hairline.
	private static func inkExtent(of view: NSView) -> (leading: CGFloat, trailing: CGFloat)? {
		guard let columns = inkColumns(of: view), let first = columns.firstIndex(of: true),
			let last = columns.lastIndex(of: true)
		else { return nil }
		return (CGFloat(first) / 2, CGFloat(columns.count - 1 - last) / 2)
	}

	/// For each pixel column at 2×, whether anything differs from the bar's fill below the hairline.
	private static func inkColumns(of view: NSView) -> [Bool]? {
		let scale = 2
		let bounds = view.bounds
		guard let bitmap = NSBitmapImageRep(
			bitmapDataPlanes: nil, pixelsWide: Int(bounds.width) * scale, pixelsHigh: Int(bounds.height) * scale,
			bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
			bytesPerRow: 0, bitsPerPixel: 32)
		else { return nil }
		bitmap.size = bounds.size
		view.cacheDisplay(in: bounds, to: bitmap)
		let data = bitmap.bitmapData!
		func pixel(_ x: Int, _ y: Int) -> UInt32 {
			let p = data + y * bitmap.bytesPerRow + x * 4
			return UInt32(p[0]) << 24 | UInt32(p[1]) << 16 | UInt32(p[2]) << 8 | UInt32(p[3])
		}
		let fill = pixel(1, bitmap.pixelsHigh - 2)
		// Skip the hairline rows at the top.
		return (0..<bitmap.pixelsWide).map { x in (4..<bitmap.pixelsHigh).contains { pixel(x, $0) != fill } }
	}

	// MARK: - Values from the editor

	@Test func refreshStatusCarriesTheEditorsValues() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let app = AppModel(decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let url = try write("int a;\nint bb;\nint ccc;\n", to: "values.cpp", in: directory)
		_ = try #require(await workspace.open(url: url))
		let editor = workspace.pane(.main).editor

		// Caret on line 2 after "int ": position 11 (0-based), column 5.
		editor.send(Sci.SCI_SETSEL, wParam: 11, lParam: 11)
		app.refreshStatus()
		var status = try #require(app.status)
		#expect(status.languageName == "C++")
		#expect(status.line == 2 && status.column == 5 && status.position == 12)
		#expect(status.selection == nil)
		#expect(status.length == 24 && status.lineCount == 4)
		#expect(status.eol == .unix)
		#expect(status.encoding.uniMode == .utf8NoBOM)
		#expect(!status.isReadOnly)

		// "bb;\nint cc" selected: 10 characters over 2 lines; the caret is at its end.
		editor.send(Sci.SCI_SETSEL, wParam: 11, lParam: 21)
		app.refreshStatus()
		status = try #require(app.status)
		#expect(status.selection == StatusLine.Selection(characters: 10, lines: 2))
		#expect(status.line == 3 && status.column == 7)
	}

	// MARK: - Menus

	@Test func eolMenuListsTheThreeFormatsWithTheCurrentOneChecked() {
		let items = StatusMenus.eolItems(current: .unix)
		#expect(items.map(\.title) == ["Windows (CR LF)", "Macintosh (CR)", "Unix (LF)"])
		#expect(items.map(\.isChecked) == [false, false, true])
	}

	/// The menu bar's "Encode in" and "Convert to" entries, without the two ANSI entries the menu bar
	/// shows disabled (ENC-SYS-1): the spec names four of each.
	@Test func encodingMenuHasTheMenuBarsEnabledEntriesWithTheCurrentModeChecked() {
		let groups = StatusMenus.encodingItems(
			current: EncodingState(uniMode: .utf16LE, codePage: -1, hasBOM: true))
		#expect(groups.count == 2)
		#expect(groups[0].map(\.title) == EncodingMenuEntry.encodeIn.map(\.title))
		#expect(groups[1].map(\.title) == EncodingMenuEntry.convertTo.map(\.title))
		#expect(
			groups[0].map(\.title)
				== ["Encode in UTF-8", "Encode in UTF-8-BOM", "Encode in UTF-16 BE BOM", "Encode in UTF-16 LE BOM"])
		#expect(
			groups[1].map(\.title)
				== ["Convert to UTF-8", "Convert to UTF-8-BOM", "Convert to UTF-16 BE BOM", "Convert to UTF-16 LE BOM"])
		#expect(groups[0].map(\.isChecked) == [false, false, false, true])
		// "Convert to" entries are actions, never checked.
		#expect(groups[1].allSatisfy { !$0.isCheckable })

		// A code-page document is in none of the four modes.
		let codePage = StatusMenus.encodingItems(
			current: EncodingState(uniMode: .utf8NoBOM, codePage: 932, hasBOM: false))
		#expect(codePage[0].allSatisfy { !$0.isChecked })
	}

	@Test func choosingAnEOLItemConvertsTheActiveBuffer() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let app = AppModel(decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let buffer = try #require(await workspace.open(url: try write("a\nb\n", to: "eol.txt", in: directory)))
		try #require(buffer.eol == .unix)

		let item = try #require(StatusMenus.eolItems(current: buffer.eol).first { $0.title == "Windows (CR LF)" })
		await item.run(app)

		#expect(buffer.eol == .windows)
		#expect(buffer.text == Data("a\r\nb\r\n".utf8))
		#expect(app.status?.eol == .windows)
	}

	/// Each encoding item does exactly what its Encoding-menu entry does: the same file, one changed
	/// through the status-bar item and one through the menu bar's action, ends in the same state.
	@Test func choosingAnEncodingItemDoesWhatTheEncodingMenuDoes() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let text = "caf\u{e9} na\u{ef}ve\n"

		for (group, index) in [(0, 1), (1, 3), (1, 1)] {
			let viaStatus = AppModel(
				decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
			let viaMenu = AppModel(
				decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
			let a = try #require(
				await viaStatus.workspace?.open(url: try write(text, to: "s\(group)\(index).txt", in: directory)))
			let b = try #require(
				await viaMenu.workspace?.open(url: try write(text, to: "m\(group)\(index).txt", in: directory)))

			let item = StatusMenus.encodingItems(current: a.encoding)[group][index]
			await item.run(viaStatus)
			if group == 0 {
				await viaMenu.encodeActive(in: EncodingMenuEntry.encodeIn[index].mode)
			} else {
				viaMenu.convertActive(to: EncodingMenuEntry.convertTo[index].mode)
			}

			#expect(a.encoding == b.encoding, "\(item.title)")
			#expect(a.text == b.text, "\(item.title)")
			#expect(a.isDirty == b.isDirty, "\(item.title)")
			// The entry did something: the state differs from the file as opened (UTF-8).
			#expect(a.encoding.uniMode != .utf8NoBOM, "\(item.title)")
		}
	}

	/// The status-bar menus go through the menu bar's guarded actions, so while a question owns the
	/// workspace they are refused exactly like the menu bar's entries.
	@Test func statusMenusAreRefusedWhileTheWorkspaceIsAsking() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let app = AppModel(decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let buffer = try #require(await workspace.open(url: try write("a\nb\n", to: "gate.txt", in: directory)))

		let quit = try #require(app.beginQuit())
		try #require(workspace.isAsking)
		await StatusMenus.eolItems(current: buffer.eol)[0].run(app)
		for group in StatusMenus.encodingItems(current: buffer.encoding) {
			for item in group { await item.run(app) }
		}
		#expect(buffer.eol == .unix)
		#expect(buffer.encoding.uniMode == .utf8NoBOM)
		#expect(buffer.text == Data("a\nb\n".utf8))
		_ = await quit()
		#expect(!workspace.isAsking)
	}

	// MARK: - Fixtures

	private func temporaryDirectory() throws -> URL {
		let directory = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraStatus-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		return directory
	}

	private func write(_ text: String, to name: String, in directory: URL) throws -> URL {
		let url = directory.appendingPathComponent(name)
		try Data(text.utf8).write(to: url)
		return url
	}
}
