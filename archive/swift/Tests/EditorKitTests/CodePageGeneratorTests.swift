import Foundation
import Testing

@testable import EditorKit

/// The generator that produces `Sources/NppCore/compat/codepages` (ENC-CP-1): its output must be
/// deterministic, and it must refuse a source whose bytes do not match `SOURCES.md`.
///
/// Both tests work on a copy of `tools/` in a temporary directory — never on the tree — so a
/// tampered source cannot leave anything behind.
struct CodePageGeneratorTests {
	private static var repository: URL {
		URL(fileURLWithPath: #filePath)
			.deletingLastPathComponent()  // EditorKitTests
			.deletingLastPathComponent()  // Tests
			.deletingLastPathComponent()  // repository root
	}

	private struct Copy {
		let root: URL
		let executable: URL

		var generatedHeader: URL { root.appendingPathComponent("Sources/NppCore/compat/codepages/CodePageTables.h") }
		var generatedSource: URL { root.appendingPathComponent("Sources/NppCore/compat/codepages/CodePageTables.cpp") }
	}

	private func makeCopy() throws -> Copy {
		let fileManager = FileManager.default
		let root = fileManager.temporaryDirectory
			.appendingPathComponent("codepages-\(UUID().uuidString)", isDirectory: true)
		let tools = root.appendingPathComponent("tools", isDirectory: true)
		try fileManager.createDirectory(at: tools, withIntermediateDirectories: true)

		try fileManager.copyItem(
			at: Self.repository.appendingPathComponent("tools/gen-codepages.swift"),
			to: tools.appendingPathComponent("gen-codepages.swift"))
		try fileManager.copyItem(
			at: Self.repository.appendingPathComponent("tools/codepages"),
			to: tools.appendingPathComponent("codepages"))

		// Compile once: interpreting the script for every run would dominate the test time.
		let executable = root.appendingPathComponent("gen-codepages")
		let compile = Process()
		compile.executableURL = URL(fileURLWithPath: "/usr/bin/swiftc")
		compile.arguments = ["-O", tools.appendingPathComponent("gen-codepages.swift").path, "-o", executable.path]
		compile.standardOutput = FileHandle.nullDevice
		compile.standardError = FileHandle.nullDevice
		try compile.run()
		compile.waitUntilExit()
		try #require(compile.terminationStatus == 0, "the generator did not compile")
		return Copy(root: root, executable: executable)
	}

	@discardableResult
	private func run(_ copy: Copy) throws -> (status: Int32, error: String) {
		let process = Process()
		process.executableURL = copy.executable
		let errorPipe = Pipe()
		process.standardOutput = FileHandle.nullDevice
		process.standardError = errorPipe
		try process.run()
		let errorData = errorPipe.fileHandleForReading.readDataToEndOfFile()
		process.waitUntilExit()
		return (process.terminationStatus, String(decoding: errorData, as: UTF8.self))
	}

	@Test func generatorOutputIsDeterministic() throws {
		let copy = try makeCopy()
		defer { try? FileManager.default.removeItem(at: copy.root) }

		try #require(try run(copy).status == 0)
		let first = try Data(contentsOf: copy.generatedSource)
		let firstHeader = try Data(contentsOf: copy.generatedHeader)
		#expect(first.count > 1_000_000)

		try #require(try run(copy).status == 0)
		#expect(try Data(contentsOf: copy.generatedSource) == first)
		#expect(try Data(contentsOf: copy.generatedHeader) == firstHeader)
	}

	@Test func committedTablesMatchTheGenerator() throws {
		// The committed tables are the generator's output, byte for byte: a hand edit, a missed
		// regeneration after a generator fix, or a table changed on only one side, fails here.
		let copy = try makeCopy()
		defer { try? FileManager.default.removeItem(at: copy.root) }
		try #require(try run(copy).status == 0)

		let committed = Self.repository.appendingPathComponent("Sources/NppCore/compat/codepages")
		#expect(
			try Data(contentsOf: copy.generatedSource)
				== Data(contentsOf: committed.appendingPathComponent("CodePageTables.cpp")))
		#expect(
			try Data(contentsOf: copy.generatedHeader)
				== Data(contentsOf: committed.appendingPathComponent("CodePageTables.h")))
	}

	@Test func generatorRejectsATamperedSource() throws {
		let copy = try makeCopy()
		defer { try? FileManager.default.removeItem(at: copy.root) }

		try #require(try run(copy).status == 0)
		let generated = try Data(contentsOf: copy.generatedSource)

		// One byte changed in a pinned table: SOURCES.md no longer matches, so the generator must stop
		// before writing anything.
		let table = copy.root.appendingPathComponent("tools/codepages/sources/PC/CP437.TXT")
		var tampered = try Data(contentsOf: table)
		tampered.append(0x0A)
		try tampered.write(to: table)

		let outcome = try run(copy)
		#expect(outcome.status != 0)
		#expect(outcome.error.contains("hash mismatch"))
		#expect(try Data(contentsOf: copy.generatedSource) == generated)
	}
}
