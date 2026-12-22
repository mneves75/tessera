import Foundation
import Observation

@MainActor
@Observable
final class LibraryModel {
    let store: VaultStore

    var query = ""
    var folderFilter: String?
    private(set) var selectedPath: String?
    private(set) var notes: [NoteSummary] = []
    private(set) var folders: [FolderCount] = []
    private(set) var skipped: [SkippedNote] = []
    private(set) var unfilteredCount = 0
    private(set) var isLoading = false
    private(set) var hasLoaded = false
    private(set) var errorMessage: String?
    /// Why the vault has never been listed. Shown in place of the list with a retry, not as an alert.
    private(set) var loadFailure: String?
    private(set) var lastRefresh: Date?
    /// Counts notes moved to the trash, for feedback that outlives the editor that asked.
    private(set) var trashedNoteCount = 0

    /// Editor currently on screen, so switching notes or backgrounding the app flushes it.
    @ObservationIgnored var activeEditor: NoteEditorModel?
    @ObservationIgnored private var vaultGeneration: UInt64 = 0
    @ObservationIgnored private var refreshGeneration: UInt64 = 0
    @ObservationIgnored private var selectionTask: Task<Void, Never>?

    init(store: VaultStore) {
        self.store = store
    }

    var searchKey: String {
        "\(query)\u{1F}\(folderFilter ?? "")"
    }

    var pinnedNotes: [NoteSummary] {
        notes.filter(\.pinned)
    }

    var otherNotes: [NoteSummary] {
        notes.filter { !$0.pinned }
    }

    var selectedNote: NoteSummary? {
        guard let selectedPath else { return nil }
        return notes.first { $0.path == selectedPath }
    }

    var isFiltering: Bool {
        !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || folderFilter != nil
    }

    var selectionCountLabel: String {
        let total = isFiltering ? notes.count : unfilteredCount
        return total == 1 ? "1 nota" : "\(total) notas"
    }

    // MARK: - Lifecycle

    func start() async {
        await store.prepareLocalVaultIfNeeded()
        await refresh()
    }

    func refresh() async {
        refreshGeneration &+= 1
        let vGen = vaultGeneration
        let gen = refreshGeneration
        let currentQuery = query
        let currentFolder = folderFilter ?? ""
        let filtering = isFiltering
        if !hasLoaded {
            isLoading = true
        }
        do {
            let result = try await store.engine.scan(
                query: currentQuery,
                folder: currentFolder
            )
            guard !Task.isCancelled, gen == refreshGeneration, vGen == vaultGeneration else { return }
            notes = result.notes
            folders = result.folders
            skipped = result.skipped
            errorMessage = nil
            loadFailure = nil
            lastRefresh = .now
            if !filtering {
                unfilteredCount = result.notes.count
            }
            hasLoaded = true
            if let selectedPath, !notes.contains(where: { $0.path == selectedPath }) {
                if !filtering && !hasUnsavedActiveEditor(for: selectedPath) {
                    self.selectedPath = nil
                }
            }
        } catch {
            guard !Task.isCancelled, gen == refreshGeneration, vGen == vaultGeneration else { return }
            if hasLoaded {
                errorMessage = error.localizedDescription
            } else {
                loadFailure = error.localizedDescription
            }
        }
        if gen == refreshGeneration, vGen == vaultGeneration {
            isLoading = false
        }
    }

    func setQuery(_ value: String) {
        query = value
    }

    func setFolder(_ value: String?) {
        folderFilter = value
    }

    func select(_ path: String?) {
        guard path != selectedPath else { return }
        selectionTask?.cancel()
        if let current = selectedPath, hasUnsavedActiveEditor(for: current) {
            selectionTask = Task { @MainActor [weak self] in
                _ = await self?.selectNote(path)
            }
            return
        }
        let previous = selectedPath
        selectedPath = path
        if let editor = activeEditor, editor.path == previous {
            selectionTask = Task { @MainActor in
                _ = await editor.flush(recordVersion: true)
            }
        }
    }

    @discardableResult
    func selectNote(_ path: String?) async -> Bool {
        guard !Task.isCancelled else { return false }
        guard path != selectedPath else { return true }
        if let editor = activeEditor, editor.path == selectedPath {
            let saved = await editor.flush(recordVersion: true)
            guard !Task.isCancelled else { return false }
            guard saved else {
                if errorMessage == nil && editor.conflictMessage == nil {
                    errorMessage = "Não foi possível salvar a nota atual antes de trocar de nota."
                }
                return false
            }
        }
        selectedPath = path
        return true
    }

