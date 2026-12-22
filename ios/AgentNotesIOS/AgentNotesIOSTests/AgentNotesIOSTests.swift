import Foundation
import SwiftUI
import UIKit
import XCTest

@testable import AgentNotesIOS

final class AgentNotesIOSTests: XCTestCase {
    private var scratch: URL!

    override func setUpWithError() throws {
        #if targetEnvironment(simulator)
        // CoreSimulator leaves `Devices/<UDID>/data` group-writable, which safe_save's ancestor
        // guard rightly refuses for `.agentnotes`; a device container's ancestors are clean, and
        // the sticky `/private/tmp` passes the same guard.
        let base = URL(fileURLWithPath: "/private/tmp", isDirectory: true)
        #else
        let base = FileManager.default.temporaryDirectory
        #endif
        scratch = base
            .appendingPathComponent("agentnotes-ios-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        if let scratch {
            try? FileManager.default.removeItem(at: scratch)
        }
    }

    private var vaultURL: URL {
        scratch.appendingPathComponent("vault", isDirectory: true)
    }

    private var vaultPath: String {
        vaultURL.path(percentEncoded: false)
    }

    private var versionsPath: String {
        scratch.appendingPathComponent("versions", isDirectory: true).path(percentEncoded: false)
    }

    // MARK: - Vault

    func testSeedScanAndAccentInsensitiveSearch() throws {
        let seed = try AgentNotesBridge.seedWelcome(vaultPath: vaultPath)
        XCTAssertTrue(seed.ok)
        XCTAssertEqual(seed.createdNotes, 3)

        let secondSeed = try AgentNotesBridge.seedWelcome(vaultPath: vaultPath)
        XCTAssertEqual(secondSeed.createdNotes, 0)

        // Search covers bodies too, so each query names a word only one seed note holds.
        let privacidade = try AgentNotesBridge.scan(
            vaultPath: vaultPath,
            query: "privacidade",
            folder: ""
        )
        XCTAssertEqual(privacidade.notes.map(\.path), ["Projetos/Arquitetura Local.md"])
        XCTAssertFalse(privacidade.notes[0].snippet.isEmpty)

        // "edicao" without accents finds "Edição".
        let edicao = try AgentNotesBridge.scan(vaultPath: vaultPath, query: "edicao", folder: "")
        XCTAssertEqual(edicao.notes.map(\.title), ["Atalhos e Markdown"])

        let scoped = try AgentNotesBridge.scan(
            vaultPath: vaultPath,
            query: "",
            folder: "Projetos"
        )
        XCTAssertEqual(scoped.notes.map(\.path), ["Projetos/Arquitetura Local.md"])

        let all = try AgentNotesBridge.scan(vaultPath: vaultPath, query: "", folder: "")
        XCTAssertEqual(all.notes.count, 3)
        XCTAssertEqual(all.notes.first?.path, "Boas-vindas.md")
        XCTAssertTrue(all.notes.first?.pinned == true)
        XCTAssertTrue(all.folders.contains { $0.path == "Projetos" && $0.count == 1 })
    }

    func testCreateFolderAppearsEvenWhenEmpty() throws {
        _ = try AgentNotesBridge.createFolder(vaultPath: vaultPath, relFolder: "Pesquisa")
        let scan = try AgentNotesBridge.scan(vaultPath: vaultPath, query: "", folder: "")
        XCTAssertTrue(scan.folders.contains { $0.path == "Pesquisa" && $0.count == 0 })
    }

    // MARK: - Notes

    func testCreateReadSaveAndVersionRoundTrip() throws {
        _ = try AgentNotesBridge.seedWelcome(vaultPath: vaultPath)
        let created = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "Projetos",
            title: "Reunião Semanal",
            initialText: ""
        )
        XCTAssertEqual(created.path, "Projetos/Reunião Semanal.md")
        XCTAssertEqual(created.title, "Reunião Semanal")

        var binding: OpaquePointer?
        defer { AgentNotesBridge.freeBinding(&binding) }

