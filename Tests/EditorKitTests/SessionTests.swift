import Foundation
import NppCore
import Testing

/// `session.xml` read and written by Notepad++ v8.9.9's own reader and writer, extracted into
/// NppCore (ADR 0007, SES-READ-1).
///
/// The fixture below is written by hand from `NppParameters::writeSession`'s attribute order
/// (Parameters.cpp:4868-4911) and its four-space indentation (NppXml.h:47-48), with one unknown
/// attribute on `<Session>` and `<File>` and one unknown element under a `<File>`.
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
}
