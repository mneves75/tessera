import Foundation
import NppCore
import Testing
import XCTest

@testable import EditorKit

/// `session.xml` and the layer that stores it: the format Notepad++ v8.9.9's own reader and writer
/// produce (SES-READ-1, ADR 0007), the `NPCSession` bridge, FILETIME (SES-05), and `SessionStore`'s
/// read, write, backup and quarantine recovery (SES-WRITE-1).
///
/// The fixture below is written by hand from `NppParameters::writeSession`'s attribute order
/// (Parameters.cpp:4868-4911) and its four-space indentation (NppXml.h:47-48), with one unknown
/// attribute on `<Session>` and `<File>` and one unknown element under a `<File>`.
@MainActor
struct SessionTests {
	/// FILETIME 2024-03-01T12:34:56Z: (unix + 11644473600) * 10^7.
	private static let fileTimeTicks: UInt64 = 133_537_700_960_000_000
	private static let fileTimeLow: UInt32 = 0xDDD7_D800
	private static let fileTimeHigh: UInt32 = 0x01DA_6BD4

	/// What Notepad++ writes for the session the test builds, hand-written from writeSession.
	///
	/// The input file the test reads is *not* canonical (two-space indent, `filename` before the
	/// other attributes, unknown attributes first), so the comparison proves the writer's order and
	/// indentation rather than echoing the input.
	private static let canonical = """
		<?xml version="1.0" encoding="UTF-8"?>
		<NotepadPlus>
		    <Session activeView="0" futureSessionAttribute="kept">
		        <mainView activeIndex="1">
		            <File firstVisibleLine="0" xOffset="24" scrollWidth="1" startPos="10" endPos="12" selMode="0" offset="0" wrapCount="0" lang="C++" encoding="-1" userReadOnly="no" filename="C:\\src\\a.cpp" backupFilePath="" originalFileLastModifTimestamp="3721910272" originalFileLastModifTimestampHigh="31091668" tabColourId="-1" RTL="no" tabPinned="no" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no" futureFileAttribute="kept">
		                <Mark line="12" />
		                <Fold line="3" />
		                <Extra>
		                    <Deep a="b" />
		                </Extra>
		            </File>
		            <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0" offset="0" wrapCount="0" lang="Normal Text" encoding="-1" userReadOnly="no" filename="new 4" backupFilePath="" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no" untitleTabRenamed="yes" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no">
		                <Mark line="2" />
		            </File>
		        </mainView>
		        <subView activeIndex="0">
		            <File firstVisibleLine="4" xOffset="0" scrollWidth="1" startPos="40" endPos="41" selMode="0" offset="0" wrapCount="0" lang="C++" encoding="-1" userReadOnly="yes" filename="C:\\src\\a.cpp" backupFilePath="" originalFileLastModifTimestamp="3721910272" originalFileLastModifTimestampHigh="31091668" tabColourId="2" RTL="yes" tabPinned="yes" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no" />
		        </subView>
		        <FileBrowser latestSelectedItem="C:\\src">
		            <root foldername="C:\\src">
		                <expanded path="C:\\src\\lib" />
		            </root>
		        </FileBrowser>
		    </Session>
		</NotepadPlus>

		"""

	/// The same session, written the way another program might have left it: unknown attributes
	/// first, `filename` out of order, two-space indentation, single-quoted declaration.
	private static let nonCanonical = """
		<?xml version='1.0' encoding='UTF-8'?>
		<NotepadPlus>
		  <Session futureSessionAttribute="kept" activeView="0">
		    <mainView activeIndex="1">
		      <File filename="C:\\src\\a.cpp" futureFileAttribute="kept" firstVisibleLine="0" xOffset="24" scrollWidth="1" startPos="10" endPos="12" selMode="0" offset="0" wrapCount="0" lang="C++" encoding="-1" userReadOnly="no" backupFilePath="" originalFileLastModifTimestamp="3721910272" originalFileLastModifTimestampHigh="31091668" tabColourId="-1" RTL="no" tabPinned="no" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no">
		        <Mark line="12" />
		        <Extra><Deep a="b" /></Extra>
		        <Fold line="3" />
		      </File>
		      <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0" offset="0" wrapCount="0" lang="Normal Text" encoding="-1" userReadOnly="no" filename="new 4" backupFilePath="" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no" untitleTabRenamed="yes" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no">
		        <Mark line="2" />
		      </File>
		    </mainView>
		    <subView activeIndex="0">
		      <File firstVisibleLine="4" xOffset="0" scrollWidth="1" startPos="40" endPos="41" selMode="0" offset="0" wrapCount="0" lang="C++" encoding="-1" userReadOnly="yes" filename="C:\\src\\a.cpp" backupFilePath="" originalFileLastModifTimestamp="3721910272" originalFileLastModifTimestampHigh="31091668" tabColourId="2" RTL="yes" tabPinned="yes" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no" />
		    </subView>
		    <FileBrowser latestSelectedItem="C:\\src">
		      <root foldername="C:\\src"><expanded path="C:\\src\\lib" /></root>
		    </FileBrowser>
		  </Session>
		</NotepadPlus>

		"""

