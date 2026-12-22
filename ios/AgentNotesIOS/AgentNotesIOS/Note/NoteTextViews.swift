import SwiftUI
import UIKit

/// Serif Markdown editor backed by `UITextView`, keeping native selection, undo and
/// hardware keyboard behavior while the Rust core owns persistence.
struct MarkdownTextView: UIViewRepresentable {
    static let baseTopInset: CGFloat = 8

    @Binding var text: String
    /// Height of the banner floating over the top edge; reserved as extra top content inset.
    var topOverlayInset: CGFloat = 0
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.delegate = context.coordinator
        view.backgroundColor = .clear
        view.textColor = .label
        view.keyboardDismissMode = .interactive
        view.autocorrectionType = .yes
        view.spellCheckingType = .yes
        view.smartQuotesType = .no
        view.smartDashesType = .no
        view.smartInsertDeleteType = .no
        view.alwaysBounceVertical = true
        view.adjustsFontForContentSizeCategory = true
        view.textContainer.lineFragmentPadding = 0
        view.contentInset = UIEdgeInsets(top: Self.baseTopInset, left: 0, bottom: 44, right: 0)
        view.textContainerInset = UIEdgeInsets(top: 12, left: 20, bottom: 12, right: 20)
        view.accessibilityLabel = "Texto da nota"
        view.accessibilityHint = "Edite a nota em Markdown. O salvamento é automático."
        let font = AgentNotesTheme.editorFont(for: dynamicTypeSize)
        view.font = font
        let attrs = Self.attributes(for: font)
        view.typingAttributes = attrs
        view.attributedText = NSAttributedString(string: text, attributes: attrs)
        context.coordinator.applyTopOverlayInset(topOverlayInset, to: view)
        return view
    }

    func updateUIView(_ uiView: UITextView, context: Context) {
        context.coordinator.parent = self
        context.coordinator.applyTopOverlayInset(topOverlayInset, to: uiView)
        guard uiView.markedTextRange == nil else { return }
        let font = AgentNotesTheme.editorFont(for: dynamicTypeSize)
        let attrs = Self.attributes(for: font)
        let fontChanged = uiView.font != font
        if fontChanged {
            uiView.font = font
            uiView.typingAttributes = attrs
        }
        if uiView.text != text || fontChanged {
            let selection = uiView.selectedRange
            uiView.attributedText = NSAttributedString(string: text, attributes: attrs)
            uiView.typingAttributes = attrs
            let limit = (text as NSString).length
            let location = min(selection.location, limit)
            let length = min(selection.length, limit - location)
            uiView.selectedRange = NSRange(location: location, length: length)
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    private static func attributes(for font: UIFont?) -> [NSAttributedString.Key: Any] {
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineSpacing = 4
        paragraph.paragraphSpacing = 6
        return [
            .font: font ?? UIFont.preferredFont(forTextStyle: .body),
            .foregroundColor: UIColor.label,
            .paragraphStyle: paragraph,
        ]
    }

    @MainActor
    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: MarkdownTextView

        init(_ parent: MarkdownTextView) {
            self.parent = parent
        }

        func textViewDidChange(_ textView: UITextView) {
            parent.text = textView.text
        }

        func textViewDidEndEditing(_ textView: UITextView) {
            applyTopOverlayInset(parent.topOverlayInset, to: textView)
        }

        /// Reserves room for the banner floating over the top edge. While the note is being edited
        /// the room only grows, and the text moves only when the caret would be covered; it shrinks
        /// once editing ends. A view resting at the top follows the inset, so its first line stays
        /// visible.
        func applyTopOverlayInset(_ inset: CGFloat, to view: UITextView) {
            let target = MarkdownTextView.baseTopInset + inset
            let editing = view.isFirstResponder
            guard abs(view.contentInset.top - target) > 0.5,
                  !editing || target > view.contentInset.top else { return }
            let wasAtTop = view.contentOffset.y <= -view.adjustedContentInset.top + 0.5
            view.contentInset.top = target
            view.verticalScrollIndicatorInsets.top = inset
            let top = -view.adjustedContentInset.top
            if editing, let caret = view.selectedTextRange?.start {
                let caretTop = view.caretRect(for: caret).minY
                if caretTop.isFinite {
                    view.contentOffset.y = max(top, min(view.contentOffset.y, caretTop + top))
                }
            } else if wasAtTop {
                view.contentOffset.y = top
            }
        }
    }
}

