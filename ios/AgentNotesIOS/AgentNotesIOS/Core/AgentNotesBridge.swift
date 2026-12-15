import Foundation

enum AgentNotesError: LocalizedError, Sendable, Equatable {
    case core(String)
    case conflict(String)
    case malformedResponse

    var errorDescription: String? {
        switch self {
        case .core(let message), .conflict(let message):
            return message
        case .malformedResponse:
            return "O núcleo do cofre devolveu uma resposta inválida."
        }
    }

    var isConflict: Bool {
        if case .conflict = self { return true }
        return false
    }
}

/// Thin Swift layer over the `agentnotes_ios_core` C ABI. Every call takes and returns
/// UTF-8/JSON so no Rust type ever crosses the boundary.
enum AgentNotesBridge {
    private struct Envelope: Decodable {
        let ok: Bool
        let error: String?
        let conflict: Bool?
    }

    // MARK: - Vault

    static func scan(vaultPath: String, query: String, folder: String) throws -> ScanResult {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try withUtf8(query) { queryPtr, queryLen in
                try withUtf8(folder) { folderPtr, folderLen in
                    try takeOwned(
                        agentnotes_ios_scan_vault_json(
                            vaultPtr,
                            vaultLen,
                            queryPtr,
                            queryLen,
                            folderPtr,
                            folderLen
                        )
                    )
                }
            }
        }
        try checkOK(data)
        return try decode(ScanResult.self, from: data)
    }

    static func seedWelcome(vaultPath: String) throws -> SeedResult {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try takeOwned(agentnotes_ios_seed_welcome_vault_json(vaultPtr, vaultLen))
        }
        try checkOK(data)
        return try decode(SeedResult.self, from: data)
    }

    // MARK: - Notes

    static func read(
        vaultPath: String,
        relPath: String,
        binding: inout OpaquePointer?
    ) throws -> ReadNote {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try withUtf8(relPath) { pathPtr, pathLen in
                try takeOwned(
                    agentnotes_ios_read_note_json(
                        vaultPtr,
                        vaultLen,
                        pathPtr,
                        pathLen,
                        &binding
                    )
                )
            }
        }
        try checkOK(data)
        return try decode(ReadNote.self, from: data)
    }

    static func save(
        vaultPath: String,
        versionsPath: String,
        relPath: String,
        binding: inout OpaquePointer?,
        text: String
    ) throws -> SaveNote {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try withUtf8(versionsPath) { versionsPtr, versionsLen in
                try withUtf8(relPath) { pathPtr, pathLen in
                    try withUtf8(text) { textPtr, textLen in
                        try takeOwned(
                            agentnotes_ios_save_note_json(
                                vaultPtr,
                                vaultLen,
                                versionsPtr,
                                versionsLen,
                                pathPtr,
                                pathLen,
                                &binding,
                                textPtr,
                                textLen
                            )
                        )
                    }
                }
            }
        }
        try checkOK(data)
        return try decode(SaveNote.self, from: data)
    }

    static func createNote(
        vaultPath: String,
        folder: String,
        title: String,
        initialText: String
    ) throws -> CreateNoteResult {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try withUtf8(folder) { folderPtr, folderLen in
                try withUtf8(title) { titlePtr, titleLen in
                    try withUtf8(initialText) { textPtr, textLen in
                        try takeOwned(
                            agentnotes_ios_create_note_json(
                                vaultPtr,
                                vaultLen,
                                folderPtr,
                                folderLen,
                                titlePtr,
                                titleLen,
                                textPtr,
                                textLen
                            )
                        )
                    }
                }
            }
        }
        try checkOK(data)
        return try decode(CreateNoteResult.self, from: data)
    }

    static func createFolder(vaultPath: String, relFolder: String) throws -> OkResult {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try withUtf8(relFolder) { folderPtr, folderLen in
                try takeOwned(
                    agentnotes_ios_create_folder_json(
                        vaultPtr,
                        vaultLen,
                        folderPtr,
                        folderLen
                    )
                )
            }
        }
        try checkOK(data)
        return try decode(OkResult.self, from: data)
    }

    static func renameNote(
        vaultPath: String,
        relPath: String,
        newTitle: String,
        rewriteWikilinks: Bool
    ) throws -> RenameNoteResult {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try withUtf8(relPath) { pathPtr, pathLen in
                try withUtf8(newTitle) { titlePtr, titleLen in
                    try takeOwned(
                        agentnotes_ios_rename_note_json(
                            vaultPtr,
                            vaultLen,
                            pathPtr,
                            pathLen,
                            titlePtr,
                            titleLen,
                            rewriteWikilinks
                        )
                    )
                }
            }
        }
        try checkOK(data)
        return try decode(RenameNoteResult.self, from: data)
    }

    static func trashNote(vaultPath: String, relPath: String) throws -> OkResult {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try withUtf8(relPath) { pathPtr, pathLen in
                try takeOwned(agentnotes_ios_trash_note_json(vaultPtr, vaultLen, pathPtr, pathLen))
            }
        }
        try checkOK(data)
        return try decode(OkResult.self, from: data)
    }

    static func togglePin(vaultPath: String, relPath: String, pinned: Bool) throws -> OkResult {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try withUtf8(relPath) { pathPtr, pathLen in
                try takeOwned(
                    agentnotes_ios_toggle_pin_json(vaultPtr, vaultLen, pathPtr, pathLen, pinned)
                )
            }
        }
        try checkOK(data)
        return try decode(OkResult.self, from: data)
    }

    static func toggleExclude(
        vaultPath: String,
        relPath: String,
        excluded: Bool
    ) throws -> OkResult {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try withUtf8(relPath) { pathPtr, pathLen in
                try takeOwned(
                    agentnotes_ios_toggle_exclude_json(
                        vaultPtr,
                        vaultLen,
                        pathPtr,
                        pathLen,
                        excluded
                    )
                )
            }
        }
        try checkOK(data)
        return try decode(OkResult.self, from: data)
    }

    static func inspect(vaultPath: String, relPath: String, text: String) throws -> InspectResult {
        let data = try withUtf8(vaultPath) { vaultPtr, vaultLen in
            try withUtf8(relPath) { pathPtr, pathLen in
                try withUtf8(text) { textPtr, textLen in
                    try takeOwned(
                        agentnotes_ios_inspect_text_json(
                            vaultPtr,
                            vaultLen,
                            pathPtr,
                            pathLen,
                            textPtr,
                            textLen
                        )
                    )
                }
            }
        }
        try checkOK(data)
        return try decode(InspectResult.self, from: data)
    }

    // MARK: - Versions

    static func listVersions(versionsPath: String, relPath: String) throws -> ListVersionsResult {
        let data = try withUtf8(versionsPath) { versionsPtr, versionsLen in
            try withUtf8(relPath) { pathPtr, pathLen in
                try takeOwned(
                    agentnotes_ios_list_versions_json(
                        versionsPtr,
                        versionsLen,
                        pathPtr,
                        pathLen
                    )
                )
            }
        }
        try checkOK(data)
        return try decode(ListVersionsResult.self, from: data)
    }

    static func readVersion(versionsPath: String, versionPath: String) throws -> ReadVersionResult {
        let data = try withUtf8(versionsPath) { versionsPtr, versionsLen in
            try withUtf8(versionPath) { pathPtr, pathLen in
                try takeOwned(
                    agentnotes_ios_read_version_json(
                        versionsPtr,
                        versionsLen,
                        pathPtr,
                        pathLen
                    )
                )
            }
        }
        try checkOK(data)
        return try decode(ReadVersionResult.self, from: data)
    }

    // MARK: - Bindings

    /// Releases an opaque binding. Exposed so tests and callers outside the app module
    /// never have to import the C header.
    static func freeBinding(_ pointer: inout OpaquePointer?) {
        if let pointer {
            agentnotes_ios_binding_free(pointer)
        }
        pointer = nil
    }

    // MARK: - Plumbing

    private static func checkOK(_ data: Data) throws {
        guard let envelope = try? JSONDecoder().decode(Envelope.self, from: data) else {
            throw AgentNotesError.malformedResponse
        }
        guard envelope.ok else {
            let message = envelope.error ?? "Falha no núcleo do cofre."
            if envelope.conflict == true {
                throw AgentNotesError.conflict(message)
            }
            throw AgentNotesError.core(message)
        }
    }

    private static func decode<T: Decodable>(_ type: T.Type, from data: Data) throws -> T {
        do {
            return try JSONDecoder().decode(type, from: data)
        } catch {
            throw AgentNotesError.malformedResponse
        }
    }

    private static func takeOwned(_ cString: UnsafeMutablePointer<CChar>?) throws -> Data {
        guard let cString else {
            throw AgentNotesError.malformedResponse
        }
        defer { agentnotes_ios_string_free(cString) }
        return Data(String(cString: cString).utf8)
    }

    private static func withUtf8<R>(
        _ string: String,
        _ body: (UnsafePointer<UInt8>?, Int) throws -> R
    ) rethrows -> R {
        let utf8 = Array(string.utf8)
        if utf8.isEmpty {
            return try body(nil, 0)
        }
        return try utf8.withUnsafeBufferPointer { buffer in
            try body(buffer.baseAddress, buffer.count)
        }
    }
}