	private func temporaryDirectory() throws -> URL {
		let directory = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraSession-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		return directory
	}

	private func read(_ url: URL, backupDirectory: URL) throws -> NPCSessionData {
		try NPCSession.readSession(
			atPath: url.path, backupDirectory: backupDirectory.path, allowsNetworkPaths: nil)
	}

	private static func file(_ name: String) -> NPCSessionFile {
		let file = NPCSessionFile()
		file.fileName = name
		return file
	}

	private func contents(_ url: URL) -> Data? {
		try? Data(contentsOf: url)
	}

	// MARK: - Round trip

	@Test func aSessionReadsAndWritesBackInNotepadsOrderAndIndentation() throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let backupDirectory = directory.appendingPathComponent("backup", isDirectory: true)
		try FileManager.default.createDirectory(at: backupDirectory, withIntermediateDirectories: true)

		let input = directory.appendingPathComponent("session.xml")
		try Data(Self.nonCanonical.utf8).write(to: input)

		let session = try read(input, backupDirectory: backupDirectory)

		// The reader's own fields, before the writer ever runs.
		#expect(session.activeView == 0)
		#expect(session.activeMainIndex == 1)
		#expect(session.activeSubIndex == 0)
		#expect(session.mainViewFiles.count == 2)
		#expect(session.subViewFiles.count == 1)
		let first = try #require(session.mainViewFiles.first)
		#expect(first.fileName == #"C:\src\a.cpp"#)
		#expect(first.languageName == "C++")
		#expect(first.encoding == -1)
		#expect(first.position.startPos == 10)
		#expect(first.position.endPos == 12)
		#expect(first.position.xOffset == 24)
		#expect(first.position.scrollWidth == 1)
		#expect(first.mapPosition.kByteInDoc == 512)
		#expect(first.mapPosition.firstVisibleDisplayLine == -1)
		#expect(first.marks.map(\.intValue) == [12])
		#expect(first.foldStates.map(\.intValue) == [3])
		#expect(first.originalFileLastModifTimestampLow == Self.fileTimeLow)
		#expect(first.originalFileLastModifTimestampHigh == Self.fileTimeHigh)
		let untitled = try #require(session.mainViewFiles.last)
		#expect(untitled.fileName == "new 4")
		#expect(untitled.isUntitledTabRenamed)
		let clone = try #require(session.subViewFiles.first)
		#expect(clone.isUserReadOnly)
		#expect(clone.individualTabColour == 2)
		#expect(clone.isRTL)
		#expect(clone.isPinned)
		#expect(clone.backupFilePath.isEmpty)
		#expect(session.fileBrowserRoots.count == 1)
		#expect(session.fileBrowserSelectedItem == #"C:\src"#)
		#expect(session.fileBrowserRoots.first?.expandedPaths == [#"C:\src\lib"#])

		// The File Browser block is the caller's decision (`_includeFileBrowser`, NppIO.cpp:2937);
		// the app's capture carries it over, and so does this round trip.
		session.includeFileBrowser = true

