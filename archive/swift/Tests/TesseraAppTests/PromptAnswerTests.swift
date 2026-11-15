import AppKit
import Testing

@testable import EditorKit
@testable import Tessera

/// Each prompt's buttons map to the decision their title promises.
///
/// The response a sheet reports is the clicked button's tag, so these tests build the real alert,
/// find each button by its title and feed its tag to the mapping. A reordered button, a renumbered
/// response or a crossed mapping fails here.
@MainActor
struct PromptAnswerTests {
	init() {
		_ = NSApplication.shared
	}

	private func response(_ title: String, in alert: NSAlert) throws -> NSApplication.ModalResponse {
		let button = try #require(alert.buttons.first { $0.title == title })
		return NSApplication.ModalResponse(rawValue: button.tag)
	}

	@Test func theSaveQuestionMapsEachButton() throws {
		let alert = PromptAlert.save(named: "a.txt", isMulti: false)
		#expect(alert.buttons.map(\.title) == ["Save", "Don't Save", "Cancel"])
		#expect(PromptAnswer.save(try response("Save", in: alert)) == .save)
		#expect(PromptAnswer.save(try response("Don't Save", in: alert)) == .discard)
		#expect(PromptAnswer.save(try response("Cancel", in: alert)) == .cancel)
		#expect(PromptAnswer.save(.abort) == .cancel)
	}

	@Test func theSaveManyQuestionWithOneDirtyBufferHasThreeButtons() throws {
		let alert = PromptAlert.save(named: "a.txt", isMulti: false)
		#expect(PromptAnswer.saveMany(try response("Save", in: alert)) == .save)
		#expect(PromptAnswer.saveMany(try response("Don't Save", in: alert)) == .discard)
		#expect(PromptAnswer.saveMany(try response("Cancel", in: alert)) == .cancel)
	}

	@Test func theSaveManyQuestionWithSeveralDirtyBuffersMapsAllFiveButtons() throws {
		let alert = PromptAlert.save(named: "a.txt", isMulti: true)
		#expect(
			alert.buttons.map(\.title) == ["Save", "Don't Save", "Cancel", "Yes to All", "No to All"])
		#expect(PromptAnswer.saveMany(try response("Save", in: alert)) == .save)
		#expect(PromptAnswer.saveMany(try response("Don't Save", in: alert)) == .discard)
		#expect(PromptAnswer.saveMany(try response("Cancel", in: alert)) == .cancel)
		#expect(PromptAnswer.saveMany(try response("Yes to All", in: alert)) == .saveAll)
		#expect(PromptAnswer.saveMany(try response("No to All", in: alert)) == .discardAll)
		#expect(try response("Yes to All", in: alert) == .alertFourthButtonReturn)
		#expect(try response("No to All", in: alert) == .alertFifthButtonReturn)
		#expect(PromptAnswer.saveMany(.abort) == .cancel)
	}

	@Test func theSaveQuestionsShareTheirWording() {
		let one = PromptAlert.save(named: "a.txt", isMulti: false)
		let many = PromptAlert.save(named: "a.txt", isMulti: true)
		#expect(one.messageText == "Save file “a.txt”?")
		#expect(one.informativeText == "Your changes will be lost if you don't save them.")
		#expect(many.messageText == one.messageText)
		#expect(many.informativeText == one.informativeText)
	}

	@Test(arguments: [false, true])
	func aYesNoQuestionIsTrueOnlyForYes(noIsDefault: Bool) throws {
		let alert = PromptAlert.yesNo(message: "Reload", text: nil, noIsDefault: noIsDefault)
		#expect(alert.buttons.map(\.title) == ["Yes", "No"])
		#expect(PromptAnswer.yes(try response("Yes", in: alert)) == true)
		#expect(PromptAnswer.yes(try response("No", in: alert)) == false)
		#expect(PromptAnswer.yes(.abort) == false)
	}

	/// *Keep this file in editor?*: No closes the buffer and its text, whose file is gone, is lost. So
	/// only the No button closes; a sheet that ends any other way keeps the file, as the question does
	/// without a window (VIEW-EXT-1).
	@Test func theKeepQuestionClosesOnlyOnNo() throws {
		let alert = PromptAlert.yesNo(message: "Keep", text: nil, noIsDefault: false)
		#expect(PromptAnswer.keep(try response("Yes", in: alert)) == true)
		#expect(PromptAnswer.keep(try response("No", in: alert)) == false)
		#expect(PromptAnswer.keep(.abort) == true)
		#expect(PromptAnswer.keep(.stop) == true)
		#expect(PromptAnswer.keep(.cancel) == true)
	}

	/// A reload that would lose changes defaults to No (Notepad_plus.cpp:2650-2668).
	@Test func aYesNoQuestionCanMakeNoTheDefault() {
		let usual = PromptAlert.yesNo(message: "m", text: nil, noIsDefault: false)
		#expect(usual.buttons.map(\.keyEquivalent) == ["\r", ""])
		let risky = PromptAlert.yesNo(message: "m", text: nil, noIsDefault: true)
		#expect(risky.buttons.map(\.keyEquivalent) == ["", "\r"])
	}

	@Test func theSaveAsOfferIsTrueOnlyForSaveAs() throws {
		let alert = PromptAlert.saveAsOffer(after: .notWritable(path: "/tmp/a.txt"))
		#expect(alert.buttons.map(\.title) == ["Save As…", "Cancel"])
		#expect(PromptAnswer.yes(try response("Save As…", in: alert)) == true)
		#expect(PromptAnswer.yes(try response("Cancel", in: alert)) == false)
	}
}