/// One block of parsed Markdown. Foundation's parser marks paragraphs, headings and list items
/// with `presentationIntent` and puts no line break between them, so a single `Text` over the
/// whole result runs every block together.
struct MarkdownBlock: Identifiable, Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        case paragraph
        case heading(level: Int)
        /// `marker` is empty for the second and later paragraphs of one item.
        case listItem(marker: String, depth: Int)
        case quote
        case code
        case tableRow(isHeader: Bool)
        case rule
    }

    /// Position in the document.
    let id: Int
    let kind: Kind
    var content: AttributedString

    static func blocks(from markdown: String) -> [MarkdownBlock] {
        var options = AttributedString.MarkdownParsingOptions()
        options.interpretedSyntax = .full
        options.failurePolicy = .returnPartiallyParsedIfPossible
        guard let parsed = try? AttributedString(markdown: markdown, options: options) else {
            return markdown.isEmpty
                ? []
                : [MarkdownBlock(id: 0, kind: .paragraph, content: AttributedString(markdown))]
        }

        var blocks: [MarkdownBlock] = []
        var startedListItems: Set<Int> = []
        var currentTableRow: Int?
        for (intent, range) in parsed.runs[\.presentationIntent] {
            var content = AttributedString(parsed[range])
            var kind = Kind.paragraph
            var listItem: (ordinal: Int, identity: Int)?
            var innermostListIsOrdered = false
            var listDepth = 0
            var isQuoted = false
            var tableRow: (identity: Int, isHeader: Bool)?
            // Components run from the innermost block outwards.
            for component in intent?.components ?? [] {
                switch component.kind {
                case .header(let level):
                    kind = .heading(level: level)
                case .codeBlock:
                    kind = .code
                case .thematicBreak:
                    kind = .rule
                case .blockQuote:
                    isQuoted = true
                case .listItem(let ordinal):
                    if listItem == nil {
                        listItem = (ordinal, component.identity)
                    }
                case .orderedList:
                    if listDepth == 0 {
                        innermostListIsOrdered = true
                    }
                    listDepth += 1
                case .unorderedList:
                    listDepth += 1
                case .tableHeaderRow:
                    tableRow = (component.identity, true)
                case .tableRow:
                    tableRow = (component.identity, false)
                default:
                    break
                }
            }

            if let tableRow {
                if tableRow.identity == currentTableRow, var row = blocks.popLast() {
                    row.content += AttributedString("  |  ") + content
                    blocks.append(row)
                    continue
                }
                currentTableRow = tableRow.identity
                kind = .tableRow(isHeader: tableRow.isHeader)
            } else if kind == .paragraph, let listItem {
                let startsItem = startedListItems.insert(listItem.identity).inserted
                let marker = innermostListIsOrdered ? "\(listItem.ordinal)." : "•"
                kind = .listItem(marker: startsItem ? marker : "", depth: max(0, listDepth - 1))
            } else if kind == .paragraph, isQuoted {
                kind = .quote
            }
            if kind == .code, content.characters.last == "\n" {
                content.characters.removeLast()
            }
            blocks.append(MarkdownBlock(id: blocks.count, kind: kind, content: content))
        }
        return blocks
    }
}

/// Parses for the preview off the main actor, one note at a time. A request cancelled while it
/// waited its turn is skipped, so typing never piles up parses of text already replaced.
actor MarkdownPreviewParser {
    func blocks(from markdown: String) -> [MarkdownBlock]? {
        Task.isCancelled ? nil : MarkdownBlock.blocks(from: markdown)
    }
}

/// Read-only Markdown rendering using Foundation's parser, so no network code or
/// third-party Markdown engine is involved.
struct MarkdownPreviewView: View {
    let text: String
    /// Height of the banner floating over the top edge.
    var topOverlayInset: CGFloat = 0

    @State private var blocks: [MarkdownBlock] = []
    @State private var hasStarted = false
    @State private var parser = MarkdownPreviewParser()

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(blocks) { block in
                    blockView(block)
                        .padding(.top, spacing(above: block))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .textSelection(.enabled)
            .padding(.horizontal, 24)
            .padding(.vertical, 18)
        }
        .contentMargins(.top, topOverlayInset, for: .scrollContent)
        .background(AgentNotesTheme.canvas)
        // A note can come from anyone: its links open only web addresses, as on the Mac.
        .environment(\.openURL, OpenURLAction { url in
            ["http", "https"].contains(url.scheme?.lowercased()) ? .systemAction : .discarded
        })
        .task(id: text) {
            if hasStarted {
                // Beside the editor the text changes on every keystroke: parse after a pause.
                try? await Task.sleep(for: .milliseconds(250))
                guard !Task.isCancelled else { return }
            }
            hasStarted = true
            guard let parsed = await parser.blocks(from: text), !Task.isCancelled else { return }
            blocks = parsed
        }
    }

    @ViewBuilder
    private func blockView(_ block: MarkdownBlock) -> some View {
        switch block.kind {
        case .paragraph:
            prose(block.content)
        case .heading(let level):
            Text(block.content)
                .font(.system(headingStyle(level), design: .serif).weight(.semibold))
                .accessibilityAddTraits(.isHeader)
        case .listItem(let marker, let depth):
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(marker)
                    .font(AgentNotesTheme.proseFont)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .frame(minWidth: 18, alignment: .trailing)
                    .accessibilityHidden(marker == "•")
                prose(block.content)
            }
            .padding(.leading, CGFloat(depth) * 20)
        case .quote:
            prose(block.content)
                .padding(.leading, 14)
                .overlay(alignment: .leading) {
                    Rectangle()
                        .fill(AgentNotesTheme.accent)
                        .frame(width: 3)
                }
        case .code:
            Text(block.content)
                .font(.system(.callout, design: .monospaced))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
                .background(AgentNotesTheme.surface, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        case .tableRow(let isHeader):
            prose(block.content)
                .fontWeight(isHeader ? .semibold : .regular)
        case .rule:
            Rectangle()
                .fill(AgentNotesTheme.hairline)
                .frame(height: 1)
                .accessibilityHidden(true)
        }
    }

    private func prose(_ content: AttributedString) -> some View {
        Text(content)
            .font(AgentNotesTheme.proseFont)
            .lineSpacing(5)
    }

    private func headingStyle(_ level: Int) -> Font.TextStyle {
        switch level {
        case 1: .title
        case 2: .title2
        case 3: .title3
        default: .headline
        }
    }

    private func spacing(above block: MarkdownBlock) -> CGFloat {
        guard block.id > 0, blocks.indices.contains(block.id - 1) else { return 0 }
        switch (blocks[block.id - 1].kind, block.kind) {
        case (.listItem, .listItem), (.tableRow, .tableRow):
            return 6
        case (_, .heading):
            return 22
        default:
            return 12
        }
    }
}
