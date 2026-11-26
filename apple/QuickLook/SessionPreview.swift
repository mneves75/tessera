// MAC-QL-1: the text Quick Look shows for a saved Notepad++ session. It reads the elements and
// attributes `NppParameters::getSessionFromXmlTree` reads (Parameters.cpp:3416-3755 at v8.9.9):
// <NotepadPlus><Session activeView><mainView|subView activeIndex><File filename lang
// userReadOnly backupFilePath/>. It never opens a file the session names.

import Darwin
import Foundation
import libxml2

let maxSessionFileBytes = 64 * 1024 * 1024
let maxSessionFiles = 10_000
let maxSessionDepth = 64
let maxSessionElements = 200_000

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

private final class SessionReader {
    var summary = SessionSummary()
    var sawSession = false
    var exceededLimits = false
    var stopped = false
    var parserContext: xmlParserCtxtPtr?

    private var path: [String] = []
    private var view: Int?
    private let maxFiles: Int
    private let maxDepth: Int
    private let maxElements: Int
    private var totalFiles = 0
    private var totalElements = 0

    init(
        maxFiles: Int = maxSessionFiles,
        maxDepth: Int = maxSessionDepth,
        maxElements: Int = maxSessionElements
    ) {
        self.maxFiles = maxFiles
        self.maxDepth = maxDepth
        self.maxElements = maxElements
    }

    func startElement(_ name: String, attributes: [String: String]) {
        guard !stopped else { return }
        totalElements += 1
        if totalElements > maxElements || path.count >= maxDepth {
            exceededLimits = true
            stop()
            return
        }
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
                stop()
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

    func endElement() {
        guard !stopped, !path.isEmpty else { return }
        if path.count == 3 { view = nil }
        path.removeLast()
    }

    private func stop() {
        stopped = true
        if let ctxt = parserContext {
            xmlStopParser(ctxt)
        }
    }
}

private func makeSAXHandler() -> xmlSAXHandler {
    var handler = xmlSAXHandler()
    handler.initialized = XML_SAX2_MAGIC
    handler.startElementNs = { ctx, localname, _, _, _, _, nbAttributes, _, attributes in
        guard let ctx, let localname else { return }
        let reader = Unmanaged<SessionReader>.fromOpaque(ctx).takeUnretainedValue()
        guard !reader.stopped else { return }
        let name = String(cString: localname)
        var attrs: [String: String] = [:]
        if nbAttributes > 0, let attributes {
            attrs.reserveCapacity(Int(nbAttributes))
            for i in 0..<Int(nbAttributes) {
                let base = i * 5
                guard
                    let attrNamePtr = attributes[base],
                    let valStart = attributes[base + 3],
                    let valEnd = attributes[base + 4]
                else { continue }
                let attrName = String(cString: attrNamePtr)
                let length = max(0, valEnd - valStart)
                let rawValue = String(
                    decoding: UnsafeBufferPointer(start: valStart, count: length),
                    as: UTF8.self)
                attrs[attrName] = decodeXmlEntities(rawValue)
            }
        }
        reader.startElement(name, attributes: attrs)
    }
    handler.endElementNs = { ctx, _, _, _ in
        guard let ctx else { return }
        let reader = Unmanaged<SessionReader>.fromOpaque(ctx).takeUnretainedValue()
        reader.endElement()
    }
    return handler
}

/// SAX2 with entity substitution disabled can deliver the ampersand as a reference.
private func decodeXmlEntities(_ raw: String) -> String {
    let bytes = raw.utf8
    guard var amp = bytes.firstIndex(of: 0x26) else { return raw }

    var out = String(decoding: bytes[..<amp], as: UTF8.self)
    out.reserveCapacity(bytes.count)
    while amp < bytes.endIndex {
        let start = bytes.index(after: amp)
        guard let delimiter = bytes[start...].firstIndex(where: { $0 == 0x26 || $0 == 0x3B }) else {
            out += String(decoding: bytes[amp...], as: UTF8.self)
            break
        }
        if bytes[delimiter] == 0x26 {
            out += String(decoding: bytes[amp..<delimiter], as: UTF8.self)
            amp = delimiter
            continue
        }

        let end = bytes.index(after: delimiter)
        let reference = String(decoding: bytes[start..<delimiter], as: UTF8.self)
        if let decoded = xmlEntity(reference) {
            out += decoded
        } else {
            out += String(decoding: bytes[amp..<end], as: UTF8.self)
        }
        amp = bytes[end...].firstIndex(of: 0x26) ?? bytes.endIndex
        out += String(decoding: bytes[end..<amp], as: UTF8.self)
    }
    return out
}

private func xmlEntity(_ reference: String) -> String? {
    switch reference {
    case "amp": return "&"
    case "lt": return "<"
    case "gt": return ">"
    case "quot": return "\""
    case "apos": return "'"
    default:
        guard reference.hasPrefix("#") else { return nil }
        let hex = reference.hasPrefix("#x") || reference.hasPrefix("#X")
        let digits = reference.dropFirst(hex ? 2 : 1)
        guard let code = UInt32(digits, radix: hex ? 16 : 10),
            let scalar = UnicodeScalar(code)
        else { return nil }
        return String(scalar)
    }
}

private func parseSessionStream(
    maxFiles: Int,
    maxDepth: Int = maxSessionDepth,
    maxElements: Int = maxSessionElements,
    feed: (_ push: (UnsafePointer<CChar>, Int32) -> Bool) throws -> Void
) throws -> SessionSummary {
    let reader = SessionReader(maxFiles: maxFiles, maxDepth: maxDepth, maxElements: maxElements)
    var handler = makeSAXHandler()
    let userData = Unmanaged.passUnretained(reader).toOpaque()
    guard let ctxt = xmlCreatePushParserCtxt(&handler, userData, nil, 0, nil) else {
        throw SessionPreviewError.notASession
    }
    defer { xmlFreeParserCtxt(ctxt) }
    // Disable network access; XML_PARSE_NOENT and XML_PARSE_DTDLOAD stay off so external
    // entities and DTDs are never resolved.
    _ = xmlCtxtUseOptions(ctxt, Int32(XML_PARSE_NONET.rawValue))
    reader.parserContext = ctxt

    var parseError: Int32 = 0
    try feed { ptr, count in
        if reader.stopped { return false }
        let rc = xmlParseChunk(ctxt, ptr, count, 0)
        if rc != 0 && !reader.stopped {
            parseError = rc
            return false
        }
        return !reader.stopped
    }
    if !reader.stopped && parseError == 0 {
        parseError = xmlParseChunk(ctxt, nil, 0, 1)
    }
    if reader.exceededLimits {
        throw SessionPreviewError.notASession
    }
    if reader.summary.truncated && reader.sawSession {
        return reader.summary
    }
    guard parseError == 0, ctxt.pointee.wellFormed != 0, reader.sawSession else {
        throw SessionPreviewError.notASession
    }
    return reader.summary
}

/// Reads at most `maxBytes` from `url`, refusing oversized files before loading them.
func readSessionFile(at url: URL, maxBytes: Int = maxSessionFileBytes) throws -> Data {
    let fd = openRegularSessionDescriptor(at: url, maxBytes: maxBytes)
    switch fd {
    case .failure(let error):
        throw error
    case .success(let descriptor):
        defer { Darwin.close(descriptor) }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 65_536)
        while true {
            let n = buffer.withUnsafeMutableBytes { raw -> Int in
                while true {
                    let rc = Darwin.read(descriptor, raw.baseAddress, raw.count)
                    if rc < 0 && errno == EINTR { continue }
                    return rc
                }
            }
            if n < 0 {
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            }
            if n == 0 { break }
            if data.count + n > maxBytes {
                throw SessionPreviewError.fileTooLarge
            }
            data.append(contentsOf: buffer.prefix(n))
        }
        return data
    }
}

