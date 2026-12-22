import SwiftUI

struct NoteListView: View {
    @Bindable var library: LibraryModel

    @State private var showNewNote = false
    @State private var showNewFolder = false
    @State private var showFolderPicker = false

    var body: some View {
        List {
            if !library.pinnedNotes.isEmpty {
                Section {
                    ForEach(library.pinnedNotes) { note in
                        noteButton(note)
                    }
                } header: {
                    Label("Fixadas", systemImage: "pin.fill")
                }
            }

            Section {
                ForEach(library.otherNotes) { note in
                    noteButton(note)
                }
            } header: {
                if library.pinnedNotes.isEmpty {
                    Text("Notas")
                } else {
                    Text("Outras notas")
                }
            } footer: {
                if !library.skipped.isEmpty {
                    Text("\(library.skipped.count) arquivo(s) ignorado(s) pelo índice.")
                }
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(AgentNotesTheme.canvas)
        .overlay {
            // First-load progress and failure sit over the empty list, so no row appears and
            // then vanishes above the notes.
            if !library.hasLoaded {
                if library.isLoading {
                    ProgressView("Indexando o cofre…")
                } else if let failure = library.loadFailure {
                    ContentUnavailableView {
                        Label("Não foi possível abrir o cofre", systemImage: "exclamationmark.triangle")
                    } description: {
                        Text(failure)
                    } actions: {
                        Button("Tentar novamente") {
                            Task { await library.refresh() }
                        }
                        .buttonStyle(.borderedProminent)
                    }
                }
            } else if library.notes.isEmpty && !library.isLoading {
                ContentUnavailableView {
                    Label(
                        library.isFiltering ? "Nenhuma nota encontrada" : "Cofre vazio",
                        systemImage: library.isFiltering ? "magnifyingglass" : "note.text"
                    )
                } description: {
                    Text(
                        library.isFiltering
                            ? "Ajuste a busca ou escolha outra pasta."
                            : "Crie a primeira nota para começar seu cofre."
                    )
                } actions: {
                    Button("Nova nota", systemImage: "square.and.pencil") {
                        showNewNote = true
                    }
                    .buttonStyle(.borderedProminent)
                }
            }
        }
        .searchable(
            text: $library.query,
            placement: .navigationBarDrawer(displayMode: .always),
            prompt: "Buscar por título ou conteúdo"
        )
        .navigationTitle("Notas")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                folderMenu
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button {
                    showNewNote = true
                } label: {
                    Label("Nova nota", systemImage: "square.and.pencil")
                }
                .accessibilityLabel("Nova nota")
                .keyboardShortcut("n", modifiers: .command)
            }
            ToolbarItem(placement: .topBarTrailing) {
                moreMenu
            }
        }
        .sheet(isPresented: $showNewNote) {
            NewNoteSheet(library: library)
        }
        .sheet(isPresented: $showNewFolder) {
            NewFolderSheet(library: library)
        }
        .sheet(isPresented: $showFolderPicker) {
            FolderPickerSheet { url in
                showFolderPicker = false
                Task { await library.openExternalVault(url) }
            } onCancel: {
                showFolderPicker = false
            }
        }
        .safeAreaInset(edge: .bottom) {
            HStack(spacing: 8) {
                Text(library.selectionCountLabel)
                    .lineLimit(1)
                Spacer(minLength: 8)
                if let lastRefresh = library.lastRefresh {
                    // Redrawn once a minute; a relative-style date would tick every second.
                    TimelineView(.everyMinute) { timeline in
                        Text("Atualizado \(lastRefresh.notesRelativeLabel(now: timeline.date))")
                            .lineLimit(1)
                    }
                }
            }
            .font(.caption.monospacedDigit())
            .foregroundStyle(.secondary)
            .padding(.horizontal, 20)
            .padding(.vertical, 8)
            .background(AgentNotesTheme.canvas)
            .overlay(alignment: .top) {
                Rectangle()
                    .fill(AgentNotesTheme.hairline)
                    .frame(height: 0.5)
            }
        }
    }

