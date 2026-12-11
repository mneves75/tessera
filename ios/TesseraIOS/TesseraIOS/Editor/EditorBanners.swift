import SwiftUI

struct LosslessWarningBanner: View {
    let encoding: String
    let onRequestUnlock: () -> Void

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
                    .lineLimit(2)
            }
            Spacer(minLength: 8)
            Button("Convert…", action: onRequestUnlock)
                .font(.caption.weight(.semibold))
                .buttonStyle(.bordered)
                .controlSize(.small)
                .frame(minHeight: 36)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(TesseraTheme.amberWarning.opacity(0.11))
        .overlay(alignment: .bottom) {
            Rectangle().fill(TesseraTheme.hairline).frame(height: 1)
        }
    }
}

struct ErrorBanner: View {
    let message: String
    let onDismiss: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "xmark.octagon.fill")
                .foregroundStyle(TesseraTheme.crimsonDanger)
                .accessibilityHidden(true)
            Text(message)
                .font(.footnote)
                .lineLimit(3)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button("Dismiss Error", systemImage: "xmark", action: onDismiss)
                .labelStyle(.iconOnly)
                .buttonStyle(.plain)
                .frame(minWidth: 44, minHeight: 44)
        }
        .padding(.leading, 14)
        .padding(.trailing, 4)
        .padding(.vertical, 4)
        .background(TesseraTheme.crimsonDanger.opacity(0.11))
        .overlay(alignment: .bottom) {
            Rectangle().fill(TesseraTheme.hairline).frame(height: 1)
        }
    }
}

struct StatusFeedbackBanner: View {
    let message: String
    let onDismiss: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "checkmark.circle.fill")
                .foregroundStyle(TesseraTheme.emeraldSuccess)
                .accessibilityHidden(true)
            Text(message)
                .font(.footnote)
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button("Dismiss Status", systemImage: "xmark", action: onDismiss)
                .labelStyle(.iconOnly)
                .buttonStyle(.plain)
                .frame(minWidth: 44, minHeight: 44)
        }
        .padding(.leading, 14)
        .padding(.trailing, 4)
        .padding(.vertical, 4)
        .background(TesseraTheme.emeraldSuccess.opacity(0.10))
        .overlay(alignment: .bottom) {
            Rectangle().fill(TesseraTheme.hairline).frame(height: 1)
        }
    }
}
