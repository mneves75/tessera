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

	// MARK: - init.sh where a verifier can run it (hardening K8, H7)

	/// Runs `init.sh` with an empty temporary HOME and only the build variables `variables` names, so
	/// a variable of the caller's own run (this suite runs inside `init.sh`) never leaks in.
	private static func runInit(_ arguments: [String], variables: [String: String] = [:]) throws -> (
		status: Int32, output: String, errors: String, home: URL
	) {
		let home = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraInit-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
		var environment = ProcessInfo.processInfo.environment
		for name in ["TESSERA_BUILD_ROOT", "TESSERA_SWIFTPM_NO_SANDBOX", "TESSERA_SIGN_IDENTITY"] {
			environment[name] = nil
		}
		environment["HOME"] = home.path
		environment["ZDOTDIR"] = home.path
		environment.merge(variables) { $1 }
		let process = Process()
		process.executableURL = URL(fileURLWithPath: "/bin/zsh")
		process.arguments = [repository.appendingPathComponent("init.sh").path] + arguments
		process.environment = environment
		let output = Pipe()
		let errors = Pipe()
		process.standardOutput = output
		process.standardError = errors
		try process.run()
		let outputData = output.fileHandleForReading.readDataToEndOfFile()
		let errorData = errors.fileHandleForReading.readDataToEndOfFile()
		process.waitUntilExit()
		return (
			process.terminationStatus, String(decoding: outputData, as: UTF8.self),
			String(decoding: errorData, as: UTF8.self), home
		)
	}

	/// Every word of `text` that is an absolute path.
	private static func absolutePaths(in text: String) -> [String] {
		text.split(whereSeparator: { $0 == " " || $0 == "\n" || $0 == "=" })
			.map(String.init)
			.filter { $0.hasPrefix("/") }
	}

	private static var trackedResults: Data? {
		try? Data(contentsOf: repository.appendingPathComponent("tests.json"))
	}

	/// Under `TESSERA_BUILD_ROOT` the plan names no path outside the root (every SwiftPM path, the
	/// temporary files and the results are under it), builds nothing, and leaves `tests.json` alone.
	@Test func aPlanUnderABuildRootNamesOnlyThatRootAndRunsNothing() throws {
		let root = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraRoot-\(UUID().uuidString)", isDirectory: true)
		defer { try? FileManager.default.removeItem(at: root) }
		let results = Self.trackedResults
		let run = try Self.runInit(["--print-plan"], variables: ["TESSERA_BUILD_ROOT": root.path])
		defer { try? FileManager.default.removeItem(at: run.home) }

		#expect(run.status == 0, "\(run.errors)")
		#expect(run.output.contains("swift build --scratch-path \(root.path)/build"))
		#expect(run.output.contains("swift test --scratch-path \(root.path)/test-build"))
		#expect(run.output.contains("\(root.path)/tests.json"))
		#expect(!run.output.contains("--disable-sandbox"))
		let paths = Self.absolutePaths(in: run.output)
		#expect(!paths.isEmpty)
		#expect(paths.allSatisfy { $0.hasPrefix(root.path + "/") }, "\(paths)")
		#expect(!FileManager.default.fileExists(atPath: root.path), "the plan created the build root")
		#expect(try Self.isEmpty(run.home), "the plan wrote into HOME")
		#expect(Self.trackedResults == results, "the plan rewrote tests.json")
	}

	/// Without a root the plan keeps today's paths; `--json` names the results file, which the plan
	/// does not write; SwiftPM's own sandbox is disabled only on request.
	@Test func aPlanWithoutARootKeepsTheDefaultPathsAndTakesTheJSONPathAndTheSandboxSwitch() throws {
		let elsewhere = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraResults-\(UUID().uuidString).json")
		let results = Self.trackedResults
		let run = try Self.runInit(
			["--print-plan", "--json", elsewhere.path], variables: ["TESSERA_SWIFTPM_NO_SANDBOX": "1"])
		defer { try? FileManager.default.removeItem(at: run.home) }

		let scratch = run.home.appendingPathComponent("Library/Developer/Tessera").path
		#expect(run.status == 0, "\(run.errors)")
		#expect(run.output.contains("swift build --scratch-path \(scratch)/build"))
		#expect(run.output.contains("--disable-sandbox"))
		#expect(run.output.contains(elsewhere.path))
		#expect(!FileManager.default.fileExists(atPath: elsewhere.path), "the plan wrote the results")
		#expect(try Self.isEmpty(run.home), "the plan wrote into HOME")
		#expect(Self.trackedResults == results, "the plan rewrote tests.json")
	}

	/// `--app` installs into ~/Applications, outside any build root: with a root set it is refused
	/// before anything runs. (`--print-plan` rides along so the unfixed script could never build.)
	@Test func anInstallIsRefusedUnderABuildRoot() throws {
		let root = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraRoot-\(UUID().uuidString)", isDirectory: true)
		defer { try? FileManager.default.removeItem(at: root) }
		let run = try Self.runInit(["--app", "--print-plan"], variables: ["TESSERA_BUILD_ROOT": root.path])
		defer { try? FileManager.default.removeItem(at: run.home) }

		#expect(run.status == 2)
		#expect(run.errors.contains("--app is refused while TESSERA_BUILD_ROOT is set"))
		#expect(run.output.isEmpty)
		#expect(!FileManager.default.fileExists(atPath: root.path))
		#expect(try Self.isEmpty(run.home))
	}
}