		// Writing the session back over the file it came from — what the app always does — produces
		// Notepad++'s attribute order and four-space indentation, with the unknown attribute and
		// element still there.
		try NPCSession.write(session, toPath: input.path)
		let written = try #require(String(data: try Data(contentsOf: input), encoding: .utf8))
		#expect(written == Self.canonical)
	}

	@Test func aSecondReadAndWriteIsByteIdentical() throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let backupDirectory = directory.appendingPathComponent("backup", isDirectory: true)
		try FileManager.default.createDirectory(at: backupDirectory, withIntermediateDirectories: true)
		let input = directory.appendingPathComponent("session.xml")
		try Data(Self.nonCanonical.utf8).write(to: input)

		let firstRead = try read(input, backupDirectory: backupDirectory)
		firstRead.includeFileBrowser = true
		try NPCSession.write(firstRead, toPath: input.path)
		let once = try Data(contentsOf: input)
		let secondRead = try read(input, backupDirectory: backupDirectory)
		secondRead.includeFileBrowser = true
		try NPCSession.write(secondRead, toPath: input.path)
		let twice = try Data(contentsOf: input)

		#expect(once == twice)
		#expect(String(decoding: once, as: UTF8.self) == Self.canonical)
	}

	@Test func anEmptySessionWritesNotepadsSkeleton() throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let output = directory.appendingPathComponent("empty.xml")
		try NPCSession.write(NPCSessionData(), toPath: output.path)
		let written = try #require(String(data: try Data(contentsOf: output), encoding: .utf8))
		#expect(
			written == """
				<?xml version="1.0" encoding="UTF-8"?>
				<NotepadPlus>
				    <Session activeView="0">
				        <mainView activeIndex="0" />
				        <subView activeIndex="0" />
				    </Session>
				</NotepadPlus>

				""")
	}

	// MARK: - Malformed input

	@Test func aFileThatIsNotASessionIsRefused() throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let backupDirectory = directory.appendingPathComponent("backup", isDirectory: true)
		let cases = [
			"",
			"not xml at all",
			"<?xml version=\"1.0\"?><Something />",
			"<?xml version=\"1.0\"?><NotepadPlus><Nothing /></NotepadPlus>",
			"<?xml version=\"1.0\"?><NotepadPlus><Session></NotepadPlus>",
		]
		for (index, text) in cases.enumerated() {
			let url = directory.appendingPathComponent("bad-\(index).xml")
			try Data(text.utf8).write(to: url)
			#expect(throws: (any Error).self) {
				_ = try read(url, backupDirectory: backupDirectory)
			}
		}
		// A file that is not there is its own failure, not a malformed one.
		#expect(throws: (any Error).self) {
			_ = try read(
				directory.appendingPathComponent("absent.xml"), backupDirectory: backupDirectory)
		}
	}

	// MARK: - Payload paths (Parameters.cpp:3577-3621)

	/// A session written on Windows names its payloads inside that machine's backup folder. Upstream
	/// refuses to follow a path outside `<settings>/backup/` and reduces it to its file name inside
	/// this one, so a session cannot point the backup reader anywhere else.
	@Test func aPayloadPathFromAnotherMachineIsConfinedToThisBackupFolder() throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let backupDirectory = directory.appendingPathComponent("backup", isDirectory: true)
		try FileManager.default.createDirectory(at: backupDirectory, withIntermediateDirectories: true)
		let localPayload = backupDirectory.appendingPathComponent("local.txt@2024-03-01_123456")

		let session = NPCSessionData()
		let foreign = NPCSessionFile()
		foreign.fileName = #"C:\src\a.txt"#
		foreign.backupFilePath = #"C:\Users\someone\AppData\Roaming\Notepad++\backup\a.txt@2024-03-01_123456"#
		let inside = NPCSessionFile()
		inside.fileName = #"C:\src\local.txt"#
		inside.backupFilePath = localPayload.path
		session.mainViewFiles = [foreign, inside]

		let url = directory.appendingPathComponent("session.xml")
		try NPCSession.write(session, toPath: url.path)
		let read = try read(url, backupDirectory: backupDirectory)

		let confined = try #require(read.mainViewFiles.first)
		#expect(confined.backupFilePath == backupDirectory.appendingPathComponent("a.txt@2024-03-01_123456").path)
		// A payload that already lives here is left exactly where it is.
		let unchanged = try #require(read.mainViewFiles.last)
		#expect(unchanged.backupFilePath == localPayload.path)
	}

	// MARK: - FILETIME (SES-05)

	@Test func fileTimeConvertsAtTheBoundaries() throws {
		let cases: [(Date, UInt64, UInt32, UInt32)] = [
			(Date(timeIntervalSince1970: -11_644_473_600), 0, 0, 0),
			(Date(timeIntervalSince1970: 0), 116_444_736_000_000_000, 0xD53E_8000, 0x019D_B1DE),
			(Date(timeIntervalSince1970: 2_147_483_648), 137_919_572_480_000_000, 0xD53E_8000,
			 0x01E9_FD1E),
			(Date(timeIntervalSince1970: 4_102_444_800), 157_469_184_000_000_000, 0x7764_0000,
			 0x022F_7163),
		]
		for (date, ticks, low, high) in cases {
			#expect(try NPCSession.fileTime(from: date) == ticks)
			#expect(try NPCSession.fileTimeLow(from: date) == low)
			#expect(try NPCSession.fileTimeHigh(from: date) == high)
			let back = try NPCSession.date(fromFileTimeLow: low, high: high)
			#expect(abs(back.timeIntervalSince(date)) < 0.000_000_1)
		}
	}

	@Test func aStoredFileTimeSurvivesWithoutPassingThroughADouble() throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let backupDirectory = directory.appendingPathComponent("backup", isDirectory: true)

		let session = NPCSessionData()
		let file = NPCSessionFile()
		file.fileName = "/tmp/a.txt"
		// A 100 ns input that no Double can hold exactly.
		file.originalFileLastModifTimestampLow = 1
		file.originalFileLastModifTimestampHigh = 0
		session.mainViewFiles = [file]

		let url = directory.appendingPathComponent("ticks.xml")
		try NPCSession.write(session, toPath: url.path)
		let again = try read(url, backupDirectory: backupDirectory)
		let stored = try #require(again.mainViewFiles.first)
		#expect(stored.originalFileLastModifTimestampLow == 1)
		#expect(stored.originalFileLastModifTimestampHigh == 0)
	}

	// MARK: - FILETIME is bounded and checked

	@Test func fileTimeRejectsValuesOutsideItsRange() throws {
		// A date before 1601-01-01 has no FILETIME.
		#expect(throws: (any Error).self) {
			_ = try NPCSession.fileTime(from: Date(timeIntervalSince1970: -11_644_473_601))
		}
		// A date whose seconds overflow the 100 ns count.
		#expect(throws: (any Error).self) {
			_ = try NPCSession.fileTime(from: Date(timeIntervalSince1970: 1e17))
		}
		#expect(throws: (any Error).self) {
			_ = try NPCSession.fileTime(from: Date(timeIntervalSince1970: .nan))
		}
		#expect(throws: (any Error).self) {
			_ = try NPCSession.fileTime(from: Date(timeIntervalSince1970: .infinity))
		}
		// The exact boundary is fine.
		#expect(try NPCSession.fileTime(from: Date(timeIntervalSince1970: -11_644_473_600)) == 0)
	}

	@Test func aHighBitFileTimeCannotBecomeADateButItsHalvesSurvive() throws {
		// FILETIME's high bit is not a Date: the conversion is refused instead of wrapping negative.
		#expect(throws: (any Error).self) {
			_ = try NPCSession.date(fromFileTimeLow: 1, high: 0x8000_0000)
		}
		#expect(throws: (any Error).self) {
			_ = try NPCSession.date(fromFileTimeLow: 0xFFFF_FFFF, high: 0xFFFF_FFFF)
		}
		// The value itself still round-trips through a session, halves untouched.
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let session = NPCSessionData()
		let file = NPCSessionFile()
		file.fileName = "/tmp/a.txt"
		file.originalFileLastModifTimestampLow = 0xFFFF_FFFF
		file.originalFileLastModifTimestampHigh = 0xFFFF_FFFF
		session.mainViewFiles = [file]
		try NPCSession.write(session, toPath: directory.sessionFile.path)
		let read = try NPCSession.readSession(
			atPath: directory.sessionFile.path, backupDirectory: directory.backupDirectory.path,
			allowsNetworkPaths: nil)
		#expect(read.mainViewFiles.first?.originalFileLastModifTimestampLow == 0xFFFF_FFFF)
		#expect(read.mainViewFiles.first?.originalFileLastModifTimestampHigh == 0xFFFF_FFFF)
	}

	// MARK: - The bridge on several threads

	/// The session reader and writer run beside the encoding layer, on several threads, with the same
	/// answer every time. The reader used the encoding layer's one shared converter; it must not.
	@Test func concurrentSessionReadsAndEncodingLoadsAgree() async throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()

		let session = NPCSessionData()
		let first = NPCSessionFile()
		// A path with a supplementary character and a non-ASCII language name.
		first.fileName = "/tmp/日本語/𝒜 report.txt"
		first.languageName = "C++"
		let second = NPCSessionFile()
		second.fileName = "/tmp/Проверка/a.txt"
		session.mainViewFiles = [first, second]
		let url = directory.sessionFile
		try NPCSession.write(session, toPath: url.path)

		let japanese = String(repeating: "日本語のテキストです。", count: 40)
		let bytes = Data(japanese.data(using: .shiftJIS)!)
		let expectedText = Data(japanese.utf8)
		let options = NPCLoadOptions()
		options.detectsEncoding = false
		options.forcedCodePage = 932
		let expectedDocument = try NPCEncoding.loadBytes(bytes, options: options).documentBytes

		let failures = ConcurrencyFailures()
		DispatchQueue.concurrentPerform(iterations: 8) { worker in
			for _ in 0..<25 {
				do {
					let read = try NPCSession.readSession(
						atPath: url.path, backupDirectory: directory.backupDirectory.path,
						allowsNetworkPaths: nil)
					if read.mainViewFiles.count != 2
						|| read.mainViewFiles[0].fileName != "/tmp/日本語/𝒜 report.txt"
						|| read.mainViewFiles[0].languageName != "C++"
						|| read.mainViewFiles[1].fileName != "/tmp/Проверка/a.txt"
					{
						failures.add(
							"worker \(worker): session read returned another answer: "
								+ "\(read.mainViewFiles.count) entries, first "
								+ "\(read.mainViewFiles.first?.fileName ?? "nil")")
					}
				} catch {
					failures.add("worker \(worker): session read failed: \(error)")
				}
				do {
					let loaded = try NPCEncoding.loadBytes(bytes, options: options)
					if loaded.documentBytes != expectedDocument || loaded.documentBytes != expectedText {
						failures.add("worker \(worker): encoding load returned another answer")
					}
					let written = try NPCEncoding.fileBytes(
						forDocument: expectedDocument, uniMode: .utf16LE, codePage: -1)
					if written.isEmpty {
						failures.add("worker \(worker): encoding write returned nothing")
					}
				} catch {
					failures.add("worker \(worker): encoding failed: \(error)")
				}
			}
		}
		#expect(failures.isEmpty, "\(failures.count) wrong answers; first: \(failures.first)")
	}

	// MARK: - SessionStore read, write, backup and quarantine recovery (SES-WRITE-1)

	@Test func writingASessionKeepsThePreviousFileAsTheCorruptionBackup() throws {
		let fixture = try SessionFixture()
		let store = SessionStore(directory: fixture.directory)
		let first = NPCSessionData()
		first.mainViewFiles = [Self.file("/tmp/a.txt")]
		try store.write(first)
		let firstBytes = try #require(contents(fixture.directory.sessionFile))

		let second = NPCSessionData()
		second.mainViewFiles = [Self.file("/tmp/b.txt")]
		try store.write(second)

		#expect(contents(fixture.directory.sessionBackupFile) == firstBytes)
		let written = try store.read()
		#expect(try #require(written).mainViewFiles.first?.fileName == "/tmp/b.txt")
	}

	@Test func aFailedWriteLeavesFail2LoadAndRestoresTheBackup() throws {
		let fixture = try SessionFixture()
		let store = SessionStore(directory: fixture.directory)
		let first = NPCSessionData()
		first.mainViewFiles = [Self.file("/tmp/a.txt")]
		try store.write(first)
		try store.write(first)  // so a backup exists
		let good = try #require(contents(fixture.directory.sessionFile))
		#expect(contents(fixture.directory.sessionBackupFile) == good)

		// The write itself fails: SES-WRITE-1 step 4 moves the failed file aside and restores the
		// backup (Parameters.cpp:4986-4995).
		var operations = SessionFileOperations.system
		operations.write = { _, _ in throw SessionStoreError.writeFailed("injected") }
		store.operations = operations
		#expect(throws: (any Error).self) { try store.write(first) }

		#expect(FileManager.default.fileExists(atPath: fixture.directory.sessionFailedFile.path))
		#expect(contents(fixture.directory.sessionFile) == good)
		let restored = try store.read()
		#expect(try #require(restored).mainViewFiles.first?.fileName == "/tmp/a.txt")
	}

	@Test func aSessionCorruptOnDiskLoadsFromItsBackup() throws {
		let fixture = try SessionFixture()
		let store = SessionStore(directory: fixture.directory)
		let session = NPCSessionData()
		session.mainViewFiles = [Self.file("/tmp/a.txt")]
		try store.write(session)
		try store.write(session)  // a valid backup of the same content
		try Data("<NotepadPlus><Session>".utf8).write(to: fixture.directory.sessionFile)

		let read = try store.read()
		let recovered = try #require(read)
		#expect(recovered.mainViewFiles.first?.fileName == "/tmp/a.txt")
	}

	@Test func aCorruptPrimaryIsNeverCopiedOverTheGoodBackup() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		let good = NPCSessionData()
		let file = NPCSessionFile()
		file.fileName = "/tmp/good.txt"
		good.mainViewFiles = [file]
		try store.write(good)
		try store.write(good)  // the backup now holds `good`
		let goodBytes = try Data(contentsOf: directory.sessionBackupFile)

		// The primary is corrupt on disk (a crash in another program).
		try SessionXML.write("<NotepadPlus><Session>", to: directory.sessionFile)
		let recovered = try store.read()
		#expect(try #require(recovered).mainViewFiles.first?.fileName == "/tmp/good.txt")

		// A write that fails must restore the good backup, never the corrupt primary.
		var operations = SessionFileOperations.system
		operations.write = { _, _ in throw SessionStoreError.writeFailed("injected") }
		store.operations = operations
		#expect(throws: (any Error).self) { try store.write(good) }
		#expect(try Data(contentsOf: directory.sessionFile) == goodBytes)
		#expect(try Data(contentsOf: directory.sessionBackupFile) == goodBytes)

		// And a write that succeeds must not have replaced the good backup with the corrupt bytes.
		store.operations = .system
		try store.write(good)
		let readBack = try store.read()
		#expect(try #require(readBack).mainViewFiles.first?.fileName == "/tmp/good.txt")
	}

	@Test func aRewriteAfterRecoveringFromTheBackupKeepsItsUnknownXML() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		// The backup carries content this build does not know; the primary is unreadable.
		let backup = SessionXML.session([
			SessionXML.file("/tmp/a.txt", extra: #" futureAttribute="kept""#, children: "<Extra />")
		])
		try SessionXML.write(backup, to: directory.sessionBackupFile)
		try SessionXML.write("not xml at all", to: directory.sessionFile)

		let session = try #require(try store.read())
		#expect(session.mainViewFiles.first?.fileName == "/tmp/a.txt")
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(written.contains(#"futureAttribute="kept""#))
		#expect(written.contains("<Extra />"))
	}

	@Test func aRecoveryInterruptedAfterQuarantineStillRecoversTheGoodBackup() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		// A readable session with content this build does not know, copied into the backup.
		try SessionXML.write(
			SessionXML.session([
				SessionXML.file("/tmp/a.txt", children: "<Extra keep=\"1\" />")
			]),
			to: directory.sessionFile)
		let session = try #require(try store.read())
		try store.write(session)
		#expect(FileManager.default.fileExists(atPath: directory.sessionBackupFile.path))

		// The primary is corrupt, and the recovery is interrupted after the quarantine: the copy of
		// the backup back to the primary fails.
		try SessionXML.write("<NotepadPlus><Session>", to: directory.sessionFile)
		var operations = SessionFileOperations.system
		let realCopy = operations.copy
		operations.copy = { source, target in
			if target == directory.sessionFile {
				throw SessionStoreError.restoreFailed("injected")
			}
			try realCopy(source, target)
		}
		store.operations = operations
		#expect(throws: (any Error).self) { try store.write(session) }
		#expect(!FileManager.default.fileExists(atPath: directory.sessionFile.path))
		#expect(FileManager.default.fileExists(atPath: directory.sessionBackupFile.path))

		// A fresh reader still finds the good backup, and the next successful write preserves its
		// unknown content.
		let fresh = SessionStore(directory: directory)
		let recovered = try #require(try fresh.read())
		#expect(recovered.mainViewFiles.first?.fileName == "/tmp/a.txt")
		try fresh.write(recovered)
		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(written.contains(#"keep="1""#))
	}

	@Test func anUnreadableBackupIsNotTreatedAsGood() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		// Neither file is a session: the read fails instead of pretending to recover.
		try SessionXML.write("not xml", to: directory.sessionFile)
		try SessionXML.write("still not xml", to: directory.sessionBackupFile)
		#expect(throws: (any Error).self) { _ = try store.read() }
		// And the bytes that were there are still there.
		#expect(try String(contentsOf: directory.sessionBackupFile, encoding: .utf8) == "still not xml")
	}

	// MARK: - Unknown content follows its file, not its position

	@Test func unknownContentFollowsItsFileNotItsPosition() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		// A has an unknown attribute, B has another.
		let original = SessionXML.session([
			SessionXML.file("/tmp/A.txt", extra: #" keepForA="1""#),
			SessionXML.file("/tmp/B.txt", extra: #" keepForB="1""#),
		])
		try SessionXML.write(original, to: directory.sessionFile)
		let session = try #require(try store.read())

		// A is replaced by C, and B stays in the same place.
		let c = NPCSessionFile()
		c.fileName = "/tmp/C.txt"
		let b = try #require(session.mainViewFiles.last)
		session.mainViewFiles = [c, b]
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(!written.contains(#"keepForA="1""#))
		#expect(written.contains(#"keepForB="1""#))
	}

	@Test func unknownContentFollowsAFileMovedToTheOtherView() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		let original = SessionXML.session([
			SessionXML.file("/tmp/A.txt", extra: #" keepForA="1""#),
			SessionXML.file("/tmp/B.txt", extra: #" keepForB="1""#),
		])
		try SessionXML.write(original, to: directory.sessionFile)
		let session = try #require(try store.read())

		// A moves from the main view to the sub view.
		let a = try #require(session.mainViewFiles.first)
		session.mainViewFiles = [try #require(session.mainViewFiles.last)]
		session.subViewFiles = [a]
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(written.contains(#"keepForA="1""#))
	}

	@Test func unknownChildrenOfMarkAndFoldSurvive() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		let original = SessionXML.session([
			SessionXML.file(
				"/tmp/a.txt",
				children: """
					<Mark line="3" markerNote="kept"><MarkerMeta kind="x" /></Mark>
					<Fold line="4" foldNote="kept" />
					""")
		])
		try SessionXML.write(original, to: directory.sessionFile)
		let session = try #require(try store.read())
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(written.contains(#"markerNote="kept""#))
		#expect(written.contains("<MarkerMeta kind=\"x\" />"))
		#expect(written.contains(#"foldNote="kept""#))
	}

	@Test func unknownMarkAndFoldContentFollowsItsLineNotItsPosition() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		// Line 10 and line 20 each carry their own unknown attribute, and line 10 carries an unknown
		// child element that happens to be named `line` too.
		let children = """
			<Mark line="10" note="A"><line future="A" /></Mark>
			<Mark line="20" note="B" />
			<Fold line="10" foldNote="C" />
			<Fold line="20" foldNote="D" />
			"""
		try SessionXML.write(
			SessionXML.session([SessionXML.file("/tmp/a.txt", children: children)]),
			to: directory.sessionFile)
		let session = try #require(try store.read())

		// Line 10 is removed; line 20 stays.
		let entry = try #require(session.mainViewFiles.first)
		entry.marks = [NSNumber(value: 20)]
		entry.foldStates = [NSNumber(value: 20)]
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		#expect(written.contains(#"note="B""#))
		#expect(written.contains(#"foldNote="D""#))
		#expect(!written.contains(#"note="A""#))
		#expect(!written.contains(#"foldNote="C""#))
		#expect(!written.contains(#"future="A""#))
	}

	@Test func unknownMarkAndFoldContentSurvivesReordering() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()
		let store = SessionStore(directory: directory)

		let children = """
			<Mark line="10" note="A"><line future="A" /></Mark>
			<Mark line="20" note="B" />
			<Fold line="10" foldNote="C" />
			<Fold line="20" foldNote="D" />
			"""
		try SessionXML.write(
			SessionXML.session([SessionXML.file("/tmp/a.txt", children: children)]),
			to: directory.sessionFile)
		let session = try #require(try store.read())

		// The two lines swap places: each must keep its own unknown content.
		let entry = try #require(session.mainViewFiles.first)
		entry.marks = [NSNumber(value: 20), NSNumber(value: 10)]
		entry.foldStates = [NSNumber(value: 20), NSNumber(value: 10)]
		try store.write(session)

		let written = try String(contentsOf: directory.sessionFile, encoding: .utf8)
		let marks = Self.blocks(of: written, element: "Mark")
		#expect(marks.count == 2)
		#expect(marks[0].contains(#"line="20""#) && marks[0].contains(#"note="B""#))
		#expect(marks[1].contains(#"line="10""#) && marks[1].contains(#"note="A""#))
		#expect(marks[1].contains(#"future="A""#))
		let folds = Self.blocks(of: written, element: "Fold")
		#expect(folds.count == 2)
		#expect(folds[0].contains(#"foldNote="D""#))
		#expect(folds[1].contains(#"foldNote="C""#))
	}

	/// Each written `<element …>` block: one line when it is self-closing, through its closing tag
	/// when it carries children.
	private static func blocks(of xml: String, element: String) -> [String] {
		var blocks: [String] = []
		var search = xml.startIndex
		while let start = xml.range(of: "<\(element) ", range: search..<xml.endIndex) {
			let lineEnd = xml.range(of: "\n", range: start.lowerBound..<xml.endIndex)
			let endOfLine = lineEnd?.lowerBound ?? xml.endIndex
			if xml[start.lowerBound..<endOfLine].contains("/>") {
				blocks.append(String(xml[start.lowerBound..<endOfLine]))
				search = endOfLine
				continue
			}
			guard let close = xml.range(of: "</\(element)>", range: start.lowerBound..<xml.endIndex)
			else { break }
			blocks.append(String(xml[start.lowerBound..<close.upperBound]))
			search = close.upperBound
		}
		return blocks
	}

	// MARK: - No temporary file is followed

	@Test func aSessionWriteNeverTruncatesThroughATemporarySymlink() throws {
		let root = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root.appendingPathComponent("settings"))
		try directory.createIfNeeded()
		let sentinel = root.appendingPathComponent("sentinel.txt")
		let sentinelBytes = Data("do not touch\n".utf8)
		try sentinelBytes.write(to: sentinel)
		// The predictable name the first implementation used.
		try FileManager.default.createSymbolicLink(
			at: directory.sessionFile.appendingPathExtension("tmp"), withDestinationURL: sentinel)

		let store = SessionStore(directory: directory)
		let session = NPCSessionData()
		let file = NPCSessionFile()
		file.fileName = "/tmp/a.txt"
		session.mainViewFiles = [file]
		try store.write(session)

		#expect(try Data(contentsOf: sentinel) == sentinelBytes)
		// No temporary file of ours is left behind. The planted link is not ours and stays.
		let planted = directory.sessionFile.appendingPathExtension("tmp").lastPathComponent
		let leftovers = try FileManager.default.contentsOfDirectory(
			atPath: directory.url.path
		).filter { $0 != planted && $0.contains(".tmp.") }
		#expect(leftovers.isEmpty)
	}
}

// MARK: - The reentrancy probe, in a disposable child process

/// The reentrant session read, run only as the child process the Swift Testing test below spawns.
///
/// It is an XCTest case on purpose: `xctest` can select one XCTest method, so the child runs this
/// probe alone. Run in the ordinary suite it is skipped, so a regression cannot hang the suite's own
/// runner — the parent test bounds and reaps the child instead.
final class SessionReentrancyProbe: XCTestCase {
	func testReentrantNetworkPathQuestion() throws {
		try XCTSkipUnless(
			ProcessInfo.processInfo.environment["TESSERA_SESSION_REENTRANCY_CHILD"] == "1",
			"runs only in the child process")

		let root = URL(fileURLWithPath: NSTemporaryDirectory())
			.appendingPathComponent("TesseraReentrancy-\(UUID().uuidString)", isDirectory: true)
		defer { try? FileManager.default.removeItem(at: root) }
		let directory = SettingsDirectory(url: root)
		try directory.createIfNeeded()

		let session = NPCSessionData()
		let unc = NPCSessionFile()
		unc.fileName = #"\\server\share\a.txt"#
		session.mainViewFiles = [unc]
		try NPCSession.write(session, toPath: directory.sessionFile.path)

		var answered = false
		_ = try NPCSession.readSession(
			atPath: directory.sessionFile.path,
			backupDirectory: directory.backupDirectory.path,
			allowsNetworkPaths: { _ in
				// The question reads a session itself: the same entry point, reentrant.
				_ = try? NPCSession.readSession(
					atPath: directory.sessionFile.path,
					backupDirectory: directory.backupDirectory.path,
					allowsNetworkPaths: nil)
				answered = true
				return true
			})
		XCTAssertTrue(answered, "the network-path question never ran")
	}
}

@MainActor
struct SessionReentrancyTests {
	/// The parent: a child process runs the probe with a hard deadline. If the session lock were not
	/// reentrant the child would hang, be terminated and reaped here, and this test would fail — with
	/// no stranded worker in this process and no hang of the suite's own runner.
	@Test func aNetworkPathQuestionCanReadASessionItselfInAChildProcess() throws {
		// Never spawn from the child: it must not recurse.
		guard ProcessInfo.processInfo.environment["TESSERA_SESSION_REENTRANCY_CHILD"] != "1" else {
			return
		}
		let bundle = Bundle(for: SessionReentrancyProbe.self).bundleURL
		try #require(bundle.pathExtension == "xctest", "the tests do not run from an xctest bundle")

		let process = Process()
		process.executableURL = URL(fileURLWithPath: "/usr/bin/xcrun")
		process.arguments = [
			"xctest", "-XCTest", "SessionReentrancyProbe/testReentrantNetworkPathQuestion",
			bundle.path,
		]
		var environment = ProcessInfo.processInfo.environment
		environment["TESSERA_SESSION_REENTRANCY_CHILD"] = "1"
		process.environment = environment
		process.standardOutput = FileHandle.nullDevice
		process.standardError = FileHandle.nullDevice

		try process.run()
		let deadline = Date().addingTimeInterval(30)
		while process.isRunning, Date() < deadline {
			Thread.sleep(forTimeInterval: 0.05)
		}
		if process.isRunning {
			process.terminate()
			let grace = Date().addingTimeInterval(5)
			while process.isRunning, Date() < grace {
				Thread.sleep(forTimeInterval: 0.05)
			}
			if process.isRunning {
				kill(process.processIdentifier, SIGKILL)
			}
			process.waitUntilExit()
			Issue.record("the reentrant session read hung and was killed")
			return
		}
		process.waitUntilExit()
		#expect(process.terminationStatus == 0, "the probe failed in the child process")
	}
}

// MARK: - Concurrency helpers

/// Failure messages from workers that run on several threads at once.
private final class ConcurrencyFailures: @unchecked Sendable {
	private let lock = NSLock()
	private var messages: [String] = []

	func add(_ message: String) {
		lock.lock()
		messages.append(message)
		lock.unlock()
	}

	var isEmpty: Bool {
		lock.lock()
		defer { lock.unlock() }
		return messages.isEmpty
	}

	var count: Int {
		lock.lock()
		defer { lock.unlock() }
		return messages.count
	}

	var first: String {
		lock.lock()
		defer { lock.unlock() }
		return messages.first ?? ""
	}
}