    private func noteButton(_ note: NoteSummary) -> some View {
        Button {
            library.select(note.path)
        } label: {
            NoteRow(note: note)
        }
        .buttonStyle(NotesRowButtonStyle())
        .accessibilityAddTraits(library.selectedPath == note.path ? .isSelected : [])
        .listRowBackground(
            library.selectedPath == note.path
                ? AgentNotesTheme.accent.opacity(0.14)
                : Color.clear
        )
    }

    private var folderMenu: some View {
        Menu {
            Button {
                library.setFolder(nil)
            } label: {
                Label("Todas as notas", systemImage: "tray.full")
            }
            if !library.folders.isEmpty {
                Divider()
                ForEach(library.folders) { folder in
                    Button {
                        library.setFolder(folder.path)
                    } label: {
                        Label("\(folder.path) (\(folder.count))", systemImage: "folder")
                    }
                }
            }
        } label: {
            Label(
                library.folderFilter?.split(separator: "/").last.map(String.init) ?? "Pastas",
                systemImage: "folder"
            )
        }
        .accessibilityLabel("Filtrar por pasta")
    }

    private var moreMenu: some View {
        Menu {
            Button("Nova pasta", systemImage: "folder.badge.plus") {
                showNewFolder = true
            }
            Button("Atualizar", systemImage: "arrow.clockwise") {
                Task { await library.refresh() }
            }
            Divider()
            Button("Abrir cofre…", systemImage: "folder") {
                showFolderPicker = true
            }
            if library.store.isExternal {
                Button("Usar cofre local", systemImage: "iphone") {
                    Task { await library.useLocalVault() }
                }
            }
        } label: {
            Label("Mais ações", systemImage: "ellipsis.circle")
        }
    }
}

struct NoteRow: View {
    let note: NoteSummary

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiateWithoutColor

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(note.title)
                    .font(AgentNotesTheme.titleFont)
                    .foregroundStyle(.primary)
                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 1)
                    .truncationMode(.middle)
                    .multilineTextAlignment(.leading)
                if note.pinned {
                    Image(systemName: "pin.fill")
                        .font(.caption2)
                        .foregroundStyle(AgentNotesTheme.accent)
                        .accessibilityLabel("Nota fixada")
                }
                Spacer(minLength: 0)
            }
            if !note.snippet.isEmpty {
                Text(note.snippet)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
            }
            metadataRow
        }
        .padding(.vertical, 4)
    }

    @ViewBuilder
    private var metadataRow: some View {
        Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) {
                        Label(note.displayFolder, systemImage: "folder")
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Text(note.modifiedDate.notesRelativeLabel())
                            .lineLimit(1)
                            .monospacedDigit()
                            .layoutPriority(1)
                    }
                    if note.hasSecrets || note.excluded {
                        HStack(spacing: 8) {
                            metadataBadges
                        }
                    }
                }
            } else {
                HStack(spacing: 8) {
                    Label(note.displayFolder, systemImage: "folder")
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Text(note.modifiedDate.notesRelativeLabel())
                        .lineLimit(1)
                        .monospacedDigit()
                        .layoutPriority(1)
                    Spacer(minLength: 0)
                    metadataBadges
                }
            }
        }
        .font(.caption2)
        .foregroundStyle(.secondary)
        .labelStyle(.titleAndIcon)
    }

    @ViewBuilder
    private var metadataBadges: some View {
        if note.hasSecrets {
            Label("Segredos", systemImage: "lock.shield")
                .lineLimit(1)
                .foregroundStyle(differentiateWithoutColor ? Color.primary : AgentNotesTheme.ochre)
                .accessibilityLabel("Possíveis segredos nesta nota")
        }
        if note.excluded {
            Label("Fora dos agentes", systemImage: "person.badge.minus")
                .lineLimit(1)
                .foregroundStyle(differentiateWithoutColor ? Color.primary : AgentNotesTheme.danger)
        }
    }
}
