// MAC-QL-1: the text Quick Look shows for a saved Notepad++ session. It reads the elements and
// attributes `NppParameters::getSessionFromXmlTree` reads (Parameters.cpp:3416-3755 at v8.9.9):
// <NotepadPlus><Session activeView><mainView|subView activeIndex><File filename lang
// userReadOnly backupFilePath/>. It never opens a file the session names.

import Foundation

struct SessionFile: Equatable {
    var fileName: String
    var lang: String
    var readOnly: Bool
    var backup: Bool
}

struct SessionView: Equatable {
    var activeIndex = -1
    var files: [SessionFile] = []
}

struct SessionSummary: Equatable {
    var activeView = 0
    var views = [SessionView(), SessionView()]
}

enum SessionPreviewError: Error, Equatable {
    case notASession
}

private final class SessionReader: NSObject, XMLParserDelegate {
    var summary = SessionSummary()
    private var path: [String] = []
    private var view: Int?
    var sawSession = false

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

/// Reads a session's bytes; anything that is not a Notepad++ session throws.
func readSession(_ data: Data) throws -> SessionSummary {
    let parser = XMLParser(data: data)
    parser.shouldResolveExternalEntities = false
    let reader = SessionReader()
    parser.delegate = reader
    guard parser.parse(), reader.sawSession else { throw SessionPreviewError.notASession }
    return reader.summary
}

/// The preview: each view that holds files, its files in tab order, the active one marked.
func sessionPreviewText(_ data: Data) throws -> String {
    let summary = try readSession(data)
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
    return lines.joined(separator: "\n") + "\n"
}
