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

	/// True when the app may quit: every dirty buffer was saved or discarded. Any *Cancel*, and any
	/// save that failed or was itself cancelled, keeps the app running.
	public static func shouldTerminate(
		dirtyBuffers: [Buffer],
		ask: (Buffer) async -> Answer,
		save: (Buffer) async throws -> Bool
	) async -> Bool {
		for buffer in dirtyBuffers {
			switch await ask(buffer) {
			case .cancel:
				return false
			case .discard:
				continue
			case .save:
				do {
					guard try await save(buffer) else { return false }
				} catch {
					return false
				}
			}
		}
		return true
	}
}
