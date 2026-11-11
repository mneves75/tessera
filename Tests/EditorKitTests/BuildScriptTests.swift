import Foundation
import Testing

/// `build.sh`'s signing arguments (hardening K4, ADR 0010): ad hoc without an identity, and the
/// hardened runtime with a secure timestamp when `TESSERA_SIGN_IDENTITY` names one. The dry run
/// prints them and builds nothing.
struct BuildScriptTests {
	private static var repository: URL {
		URL(fileURLWithPath: #filePath)
			.deletingLastPathComponent()  // EditorKitTests
			.deletingLastPathComponent()  // Tests
			.deletingLastPathComponent()  // repository root
	}

	/// Runs `build.sh --print-sign-args` with an empty temporary HOME, so anything the script built or
	/// installed would land there, and with `identity` as the only signing variable.
	private static func printSignArgs(identity: String?) throws -> (status: Int32, lines: [String], home: URL) {
		let home = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraBuildScript-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
		var environment = ProcessInfo.processInfo.environment
		environment["TESSERA_SIGN_IDENTITY"] = nil
		environment["HOME"] = home.path
		environment["ZDOTDIR"] = home.path
		if let identity {
			environment["TESSERA_SIGN_IDENTITY"] = identity
		}
		let process = Process()
		process.executableURL = URL(fileURLWithPath: "/bin/zsh")
		process.arguments = [repository.appendingPathComponent("build.sh").path, "--print-sign-args"]
		process.environment = environment
		let output = Pipe()
		process.standardOutput = output
		try process.run()
		let data = output.fileHandleForReading.readDataToEndOfFile()
		process.waitUntilExit()
		let lines = String(decoding: data, as: UTF8.self).split(separator: "\n").map(String.init)
		return (process.terminationStatus, lines, home)
	}

	private static func isEmpty(_ directory: URL) throws -> Bool {
		try FileManager.default.contentsOfDirectory(atPath: directory.path).isEmpty
	}

	@Test func withoutAnIdentityTheSignatureIsAdHoc() throws {
		let run = try Self.printSignArgs(identity: nil)
		defer { try? FileManager.default.removeItem(at: run.home) }
		#expect(run.status == 0)
		#expect(run.lines == ["--force", "--sign", "-"])
		#expect(try Self.isEmpty(run.home), "the dry run wrote into HOME")
	}

	@Test func aDeveloperIDSignatureHasTheHardenedRuntimeAndATimestamp() throws {
		let identity = "Developer ID Application: Dummy Name (TEAMID1234)"
		let run = try Self.printSignArgs(identity: identity)
		defer { try? FileManager.default.removeItem(at: run.home) }
		#expect(run.status == 0)
		#expect(run.lines == ["--force", "--sign", identity, "--options", "runtime", "--timestamp"])
		#expect(try Self.isEmpty(run.home), "the dry run wrote into HOME")
	}
}
