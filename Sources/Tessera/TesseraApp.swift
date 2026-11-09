import EditorKit
import SwiftUI

@main
struct TesseraApp: App {
	var body: some Scene {
		WindowGroup("Tessera") {
			EditorScreen()
		}
		.defaultSize(width: 960, height: 680)
	}
}
