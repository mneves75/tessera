// Tests of the extensions' pure Swift (MAC-QL-1, MAC-INT-2), compiled with SessionPreview.swift
// and Containing.swift by tools/apple_tests.sh. Each check prints its name; any failure exits 1.

import Foundation

var failures = 0

func check(_ name: String, _ condition: () throws -> Bool) {
    let passed = (try? condition()) ?? false
    print("\(passed ? "ok" : "FAILED")  \(name)")
    if !passed { failures += 1 }
}

let session = Data(
    """
    <?xml version="1.0" encoding="UTF-8" ?>
    <NotepadPlus>
        <Session activeView="1">
            <mainView activeIndex="1">
                <File firstVisibleLine="0" lang="Python" encoding="-1" userReadOnly="no" filename="/work/a.py" backupFilePath="" />
                <File lang="" encoding="-1" userReadOnly="yes" filename="/work/b.txt" backupFilePath="" />
                <File lang="" backupFilePath="/backup/x" />
            </mainView>
            <subView activeIndex="0">
                <File lang="" filename="new 1" backupFilePath="/Users/x/backup/new 1@2026" />
            </subView>
        </Session>
    </NotepadPlus>
    """.utf8)

check("the preview lists each view's files, the active one marked") {
    try sessionPreviewText(session) == """
        Notepad++ session: 3 documents

        Main view
          /work/a.py  [Python]
        ▸ /work/b.txt  read-only

        Second view (active)
        ▸ new 1  unsaved changes kept

        """
}

check("an empty view is left out and one document is singular") {
    let one = Data(
        #"<NotepadPlus><Session activeView="0"><mainView activeIndex="0"><File filename="/a" /></mainView><subView activeIndex="0" /></Session></NotepadPlus>"#
            .utf8)
    return try sessionPreviewText(one) == "Notepad++ session: 1 document\n\nMain view (active)\n▸ /a\n"
}

check("XML that is no session is refused") {
    do {
        _ = try readSession(Data("<NotepadPlus><GUIConfigs/></NotepadPlus>".utf8))
        return false
    } catch SessionPreviewError.notASession {
        return true
    }
}

check("bytes that are not XML are refused") {
    (try? readSession(Data([0xFF, 0x00, 0x3C]))) == nil
}

check("a File outside a view is not listed") {
    try readSession(
        Data(#"<NotepadPlus><Session><File filename="/stray" /></Session></NotepadPlus>"#.utf8)
    ).views.allSatisfy(\.files.isEmpty)
}

check("oversized session data is refused") {
    do {
        _ = try readSession(session, maxBytes: 16)
        return false
    } catch SessionPreviewError.fileTooLarge {
        return true
    }
}

check("oversized session file is refused before loading") {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let file = dir.appendingPathComponent("big.session")
    try session.write(to: file)
    do {
        _ = try readSessionFile(at: file, maxBytes: 16)
        return false
    } catch SessionPreviewError.fileTooLarge {
        return true
    }
}

check("session preview caps File entries and shows a truncation notice") {
    let text = try sessionPreviewText(session, maxFiles: 2)
    return text.contains("Notepad++ session: 2 documents")
        && text.contains("… truncated at 2 files")
        && !text.contains("new 1")
}

check("streaming session preview enforces size and File caps from disk") {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let file = dir.appendingPathComponent("stream.session")
    try session.write(to: file)
    let text = try sessionPreviewText(at: file, maxBytes: 4096, maxFiles: 2)
    let truncated =
        text.contains("Notepad++ session: 2 documents")
        && text.contains("… truncated at 2 files")
        && !text.contains("new 1")
    do {
        _ = try sessionPreviewText(at: file, maxBytes: 16)
        return false
    } catch SessionPreviewError.fileTooLarge {
        return truncated
    }
}

check("streaming session preview handles multi-chunk (>64 KiB) files and XML entities") {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let file = dir.appendingPathComponent("multi.session")
    var xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<NotepadPlus><Session activeView=\"0\"><mainView activeIndex=\"0\">\n"
    xml += "<File filename=\"/tmp/a &amp; b.txt\" lang=\"Rust\"/>\n"
    xml += "<File filename=\"/tmp/a &amp;lt; &#38;#65; &#xE9;.txt\" lang=\"Rust\"/>\n"
    for i in 1..<800 {
        xml += "<File filename=\"/tmp/long_directory_padding_for_multi_chunk_streaming_\(i)/file_\(i).txt\" lang=\"Normal Text\"/>\n"
    }
    xml += "</mainView></Session></NotepadPlus>\n"
    let data = Data(xml.utf8)
    guard data.count > 70_000 else { return false }
    try data.write(to: file)
    let text = try sessionPreviewText(at: file, maxFiles: 10)
    return text.contains("/tmp/a & b.txt  [Rust]")
        && text.contains("/tmp/a &lt; &#65; é.txt  [Rust]")
        && text.contains("Notepad++ session: 10 documents")
        && text.contains("… truncated at 10 files")
}

check("streaming session preview rejects FIFOs without blocking and caps XML depth") {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let fifo = dir.appendingPathComponent("pipe.session")
    guard mkfifo(fifo.path, 0o600) == 0 else { return false }
    var fifoRejected = false
    do {
        _ = try sessionPreviewText(at: fifo)
    } catch SessionPreviewError.notASession {
        fifoRejected = true
    }
    let deep = Data(
        (String(repeating: "<a>", count: 80) + String(repeating: "</a>", count: 80)).utf8)
    var deepRejected = false
    do {
        _ = try sessionPreviewText(deep)
    } catch SessionPreviewError.notASession {
        deepRejected = true
    }
    return fifoRejected && deepRejected
}

check("the extension finds Tessera.app from Contents/Extensions") {
    containingApp(
        of: URL(fileURLWithPath: "/Applications/Tessera.app/Contents/Extensions/TesseraIntents.appex")
    )?.path == "/Applications/Tessera.app"
}

check("an extension outside an app has no containing app") {
    containingApp(of: URL(fileURLWithPath: "/tmp/build/TesseraIntents.appex")) == nil
        && containingApp(of: URL(fileURLWithPath: "/tmp/X.app/Contents/Extensions/Y")) == nil
}

check("the service name is the one Info.plist.in declares") {
    let plist = URL(fileURLWithPath: CommandLine.arguments[1])
    let info = try PropertyListSerialization.propertyList(
        from: try Data(contentsOf: plist), format: nil) as? [String: Any]
    let services = info?["NSServices"] as? [[String: Any]] ?? []
    return services.contains {
        ($0["NSMenuItem"] as? [String: String])?["default"] == newDocumentService
    }
}

exit(failures == 0 ? 0 : 1)
