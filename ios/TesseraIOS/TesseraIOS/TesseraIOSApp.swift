import SwiftUI

@main
struct TesseraIOSApp: App {
    var body: some Scene {
        WindowGroup {
            TesseraSceneRootView()
        }
    }
}

private struct TesseraSceneRootView: View {
    @State private var incomingURL: URL?

    var body: some View {
        DocumentBrowserView(incomingURL: $incomingURL)
            .ignoresSafeArea()
            .onOpenURL { url in
                incomingURL = url
            }
    }
}