        let note = try AgentNotesBridge.read(
            vaultPath: vaultPath,
            relPath: created.path,
            binding: &binding
        )
        XCTAssertNotNil(binding)
        XCTAssertEqual(note.text, "# Reunião Semanal\n\n")
        XCTAssertGreaterThan(note.stats.words, 0)
        XCTAssertGreaterThanOrEqual(note.stats.lines, 1)

        let body = "# Reunião Semanal\n\n- pauta\n- decisões\n"
        let saved = try AgentNotesBridge.save(
            vaultPath: vaultPath,
            versionsPath: versionsPath,
            relPath: created.path,
            binding: &binding,
            text: body
        )
        XCTAssertTrue(saved.versionRecorded)
        XCTAssertEqual(saved.savedBytes, body.utf8.count)
        XCTAssertGreaterThanOrEqual(saved.stats.words, 4)

        let versions = try AgentNotesBridge.listVersions(
            versionsPath: versionsPath,
            relPath: created.path
        )
        XCTAssertFalse(versions.versions.isEmpty)
        let restored = try AgentNotesBridge.readVersion(
            versionsPath: versionsPath,
            versionPath: versions.versions[0].path
        )
        XCTAssertEqual(restored.text, body)
    }

    func testExternalChangeIsReportedAsConflict() throws {
        let created = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "Conflito",
            initialText: "original\n"
        )

        var binding: OpaquePointer?
        defer { AgentNotesBridge.freeBinding(&binding) }

        _ = try AgentNotesBridge.read(
            vaultPath: vaultPath,
            relPath: created.path,
            binding: &binding
        )

        try Data("externo\n".utf8).write(
            to: vaultURL.appendingPathComponent(created.path)
        )

        XCTAssertThrowsError(
            try AgentNotesBridge.save(
                vaultPath: vaultPath,
                versionsPath: "",
                relPath: created.path,
                binding: &binding,
                text: "minha versão\n"
            )
        ) { error in
            guard let notesError = error as? AgentNotesError, notesError.isConflict else {
                return XCTFail("esperava conflito, recebeu \(error)")
            }
        }

        AgentNotesBridge.freeBinding(&binding)
        let reloaded = try AgentNotesBridge.read(
            vaultPath: vaultPath,
            relPath: created.path,
            binding: &binding
        )
        XCTAssertEqual(reloaded.text, "externo\n")
    }

    func testWikilinksBacklinksAndSecretsStayLocal() throws {
        let target = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "Notas",
            title: "Alvo",
            initialText: "# Alvo\n"
        )
        let sourceBody = """
        # Fonte

        Veja [[Alvo]] e [[Inexistente]].

        chave AKIAIOSFODNN7EXAMPLE
        """
        let source = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "Notas",
            title: "Fonte",
            initialText: sourceBody
        )

        var binding: OpaquePointer?
        defer { AgentNotesBridge.freeBinding(&binding) }

        let note = try AgentNotesBridge.read(
            vaultPath: vaultPath,
            relPath: source.path,
            binding: &binding
        )
        XCTAssertEqual(note.wikilinks.count, 2)
        XCTAssertEqual(note.wikilinks.first?.target, "Alvo")
        XCTAssertEqual(note.wikilinks.first?.resolvedPath, target.path)
        XCTAssertNil(note.wikilinks.last?.resolvedPath)
        XCTAssertEqual(note.secrets.count, 1)
        XCTAssertEqual(note.secrets.first?.kind, "aws_access_key")
        XCTAssertEqual(note.secrets.first?.label, "Chave de acesso AWS")
        XCTAssertFalse(note.secrets.contains { $0.label.contains("AKIA") })

        AgentNotesBridge.freeBinding(&binding)
        let backlinked = try AgentNotesBridge.read(
            vaultPath: vaultPath,
            relPath: target.path,
            binding: &binding
        )
        XCTAssertEqual(backlinked.backlinks.map(\.path), [source.path])
    }

    func testRenameRewritesWikilinksAndTrashMovesNote() throws {
        _ = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "Alvo",
            initialText: "# Alvo\n"
        )
        _ = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "Fonte",
            initialText: "Ver [[Alvo]]\n"
        )

        let renamed = try AgentNotesBridge.renameNote(
            vaultPath: vaultPath,
            relPath: "Alvo.md",
            newTitle: "Destino",
            rewriteWikilinks: true
        )
        XCTAssertEqual(renamed.path, "Destino.md")
        XCTAssertEqual(renamed.title, "Destino")
        XCTAssertEqual(renamed.rewrittenNotes, 1)

        var binding: OpaquePointer?
        defer { AgentNotesBridge.freeBinding(&binding) }
        let fonte = try AgentNotesBridge.read(
            vaultPath: vaultPath,
            relPath: "Fonte.md",
            binding: &binding
        )
        XCTAssertTrue(fonte.text.contains("[[Destino]]"))

        _ = try AgentNotesBridge.trashNote(vaultPath: vaultPath, relPath: "Destino.md")
        XCTAssertFalse(
            FileManager.default.fileExists(atPath: vaultURL.appendingPathComponent("Destino.md").path)
        )
        XCTAssertTrue(
            FileManager.default.fileExists(
                atPath: vaultURL.appendingPathComponent("Trash/Destino.md").path
            )
        )
    }

    func testPinAndAgentExclusionPersistInHiddenState() throws {
        let created = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "Sensível",
            initialText: "conteúdo\n"
        )

        _ = try AgentNotesBridge.togglePin(vaultPath: vaultPath, relPath: created.path, pinned: true)
        _ = try AgentNotesBridge.toggleExclude(
            vaultPath: vaultPath,
            relPath: created.path,
            excluded: true
        )

        let scan = try AgentNotesBridge.scan(vaultPath: vaultPath, query: "", folder: "")
        let summary = try XCTUnwrap(scan.notes.first { $0.path == created.path })
        XCTAssertTrue(summary.pinned)
        XCTAssertTrue(summary.excluded)
        XCTAssertEqual(scan.notes.first?.path, created.path)

        let state = vaultURL.appendingPathComponent(".agentnotes")
        XCTAssertTrue(FileManager.default.fileExists(atPath: state.appendingPathComponent("pins.json").path))
        XCTAssertTrue(
            FileManager.default.fileExists(
                atPath: state.appendingPathComponent("agent-exclude.json").path
            )
        )

        _ = try AgentNotesBridge.togglePin(vaultPath: vaultPath, relPath: created.path, pinned: false)
        _ = try AgentNotesBridge.toggleExclude(
            vaultPath: vaultPath,
            relPath: created.path,
            excluded: false
        )
        let cleared = try AgentNotesBridge.scan(vaultPath: vaultPath, query: "", folder: "")
        let clearedSummary = try XCTUnwrap(cleared.notes.first { $0.path == created.path })
        XCTAssertFalse(clearedSummary.pinned)
        XCTAssertFalse(clearedSummary.excluded)
    }

    func testInspectUsesUnsavedTextWithoutTouchingDisk() throws {
        let created = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "Rascunho",
            initialText: "salvo\n"
        )
        let draft = "# Rascunho\n\n[[Alvo]]\n\ntoken ghp_abcdefghijklmnopqrstuvwxyz0123456789\n"
        let inspected = try AgentNotesBridge.inspect(
            vaultPath: vaultPath,
            relPath: created.path,
            text: draft
        )
        XCTAssertEqual(inspected.secrets.first?.kind, "github_token")
        XCTAssertEqual(inspected.headings.first?.text, "Rascunho")
        XCTAssertEqual(inspected.wikilinks.count, 1)

        let onDisk = try String(
            contentsOf: vaultURL.appendingPathComponent(created.path),
            encoding: .utf8
        )
        XCTAssertEqual(onDisk, "salvo\n")
    }

    // MARK: - Safety

    func testTraversalSymlinkAndHiddenPathsAreRejected() throws {
        _ = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "Legítima",
            initialText: "ok\n"
        )

        var binding: OpaquePointer?
        defer { AgentNotesBridge.freeBinding(&binding) }

        XCTAssertThrowsError(
            try AgentNotesBridge.read(
                vaultPath: vaultPath,
                relPath: "../fora.md",
                binding: &binding
            )
        )
        XCTAssertThrowsError(
            try AgentNotesBridge.read(
                vaultPath: vaultPath,
                relPath: ".agentnotes/pins.json",
                binding: &binding
            )
        )
        XCTAssertThrowsError(
            try AgentNotesBridge.read(
                vaultPath: vaultPath,
                relPath: "Trash/Legítima.md",
                binding: &binding
            )
        )

        let outside = scratch.appendingPathComponent("outside", isDirectory: true)
        try FileManager.default.createDirectory(at: outside, withIntermediateDirectories: true)
        try Data("fora\n".utf8).write(to: outside.appendingPathComponent("fora.md"))
        try FileManager.default.createSymbolicLink(
            at: vaultURL.appendingPathComponent("atalho"),
            withDestinationURL: outside
        )
        XCTAssertThrowsError(
            try AgentNotesBridge.read(
                vaultPath: vaultPath,
                relPath: "atalho/fora.md",
                binding: &binding
            )
        )
    }

    func testVaultEngineReadFailurePreservesBinding() async throws {
        let versionsURL = scratch.appendingPathComponent("versions", isDirectory: true)
        let engine = VaultEngine(
            vaultPath: vaultPath,
            versionsPath: versionsURL.path(percentEncoded: false)
        )
        _ = try await engine.createNote(folder: "", title: "Preservada", initialText: "Inicial\n")
        let initial = try await engine.read(path: "Preservada.md")
        XCTAssertEqual(initial.text, "Inicial\n")

        let noteURL = vaultURL.appendingPathComponent("Preservada.md")
        try FileManager.default.setAttributes([.posixPermissions: 0o000], ofItemAtPath: noteURL.path)
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: noteURL.path)
        }

        do {
            _ = try await engine.read(path: "Preservada.md")
            XCTFail("Expected unreadable file to throw")
        } catch {
            // Expected permission error on chmod 000 note.
        }

        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: noteURL.path)
        let saved = try await engine.save(path: "Preservada.md", text: "Atualizada\n", recordVersion: false)
        XCTAssertTrue(saved.ok)
        let reread = try await engine.read(path: "Preservada.md")
        XCTAssertEqual(reread.text, "Atualizada\n")
    }

    @MainActor
    func testNoteEditorModelFlushRecordsVersionAfterAutosaveAndRecoversConflict() async throws {
        let versionsURL = scratch.appendingPathComponent("versions", isDirectory: true)
        let engine = VaultEngine(
            vaultPath: vaultPath,
            versionsPath: versionsURL.path(percentEncoded: false)
        )
        _ = try await engine.createNote(folder: "", title: "Fluxo", initialText: "v1\n")

        let editor = NoteEditorModel(path: "Fluxo.md", engine: engine)
        await editor.load()
        XCTAssertTrue(editor.isLoaded)

        editor.updateText("v2\n")
        let autosaved = await editor.saveIfNeeded(recordVersion: false)
        XCTAssertTrue(autosaved)
        XCTAssertFalse(editor.isDirty)
        XCTAssertEqual(editor.versions.count, 0)

        let flushed = await editor.flush(recordVersion: true)
        XCTAssertTrue(flushed)
        XCTAssertEqual(editor.versions.count, 1)

        let noteURL = vaultURL.appendingPathComponent("Fluxo.md")
        try Data("externo\n".utf8).write(to: noteURL)
        editor.updateText("conflito\n")

        let blocked = await editor.flush(recordVersion: true)
        XCTAssertFalse(blocked)
        XCTAssertNotNil(editor.conflictMessage)

        await editor.reloadFromDisk()
        XCTAssertEqual(editor.text, "externo\n")
        XCTAssertNil(editor.conflictMessage)
        XCTAssertFalse(editor.isDirty)

        try Data("externo2\n".utf8).write(to: noteURL)
        editor.updateText("meu-texto\n")
        let blockedBeforeOverwrite = await editor.flush(recordVersion: true)
        XCTAssertFalse(blockedBeforeOverwrite)
        await editor.overwriteConflict()
        XCTAssertNil(editor.conflictMessage)
        XCTAssertFalse(editor.isDirty)
        let finalNote = try await engine.read(path: "Fluxo.md")
        XCTAssertEqual(finalNote.text, "meu-texto\n")
    }

    @MainActor
    func testLibraryModelAbortsSwitchRenameTrashWhenFlushFails() async throws {
        let suite = "com.agentnotes.ios.tests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let versionsURL = scratch.appendingPathComponent("versions", isDirectory: true)
        let store = VaultStore(
            defaults: defaults,
            localVaultURL: vaultURL,
            versionsURL: versionsURL
        )
        let library = LibraryModel(store: store)

        _ = try await store.engine.createNote(folder: "", title: "Primeira", initialText: "A\n")
        _ = try await store.engine.createNote(folder: "", title: "Segunda", initialText: "B\n")
        await library.refresh()

        let selected = await library.selectNote("Primeira.md")
        XCTAssertTrue(selected)
        let editor = NoteEditorModel(path: "Primeira.md", engine: store.engine)
        library.activeEditor = editor
        await editor.load()
        XCTAssertTrue(editor.isLoaded)

        try Data("conflito externo\n".utf8).write(to: vaultURL.appendingPathComponent("Primeira.md"))
        editor.updateText("alteração local\n")

        let switched = await library.selectNote("Segunda.md")
        XCTAssertFalse(switched)
        XCTAssertEqual(library.selectedPath, "Primeira.md")

        do {
            _ = try await library.renameNote(path: "Primeira.md", to: "Renomeada", rewriteWikilinks: false)
            XCTFail("Expected rename to abort when flush fails")
        } catch {
            // Expected flush failure.
        }

        do {
            try await library.trashNote(path: "Primeira.md")
            XCTFail("Expected trash to abort when flush fails")
        } catch {
            // Expected flush failure.
        }

        let otherVault = scratch.appendingPathComponent("externo", isDirectory: true)
        try FileManager.default.createDirectory(at: otherVault, withIntermediateDirectories: true)
        await library.openExternalVault(otherVault)
        XCTAssertEqual(library.selectedPath, "Primeira.md")
        XCTAssertTrue(library.activeEditor === editor)
        XCTAssertFalse(store.isExternal)
    }

    // MARK: - Explicit State Machines & Layout Stability

    @MainActor
    func testNoteEditorFlushPersistsEditTypedWhileSaveIsInFlight() async throws {
        let versionsDir = scratch.appendingPathComponent("versions", isDirectory: true)
        try FileManager.default.createDirectory(at: versionsDir, withIntermediateDirectories: true)
        _ = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "Fluxo",
            initialText: "v0\n"
        )
        let engine = VaultEngine(vaultPath: vaultPath, versionsPath: versionsPath)
        let model = NoteEditorModel(path: "Fluxo.md", engine: engine)
        await model.load()
        XCTAssertTrue(model.isLoaded)

        model.updateText("v1\n")
        async let firstSave: Bool = model.saveIfNeeded(recordVersion: false)
        await Task.yield()
        model.updateText("v2 during save\n")
        let flushed = await model.flush(recordVersion: false)
        let firstOk = await firstSave
        XCTAssertTrue(flushed)
        XCTAssertTrue(firstOk)

        XCTAssertFalse(model.isDirty)
        let onDisk = try String(
            contentsOf: vaultURL.appendingPathComponent("Fluxo.md"),
            encoding: .utf8
        )
        XCTAssertEqual(onDisk, "v2 during save\n")
    }

    @MainActor
    func testNoteEditorReloadAndStaleInspectDoNotClobberNewerEdits() async throws {
        let versionsDir = scratch.appendingPathComponent("versions", isDirectory: true)
        try FileManager.default.createDirectory(at: versionsDir, withIntermediateDirectories: true)
        _ = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "Inspecao",
            initialText: "# Titulo Inicial\n"
        )
        let engine = VaultEngine(vaultPath: vaultPath, versionsPath: versionsPath)
        let model = NoteEditorModel(path: "Inspecao.md", engine: engine)
        await model.load()

        async let staleInspect: Void = model.inspectNow()
        model.updateText("# Novo Titulo\n\n[[Destino]]\n")
        await staleInspect
        await model.inspectNow()

        XCTAssertEqual(model.headings.first?.text, "Novo Titulo")
        XCTAssertEqual(model.links.first?.target, "Destino")

        await model.reloadFromDisk()
        XCTAssertEqual(model.text, "# Titulo Inicial\n")
        XCTAssertEqual(model.headings.first?.text, "Titulo Inicial")
    }

    @MainActor
    func testLibraryModelOutOfOrderRefreshAndSelectionFlushBeforeMutation() async throws {
        let suite = "com.agentnotes.ios.tests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let versionsDir = scratch.appendingPathComponent("versions", isDirectory: true)
        try FileManager.default.createDirectory(at: versionsDir, withIntermediateDirectories: true)
        _ = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "Alfa",
            initialText: "# Alfa\nalpha-token\n"
        )
        _ = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "Beta",
            initialText: "# Beta\nbeta-token\n"
        )
        let store = VaultStore(defaults: defaults, localVaultURL: vaultURL, versionsURL: versionsDir)
        let library = LibraryModel(store: store)
        await library.start()

        library.select("Alfa.md")
        let editor = NoteEditorModel(path: "Alfa.md", engine: store.engine)
        await editor.load()
        library.activeEditor = editor
        editor.updateText("# Alfa\neditado antes de mover\n")

        // Switch selection and immediately run a vault mutation; mutation must flush pending edit first.
        library.select("Beta.md")
        let renamed = try await library.renameNote(path: "Alfa.md", to: "Alfa Renovada", rewriteWikilinks: false)
        XCTAssertEqual(renamed, "Alfa Renovada.md")
        let onDisk = try String(
            contentsOf: vaultURL.appendingPathComponent("Alfa Renovada.md"),
            encoding: .utf8
        )
        XCTAssertEqual(onDisk, "# Alfa\neditado antes de mover\n")

        // Rapid query transitions settle cleanly on the latest query.
        library.setQuery("alpha-token")
        async let staleRefresh: Void = library.refresh()
        library.setQuery("beta-token")
        await library.refresh()
        await staleRefresh
        XCTAssertEqual(library.notes.map(\.path), ["Beta.md"])
    }

    @MainActor
    func testNoteEditorStatusBarKeepsConstantHeightAcrossWidthsTypesAndStates() {
        let states: [(NoteStats?, NoteEditorModel.SaveState, Bool)] = [
            (nil, .idle, false),
            (NoteStats(lines: 1, words: 1, chars: 5, readingMinutes: 0), .saving, true),
            (NoteStats(lines: 420, words: 12_345, chars: 98_765, readingMinutes: 62), .saved(.now), false),
            (NoteStats(lines: 9999, words: 99_999, chars: 999_999, readingMinutes: 500), .failed("Erro"), true),
        ]
        for width in [320.0, 390.0, 1024.0] {
            for typeSize in [DynamicTypeSize.large, .accessibility3] {
                let proposal = CGSize(width: width, height: 1000)
                let sizes = states.map { stats, saveState, isDirty in
                    UIHostingController(
                        rootView: NoteEditorStatusBar(
                            stats: stats,
                            saveState: saveState,
                            isDirty: isDirty
                        )
                        .dynamicTypeSize(typeSize)
                    ).sizeThatFits(in: proposal)
                }
                let baseline = sizes[0]
                for (idx, size) in sizes.enumerated() {
                    let context = "width=\(width) type=\(typeSize) state=\(idx)"
                    XCTAssertEqual(size.height, baseline.height, accuracy: 0.5, context)
                    XCTAssertLessThanOrEqual(size.width, width, context)
                }
            }
        }
    }

    @MainActor
    func testNoteEditorFlushWithRecordVersionVersionsConcurrentEdit() async throws {
        let versionsDir = scratch.appendingPathComponent("versions", isDirectory: true)
        try FileManager.default.createDirectory(at: versionsDir, withIntermediateDirectories: true)
        _ = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "",
            title: "VersaoConcorrente",
            initialText: "v0\n"
        )
        let engine = VaultEngine(vaultPath: vaultPath, versionsPath: versionsPath)
        let model = NoteEditorModel(path: "VersaoConcorrente.md", engine: engine)
        await model.load()
        XCTAssertTrue(model.isLoaded)

        // Phase 1: autosave (unversioned) in flight on v1 while v2 is typed and flush(recordVersion: true) drains it.
        model.updateText("v1\n")
        async let autosave: Bool = model.saveIfNeeded(recordVersion: false)
        await Task.yield()
        model.updateText("v2 during autosave\n")
        let flushedV2 = await model.flush(recordVersion: true)
        let autoOk = await autosave
        XCTAssertTrue(flushedV2)
        XCTAssertTrue(autoOk)
        XCTAssertFalse(model.isDirty)
        XCTAssertEqual(model.lastVersionedText, "v2 during autosave\n")

        let latestVersion = try XCTUnwrap(model.versions.first)
        let versionBody = try await engine.readVersion(path: latestVersion.path)
        XCTAssertEqual(versionBody, "v2 during autosave\n")

        // Phase 2: flush(recordVersion: true) keeps recordVersion sticky when v3 is typed mid-flight.
        model.updateText("v3 initial\n")
        async let versionedFlush: Bool = model.flush(recordVersion: true)
        await Task.yield()
        model.updateText("v3 during versioned flush\n")
        let flushedV3 = await versionedFlush
        XCTAssertTrue(flushedV3)
        XCTAssertFalse(model.isDirty)
        XCTAssertEqual(model.lastVersionedText, "v3 during versioned flush\n")

        let onDisk = try String(
            contentsOf: vaultURL.appendingPathComponent("VersaoConcorrente.md"),
            encoding: .utf8
        )
        XCTAssertEqual(onDisk, "v3 during versioned flush\n")
    }

    @MainActor
    func testLibraryModelFolderFilterChangePreservesDirtyActiveEditorSelection() async throws {
        let suite = "com.agentnotes.ios.tests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let versionsDir = scratch.appendingPathComponent("versions", isDirectory: true)
        try FileManager.default.createDirectory(at: versionsDir, withIntermediateDirectories: true)
        let noteA = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "PastaA",
            title: "NotaA",
            initialText: "# A\ninicial\n"
        )
        _ = try AgentNotesBridge.createNote(
            vaultPath: vaultPath,
            folder: "PastaB",
            title: "NotaB",
            initialText: "# B\noutro\n"
        )
        let store = VaultStore(defaults: defaults, localVaultURL: vaultURL, versionsURL: versionsDir)
        let library = LibraryModel(store: store)
        await library.start()

        library.select(noteA.path)
        let editor = NoteEditorModel(path: noteA.path, engine: store.engine)
        await editor.load()
        library.activeEditor = editor
        editor.updateText("# A\neditada antes do filtro\n")

        library.setFolder("PastaB")
        await library.refresh()

        XCTAssertEqual(library.selectedPath, noteA.path)
        XCTAssertTrue(editor.isDirty)
        let flushed = await editor.flush(recordVersion: false)
        XCTAssertTrue(flushed)
        let onDisk = try String(
            contentsOf: vaultURL.appendingPathComponent(noteA.path),
            encoding: .utf8
        )
        XCTAssertEqual(onDisk, "# A\neditada antes do filtro\n")
    }

    @MainActor
    func testLibraryModelFirstLoadFailureCanBeRetriedAndLaterFailuresKeepTheList() async throws {
        let suite = "com.agentnotes.ios.tests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let versionsDir = scratch.appendingPathComponent("versions", isDirectory: true)
        try FileManager.default.createDirectory(at: versionsDir, withIntermediateDirectories: true)

        // A regular file where the vault folder belongs makes the first scan fail.
        let vaultFile = scratch.appendingPathComponent("vault", isDirectory: false)
        try Data("not a folder".utf8).write(to: vaultFile)
        let store = VaultStore(defaults: defaults, localVaultURL: vaultURL, versionsURL: versionsDir)
        let library = LibraryModel(store: store)
        await library.start()
        XCTAssertFalse(library.hasLoaded)
        XCTAssertFalse(library.isLoading)
        XCTAssertNotNil(library.loadFailure, "the list must be able to say why it is empty")
        XCTAssertNil(library.errorMessage, "the retry state replaces the alert on a first load")

        // "Tentar novamente" once the cause is gone.
        try FileManager.default.removeItem(at: vaultFile)
        await library.refresh()
        XCTAssertTrue(library.hasLoaded)
        XCTAssertFalse(library.isLoading)
        XCTAssertNil(library.loadFailure)

        // With a list on screen, a failing refresh keeps it and reports through the alert.
        try FileManager.default.removeItem(at: vaultURL)
        try Data("not a folder".utf8).write(to: vaultFile)
        await library.refresh()
        XCTAssertTrue(library.hasLoaded)
        XCTAssertNil(library.loadFailure)
        XCTAssertNotNil(library.errorMessage)
    }

    @MainActor
    func testTheSecretsBannerNeverCoversTheCaret() throws {
        final class EditingTextView: UITextView {
            override var isFirstResponder: Bool { true }
        }
        let coordinator = MarkdownTextView(text: .constant("")).makeCoordinator()
        let view = EditingTextView(frame: CGRect(x: 0, y: 0, width: 320, height: 480))
        view.text = String(repeating: "linha\n", count: 200)
        view.layoutIfNeeded()
        view.selectedRange = NSRange(location: 0, length: 0)
        view.contentOffset = .zero
        coordinator.applyTopOverlayInset(60, to: view)
        let caret = view.caretRect(for: try XCTUnwrap(view.selectedTextRange).start)
        XCTAssertGreaterThanOrEqual(caret.minY - view.contentOffset.y, 60)
    }

    func testMarkdownPreviewKeepsBlocksApart() {
        let source = """
        # Título

        Primeiro parágrafo com **negrito**
        na mesma linha.

        Segundo parágrafo.

        - item a
        - item b
          - aninhado

        1. primeiro
        2. segundo

           continuação

        > citação

        ```
        let x = 1
        ```

        | A | B |
        |---|---|
        | 1 | 2 |
        """
        let blocks = MarkdownBlock.blocks(from: source)
        XCTAssertEqual(blocks.map(\.kind), [
            .heading(level: 1),
            .paragraph,
            .paragraph,
            .listItem(marker: "•", depth: 0),
            .listItem(marker: "•", depth: 0),
            .listItem(marker: "•", depth: 1),
            .listItem(marker: "1.", depth: 0),
            .listItem(marker: "2.", depth: 0),
            .listItem(marker: "", depth: 0),
            .quote,
            .code,
            .tableRow(isHeader: true),
            .tableRow(isHeader: false),
        ])
        XCTAssertEqual(blocks.map { String($0.content.characters) }, [
            "Título",
            "Primeiro parágrafo com negrito na mesma linha.",
            "Segundo parágrafo.",
            "item a",
            "item b",
            "aninhado",
            "primeiro",
            "segundo",
            "continuação",
            "citação",
            "let x = 1",
            "A  |  B",
            "1  |  2",
        ])
        XCTAssertEqual(blocks.map(\.id), Array(blocks.indices))
        XCTAssertEqual(blocks[1].content.runs.contains { $0.inlinePresentationIntent == .stronglyEmphasized }, true)
        XCTAssertTrue(MarkdownBlock.blocks(from: "").isEmpty)
    }
}
