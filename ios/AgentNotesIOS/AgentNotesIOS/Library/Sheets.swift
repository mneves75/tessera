import SwiftUI
import UniformTypeIdentifiers

struct NewNoteSheet: View {
    let library: LibraryModel

    @Environment(\.dismiss) private var dismiss
    @State private var title = ""
    @State private var folder = ""
    @State private var isCreating = false
    @State private var errorMessage: String?
    @FocusState private var titleFocused: Bool

    var body: some View {
        NavigationStack {
            Form {
                Section("Título") {
                    TextField("Nome da nota", text: $title)
                        .focused($titleFocused)
                        .submitLabel(.done)
                        .onSubmit(create)
                }
                Section("Pasta") {
                    Picker("Pasta de destino", selection: $folder) {
                        Text("Raiz do cofre").tag("")
                        ForEach(library.folders) { folder in
                            Text(folder.path).tag(folder.path)
                        }
                    }
                }
                if let errorMessage {
                    Section {
                        Text(errorMessage)
                            .foregroundStyle(AgentNotesTheme.danger)
                    }
                }
            }
            .navigationTitle("Nova nota")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancelar") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Criar", action: create)
                        .disabled(trimmedTitle.isEmpty || isCreating)
                }
            }
            .task {
                folder = library.folderFilter ?? ""
                titleFocused = true
            }
        }
    }

    private var trimmedTitle: String {
        title.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func create() {
        guard !trimmedTitle.isEmpty, !isCreating else { return }
        isCreating = true
        errorMessage = nil
        Task {
            do {
                _ = try await library.createNote(
                    title: trimmedTitle,
                    folder: folder.isEmpty ? nil : folder
                )
                dismiss()
            } catch {
                errorMessage = error.localizedDescription
                isCreating = false
            }
        }
    }
}

struct NewFolderSheet: View {
    let library: LibraryModel

    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var isCreating = false
    @State private var errorMessage: String?
    @FocusState private var nameFocused: Bool

    var body: some View {
        NavigationStack {
            Form {
                Section("Nome da pasta") {
                    TextField("Ex.: Projetos", text: $name)
                        .focused($nameFocused)
                        .submitLabel(.done)
                        .onSubmit(create)
                }
                Section {
                    Text(
                        library.folderFilter.map { "Dentro de \($0)." }
                            ?? "Na raiz do cofre."
                    )
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                }
                if let errorMessage {
                    Section {
                        Text(errorMessage)
                            .foregroundStyle(AgentNotesTheme.danger)
                    }
                }
            }
            .navigationTitle("Nova pasta")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancelar") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Criar", action: create)
                        .disabled(trimmedName.isEmpty || isCreating)
                }
            }
            .task {
                nameFocused = true
            }
        }
    }

    private var trimmedName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func create() {
        guard !trimmedName.isEmpty, !isCreating else { return }
        guard !trimmedName.contains("/") else {
            errorMessage = "O nome da pasta não pode conter “/”."
            return
        }
        isCreating = true
        errorMessage = nil
        Task {
            do {
                try await library.createFolder(named: trimmedName)
                dismiss()
            } catch {
                errorMessage = error.localizedDescription
                isCreating = false
            }
        }
    }
}

struct RenameNoteSheet: View {
    let library: LibraryModel
    let path: String
    let currentTitle: String

    @Environment(\.dismiss) private var dismiss
    @State private var title: String
    @State private var rewriteWikilinks = true
    @State private var isRenaming = false
    @State private var errorMessage: String?
    @FocusState private var titleFocused: Bool

    init(library: LibraryModel, path: String, currentTitle: String) {
        self.library = library
        self.path = path
        self.currentTitle = currentTitle
        _title = State(initialValue: currentTitle)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Novo título") {
                    TextField("Nome da nota", text: $title)
                        .focused($titleFocused)
                        .submitLabel(.done)
                        .onSubmit(rename)
                }
                Section {
                    Toggle("Atualizar links [[…]] no cofre", isOn: $rewriteWikilinks)
                } footer: {
                    Text("Links para o título antigo passam a apontar para o novo título.")
                }
                if let errorMessage {
                    Section {
                        Text(errorMessage)
                            .foregroundStyle(AgentNotesTheme.danger)
                    }
                }
            }
            .navigationTitle("Renomear nota")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancelar") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Renomear", action: rename)
                        .disabled(trimmedTitle.isEmpty || isRenaming)
                }
            }
            .task {
                titleFocused = true
            }
        }
    }

    private var trimmedTitle: String {
        title.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func rename() {
        guard !trimmedTitle.isEmpty, !isRenaming else { return }
        guard trimmedTitle != currentTitle else {
            dismiss()
            return
        }
        isRenaming = true
        errorMessage = nil
        Task {
            do {
                _ = try await library.renameNote(
                    path: path,
                    to: trimmedTitle,
                    rewriteWikilinks: rewriteWikilinks
                )
                dismiss()
            } catch {
                errorMessage = error.localizedDescription
                isRenaming = false
            }
        }
    }
}

/// Files-app folder picker used to open an external vault.
struct FolderPickerSheet: UIViewControllerRepresentable {
    let onPick: (URL) -> Void
    let onCancel: () -> Void

    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.folder], asCopy: false)
        picker.allowsMultipleSelection = false
        picker.shouldShowFileExtensions = true
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ uiViewController: UIDocumentPickerViewController, context: Context) {}

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    final class Coordinator: NSObject, UIDocumentPickerDelegate {
        private let onPick: (URL) -> Void
        private let onCancel: () -> Void

        init(_ parent: FolderPickerSheet) {
            self.onPick = parent.onPick
            self.onCancel = parent.onCancel
        }

        func documentPicker(
            _ controller: UIDocumentPickerViewController,
            didPickDocumentsAt urls: [URL]
        ) {
            guard let url = urls.first else { return }
            let onPick = onPick
            Task { @MainActor in
                onPick(url)
            }
        }

        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
            let onCancel = onCancel
            Task { @MainActor in
                onCancel()
            }
        }
    }
}
