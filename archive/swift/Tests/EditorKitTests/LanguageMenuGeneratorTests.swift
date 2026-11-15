import Foundation
import Testing

/// The generator of `Sources/NppCore/editview/LanguageMenuStrings.h` (M4a T3): the checked-in header is
/// its output byte for byte, `--check` says so without writing, and a pinned input whose bytes do not
/// match `upstream.lock` stops it before anything is written.
///
/// Every test works on a copy of the generator, its input and `upstream.lock` in a temporary directory,
/// never on the tree.
struct LanguageMenuGeneratorTests {
	private static var repository: URL {
		URL(fileURLWithPath: #filePath)
			.deletingLastPathComponent()  // EditorKitTests
			.deletingLastPathComponent()  // Tests
			.deletingLastPathComponent()  // repository root
	}

	private static let headerPath = "Sources/NppCore/editview/LanguageMenuStrings.h"
	private static let inputPath = "Sources/NppCore/upstream/Notepad_plus.rc"

	private struct Copy {
		let root: URL
		let executable: URL

		var header: URL { root.appendingPathComponent(LanguageMenuGeneratorTests.headerPath) }
		var input: URL { root.appendingPathComponent(LanguageMenuGeneratorTests.inputPath) }
	}

	private func makeCopy() throws -> Copy {
		let fileManager = FileManager.default
		let root = fileManager.temporaryDirectory
			.appendingPathComponent("language-menu-\(UUID().uuidString)", isDirectory: true)
		for path in ["tools/gen-language-menu.swift", "upstream.lock", Self.inputPath, Self.headerPath] {
			let target = root.appendingPathComponent(path)
			try fileManager.createDirectory(
				at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
			try fileManager.copyItem(at: Self.repository.appendingPathComponent(path), to: target)
		}

		// Compile once: interpreting the script for every run would dominate the test time.
		let executable = root.appendingPathComponent("gen-language-menu")
		let compile = Process()
		compile.executableURL = URL(fileURLWithPath: "/usr/bin/swiftc")
		compile.arguments = [root.appendingPathComponent("tools/gen-language-menu.swift").path, "-o", executable.path]
		compile.standardOutput = FileHandle.nullDevice
		compile.standardError = FileHandle.nullDevice
		try compile.run()
		compile.waitUntilExit()
		try #require(compile.terminationStatus == 0, "the generator did not compile")
		return Copy(root: root, executable: executable)
	}

	private func run(_ copy: Copy, _ arguments: [String] = []) throws -> (status: Int32, error: String) {
		let process = Process()
		process.executableURL = copy.executable
		process.arguments = arguments
		let errorPipe = Pipe()
		process.standardOutput = FileHandle.nullDevice
		process.standardError = errorPipe
		try process.run()
		let errorData = errorPipe.fileHandleForReading.readDataToEndOfFile()
		process.waitUntilExit()
		return (process.terminationStatus, String(decoding: errorData, as: UTF8.self))
	}

	@Test func theCheckedInHeaderIsCurrentAndCheckRefusesAnEditedOne() throws {
		let copy = try makeCopy()
		defer { try? FileManager.default.removeItem(at: copy.root) }

		#expect(try run(copy, ["--check"]).status == 0)

		var edited = try Data(contentsOf: copy.header)
		edited.append(contentsOf: Array("// hand edit\n".utf8))
		try edited.write(to: copy.header)
		let outcome = try run(copy, ["--check"])
		#expect(outcome.status != 0)
		#expect(outcome.error.contains("is not the generator's output"))
		#expect(try Data(contentsOf: copy.header) == edited)
	}

	@Test func theOutputIsDeterministicAndIsTheCheckedInHeader() throws {
		let copy = try makeCopy()
		defer { try? FileManager.default.removeItem(at: copy.root) }
		try FileManager.default.removeItem(at: copy.header)

		try #require(try run(copy).status == 0)
		let first = try Data(contentsOf: copy.header)
		try #require(try run(copy).status == 0)
		#expect(try Data(contentsOf: copy.header) == first)
		#expect(first == (try Data(contentsOf: Self.repository.appendingPathComponent(Self.headerPath))))

		let text = String(decoding: first, as: UTF8.self)
		#expect(text.contains("{ IDM_LANG_TEXT, L\"None (Normal Text)\" }"))
		#expect(text.contains("{ IDM_LANG_BASH, L\"Shell\" }"))
	}

	@Test func anInputThatDoesNotMatchUpstreamLockIsRefused() throws {
		let copy = try makeCopy()
		defer { try? FileManager.default.removeItem(at: copy.root) }
		let header = try Data(contentsOf: copy.header)

		var tampered = try Data(contentsOf: copy.input)
		tampered.append(0x0A)
		try tampered.write(to: copy.input)

		let outcome = try run(copy)
		#expect(outcome.status != 0)
		#expect(outcome.error.contains("hash mismatch"))
		#expect(try Data(contentsOf: copy.header) == header)
	}
}
