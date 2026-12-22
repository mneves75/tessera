import SwiftUI
import UIKit

@main
@MainActor
struct AgentNotesIOSApp: App {
    @State private var library: LibraryModel

    init() {
        _library = State(initialValue: LibraryModel(store: VaultStore()))
    }

    var body: some Scene {
        WindowGroup {
            AgentNotesRootView(library: library)
        }
    }
}

struct AgentNotesRootView: View {
    @Bindable var library: LibraryModel

    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.scenePhase) private var scenePhase
    @State private var lastSearchedQuery = ""

    var body: some View {
        Group {
            if horizontalSizeClass == .compact {
                compactRoot
            } else {
                regularRoot
            }
        }
        .background(AgentNotesTheme.canvas)
        .tint(AgentNotesTheme.accent)
        // Here rather than on the editor: the editor leaves the screen as the note is trashed.
        .sensoryFeedback(.success, trigger: library.trashedNoteCount)
        .task {
            await library.start()
            lastSearchedQuery = library.query
        }
        .task(id: library.searchKey) {
            guard library.hasLoaded else { return }
            let queryChanged = library.query != lastSearchedQuery
            if queryChanged {
                try? await Task.sleep(for: .milliseconds(240))
                guard !Task.isCancelled else { return }
            }
            lastSearchedQuery = library.query
            await library.refresh()
        }
        .onChange(of: scenePhase) { _, phase in
            if phase != .active {
                let app = UIApplication.shared
                var bgTaskId: UIBackgroundTaskIdentifier = .invalid
                bgTaskId = app.beginBackgroundTask(withName: "AgentNotesFlush") {
                    if bgTaskId != .invalid {
                        app.endBackgroundTask(bgTaskId)
                        bgTaskId = .invalid
                    }
                }
                Task { @MainActor in
                    defer {
                        if bgTaskId != .invalid {
                            app.endBackgroundTask(bgTaskId)
                            bgTaskId = .invalid
                        }
                    }
                    _ = await library.flushActiveEditor(recordVersion: true)
                }
            }
        }
        .alert(
            "Erro no cofre",
            isPresented: Binding(
                get: { library.errorMessage != nil },
                set: { presented in
                    if !presented { library.clearError() }
                }
            )
        ) {
            Button("OK", role: .cancel) { library.clearError() }
        } message: {
            Text(library.errorMessage ?? "")
        }
    }

    private var compactRoot: some View {
        NavigationStack {
            NoteListView(library: library)
                .navigationDestination(
                    item: Binding(
                        get: { library.selectedPath },
                        set: { library.select($0) }
                    )
                ) { path in
                    NoteDetailPane(path: path, library: library)
                }
        }
    }

    private var regularRoot: some View {
        NavigationSplitView {
            FolderSidebar(library: library)
        } content: {
            NavigationStack {
                NoteListView(library: library)
            }
        } detail: {
            if let path = library.selectedPath {
                NavigationStack {
                    NoteDetailPane(path: path, library: library)
                }
            } else {
                ContentUnavailableView {
                    Label("Nenhuma nota selecionada", systemImage: "note.text")
                } description: {
                    Text("Escolha uma nota na lista ou crie uma nova para começar.")
                }
                .background(AgentNotesTheme.canvas)
            }
        }
    }
}
