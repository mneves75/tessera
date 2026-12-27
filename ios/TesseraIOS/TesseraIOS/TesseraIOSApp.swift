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
    @State private var urlRelay = SceneURLRelay()

    var body: some View {
        DocumentBrowserView(urlRelay: urlRelay)
            .ignoresSafeArea()
            .onOpenURL { url in
                urlRelay.handleIncomingURL(url)
            }
    }
}
