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

/// The quit's own rule (VIEW-QUIT-1 steps 1-3), which replaces M1's prompt-everything path.
///
/// In snapshot mode a dirty buffer whose payload exists is not asked about at all: the payload is
/// what the next launch recovers. Only a payload that has gone missing asks Notepad++'s
/// *"Your backup file cannot be found (deleted from outside)…"* question. With snapshot mode off,
/// every dirty buffer is asked about as a close would (`fileCloseAll`, NppIO.cpp:1204-1400).
@MainActor
public enum QuitPlan {
	public typealias Answer = TerminationPlan.Answer

	/// True when the app may quit. Any *Cancel*, and any save that failed or was cancelled, keeps it
	/// running; a failed save is reported, never swallowed.
	public static func shouldTerminate(
		buffers: [Buffer],
		isSnapshotMode: Bool,
		payloadExists: (Buffer) -> Bool,
		askSave: (Buffer) async -> Answer,
		askBackupMissing: (Buffer) async -> Answer,
		save: (Buffer) async throws -> Bool,
		reportError: (Error) -> Void = { _ in }
	) async -> Bool {
		var seen: Set<Buffer.ID> = []
		for buffer in buffers {
			guard seen.insert(buffer.id).inserted else { continue }
			guard TerminationPlan.needsPrompt(buffer) else { continue }
			guard buffer.isDirty else { continue }

			if isSnapshotMode {
				// The payload is the answer to "do you want to save this?": no question at all
				// (NppIO.cpp:1237-1270).
				if payloadExists(buffer) { continue }
				switch await askBackupMissing(buffer) {
				case .cancel:
					return false
				case .discard:
					continue
				case .save:
					guard await performSave(buffer, save: save, reportError: reportError) else {
						return false
					}
				}
				continue
			}

			switch await askSave(buffer) {
			case .cancel:
				return false
			case .discard:
				continue
			case .save:
				guard await performSave(buffer, save: save, reportError: reportError) else {
					return false
				}
			}
		}
		return true
	}

	private static func performSave(
		_ buffer: Buffer, save: (Buffer) async throws -> Bool, reportError: (Error) -> Void
	) async -> Bool {
		do {
			return try await save(buffer)
		} catch {
			reportError(error)
			return false
		}
	}
}
