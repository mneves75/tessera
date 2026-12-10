import SwiftUI

@main
struct TesseraIOSApp: App {
    var body: some Scene {
        WindowGroup {
            DocumentBrowserView()
                .ignoresSafeArea()
        }
    }
}
