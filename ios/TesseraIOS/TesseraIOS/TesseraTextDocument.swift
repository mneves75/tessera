import SwiftUI
import UniformTypeIdentifiers

struct TesseraTextDocument: FileDocument, Sendable {
    static let readableContentTypes: [UTType] = [
        .plainText,
        .utf8PlainText,
        .sourceCode,
        .data,
    ]

    var text: String
    var encoding: String
    var eol: String
    var lossless: Bool

    init(
        text: String = "",
        encoding: String = "UTF-8",
        eol: String = "LF",
        lossless: Bool = true
    ) {
        self.text = text
        self.encoding = encoding
        self.eol = eol
        self.lossless = lossless
    }

    init(configuration: ReadConfiguration) throws {
        let rawData = configuration.file.regularFileContents ?? Data()
        let decoded = try TesseraCoreBridge.decode(data: rawData)
        self.text = decoded.text
        self.encoding = decoded.encoding
        self.eol = decoded.eol
        self.lossless = decoded.lossless
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        let encoded = try TesseraCoreBridge.encode(
            text: text,
            encoding: encoding,
            eol: eol
        )
        return FileWrapper(regularFileWithContents: encoded)
    }
}
