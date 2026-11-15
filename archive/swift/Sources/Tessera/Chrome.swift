import AppKit
import SwiftUI

/// The window chrome's shared metrics (docs/specs/ui-chrome/spec.md, "Shared metrics"): only values
/// two or more views use. Everything else stays a literal where it is used.
enum Chrome {
	static let barHeight: CGFloat = 30
	static let statusHeight: CGFloat = 24
	static let titleFont = Font.system(size: 12)
	static let statusFont = Font.system(size: 11).monospacedDigit()
	/// Inactive titles and glyphs: `.secondary` measures 3.9:1 on the light bar, below WCAG 1.4.3.
	static let quietText = Color.primary.opacity(0.68)
	static let hoverFill = Color.primary.opacity(0.06)
	static let edgeInset: CGFloat = 12

	/// The bars' fill: a 5% tint over the window background. The tint is what sets the bar apart,
	/// because `windowBackgroundColor` and `textBackgroundColor` are the same colour on macOS 26.
	struct BarFill: View {
		var body: some View {
			ZStack {
				Color(nsColor: .windowBackgroundColor)
				Color.primary.opacity(0.05)
			}
		}
	}

	/// A one-pixel separator line (`1 / displayScale` points) in the system separator colour.
	struct Hairline: View {
		let axis: Axis
		@Environment(\.displayScale) private var displayScale

		var body: some View {
			let thickness = 1 / displayScale
			Rectangle()
				.fill(Color(nsColor: .separatorColor))
				.frame(
					width: axis == .vertical ? thickness : nil,
					height: axis == .horizontal ? thickness : nil)
		}
	}
}
