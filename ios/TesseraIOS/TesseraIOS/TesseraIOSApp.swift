import SwiftUI

@main
struct TesseraIOSApp: App {
    @State private var incomingURL: URL?

    var body: some Scene {
        WindowGroup {
            DocumentBrowserView(incomingURL: $incomingURL)
                .ignoresSafeArea()
                .onOpenURL { url in
                    incomingURL = url
                }
        }
    }
}
