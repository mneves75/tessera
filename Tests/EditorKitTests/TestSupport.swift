import AppKit
import Foundation
import Testing

@testable import EditorKit

/// The answers a test gives to the workspace's questions, and a record of what it was asked.
///
/// Every prompt in the rules goes through `WorkspaceDecisions`, so a test proves both what the rule
/// decided and whether it asked at all.
@MainActor
final class TestDecisions {
	var saveBeforeCloseAnswer: SaveDecision = .discard
	var saveBeforeCloseManyAnswer: SaveManyDecision = .discard
	var saveSucceeds = true
	/// When true, the save decision really writes the buffer (`Buffer.save()`), so a test can check
	/// that a *Yes* on close left the file saved and the buffer clean.
	var savesForReal = false
	var reloadAnswer = false
	var keepAnswer = true
	var createAnswer = true

	/// Runs while a question is still open, before its answer is returned: how a test closes a
	/// buffer under a question that is waiting for an answer, or tries a command that must not run.
	var whileAsking: (() async -> Void)?

	var saveBeforeCloseCalls: [Buffer] = []
	var saveBeforeCloseManyCalls: [(buffer: Buffer, isMulti: Bool)] = []
	var saveCalls: [Buffer] = []
	var reloadCalls: [Buffer] = []
	var keepCalls: [Buffer] = []
	var createCalls: [URL] = []
	var errors: [Error] = []

	var decisions: WorkspaceDecisions {
		WorkspaceDecisions(
			saveBeforeClose: { buffer in
				await self.whileAsking?()
				self.saveBeforeCloseCalls.append(buffer)
				return self.saveBeforeCloseAnswer
			},
			saveBeforeCloseMany: { buffer, isMulti in
				await self.whileAsking?()
				self.saveBeforeCloseManyCalls.append((buffer: buffer, isMulti: isMulti))
				return self.saveBeforeCloseManyAnswer
			},
			save: { buffer in
				self.saveCalls.append(buffer)
				if self.savesForReal {
					try buffer.save()
				}
				return self.saveSucceeds
			},
			reloadModified: { buffer in
				await self.whileAsking?()
				self.reloadCalls.append(buffer)
				return self.reloadAnswer
			},
			keepDeletedFile: { buffer in
				await self.whileAsking?()
				self.keepCalls.append(buffer)
				return self.keepAnswer
			},
			createMissingFile: { url in
				await self.whileAsking?()
				self.createCalls.append(url)
				return self.createAnswer
			},
			reportError: { error in
				self.errors.append(error)
			})
	}
}

@MainActor
enum TestSupport {
	/// A temporary folder for one test, removed by the caller's `defer`.
	static func temporaryDirectory() throws -> URL {
		let directory = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraTests-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		return directory
	}

	@discardableResult
	static func write(_ text: String, to name: String, in directory: URL) throws -> URL {
		let url = directory.appendingPathComponent(name)
		try Data(text.utf8).write(to: url)
		return url
	}

	/// The repository's pristine copies of Notepad++'s three model files, so every test gets real
	/// languages and styles (ADR 0009).
	static let modelsDirectory = URL(fileURLWithPath: #filePath)
		.deletingLastPathComponent()  // EditorKitTests
		.deletingLastPathComponent()  // Tests
		.deletingLastPathComponent()  // repository root
		.appendingPathComponent("Sources/NppCore/upstream/models", isDirectory: true)

	static func workspace(_ decisions: TestDecisions = TestDecisions()) throws -> Workspace {
		try #require(Workspace(decisions: decisions.decisions, modelsDirectory: modelsDirectory))
	}

}
