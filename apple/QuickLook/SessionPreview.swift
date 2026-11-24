// MAC-QL-1: the text Quick Look shows for a saved Notepad++ session. It reads the elements and
// attributes `NppParameters::getSessionFromXmlTree` reads (Parameters.cpp:3416-3755 at v8.9.9):
// <NotepadPlus><Session activeView><mainView|subView activeIndex><File filename lang
// userReadOnly backupFilePath/>. It never opens a file the session names.

import Darwin
import Foundation

let maxSessionFileBytes = 64 * 1024 * 1024
let maxSessionFiles = 10_000

struct SessionFile {
    var fileName: String
    var lang: String
    var readOnly: Bool
    var backup: Bool
}

struct SessionView {
    var activeIndex = -1
    var files: [SessionFile] = []
}

struct SessionSummary {
    var activeView = 0
    var views = [SessionView(), SessionView()]
    var truncated = false
}

enum SessionPreviewError: Error, Equatable {
    case notASession
    case fileTooLarge
}

private final class SessionReader: NSObject, XMLParserDelegate {
    var summary = SessionSummary()
    private var path: [String] = []
    private var view: Int?
    private let maxFiles: Int
    private var totalFiles = 0
    var sawSession = false

    init(maxFiles: Int = maxSessionFiles) {
        self.maxFiles = maxFiles
    }

    func parser(
        _ parser: XMLParser, didStartElement name: String, namespaceURI: String?,
        qualifiedName: String?, attributes: [String: String] = [:]
    ) {
        path.append(name)
        switch (path.count, name) {
        case (2, "Session") where path[0] == "NotepadPlus":
            sawSession = true
            if let active = Int(attributes["activeView"] ?? ""), active >= 0 {
                summary.activeView = active
            }
        case (3, "mainView"), (3, "subView"):
            guard path[1] == "Session" else { break }
            let index = name == "mainView" ? 0 : 1
            view = index
            if let active = Int(attributes["activeIndex"] ?? ""), active >= 0 {
                summary.views[index].activeIndex = active
            }
        case (4, "File"):
            // Parameters.cpp: an entry without filename is skipped.
            guard let index = view, let fileName = attributes["filename"] else { break }
            guard totalFiles < maxFiles else {
                summary.truncated = true
                parser.abortParsing()
                break
            }
            totalFiles += 1
            summary.views[index].files.append(
                SessionFile(
                    fileName: fileName,
                    lang: attributes["lang"] ?? "",
                    readOnly: attributes["userReadOnly"] == "yes",
                    backup: !(attributes["backupFilePath"] ?? "").isEmpty))
        default:
            break
        }
    }

    func parser(
        _ parser: XMLParser, didEndElement name: String, namespaceURI: String?,
        qualifiedName: String?
    ) {
        if path.count == 3 { view = nil }
        path.removeLast()
    }
}

/// Reads at most `maxBytes` from `url`, refusing oversized files before loading them.
func readSessionFile(at url: URL, maxBytes: Int = maxSessionFileBytes) throws -> Data {
    if let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size > maxBytes {
        throw SessionPreviewError.fileTooLarge
    }
    let handle = try FileHandle(forReadingFrom: url)
    defer { try? handle.close() }
    let data = try handle.read(upToCount: maxBytes + 1) ?? Data()
    if data.count > maxBytes {
        throw SessionPreviewError.fileTooLarge
    }
    return data
}

/// Reads a session's bytes; anything that is not a Notepad++ session or exceeds bounds throws.
func readSession(
    _ data: Data, maxBytes: Int = maxSessionFileBytes, maxFiles: Int = maxSessionFiles
) throws -> SessionSummary {
    if data.count > maxBytes {
        throw SessionPreviewError.fileTooLarge
    }
    return try parseSession(XMLParser(data: data), maxFiles: maxFiles)
}

