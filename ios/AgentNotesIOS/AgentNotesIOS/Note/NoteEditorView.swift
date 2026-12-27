import SwiftUI
import UIKit

struct NoteDetailPane: View {
    let path: String
    @Bindable var library: LibraryModel

    @State private var model: NoteEditorModel?

    var body: some View {
        Group {
            if let model {
                NoteEditorView(model: model, library: library)
            } else {
                VStack(spacing: 12) {
                    ProgressView()
                    Text("Abrindo nota…")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(AgentNotesTheme.canvas)
            }
        }
        .task(id: path) {
            let editor = NoteEditorModel(path: path, engine: library.store.engine)
            model = editor
            library.activeEditor = editor
            await editor.load()
        }
        .onDisappear {
            if let model, library.activeEditor === model {
                library.activeEditor = nil
            }
        }
    }
}

struct NoteEditorView: View {
    enum EditorMode: String, CaseIterable, Identifiable {
        case edit
        case split
        case preview

        var id: String { rawValue }

        var label: String {
            switch self {
            case .edit: "Editar"
            case .split: "Dividir"
            case .preview: "Visualizar"
            }
        }

        var systemImage: String {
            switch self {
            case .edit: "square.and.pencil"
            case .split: "rectangle.split.2x1"
            case .preview: "doc.richtext"
            }
        }
    }

    @Bindable var model: NoteEditorModel
    @Bindable var library: LibraryModel

    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiateWithoutColor
    @State private var mode: EditorMode = .edit
    @State private var showInspector = false
    @State private var showRename = false
    @State private var showTrashConfirmation = false
    @State private var actionError: String?
    @State private var secretsBannerHeight: CGFloat = 0

