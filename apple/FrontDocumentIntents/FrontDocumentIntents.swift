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
        case get = 0
        case set = 1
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
        let name = action == .get ? "get_front_document_text" : "set_front_document_text"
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
struct GetFrontDocumentText: AppIntent {
    static let title: LocalizedStringResource = "Get Front Document Text"
    static let description = IntentDescription("Returns the current text of Tessera's active document.")
    static let openAppWhenRun = true
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

    @available(macOS 26.0, *)
    static var supportedModes: IntentModes { .foreground(.immediate) }

    @MainActor
    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        .result(value: try await FrontDocumentRequests.send(.get))
    }
}

@available(macOS 13.0, *)
struct SetFrontDocumentText: AppIntent {
    static let title: LocalizedStringResource = "Set Front Document Text"
    static let description = IntentDescription("Replaces the active document's text without saving it.")
    static let openAppWhenRun = true
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

    @available(macOS 26.0, *)
    static var supportedModes: IntentModes { .foreground(.immediate) }

    @Parameter(title: "Text")
    var text: String

    static var parameterSummary: some ParameterSummary {
        Summary("Set front document text to \(\.$text)")
    }

    @MainActor
    func perform() async throws -> some IntentResult {
        _ = try await FrontDocumentRequests.send(.set, text: text)
        return .result()
    }
}
