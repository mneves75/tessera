import Foundation

/// Serializes every vault FFI call off the main actor and owns the opaque
/// `safe_save` bindings for notes that were read but not yet saved.
actor VaultEngine {
    let vaultPath: String
    let versionsPath: String

    private var bindings: [String: OpaquePointer] = [:]

    init(vaultPath: String, versionsPath: String) {
        self.vaultPath = vaultPath
        self.versionsPath = versionsPath
    }

    isolated deinit {
        for pointer in bindings.values {
            agentnotes_ios_binding_free(pointer)
        }
    }

    // MARK: - Vault

    func scan(query: String, folder: String) throws -> ScanResult {
        try AgentNotesBridge.scan(vaultPath: vaultPath, query: query, folder: folder)
    }

    @discardableResult
    func seedWelcomeNotes() throws -> SeedResult {
        try AgentNotesBridge.seedWelcome(vaultPath: vaultPath)
    }

    // MARK: - Notes

    func read(path: String) throws -> ReadNote {
        var slot: OpaquePointer?
        do {
            let note = try AgentNotesBridge.read(
                vaultPath: vaultPath,
                relPath: path,
                binding: &slot
            )
            closeBinding(for: path)
            bindings[path] = slot
            return note
        } catch {
            AgentNotesBridge.freeBinding(&slot)
            throw error
        }
    }

    func save(path: String, text: String, recordVersion: Bool) throws -> SaveNote {
        var slot = bindings[path]
        do {
            let saved = try AgentNotesBridge.save(
                vaultPath: vaultPath,
                versionsPath: recordVersion ? versionsPath : "",
                relPath: path,
                binding: &slot,
                text: text
            )
            bindings[path] = slot
            return saved
        } catch {
            // A conflict or I/O failure leaves the previous binding intact; keep it so the
            // reader can retry after deciding what to do.
            if let slot {
                bindings[path] = slot
            }
            throw error
        }
    }

    func inspect(path: String, text: String) throws -> InspectResult {
        try AgentNotesBridge.inspect(vaultPath: vaultPath, relPath: path, text: text)
    }

    func createNote(folder: String, title: String, initialText: String) throws -> CreateNoteResult {
        try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: folder,
            title: title,
            initialText: initialText
        )
    }

    func createFolder(relFolder: String) throws -> OkResult {
        try AgentNotesBridge.createFolder(vaultPath: vaultPath, relFolder: relFolder)
    }

    func renameNote(path: String, newTitle: String, rewriteWikilinks: Bool) throws -> RenameNoteResult {
        let result = try AgentNotesBridge.renameNote(
            vaultPath: vaultPath,
            relPath: path,
            newTitle: newTitle,
            rewriteWikilinks: rewriteWikilinks
        )
        closeBinding(for: path)
        return result
    }

    func trashNote(path: String) throws -> OkResult {
        let result = try AgentNotesBridge.trashNote(vaultPath: vaultPath, relPath: path)
        closeBinding(for: path)
        return result
    }

    func togglePin(path: String, pinned: Bool) throws -> OkResult {
        try AgentNotesBridge.togglePin(vaultPath: vaultPath, relPath: path, pinned: pinned)
    }

    func toggleExclude(path: String, excluded: Bool) throws -> OkResult {
        try AgentNotesBridge.toggleExclude(
            vaultPath: vaultPath,
            relPath: path,
            excluded: excluded
        )
    }

    // MARK: - Versions

    func listVersions(path: String) throws -> [VersionEntry] {
        try AgentNotesBridge.listVersions(versionsPath: versionsPath, relPath: path).versions
    }

    func readVersion(path: String) throws -> String {
        try AgentNotesBridge.readVersion(versionsPath: versionsPath, versionPath: path).text
    }

    // MARK: - Bindings

    /// Drops the revision guard so the next save overwrites whatever is on disk.
    func discardBinding(path: String) {
        closeBinding(for: path)
    }

    private func closeBinding(for path: String) {
        guard let pointer = bindings.removeValue(forKey: path) else { return }
        agentnotes_ios_binding_free(pointer)
    }
}