    var body: some View {
        Group {
            switch model.loadState {
            case .loading:
                VStack(spacing: 12) {
                    ProgressView()
                    Text("Carregando \(model.title.isEmpty ? "nota" : model.title)…")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(AgentNotesTheme.canvas)

            case .failed(let message):
                ContentUnavailableView {
                    Label("Não foi possível abrir a nota", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(message)
                } actions: {
                    Button("Tentar novamente") {
                        Task { await model.reloadFromDisk() }
                    }
                    .buttonStyle(.borderedProminent)
                }
                .background(AgentNotesTheme.canvas)

            case .loaded:
                loadedBody
            }
        }
        .background {
            Button(effectiveMode == .preview ? "Editar nota" : "Visualizar nota") {
                mode = effectiveMode == .preview ? .edit : .preview
            }
            .keyboardShortcut("p", modifiers: [.command, .shift])
            .opacity(0)
            .frame(width: 0, height: 0)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
        .sensoryFeedback(trigger: model.saveState) { _, state in
            if case .failed = state {
                return .error
            }
            return nil
        }
        .navigationTitle(model.title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if model.isLoaded {
                ToolbarItem(placement: .topBarTrailing) {
                    modeMenu
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        showInspector.toggle()
                    } label: {
                        Label("Inspetor", systemImage: "sidebar.trailing")
                    }
                    .accessibilityLabel("Mostrar inspetor da nota")
                    .keyboardShortcut("i", modifiers: [.command, .option])
                }
                ToolbarItem(placement: .topBarTrailing) {
                    actionsMenu
                }
            }
        }
        .inspector(isPresented: $showInspector) {
            NoteInspectorView(
                model: model,
                library: library,
                onNavigate: { path in
                    showInspector = false
                    library.select(path)
                },
                onClose: { showInspector = false }
            )
        }
        .sheet(isPresented: $showRename) {
            RenameNoteSheet(
                library: library,
                path: model.path,
                currentTitle: model.title
            )
        }
        .confirmationDialog(
            "Mover para a Lixeira?",
            isPresented: $showTrashConfirmation,
            titleVisibility: .visible
        ) {
            Button("Mover para a Lixeira", role: .destructive) {
                moveToTrash()
            }
            Button("Cancelar", role: .cancel) {}
        } message: {
            Text("A nota vai para a pasta Trash do cofre e pode ser recuperada pelo app Arquivos.")
        }
        .alert(
            "Conflito de edição",
            isPresented: Binding(
                get: { model.conflictMessage != nil },
                set: { presented in
                    if !presented {
                        model.clearConflict()
                    }
                }
            )
        ) {
            Button("Recarregar do disco") {
                Task { await model.reloadFromDisk() }
            }
            Button("Manter minha versão", role: .destructive) {
                Task { await model.overwriteConflict() }
            }
            Button("Cancelar", role: .cancel) {
                model.clearConflict()
            }
        } message: {
            Text(model.conflictMessage ?? "")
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

    private var loadedBody: some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            // The banner arrives a moment after a secret is typed. Floating it over the top edge
            // keeps the text where it is; its height is reserved as top inset instead.
            .overlay(alignment: .top) {
                VStack(spacing: 0) {
                    if model.hasSecrets {
                        secretsBanner
                    }
                }
                .onGeometryChange(for: CGFloat.self) { proxy in
                    proxy.size.height
                } action: { height in
                    secretsBannerHeight = height
                }
            }
            .background(AgentNotesTheme.canvas)
        .safeAreaInset(edge: .bottom) {
            NoteEditorStatusBar(
                stats: model.stats,
                saveState: model.saveState,
                isDirty: model.isDirty
            )
        }
    }

    @ViewBuilder
    private var content: some View {
        switch effectiveMode {
        case .edit:
            MarkdownTextView(text: textBinding, topOverlayInset: secretsBannerHeight)
        case .preview:
            MarkdownPreviewView(text: model.text, topOverlayInset: secretsBannerHeight)
        case .split:
            HStack(spacing: 0) {
                MarkdownTextView(text: textBinding, topOverlayInset: secretsBannerHeight)
                Rectangle()
                    .fill(AgentNotesTheme.hairline)
                    .frame(width: 0.5)
                MarkdownPreviewView(text: model.text, topOverlayInset: secretsBannerHeight)
            }
        }
    }

    private var effectiveMode: EditorMode {
        if horizontalSizeClass == .compact, mode == .split {
            return .edit
        }
        return mode
    }

    private var availableModes: [EditorMode] {
        horizontalSizeClass == .compact ? [.edit, .preview] : EditorMode.allCases
    }

    private var textBinding: Binding<String> {
        Binding(
            get: { model.text },
            set: { model.updateText($0) }
        )
    }

    private var modeMenu: some View {
        Menu {
            Picker("Modo de exibição", selection: $mode) {
                ForEach(availableModes) { candidate in
                    Label(candidate.label, systemImage: candidate.systemImage)
                        .tag(candidate)
                }
            }
        } label: {
            Label("Modo de exibição", systemImage: effectiveMode.systemImage)
        }
        .accessibilityLabel("Modo de exibição: \(effectiveMode.label)")
    }

    private var actionsMenu: some View {
        Menu {
            Button("Salvar agora", systemImage: "square.and.arrow.down") {
                Task { await model.flush(recordVersion: true) }
            }
            .disabled(!model.isDirty)
            Button("Renomear…", systemImage: "character.cursor.ibeam") {
                showRename = true
            }
            Button(
                model.pinned ? "Desafixar" : "Fixar",
                systemImage: model.pinned ? "pin.slash" : "pin"
            ) {
                togglePin()
            }
            Button(
                model.excluded ? "Reincluir nos agentes" : "Excluir dos agentes",
                systemImage: model.excluded ? "person.badge.plus" : "person.badge.minus"
            ) {
                toggleExclusion()
            }
            Divider()
            Button("Mover para a Lixeira", systemImage: "trash", role: .destructive) {
                showTrashConfirmation = true
            }
        } label: {
            Label("Ações da nota", systemImage: "ellipsis.circle")
        }
    }

    private var secretsBanner: some View {
        // At accessibility sizes the button moves under the text instead of squeezing it.
        let layout = dynamicTypeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2))
            : AnyLayout(HStackLayout(alignment: .center, spacing: 10))
        return layout {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: "lock.shield")
                    .foregroundStyle(AgentNotesTheme.ochre)
                    .font(.title3)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(
                        model.secrets.count == 1
                            ? "Possível segredo nesta nota"
                            : "\(model.secrets.count) possíveis segredos nesta nota"
                    )
                    .font(.footnote.weight(.semibold))
                    Text(
                        model.excluded
                            ? "A nota está excluída dos agentes."
                            : "Detectado localmente; o valor não é exibido nem enviado a lugar algum."
                    )
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            Button(model.excluded ? "Reincluir" : "Excluir dos agentes") {
                toggleExclusion()
            }
            .font(.caption.weight(.semibold))
            .buttonStyle(NotesChipButtonStyle())
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 6)
        .background(AgentNotesTheme.ochre.opacity(0.14))
        .background(AgentNotesTheme.canvas)
        .overlay(alignment: .bottom) {
            Rectangle()
                .fill(AgentNotesTheme.hairline)
                .frame(height: 0.5)
        }
    }

