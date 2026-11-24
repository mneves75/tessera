import AppIntents
import OSLog

@available(macOS 13.0, *)
private enum FrontDocumentError: Error, CustomLocalizedStringResourceConvertible {
    case noDocument
    case readOnly
    case unavailable
    case busy

    init(status: UInt32) {
        switch status {
        case 1: self = .noDocument
        case 2: self = .readOnly
        case 4: self = .busy
        default: self = .unavailable
        }
    }

    var localizedStringResource: LocalizedStringResource {
        switch self {
        case .noDocument: "No Tessera document is active."
        case .readOnly: "The active document is read-only."
        case .unavailable: "The active document is unavailable."
        case .busy: "Tessera is handling other Shortcuts requests. Try again."
        }
    }
}

@available(macOS 13.0, *)
@MainActor
private enum FrontDocumentRequests {
    enum Action: UInt32 {
        case getEntire = 0
        case setEntire = 1
        case getSelection = 2
        case getSelectionOrEntire = 3
        case setSelection = 4
        case setSelectionRange = 5
    }

    private static var lastTicket: UInt64 = 0
    private static var pending: [UInt64: CheckedContinuation<String, any Error>] = [:]
    private static let audit = Logger(subsystem: "com.mneves.tessera", category: "shortcuts")

    static func send(_ action: Action, text: String = "") async throws -> String {
        try Task.checkCancellation()
        let (ticket, overflow) = lastTicket.addingReportingOverflow(1)
        guard !overflow else { throw FrontDocumentError.unavailable }
        lastTicket = ticket
        var text = text
        let result: String = try await withCheckedThrowingContinuation { continuation in
            pending[ticket] = continuation
            let status = text.withUTF8 {
                tessera_submit_front_document_intent(ticket, action.rawValue, $0.baseAddress, $0.count)
            }
            if status != 0 {
                finish(ticket, status: status, text: "")
            }
        }
        let name: String = switch action {
        case .getEntire, .getSelection, .getSelectionOrEntire: "get_front_document_text"
        case .setEntire, .setSelection: "set_front_document_text"
        case .setSelectionRange: "set_front_document_selection_range"
        }
        audit.notice("action=\(name, privacy: .public) source=shortcuts actor=local_device_authenticated outcome=success")
        return result
    }

    static func finish(_ ticket: UInt64, status: UInt32, text: String) {
        guard let continuation = pending.removeValue(forKey: ticket) else { return }
        if status == 0 {
            continuation.resume(returning: text)
        } else {
            continuation.resume(throwing: FrontDocumentError(status: status))
        }
    }
}

@_cdecl("tessera_finish_front_document_intent")
func finishFrontDocumentIntent(
    _ ticket: UInt64, _ status: UInt32, _ bytes: UnsafePointer<UInt8>?, _ count: Int
) {
    guard #available(macOS 13.0, *) else { return }
    let text = String(decoding: UnsafeBufferPointer(start: bytes, count: count), as: UTF8.self)
    // Copy Rust's borrowed bytes before handing the result to the continuation's actor.
    Task { @MainActor in
        FrontDocumentRequests.finish(ticket, status: status, text: text)
    }
}

@available(macOS 13.0, *)
enum FrontDocumentTextSource: String, AppEnum {
    case entireDocument
    case selection
    case selectionOrEntireDocument

    static let typeDisplayRepresentation = TypeDisplayRepresentation(name: "Text Source")
    static let caseDisplayRepresentations: [Self: DisplayRepresentation] = [
        .entireDocument: "Entire Document",
        .selection: "Selection",
        .selectionOrEntireDocument: "Selection or Entire Document",
    ]
}

@available(macOS 13.0, *)
enum FrontDocumentTextTarget: String, AppEnum {
    case entireDocument
    case selection

    static let typeDisplayRepresentation = TypeDisplayRepresentation(name: "Set Text Target")
    static let caseDisplayRepresentations: [Self: DisplayRepresentation] = [
        .entireDocument: "Entire Document",
        .selection: "Selection",
    ]
}

@available(macOS 13.0, *)
struct GetFrontDocumentText: AppIntent {
    static let title: LocalizedStringResource = "Get Front Document Text"
    static let description = IntentDescription("Returns the current text of Tessera's active document.")
    static let openAppWhenRun = true
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

    @available(macOS 26.0, *)
    static var supportedModes: IntentModes { .foreground(.immediate) }

    @Parameter(title: "Source", default: .entireDocument)
    var source: FrontDocumentTextSource

    static var parameterSummary: some ParameterSummary {
        Summary("Get \(\.$source) from the front document")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        let action: FrontDocumentRequests.Action = switch source {
        case .entireDocument: .getEntire
        case .selection: .getSelection
        case .selectionOrEntireDocument: .getSelectionOrEntire
        }
        return .result(value: try await FrontDocumentRequests.send(action))
    }
}

@available(macOS 13.0, *)
struct SetFrontDocumentText: AppIntent {
    static let title: LocalizedStringResource = "Set Front Document Text"
    static let description = IntentDescription("Replaces text in the active document without saving it.")
    static let openAppWhenRun = true
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

    @available(macOS 26.0, *)
    static var supportedModes: IntentModes { .foreground(.immediate) }

    @Parameter(title: "Target", default: .entireDocument)
    var target: FrontDocumentTextTarget

    @Parameter(title: "Text")
    var text: String

    static var parameterSummary: some ParameterSummary {
        Summary("Set \(\.$target) in the front document to \(\.$text)")
    }

    @MainActor
    func perform() async throws -> some IntentResult {
        let action: FrontDocumentRequests.Action = switch target {
        case .entireDocument: .setEntire
        case .selection: .setSelection
        }
        _ = try await FrontDocumentRequests.send(action, text: text)
        return .result()
    }
}

@available(macOS 13.0, *)
struct SetFrontDocumentSelectionRange: AppIntent {
    static let title: LocalizedStringResource = "Set Front Document Selection Range"
    static let description = IntentDescription("Sets the selection range in Tessera's active document.")
    static let openAppWhenRun = true
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

    @available(macOS 26.0, *)
    static var supportedModes: IntentModes { .foreground(.immediate) }

    @Parameter(title: "Start", default: 0)
    var start: Int

    @Parameter(title: "Length", default: 0)
    var length: Int

    static var parameterSummary: some ParameterSummary {
        Summary("Set front document selection to start \(\.$start) with length \(\.$length)")
    }

    @MainActor
    func perform() async throws -> some IntentResult {
        let s = max(0, start)
        let l = max(0, length)
        _ = try await FrontDocumentRequests.send(.setSelectionRange, text: "\(s):\(l)")
        return .result()
    }
}