    @discardableResult
    func flushActiveEditor(recordVersion: Bool) async -> Bool {
        guard let editor = activeEditor else { return true }
        return await editor.flush(recordVersion: recordVersion)
    }

    private func isFailed(_ state: NoteEditorModel.SaveState) -> Bool {
        if case .failed = state { return true }
        return false
    }

    private func hasUnsavedActiveEditor(for path: String) -> Bool {
        guard let editor = activeEditor, editor.path == path else { return false }
        return editor.isDirty || editor.conflictMessage != nil || isFailed(editor.saveState)
    }

    private func ensureActiveEditorFlushed(recordVersion: Bool) async throws {
        await selectionTask?.value
        guard await flushActiveEditor(recordVersion: recordVersion) else {
            throw AgentNotesError.core(
                activeEditor?.conflictMessage ?? "Não foi possível salvar a nota atual antes de continuar."
            )
        }
    }

    // MARK: - Mutations

    @discardableResult
    func createNote(title: String, folder: String?) async throws -> NoteSummary? {
        try await ensureActiveEditorFlushed(recordVersion: false)
        let targetFolder = folder ?? folderFilter ?? ""
        let result = try await store.engine.createNote(
            folder: targetFolder,
            title: title,
            initialText: ""
        )
        await refresh()
        selectedPath = result.path
        return notes.first { $0.path == result.path }
    }

    func createFolder(named name: String) async throws {
        let parent = folderFilter.map { "\($0)/" } ?? ""
        _ = try await store.engine.createFolder(relFolder: parent + name)
        await refresh()
    }

    @discardableResult
    func renameNote(path: String, to newTitle: String, rewriteWikilinks: Bool) async throws -> String {
        try await ensureActiveEditorFlushed(recordVersion: false)
        let result = try await store.engine.renameNote(
            path: path,
            newTitle: newTitle,
            rewriteWikilinks: rewriteWikilinks
        )
        if activeEditor?.path == path {
            activeEditor = nil
        }
        await refresh()
        selectedPath = result.path
        return result.path
    }

    func trashNote(path: String) async throws {
        try await ensureActiveEditorFlushed(recordVersion: false)
        _ = try await store.engine.trashNote(path: path)
        if activeEditor?.path == path {
            activeEditor = nil
        }
        if selectedPath == path {
            selectedPath = nil
        }
        trashedNoteCount += 1
        await refresh()
    }

    func togglePin(_ note: NoteSummary) async throws {
        _ = try await store.engine.togglePin(path: note.path, pinned: !note.pinned)
        await refresh()
    }

    func toggleExclude(_ note: NoteSummary) async throws {
        _ = try await store.engine.toggleExclude(path: note.path, excluded: !note.excluded)
        await refresh()
    }

    // MARK: - Vault switching

    func openExternalVault(_ url: URL) async {
        await selectionTask?.value
        guard await flushActiveEditor(recordVersion: true) else {
            errorMessage = activeEditor?.conflictMessage ?? "Não foi possível salvar a nota atual antes de trocar de cofre."
            return
        }
        selectionTask?.cancel()
        do {
            try store.openExternalVault(url)
            activeEditor = nil
            selectedPath = nil
            resetForNewVault()
            await refresh()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func useLocalVault() async {
        await selectionTask?.value
        guard await flushActiveEditor(recordVersion: true) else {
            errorMessage = activeEditor?.conflictMessage ?? "Não foi possível salvar a nota atual antes de trocar de cofre."
            return
        }
        selectionTask?.cancel()
        activeEditor = nil
        selectedPath = nil
        store.useLocalVault()
        resetForNewVault()
        await store.prepareLocalVaultIfNeeded()
        await refresh()
    }

    private func resetForNewVault() {
        vaultGeneration &+= 1
        refreshGeneration &+= 1
        query = ""
        folderFilter = nil
        notes = []
        folders = []
        skipped = []
        unfilteredCount = 0
        hasLoaded = false
        isLoading = false
        loadFailure = nil
    }

    func present(error: Error) {
        errorMessage = error.localizedDescription
    }

    func clearError() {
        errorMessage = nil
    }
}