/// Streams a session file directly from an opened descriptor after `fstat` regular-file and
/// size validation, enforcing `maxBytes` during streaming so concurrent growth or replacement
/// cannot bypass the byte cap while keeping Quick Look peak memory low.
func readSession(
    at url: URL, maxBytes: Int = maxSessionFileBytes, maxFiles: Int = maxSessionFiles
) throws -> SessionSummary {
    let handle = try FileHandle(forReadingFrom: url)
    var st = stat()
    guard fstat(handle.fileDescriptor, &st) == 0,
        (st.st_mode & S_IFMT) == S_IFREG
    else {
        try? handle.close()
        throw SessionPreviewError.notASession
    }
    if st.st_size > Int64(maxBytes) {
        try? handle.close()
        throw SessionPreviewError.fileTooLarge
    }

    var inStream: InputStream?
    var outStream: OutputStream?
    Stream.getBoundStreams(withBufferSize: 65_536, inputStream: &inStream, outputStream: &outStream)
    guard let input = inStream, let output = outStream else {
        try? handle.close()
        throw SessionPreviewError.notASession
    }

    final class StreamFeedState: @unchecked Sendable {
        let lock = NSLock()
        let output: OutputStream
        var exceededBytes = false
        init(_ output: OutputStream) { self.output = output }
    }
    let feed = StreamFeedState(output)
    let done = DispatchSemaphore(value: 0)
    output.open()

    DispatchQueue.global(qos: .userInitiated).async {
        defer {
            feed.output.close()
            try? handle.close()
            done.signal()
        }
        var total = 0
        let chunkSize = 65_536
        while true {
            let chunk: Data?
            do {
                chunk = try handle.read(upToCount: chunkSize)
            } catch {
                break
            }
            guard let data = chunk, !data.isEmpty else { break }
            total += data.count
            if total > maxBytes {
                feed.lock.lock()
                feed.exceededBytes = true
                feed.lock.unlock()
                break
            }
            let wroteAll = data.withUnsafeBytes { raw -> Bool in
                guard let base = raw.bindMemory(to: UInt8.self).baseAddress else { return true }
                var offset = 0
                while offset < data.count {
                    let n = feed.output.write(
                        base.advanced(by: offset), maxLength: data.count - offset)
                    if n <= 0 { return false }
                    offset += n
                }
                return true
            }
            if !wroteAll { break }
        }
    }

    let summary: SessionSummary
    do {
        summary = try parseSession(XMLParser(stream: input), maxFiles: maxFiles)
    } catch {
        input.close()
        done.wait()
        feed.lock.lock()
        let overflow = feed.exceededBytes
        feed.lock.unlock()
        if overflow {
            throw SessionPreviewError.fileTooLarge
        }
        throw error
    }
    input.close()
    done.wait()
    feed.lock.lock()
    let overflow = feed.exceededBytes
    feed.lock.unlock()
    if overflow {
        throw SessionPreviewError.fileTooLarge
    }
    return summary
}

private func parseSession(_ parser: XMLParser, maxFiles: Int) throws -> SessionSummary {
    parser.shouldResolveExternalEntities = false
    let reader = SessionReader(maxFiles: maxFiles)
    parser.delegate = reader
    let parsed = parser.parse()
    guard (parsed || reader.summary.truncated), reader.sawSession else {
        throw SessionPreviewError.notASession
    }
    return reader.summary
}

/// The preview: each view that holds files, its files in tab order, the active one marked.
func sessionPreviewText(
    _ data: Data, maxBytes: Int = maxSessionFileBytes, maxFiles: Int = maxSessionFiles
) throws -> String {
    formatSessionPreview(
        try readSession(data, maxBytes: maxBytes, maxFiles: maxFiles), maxFiles: maxFiles)
}

/// Streams the session file at `url` and formats its Quick Look preview text.
func sessionPreviewText(
    at url: URL, maxBytes: Int = maxSessionFileBytes, maxFiles: Int = maxSessionFiles
) throws -> String {
    formatSessionPreview(
        try readSession(at: url, maxBytes: maxBytes, maxFiles: maxFiles), maxFiles: maxFiles)
}

private func formatSessionPreview(_ summary: SessionSummary, maxFiles: Int) -> String {
    let count = summary.views.reduce(0) { $0 + $1.files.count }
    var lines = ["Notepad++ session: \(count) document\(count == 1 ? "" : "s")"]
    for (index, view) in summary.views.enumerated() where !view.files.isEmpty {
        let name = index == 0 ? "Main view" : "Second view"
        lines.append("")
        lines.append(summary.activeView == index ? "\(name) (active)" : name)
        for (position, file) in view.files.enumerated() {
            var line = (position == view.activeIndex ? "▸ " : "  ") + file.fileName
            if !file.lang.isEmpty { line += "  [\(file.lang)]" }
            if file.readOnly { line += "  read-only" }
            if file.backup { line += "  unsaved changes kept" }
            lines.append(line)
        }
    }
    if summary.truncated {
        lines.append("")
        lines.append("… truncated at \(maxFiles) files")
    }
    return lines.joined(separator: "\n") + "\n"
}
