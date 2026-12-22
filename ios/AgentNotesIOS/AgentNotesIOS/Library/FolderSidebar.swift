import SwiftUI

struct FolderSidebar: View {
    @Bindable var library: LibraryModel

    @State private var showFolderPicker = false

    var body: some View {
        List {
            Section {
                filterRow(
                    title: "Todas as notas",
                    systemImage: "tray.full",
                    count: library.unfilteredCount,
                    isSelected: library.folderFilter == nil
                ) {
                    library.setFolder(nil)
                }
            } header: {
                Text(library.store.vaultName)
            } footer: {
                Text(library.store.vaultLocationDescription)
            }

            Section("Pastas") {
                if library.folders.isEmpty {
                    Text("Nenhuma pasta ainda")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(library.folders) { folder in
                        filterRow(
                            title: folder.path,
                            systemImage: "folder",
                            count: folder.count,
                            isSelected: library.folderFilter == folder.path
                        ) {
                            library.setFolder(folder.path)
                        }
                    }
                }
            }

            Section("Cofre") {
                Button {
                    showFolderPicker = true
                } label: {
                    Label("Abrir cofre…", systemImage: "folder")
                }
                if library.store.isExternal {
                    Button {
                        Task { await library.useLocalVault() }
                    } label: {
                        Label("Usar cofre local", systemImage: "iphone")
                    }
                }
                Button {
                    Task { await library.refresh() }
                } label: {
                    Label("Atualizar índice", systemImage: "arrow.clockwise")
                }
            }
        }
        .listStyle(.sidebar)
        .scrollContentBackground(.hidden)
        .background(AgentNotesTheme.sidebar)
        .navigationTitle("Agents Notes")
        .tint(AgentNotesTheme.accent)
        .sheet(isPresented: $showFolderPicker) {
            FolderPickerSheet { url in
                showFolderPicker = false
                Task { await library.openExternalVault(url) }
            } onCancel: {
                showFolderPicker = false
            }
        }
    }

    private func filterRow(
        title: String,
        systemImage: String,
        count: Int,
        isSelected: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Label(title, systemImage: systemImage)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 6)
                Text("\(count)")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
            .padding(.vertical, 2)
        }
        .buttonStyle(NotesRowButtonStyle())
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .listRowBackground(
            isSelected ? AgentNotesTheme.accent.opacity(0.16) : Color.clear
        )
    }
}