/// Opens `url` non-blockingly so FIFOs never hang, validates `S_IFREG` and `st_size <= maxBytes`
/// on the opened descriptor (`fstat`), and clears `O_NONBLOCK` for blocking regular-file reads.
private func openRegularSessionDescriptor(at url: URL, maxBytes: Int) -> Result<Int32, Error> {
    let fd = url.withUnsafeFileSystemRepresentation { pathPtr -> Int32 in
        guard let pathPtr else {
            errno = EINVAL
            return -1
        }
        return Darwin.open(pathPtr, O_RDONLY | O_NONBLOCK | O_CLOEXEC)
    }
    guard fd >= 0 else {
        return .failure(POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO))
    }
    var st = stat()
    guard fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG else {
        Darwin.close(fd)
        return .failure(SessionPreviewError.notASession)
    }
    if st.st_size > Int64(maxBytes) {
        Darwin.close(fd)
        return .failure(SessionPreviewError.fileTooLarge)
    }
    let flags = fcntl(fd, F_GETFL)
    if flags >= 0 {
        _ = fcntl(fd, F_SETFL, flags & ~O_NONBLOCK)
    }
    return .success(fd)
}

/// Reads a session's bytes; anything that is not a Notepad++ session or exceeds bounds throws.
func readSession(
    _ data: Data, maxBytes: Int = maxSessionFileBytes, maxFiles: Int = maxSessionFiles
) throws -> SessionSummary {
    if data.count > maxBytes {
        throw SessionPreviewError.fileTooLarge
    }
    return try parseSessionStream(maxFiles: maxFiles) { push in
        let chunkSize = 65_536
        var offset = 0
        while offset < data.count {
            let end = min(offset + chunkSize, data.count)
            let keepGoing = data[offset..<end].withUnsafeBytes { raw -> Bool in
                guard let ptr = raw.bindMemory(to: CChar.self).baseAddress else { return true }
                return push(ptr, Int32(end - offset))
            }
            if !keepGoing { break }
            offset = end
        }
    }
}

/// Streams a session file directly from a single `O_NONBLOCK`-opened regular-file descriptor
/// through libxml2's push parser, enforcing `maxBytes`, `maxFiles`, `maxDepth`, and `maxElements`
/// live so Quick Look stops immediately at the truncation cap with minimal peak memory.
func readSession(
    at url: URL, maxBytes: Int = maxSessionFileBytes, maxFiles: Int = maxSessionFiles
) throws -> SessionSummary {
    let fd: Int32
    switch openRegularSessionDescriptor(at: url, maxBytes: maxBytes) {
    case .success(let opened): fd = opened
    case .failure(let error): throw error
    }
    defer { Darwin.close(fd) }

    return try parseSessionStream(maxFiles: maxFiles) { push in
        var buffer = [CChar](repeating: 0, count: 65_536)
        var total = 0
        while true {
            let n = buffer.withUnsafeMutableBufferPointer { raw -> Int in
                while true {
                    let rc = Darwin.read(fd, raw.baseAddress, raw.count)
                    if rc < 0 && errno == EINTR { continue }
                    return rc
                }
            }
            if n < 0 {
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            }
            if n == 0 { break }
            total += n
            if total > maxBytes {
                throw SessionPreviewError.fileTooLarge
            }
            let keepGoing = buffer.withUnsafeBufferPointer { raw -> Bool in
                guard let ptr = raw.baseAddress else { return true }
                return push(ptr, Int32(n))
            }
            if !keepGoing { break }
        }
    }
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
