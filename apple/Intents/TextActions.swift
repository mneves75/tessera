import AppIntents

private enum TextActionError: Error, CustomLocalizedStringResourceConvertible {
    case searchFailed
    case transformFailed

    var localizedStringResource: LocalizedStringResource {
        switch self {
        case .searchFailed: "Tessera could not complete the search operation. Check the search and replacement expressions."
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

struct ExtractLinesContaining: AppIntent {
    static let title: LocalizedStringResource = "Extract Lines Containing"
    static let description = IntentDescription("Keeps only lines containing matches for the given string or pattern.")

    @Parameter(title: "Text")
    var text: String

    @Parameter(title: "Match")
    var query: String

    @Parameter(title: "Search mode", default: .normal)
    var mode: TextSearchMode

    @Parameter(title: "Match case", default: false)
    var matchCase: Bool

    @Parameter(title: "Whole word", default: false)
    var wholeWord: Bool

    static var parameterSummary: some ParameterSummary {
        Summary("Extract lines containing \(\.$query) from \(\.$text)") {
            \.$mode
            \.$matchCase
            \.$wholeWord
        }
    }

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        let options = TesseraReplaceOptions(
            mode: mode.rawValue, match_case: matchCase, whole_word: wholeWord,
            dot_matches_newline: false)
        let result = withInput(text) { input in
            withInput(query) { find in
                tessera_extract_lines_containing(input, find, options)
            }
        }
        return .result(value: try takeText(result))
    }
}

struct DeleteLinesContaining: AppIntent {
    static let title: LocalizedStringResource = "Delete Lines Containing"
    static let description = IntentDescription("Removes lines containing a match for the given string or pattern.")

    @Parameter(title: "Text")
    var text: String

    @Parameter(title: "Match")
    var query: String

    @Parameter(title: "Search mode", default: .normal)
    var mode: TextSearchMode

    @Parameter(title: "Match case", default: false)
    var matchCase: Bool

    @Parameter(title: "Whole word", default: false)
    var wholeWord: Bool

    static var parameterSummary: some ParameterSummary {
        Summary("Delete lines containing \(\.$query) from \(\.$text)") {
            \.$mode
            \.$matchCase
            \.$wholeWord
        }
    }

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        let options = TesseraReplaceOptions(
            mode: mode.rawValue, match_case: matchCase, whole_word: wholeWord,
            dot_matches_newline: false)
        let result = withInput(text) { input in
            withInput(query) { find in
                tessera_delete_lines_containing(input, find, options)
            }
        }
        return .result(value: try takeText(result))
    }
}

struct ProcessDuplicateLines: AppIntent {
    static let title: LocalizedStringResource = "Process Duplicate Lines"
    static let description = IntentDescription("Removes duplicate lines with configurable match behavior.")

    @Parameter(title: "Text")
    var text: String

    @Parameter(title: "Case sensitive", default: true)
    var caseSensitive: Bool

    @Parameter(title: "Ignore leading whitespace", default: false)
    var ignoreLeadingWhitespace: Bool

    @Parameter(title: "Ignore empty lines", default: false)
    var ignoreEmptyLines: Bool

    @Parameter(title: "Match numbers numerically", default: false)
    var matchNumbersNumerically: Bool

    @Parameter(title: "Remove all matches", default: false)
    var removeAllMatches: Bool

    static var parameterSummary: some ParameterSummary {
        Summary("Process duplicate lines in \(\.$text)") {
            \.$caseSensitive
            \.$ignoreLeadingWhitespace
            \.$ignoreEmptyLines
            \.$matchNumbersNumerically
            \.$removeAllMatches
        }
    }

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        let options = TesseraDedupOptions(
            case_sensitive: caseSensitive,
            ignore_leading_whitespace: ignoreLeadingWhitespace,
            ignore_empty_lines: ignoreEmptyLines,
            match_numbers_numerically: matchNumbersNumerically,
            remove_all_matches: removeAllMatches)
        let result = withInput(text) { tessera_process_duplicate_lines($0, options) }
        return .result(value: try takeText(result))
    }
}

enum TextTransformOperation: UInt32, AppEnum {
    case upperCase = 0
    case lowerCase = 1
    case titleCase = 2
    case wordCase = 3
    case sentenceCase = 4
    case lineCase = 5
    case alternateCase = 6
    case stripTrailingWhitespace = 7
    case removeBlankLines = 8
    case removeLineBreaks = 9
    case ensureLineBreakAtEof = 10
    case normalizeLineEndings = 11
    case normalizeSpaces = 12
    case educateQuotes = 13
    case straightenQuotes = 14
    case precomposeUnicode = 15
    case decomposeUnicode = 16
    case stripDiacriticals = 17
    case convertToAscii = 18

    static let typeDisplayRepresentation = TypeDisplayRepresentation(name: "Text Operation")
    static let caseDisplayRepresentations: [Self: DisplayRepresentation] = [
        .upperCase: "Upper Case",
        .lowerCase: "Lower Case",
        .titleCase: "Title Case",
        .wordCase: "Word Case",
        .sentenceCase: "Sentence Case",
        .lineCase: "Line Case",
        .alternateCase: "Alternate Case",
        .stripTrailingWhitespace: "Strip Trailing Whitespace",
        .removeBlankLines: "Remove Blank Lines",
        .removeLineBreaks: "Remove Line Breaks",
        .ensureLineBreakAtEof: "Ensure Line Break at EOF",
        .normalizeLineEndings: "Normalize Line Endings",
        .normalizeSpaces: "Normalize Spaces",
        .educateQuotes: "Educate Quotes",
        .straightenQuotes: "Straighten Quotes",
        .precomposeUnicode: "Precompose Unicode (NFC)",
        .decomposeUnicode: "Decompose Unicode (NFD)",
        .stripDiacriticals: "Strip Diacriticals",
        .convertToAscii: "Convert to ASCII",
    ]
}

struct TransformText: AppIntent {
    static let title: LocalizedStringResource = "Transform Text"
    static let description = IntentDescription("Transforms input text using a Tessera text operation.")

    @Parameter(title: "Text")
    var text: String

    @Parameter(title: "Operation", default: .stripTrailingWhitespace)
    var operation: TextTransformOperation

    static var parameterSummary: some ParameterSummary {
        Summary("Transform \(\.$text) using \(\.$operation)")
    }

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        let result = withInput(text) { tessera_transform_text($0, operation.rawValue) }
        return .result(value: try takeText(result))
    }
}
