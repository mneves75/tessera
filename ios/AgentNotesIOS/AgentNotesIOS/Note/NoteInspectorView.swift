import SwiftUI

struct NoteInspectorView: View {
    let model: NoteEditorModel
    @Bindable var library: LibraryModel
    let onNavigate: (String) -> Void
    let onClose: () -> Void

    @State private var pendingRestore: VersionEntry?
    @State private var showRestoreConfirmation = false
    @State private var actionError: String?

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private var titleLineLimit: Int {
        dynamicTypeSize.isAccessibilitySize ? 3 : 1
    }

    private var loadFailureMessage: String? {
        if case .failed(let message) = model.loadState {
            return message
        }
        return nil
    }

    var body: some View {
        List {
            if loadFailureMessage == nil {
                statsSection
                if !model.secrets.isEmpty {
                    secretsSection
                }
                linksSection
                backlinksSection
                outlineSection
                versionsSection
                vaultSection
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(AgentNotesTheme.surface)
        .overlay {
            if let loadFailureMessage {
                // The note never loaded, so there is nothing to inspect; a spinner here would never stop.
                ContentUnavailableView {
                    Label("Inspetor indisponível", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(loadFailureMessage)
                } actions: {
                    Button("Tentar novamente") {
                        Task { await model.reloadFromDisk() }
                    }
                    .buttonStyle(.borderedProminent)
                }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) { header }
        .confirmationDialog(
            "Restaurar esta versão?",
            isPresented: $showRestoreConfirmation,
            titleVisibility: .visible
        ) {
            Button("Restaurar") {
                restorePendingVersion()
            }
            Button("Cancelar", role: .cancel) {
                pendingRestore = nil
            }
        } message: {
            Text("O conteúdo atual será substituído pela versão escolhida e uma nova versão será gravada.")
        }
        .alert(
            "Não foi possível concluir",
            isPresented: Binding(
                get: { actionError != nil },
                set: { presented in
                    if !presented { actionError = nil }
                }
            )
        ) {
            Button("OK", role: .cancel) { actionError = nil }
        } message: {
            Text(actionError ?? "")
        }
    }

    /// Drawn here because the sheet an iPhone shows this in, opened from a pushed screen, never
    /// displays a navigation bar of its own.
    private var header: some View {
        // Side by side, or stacked when large text leaves no room for both.
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                headerTitle
                Spacer(minLength: 0)
                closeButton
            }
            VStack(alignment: .leading, spacing: 4) {
                headerTitle
                closeButton
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 6)
        .background(AgentNotesTheme.surface)
    }

    private var headerTitle: some View {
        Text("Inspetor")
            .font(.headline)
            .accessibilityAddTraits(.isHeader)
    }

    private var closeButton: some View {
        Button("Fechar", action: onClose)
            .frame(minWidth: 44, minHeight: 44)
            .contentShape(Rectangle())
    }

    // MARK: - Sections

    @ViewBuilder
    private var statsSection: some View {
        Section("Estatísticas") {
            if let stats = model.stats {
                LabeledContent("Palavras", value: "\(stats.words)")
                LabeledContent("Caracteres", value: "\(stats.chars)")
                LabeledContent("Linhas", value: "\(stats.lines)")
                LabeledContent("Leitura", value: "\(stats.readingMinutes) min")
            } else if model.loadState == .loading {
                ProgressView()
            } else {
                Text("Estatísticas indisponíveis.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private var secretsSection: some View {
        Section {
            ForEach(model.secrets, id: \.self) { finding in
                HStack {
                    Image(systemName: "lock.shield")
                        .foregroundStyle(AgentNotesTheme.ochre)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(finding.label)
                            .font(.subheadline.weight(.medium))
                        Text("Linha \(finding.line) · \(finding.kind)")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            Button(
                model.excluded ? "Reincluir nos agentes" : "Excluir dos agentes",
                systemImage: model.excluded ? "person.badge.plus" : "person.badge.minus"
            ) {
                Task {
                    do {
                        try await model.toggleExclusion()
                        await library.refresh()
                    } catch {
                        actionError = error.localizedDescription
                    }
                }
            }
        } header: {
            Label("Segredos", systemImage: "exclamationmark.shield")
        } footer: {
            Text("Valores nunca são exibidos. A detecção é local e não chama a rede.")
        }
    }

    private var linksSection: some View {
        Section("Links de saída") {
            if model.links.isEmpty {
                Text("Nenhum link [[…]] nesta nota.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(model.links, id: \.self) { link in
                    if let destination = link.resolvedPath {
                        Button {
                            onNavigate(destination)
                        } label: {
                            HStack(spacing: 8) {
                                Image(systemName: "link")
                                    .foregroundStyle(AgentNotesTheme.accent)
                                Text(link.display)
                                    .lineLimit(titleLineLimit)
                                    .multilineTextAlignment(.leading)
                                Spacer(minLength: 0)
                                Image(systemName: "chevron.forward")
                                    .font(.caption2)
                                    .foregroundStyle(.tertiary)
                                    .accessibilityHidden(true)
                            }
                        }
                        .buttonStyle(NotesRowButtonStyle())
                    } else {
                        HStack(spacing: 8) {
                            Image(systemName: "link.badge.plus")
                                .foregroundStyle(.secondary)
                            Text(link.display)
                                .foregroundStyle(.secondary)
                                .lineLimit(titleLineLimit)
                            Spacer(minLength: 0)
                            Text("sem nota")
                                .font(.caption2)
                                .foregroundStyle(.tertiary)
                        }
                    }
                }
            }
        }
    }

    private var backlinksSection: some View {
        Section("Backlinks") {
            if model.backlinks.isEmpty {
                Text("Nenhuma outra nota aponta para esta.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(model.backlinks, id: \.path) { backlink in
                    Button {
                        onNavigate(backlink.path)
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: "arrow.turn.down.left")
                                .foregroundStyle(AgentNotesTheme.accent)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(backlink.title)
                                    .font(.subheadline)
                                    .lineLimit(titleLineLimit)
                                    .multilineTextAlignment(.leading)
                                Text(backlink.folder.isEmpty ? "Raiz do cofre" : backlink.folder)
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: "chevron.forward")
                                .font(.caption2)
                                .foregroundStyle(.tertiary)
                                .accessibilityHidden(true)
                        }
                    }
                    .buttonStyle(NotesRowButtonStyle())
                }
            }
        }
    }

    private var outlineSection: some View {
        Section("Estrutura") {
            if model.headings.isEmpty {
                Text("Nenhum título Markdown.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(model.headings, id: \.self) { heading in
                    HStack(spacing: 8) {
                        Text(String(repeating: "#", count: Int(heading.level)))
                            .font(.caption.monospaced())
                            .foregroundStyle(AgentNotesTheme.accent)
                            .frame(width: 34, alignment: .leading)
                        Text(heading.text)
                            .font(heading.level == 1 ? .subheadline.weight(.semibold) : .subheadline)
                            .lineLimit(titleLineLimit)
                        Spacer(minLength: 0)
                        Text("L\(heading.line)")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.tertiary)
                    }
                    .padding(.leading, CGFloat(max(0, Int(heading.level) - 1)) * 6)
                }
            }
        }
    }

    private var versionsSection: some View {
        Section {
            if model.versions.isEmpty {
                Text("Nenhuma versão gravada ainda.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(model.versions) { version in
                    HStack(spacing: 10) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(version.savedDate, format: .dateTime.day().month(.abbreviated).hour().minute())
                                .font(.subheadline)
                            Text(
                                ByteCountFormatter.string(
                                    fromByteCount: Int64(version.bytes),
                                    countStyle: .file
                                )
                            )
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                        }
                        Spacer(minLength: 0)
                        Button("Restaurar") {
                            pendingRestore = version
                            showRestoreConfirmation = true
                        }
                        .font(.caption.weight(.semibold))
                        .buttonStyle(NotesChipButtonStyle())
                    }
                }
            }
            Button("Atualizar versões", systemImage: "arrow.clockwise") {
                Task { await model.loadVersions() }
            }
            .font(.footnote)
        } header: {
            Text("Versões")
        } footer: {
            Text("As versões ficam fora do cofre sincronizado e são gravadas ao salvar.")
        }
    }

    private var vaultSection: some View {
        Section("Cofre") {
            LabeledContent("Pasta") {
                Text(model.displayFolder)
                    .lineLimit(2)
                    .truncationMode(.middle)
            }
            LabeledContent("Caminho") {
                Text(model.path)
                    .lineLimit(2)
                    .truncationMode(.middle)
            }
            LabeledContent("Fixada", value: model.pinned ? "Sim" : "Não")
            LabeledContent("Agentes", value: model.excluded ? "Excluída" : "Permitida")
            LabeledContent("Salvamento", value: "safe_save atômico")
        }
    }

    private func restorePendingVersion() {
        guard let pendingRestore else { return }
        self.pendingRestore = nil
        Task {
            await model.restore(pendingRestore)
        }
    }
}