    private func togglePin() {
        Task {
            do {
                try await model.togglePin()
                await library.refresh()
            } catch {
                actionError = error.localizedDescription
            }
        }
    }

    private func toggleExclusion() {
        Task {
            do {
                try await model.toggleExclusion()
                await library.refresh()
            } catch {
                actionError = error.localizedDescription
            }
        }
    }

    private func moveToTrash() {
        Task {
            do {
                try await library.trashNote(path: model.path)
                if library.selectedPath == model.path {
                    library.select(nil)
                }
            } catch {
                actionError = error.localizedDescription
            }
        }
    }
}

struct NoteEditorStatusBar: View {
    let stats: NoteStats?
    let saveState: NoteEditorModel.SaveState
    let isDirty: Bool

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiateWithoutColor

    var body: some View {
        VStack(spacing: 0) {
            Rectangle()
                .fill(AgentNotesTheme.hairline)
                .frame(height: 0.5)

            ViewThatFits(in: .horizontal) {
                regularLayout
                compactLayout
                ScrollView(.horizontal, showsIndicators: false) {
                    compactLayout
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .font(.caption.monospacedDigit())
            .foregroundStyle(.secondary)
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .background(.regularMaterial)
        }
        .accessibilityElement(children: .combine)
    }

    private var regularLayout: some View {
        HStack(spacing: 12) {
            if !dynamicTypeSize.isAccessibilitySize {
                reserved("00000 palavras", displaying: wordsText)
                reserved("000000 caract.", displaying: charsText)
                reserved("000 min", displaying: minutesText)
            }
            Spacer(minLength: 8)
            saveIndicator
        }
    }

    private var compactLayout: some View {
        HStack(spacing: 8) {
            if !dynamicTypeSize.isAccessibilitySize {
                reserved("00000P • 000 min", displaying: compactStatsText)
            }
            Spacer(minLength: 4)
            saveIndicator
        }
    }

    private var wordsText: String {
        stats.map { "\($0.words) palavras" } ?? "— palavras"
    }

    private var charsText: String {
        stats.map { "\($0.chars) caract." } ?? "— caract."
    }

    private var minutesText: String {
        stats.map { "\($0.readingMinutes) min" } ?? "— min"
    }

    private var compactStatsText: String {
        stats.map { "\($0.words)P • \($0.readingMinutes) min" } ?? "—P • — min"
    }

    private var saveInfo: (label: String, symbol: String, isError: Bool) {
        switch saveState {
        case .saving:
            return ("Salvando…", "arrow.triangle.2.circlepath", false)
        case .failed:
            return ("Falha ao salvar", "exclamationmark.triangle", true)
        case .saved:
            return ("Salvo", "checkmark.circle", false)
        case .idle:
            return isDirty
                ? ("Alterações não salvas", "circle.dashed", false)
                : ("Salvo no disco", "checkmark.circle", false)
        }
    }

    private var saveIndicator: some View {
        let info = saveInfo
        return HStack(spacing: 4) {
            Image(systemName: info.symbol)
                .frame(width: 14, alignment: .center)
            reserved("Alterações não salvas", displaying: info.label)
        }
        .foregroundStyle(info.isError ? (differentiateWithoutColor ? Color.primary : AgentNotesTheme.danger) : Color.secondary)
        .accessibilityLabel(info.label)
    }

    private func reserved(_ placeholder: String, displaying value: String) -> some View {
        Text(verbatim: placeholder)
            .lineLimit(1)
            .hidden()
            .accessibilityHidden(true)
            .overlay(alignment: .leading) {
                Text(verbatim: value)
                    .lineLimit(1)
            }
            .fixedSize()
    }
}
