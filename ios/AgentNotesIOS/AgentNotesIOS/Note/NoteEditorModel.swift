import Foundation
import Observation

@MainActor
@Observable
final class NoteEditorModel {
    enum LoadState: Equatable {
        case loading
        case loaded
        case failed(String)
    }

    enum SaveState: Equatable {
        case idle
        case saving
        case saved(Date)
        case failed(String)
    }

    let path: String
    private let engine: VaultEngine

    private(set) var title = ""
    private(set) var folder = ""
    private(set) var text = ""
    private(set) var lastPersistedText = ""
    private(set) var pinned = false
    private(set) var excluded = false
    private(set) var links: [WikiLink] = []
    private(set) var backlinks: [Backlink] = []
    private(set) var secrets: [SecretFinding] = []
    private(set) var headings: [Heading] = []
    private(set) var stats: NoteStats?
    private(set) var versions: [VersionEntry] = []
    private(set) var loadState: LoadState = .loading
    private(set) var saveState: SaveState = .idle
    private(set) var conflictMessage: String?

    @ObservationIgnored private var saveTask: Task<Void, Never>?
    @ObservationIgnored private var inspectTask: Task<Void, Never>?
    @ObservationIgnored private var inFlightSaveTask: Task<Bool, Never>?
    @ObservationIgnored private var loadGeneration: UInt64 = 0
    @ObservationIgnored private var lastVersionedText: String?
    @ObservationIgnored private var pendingRecordVersion = false

    init(path: String, engine: VaultEngine) {
        self.path = path
        self.engine = engine
    }

    deinit {
        saveTask?.cancel()
        inspectTask?.cancel()
    }

    var isDirty: Bool {
        text != lastPersistedText
    }

    private var isSaveFailed: Bool {
        if case .failed = saveState { return true }
        return false
    }

    var isLoaded: Bool {
        loadState == .loaded
    }

    var hasSecrets: Bool {
        !secrets.isEmpty
    }

    var displayFolder: String {
        folder.isEmpty ? "Raiz do cofre" : folder
    }

    // MARK: - Loading

    func load() async {
        saveTask?.cancel()
        inspectTask?.cancel()
        loadGeneration &+= 1
        let gen = loadGeneration
        loadState = .loading
        do {
            let note = try await engine.read(path: path)
            guard gen == loadGeneration else { return }
            title = note.title
            folder = note.folder
            text = note.text
            lastPersistedText = note.text
            lastVersionedText = note.text
            pinned = note.pinned
            excluded = note.excluded
            links = note.wikilinks
            backlinks = note.backlinks
            secrets = note.secrets
            headings = note.headings
            stats = note.stats
            conflictMessage = nil
            saveState = .idle
            loadState = .loaded
            await loadVersions()
        } catch {
            guard gen == loadGeneration else { return }
            loadState = .failed(error.localizedDescription)
        }
    }

    func reloadFromDisk() async {
        saveTask?.cancel()
        inspectTask?.cancel()
        _ = await inFlightSaveTask?.value
        await load()
    }

    // MARK: - Editing

    func updateText(_ newText: String) {
        guard newText != text, isLoaded else { return }
        text = newText
        scheduleAutosave()
        scheduleInspect()
    }

    @discardableResult
    func flush(recordVersion: Bool) async -> Bool {
        saveTask?.cancel()
        return await saveIfNeeded(recordVersion: recordVersion)
    }

