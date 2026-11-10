import Foundation

/// The quit decision of the app: for every dirty buffer, *Save* / *Don't Save* / *Cancel*.
///
/// The rule lives here, without AppKit, so it is tested for every answer on more than one buffer.
/// `AppDelegate` answers `applicationShouldTerminate` with `.terminateLater` and calls
/// `NSApp.reply(toApplicationShouldTerminate:)` with this result, which lets the prompts be sheets.
@MainActor
public enum TerminationPlan {
	public enum Answer: Sendable, Equatable {
		case save
		case discard
		case cancel
	}

	/// True when the app may quit: every dirty buffer that has something to lose was saved or
	/// discarded. Any *Cancel*, and any save that failed or was itself cancelled, keeps the app
	/// running — and a failed save is reported, never swallowed.
	public static func shouldTerminate(
		dirtyBuffers: [Buffer],
		ask: (Buffer) async -> Answer,
		save: (Buffer) async throws -> Bool,
		reportError: (Error) -> Void = { _ in }
	) async -> Bool {
		for buffer in dirtyBuffers {
			guard needsPrompt(buffer) else { continue }
			switch await ask(buffer) {
			case .cancel:
				return false
			case .discard:
				continue
			case .save:
				do {
					guard try await save(buffer) else { return false }
				} catch {
					reportError(error)
					return false
				}
			}
		}
		return true
	}

	/// An untitled buffer with no text has nothing to save, so the quit does not ask about it: the
	/// close-all pass skips `isUntitled() && docLength() == 0` (NppIO.cpp:1223-1226).
	public static func needsPrompt(_ buffer: Buffer) -> Bool {
		!(buffer.isUntitled && buffer.isEmpty)
	}
}
