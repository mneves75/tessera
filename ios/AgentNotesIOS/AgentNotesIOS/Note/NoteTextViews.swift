import SwiftUI
import UIKit

/// Serif Markdown editor backed by `UITextView`, keeping native selection, undo and
/// hardware keyboard behavior while the Rust core owns persistence.
struct MarkdownTextView: UIViewRepresentable {
    @Binding var text: String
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
        view.contentInset = UIEdgeInsets(top: 8, left: 0, bottom: 44, right: 0)
        view.textContainerInset = UIEdgeInsets(top: 12, left: 20, bottom: 12, right: 20)
        view.accessibilityLabel = "Texto da nota"
        view.accessibilityHint = "Edite a nota em Markdown. O salvamento é automático."
        let font = AgentNotesTheme.editorFont(for: dynamicTypeSize)
        view.font = font
        let attrs = Self.attributes(for: font)
        view.typingAttributes = attrs
        view.attributedText = NSAttributedString(string: text, attributes: attrs)
        return view
    }

    func updateUIView(_ uiView: UITextView, context: Context) {
        context.coordinator.parent = self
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

    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: MarkdownTextView

        init(_ parent: MarkdownTextView) {
            self.parent = parent
        }

        func textViewDidChange(_ textView: UITextView) {
            parent.text = textView.text
        }
    }
}

/// Read-only Markdown rendering using Foundation's parser, so no network code or
/// third-party Markdown engine is involved.
struct MarkdownPreviewView: View {
    let text: String

    var body: some View {
        ScrollView {
            Text(attributed)
                .font(AgentNotesTheme.proseFont)
                .lineSpacing(5)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
                .padding(.horizontal, 24)
                .padding(.vertical, 18)
        }
        .background(AgentNotesTheme.canvas)
    }

    private var attributed: AttributedString {
        var options = AttributedString.MarkdownParsingOptions()
        options.interpretedSyntax = .full
        options.failurePolicy = .returnPartiallyParsedIfPossible
        return (try? AttributedString(markdown: text, options: options)) ?? AttributedString(text)
    }
}