    @discardableResult
    func saveIfNeeded(recordVersion: Bool) async -> Bool {
        while let active = inFlightSaveTask {
            pendingRecordVersion = pendingRecordVersion || recordVersion
            _ = await active.value
        }
        guard isLoaded else {
            return !isDirty
        }

        let needsVersionOnly = recordVersion && lastVersionedText != text
        let needsPendingVersion = pendingRecordVersion && lastVersionedText != text
        if !isDirty && !needsVersionOnly && !needsPendingVersion {
            let hadPendingVersion = pendingRecordVersion || recordVersion
            pendingRecordVersion = false
            if hadPendingVersion {
                await loadVersions()
            }
            return !isDirty && conflictMessage == nil && !isSaveFailed
        }

        var wantVersion = recordVersion || pendingRecordVersion
        pendingRecordVersion = false
        var lastSucceeded = await performSave(recordVersion: wantVersion)

        while lastSucceeded && (isDirty || (pendingRecordVersion && lastVersionedText != text)) {
            wantVersion = pendingRecordVersion
            pendingRecordVersion = false
            lastSucceeded = await performSave(recordVersion: wantVersion)
        }

        return lastSucceeded && !isDirty && conflictMessage == nil && !isSaveFailed
    }

    private func scheduleAutosave() {
        saveTask?.cancel()
        saveTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(650))
            guard !Task.isCancelled else { return }
            await self?.saveIfNeeded(recordVersion: false)
        }
    }

    private func performSave(recordVersion: Bool) async -> Bool {
        guard isLoaded, inFlightSaveTask == nil else { return false }
        let gen = loadGeneration
        let snapshot = text
        saveState = .saving
        let task = Task<Bool, Never> { @MainActor in
            do {
                let saved = try await engine.save(
                    path: path,
                    text: snapshot,
                    recordVersion: recordVersion
                )
                guard gen == loadGeneration else { return false }
                lastPersistedText = snapshot
                if recordVersion || saved.versionRecorded {
                    lastVersionedText = snapshot
                }
                links = saved.wikilinks
                secrets = saved.secrets
                headings = saved.headings
                stats = saved.stats
                saveState = .saved(.now)
                conflictMessage = nil
                if recordVersion || saved.versionRecorded {
                    await loadVersions()
                }
                return true
            } catch {
                guard gen == loadGeneration else { return false }
                saveState = .failed(error.localizedDescription)
                if let notesError = error as? AgentNotesError, notesError.isConflict {
                    conflictMessage = notesError.localizedDescription
                }
                return false
            }
        }
        inFlightSaveTask = task
        let succeeded = await task.value
        inFlightSaveTask = nil
        return succeeded
    }

    // MARK: - Live inspection

    private func scheduleInspect() {
        inspectTask?.cancel()
        inspectTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled else { return }
            await self?.inspectNow()
        }
    }

    private func inspectNow() async {
        guard isLoaded else { return }
        let gen = loadGeneration
        let snapshot = text
        do {
            let result = try await engine.inspect(path: path, text: snapshot)
            guard !Task.isCancelled, gen == loadGeneration, text == snapshot else { return }
            links = result.wikilinks
            secrets = result.secrets
            headings = result.headings
            stats = result.stats
        } catch {
            // Inspection is advisory; typing must keep working when it fails.
        }
    }

    // MARK: - Versions

    func loadVersions() async {
        do {
            versions = try await engine.listVersions(path: path)
        } catch {
            versions = []
        }
    }

    func restore(_ version: VersionEntry) async {
        do {
            let restored = try await engine.readVersion(path: version.path)
            updateText(restored)
            await flush(recordVersion: true)
        } catch {
            saveState = .failed(error.localizedDescription)
        }
    }

    // MARK: - Conflict recovery

    func overwriteConflict() async {
        _ = await inFlightSaveTask?.value
        await engine.discardBinding(path: path)
        conflictMessage = nil
        saveState = .idle
        _ = await saveIfNeeded(recordVersion: true)
    }

    // MARK: - Pin and exclusion

    func togglePin() async throws {
        _ = try await engine.togglePin(path: path, pinned: !pinned)
        pinned.toggle()
    }

    func toggleExclusion() async throws {
        _ = try await engine.toggleExclude(path: path, excluded: !excluded)
        excluded.toggle()
    }

    func clearConflict() {
        conflictMessage = nil
    }
}
