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
    private(set) var lastRefresh: Date?

    /// Editor currently on screen, so switching notes or backgrounding the app flushes it.
    @ObservationIgnored var activeEditor: NoteEditorModel?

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
        if !hasLoaded {
            isLoading = true
        }
        do {
            let result = try await store.engine.scan(
                query: query,
                folder: folderFilter ?? ""
            )
            notes = result.notes
            folders = result.folders
            skipped = result.skipped
            errorMessage = nil
            lastRefresh = .now
            if !isFiltering {
                unfilteredCount = result.notes.count
            }
            hasLoaded = true
            if let selectedPath, !notes.contains(where: { $0.path == selectedPath }) {
                self.selectedPath = nil
            }
        } catch {
            errorMessage = error.localizedDescription
        }
        isLoading = false
    }

    func setQuery(_ value: String) {
        query = value
    }

    func setFolder(_ value: String?) {
        folderFilter = value
        Task { await refresh() }
    }

    func select(_ path: String?) {
        guard path != selectedPath else { return }
        let previous = selectedPath
        selectedPath = path
        if let editor = activeEditor, editor.path == previous {
            Task { await editor.flush(recordVersion: true) }
        }
    }

    func flushActiveEditor(recordVersion: Bool) async {
        await activeEditor?.flush(recordVersion: recordVersion)
    }

    // MARK: - Mutations

    @discardableResult
    func createNote(title: String, folder: String?) async throws -> NoteSummary? {
        await activeEditor?.flush(recordVersion: false)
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
        await activeEditor?.flush(recordVersion: false)
        let result = try await store.engine.renameNote(
            path: path,
            newTitle: newTitle,
            rewriteWikilinks: rewriteWikilinks
        )
        await refresh()
        selectedPath = result.path
        return result.path
    }

    func trashNote(path: String) async throws {
        await activeEditor?.flush(recordVersion: false)
        _ = try await store.engine.trashNote(path: path)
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
        await activeEditor?.flush(recordVersion: true)
        activeEditor = nil
        selectedPath = nil
        do {
            try store.openExternalVault(url)
            resetForNewVault()
            await refresh()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func useLocalVault() async {
        await activeEditor?.flush(recordVersion: true)
        activeEditor = nil
        selectedPath = nil
        store.useLocalVault()
        resetForNewVault()
        await store.prepareLocalVaultIfNeeded()
        await refresh()
    }

    private func resetForNewVault() {
        query = ""
        folderFilter = nil
        notes = []
        folders = []
        skipped = []
        unfilteredCount = 0
        hasLoaded = false
    }

    func present(error: Error) {
        errorMessage = error.localizedDescription
    }

    func clearError() {
        errorMessage = nil
    }
}
