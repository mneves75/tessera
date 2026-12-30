import SwiftUI

// Banners float over the top of the editor, so each one paints an opaque canvas under its tint.

struct LosslessWarningBanner: View {
    let encoding: String
    let onRequestUnlock: () -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(TesseraTheme.amberWarning)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text("Read-Only Protection Active")
                    .font(.caption.weight(.semibold))
                Text("Lossy decode (\(encoding)). Original undecodable bytes are preserved.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button("Convert…", action: onRequestUnlock)
                .font(.caption.weight(.semibold))
                .buttonStyle(TesseraChipButtonStyle())
        }
        .padding(.leading, 14)
        .padding(.trailing, 8)
        .padding(.vertical, 4)
        .bannerSurface(tint: TesseraTheme.amberWarning.opacity(0.11))
    }
}

struct ErrorBanner: View {
    let message: String
    let onDismiss: () -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "xmark.octagon.fill")
                .foregroundStyle(TesseraTheme.crimsonDanger)
                .accessibilityHidden(true)
            Text(message)
                .font(.footnote)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 3)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button("Dismiss Error", systemImage: "xmark", action: onDismiss)
                .buttonStyle(TesseraIconButtonStyle())
        }
        .padding(.leading, 14)
        .padding(.trailing, 4)
        .padding(.vertical, 4)
        .bannerSurface(tint: TesseraTheme.crimsonDanger.opacity(0.11))
    }
}

struct StatusFeedbackBanner: View {
    let message: String
    let onDismiss: () -> Void
    @State private var hovering = false
    private enum Element: Hashable { case message, dismiss }
    @AccessibilityFocusState private var focused: Element?
    @FocusState private var dismissFocused: Bool

    private var paused: Bool { hovering || focused != nil || dismissFocused }

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "checkmark.circle.fill")
                .foregroundStyle(TesseraTheme.emeraldSuccess)
                .accessibilityHidden(true)
            Text(message)
                .font(.footnote)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityFocused($focused, equals: .message)
            Button("Dismiss Status", systemImage: "xmark", action: onDismiss)
                .buttonStyle(TesseraIconButtonStyle())
                .accessibilityFocused($focused, equals: .dismiss)
                .focused($dismissFocused)
        }
        .padding(.leading, 14)
        .padding(.trailing, 4)
        .padding(.vertical, 4)
        .bannerSurface(tint: TesseraTheme.emeraldSuccess.opacity(0.10))
        .onHover { hovering = $0 }
        .onAppear { AccessibilityNotification.Announcement(message).post() }
        .task(id: paused) {
            guard !paused else { return }
            try? await Task.sleep(for: .seconds(max(3, Double(message.count) / 15)))
            guard !Task.isCancelled else { return }
            onDismiss()
        }
    }
}

/// Regex errors from the find bar. They clear as soon as the pattern changes, so there is no dismiss control.
struct FindErrorBanner: View {
    let message: String

    var body: some View {
        Text(message)
            .font(.caption)
            .foregroundStyle(TesseraTheme.crimsonDanger)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .bannerSurface(tint: TesseraTheme.elevated)
    }
}

private extension View {
    func bannerSurface(tint: Color) -> some View {
        background(tint)
            .background(TesseraTheme.canvas)
            .overlay(alignment: .bottom) {
                Rectangle().fill(TesseraTheme.hairline).frame(height: 1)
            }
    }
}
