import AppIntents

private enum TextActionError: Error, CustomLocalizedStringResourceConvertible {
    case searchFailed
    case transformFailed

    var localizedStringResource: LocalizedStringResource {
        switch self {
        case .searchFailed: "Tessera could not complete the replacement. Check the search and replacement expressions."
        case .transformFailed: "Tessera could not transform the text."
        }
    }
}

private func withInput<T>(_ text: String, _ call: (TesseraTextInput) -> T) -> T {
    var text = text
    return text.withUTF8 { buffer in
        call(TesseraTextInput(bytes: buffer.baseAddress, count: buffer.count))
    }
}

private func takeText(_ result: TesseraTextResult) throws -> String {
    defer { tessera_free_text_result(result) }
    switch result.status {
    case 0:
        let bytes = UnsafeBufferPointer(start: result.bytes, count: result.count)
        return String(decoding: bytes, as: UTF8.self)
    case 2:
        throw TextActionError.searchFailed
    default:
        throw TextActionError.transformFailed
    }
}

struct SortLines: AppIntent {
    static let title: LocalizedStringResource = "Sort Lines"
    static let description = IntentDescription("Sorts the lines of the supplied text.")

    @Parameter(title: "Text")
    var text: String

    @Parameter(title: "Descending", default: false)
    var descending: Bool

    @Parameter(title: "Match case", default: true)
    var matchCase: Bool

    static var parameterSummary: some ParameterSummary {
        Summary("Sort lines in \(\.$text)") {
            \.$descending
            \.$matchCase
        }
    }

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        let result = withInput(text) { tessera_sort_lines($0, descending, matchCase) }
        return .result(value: try takeText(result))
    }
}

enum TextSearchMode: UInt32, AppEnum {
    case normal = 0
    case extended = 1
    case regex = 2

    static let typeDisplayRepresentation = TypeDisplayRepresentation(name: "Search mode")
    static let caseDisplayRepresentations: [Self: DisplayRepresentation] = [
        .normal: "Normal",
        .extended: "Extended",
        .regex: "Regular expression",
    ]
}

struct ReplaceAllInText: AppIntent {
    static let title: LocalizedStringResource = "Replace All in Text"
    static let description = IntentDescription("Replaces every match in the supplied text.")

    @Parameter(title: "Text")
    var text: String

    @Parameter(title: "Find")
    var query: String

    @Parameter(title: "Replace with", default: "")
    var replacement: String

    @Parameter(title: "Search mode", default: .normal)
    var mode: TextSearchMode

    @Parameter(title: "Match case", default: false)
    var matchCase: Bool

    @Parameter(title: "Whole word", default: false)
    var wholeWord: Bool

    @Parameter(title: ". matches newline", default: false)
    var dotMatchesNewline: Bool

    static var parameterSummary: some ParameterSummary {
        Summary("Replace all \(\.$query) with \(\.$replacement) in \(\.$text)") {
            \.$mode
            \.$matchCase
            \.$wholeWord
            \.$dotMatchesNewline
        }
    }

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        let options = TesseraReplaceOptions(
            mode: mode.rawValue, match_case: matchCase, whole_word: wholeWord,
            dot_matches_newline: dotMatchesNewline)
        let result = withInput(text) { input in
            withInput(query) { find in
                withInput(replacement) { replace in
                    tessera_replace_all_in_text(input, find, replace, options)
                }
            }
        }
        return .result(value: try takeText(result))
    }
}
