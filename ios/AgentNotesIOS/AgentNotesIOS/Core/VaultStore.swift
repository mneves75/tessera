import Foundation
import Observation

/// Resolves where the vault lives and keeps the security-scoped access alive while the
/// external folder is in use. The vault is either the app-local folder in `Documents`
/// (seeded on first launch) or a folder the reader picked in the Files app.
@MainActor
@Observable
final class VaultStore {
    static let bookmarkKey = "agentnotes.ios.vault.bookmark.v1"
    static let vaultFolderName = "Agents Notes"

    private(set) var vaultURL: URL
    private(set) var versionsURL: URL
    private(set) var isExternal: Bool
    private(set) var engine: VaultEngine

    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let localVaultURL: URL
    @ObservationIgnored nonisolated(unsafe) private var scopedURL: URL?

    deinit {
        scopedURL?.stopAccessingSecurityScopedResource()
    }

    init(
        defaults: UserDefaults = .standard,
        localVaultURL: URL? = nil,
        versionsURL: URL? = nil
    ) {
        self.defaults = defaults

        let versions = versionsURL ?? Self.defaultVersionsURL()
        let localVault = localVaultURL ?? Self.defaultVaultURL()
        self.localVaultURL = localVault
        var resolvedVault = localVault
        var resolvedExternal = false
        var resolvedScoped: URL?

        if let bookmark = defaults.data(forKey: Self.bookmarkKey),
            let resolved = try? Self.resolve(bookmark: bookmark)
        {
            resolvedVault = resolved.url
            resolvedExternal = true
            resolvedScoped = resolved.scoped
            if resolved.stale {
                if let refreshed = try? resolved.url.bookmarkData(
                    options: .minimalBookmark,
                    includingResourceValuesForKeys: nil,
                    relativeTo: nil
                ) {
                    defaults.set(refreshed, forKey: Self.bookmarkKey)
                }
            }
        }

        self.versionsURL = versions
        self.vaultURL = resolvedVault
        self.isExternal = resolvedExternal
        self.scopedURL = resolvedScoped
        self.engine = VaultEngine(
            vaultPath: resolvedVault.path(percentEncoded: false),
            versionsPath: versions.path(percentEncoded: false)
        )
    }

    var vaultName: String {
        vaultURL.lastPathComponent
    }

    var vaultLocationDescription: String {
        isExternal ? "Pasta externa" : "Cofre local do aparelho"
    }

    func openExternalVault(_ url: URL) throws {
        let scoped = url.startAccessingSecurityScopedResource()
        let bookmark: Data
        do {
            bookmark = try url.bookmarkData(
                options: .minimalBookmark,
                includingResourceValuesForKeys: nil,
                relativeTo: nil
            )
        } catch {
            if scoped {
                url.stopAccessingSecurityScopedResource()
            }
            throw error
        }
        stopAccessingCurrentVault()
        defaults.set(bookmark, forKey: Self.bookmarkKey)
        scopedURL = scoped ? url : nil
        vaultURL = url.standardizedFileURL
        isExternal = true
        engine = VaultEngine(
            vaultPath: vaultURL.path(percentEncoded: false),
            versionsPath: versionsURL.path(percentEncoded: false)
        )
    }

    func useLocalVault() {
        stopAccessingCurrentVault()
        defaults.removeObject(forKey: Self.bookmarkKey)
        let localVault = localVaultURL
        vaultURL = localVault
        isExternal = false
        engine = VaultEngine(
            vaultPath: localVault.path(percentEncoded: false),
            versionsPath: versionsURL.path(percentEncoded: false)
        )
    }

    /// Seeds the pt-BR welcome notes the first time the local vault is empty.
    func prepareLocalVaultIfNeeded() async {
        guard !isExternal else { return }
        _ = try? await engine.seedWelcomeNotes()
    }

    func releaseScopedAccess() {
        stopAccessingCurrentVault()
    }

    private func stopAccessingCurrentVault() {
        scopedURL?.stopAccessingSecurityScopedResource()
        scopedURL = nil
    }

    // MARK: - Locations

    static func defaultVaultURL() -> URL {
        let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)
        let base = documents.first ?? FileManager.default.temporaryDirectory
        return base.appendingPathComponent(vaultFolderName, isDirectory: true)
    }

    static func defaultVersionsURL() -> URL {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)
        let base = support.first ?? FileManager.default.temporaryDirectory
        return base
            .appendingPathComponent("AgentsNotes", isDirectory: true)
            .appendingPathComponent("Versions", isDirectory: true)
    }

    private static func resolve(bookmark: Data) throws -> (url: URL, scoped: URL?, stale: Bool) {
        var stale = false
        let url = try URL(
            resolvingBookmarkData: bookmark,
            options: [.withoutUI],
            relativeTo: nil,
            bookmarkDataIsStale: &stale
        )
        let scoped = url.startAccessingSecurityScopedResource() ? url : nil
        return (url.standardizedFileURL, scoped, stale)
    }
}
