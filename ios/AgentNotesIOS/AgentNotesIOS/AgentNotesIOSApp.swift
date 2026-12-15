import SwiftUI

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
        .task {
            await library.start()
        }
        .task(id: library.searchKey) {
            guard library.hasLoaded else { return }
            try? await Task.sleep(for: .milliseconds(240))
            guard !Task.isCancelled else { return }
            await library.refresh()
        }
        .onChange(of: scenePhase) { _, phase in
            if phase != .active {
                Task { await library.flushActiveEditor(recordVersion: true) }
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
