// MAC-INT-2: what the intents need from where the extension sits, kept apart from the intents so
// the Swift tests compile it alone.

import Foundation

/// The name of Tessera's text service (MAC-SVC-1), as Tessera.app's `NSServices` declares it.
let newDocumentService = "New Tessera Document with Selection"

/// The app that holds an extension at `Tessera.app/Contents/Extensions/<name>.appex`, or nil
/// for an extension that is not inside an app.
func containingApp(of extensionURL: URL) -> URL? {
    let contents = extensionURL.deletingLastPathComponent().deletingLastPathComponent()
    let app = contents.deletingLastPathComponent()
    guard extensionURL.pathExtension == "appex", contents.lastPathComponent == "Contents",
        app.pathExtension == "app"
    else { return nil }
    return app
}
