import SwiftUI
import UniformTypeIdentifiers

struct TesseraTextDocument: FileDocument, Sendable {
    static let readableContentTypes: [UTType] = [
        .plainText,
        .utf8PlainText,
        .sourceCode,
    ]

    var text: String
    var encoding: String
    var eol: String
    var exceptions: [EolException]
    var originalText: String
    var originalEol: String
    var lossless: Bool

    init(
        text: String = "",
        encoding: String = "UTF-8",
        eol: String = "LF",
        exceptions: [EolException] = [],
        lossless: Bool = true
    ) {
        self.text = text
        self.encoding = encoding
        self.eol = eol
        self.exceptions = exceptions
        self.originalText = text
        self.originalEol = eol
        self.lossless = lossless
    }

    init(configuration: ReadConfiguration) throws {
        let rawData = configuration.file.regularFileContents ?? Data()
        let decoded = try TesseraCoreBridge.decode(data: rawData)
        self.text = decoded.text
        self.encoding = decoded.encoding
        self.eol = decoded.eol
        self.exceptions = decoded.exceptions
        self.originalText = decoded.text
        self.originalEol = decoded.eol
        self.lossless = decoded.lossless
    }

    func encodeForWrite() throws -> Data {
        guard lossless else {
            throw TesseraCoreError.coreFailure(
                "Lossy-decoded document (\(encoding)) cannot overwrite the original bytes; convert to UTF-8 first."
            )
        }
        let preservedExceptions = (text == originalText && eol == originalEol) ? exceptions : []
        return try TesseraCoreBridge.encode(
            text: text,
            encoding: encoding,
            eol: eol,
            exceptions: preservedExceptions
        )
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: try encodeForWrite())
    }

    mutating func convertToUtf8() {
        encoding = "UTF-8"
        exceptions = []
        lossless = true
    }
}
