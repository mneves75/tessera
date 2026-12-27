import Foundation

/// One note as returned by `agentnotes_ios_scan_vault_json`.
struct NoteSummary: Codable, Identifiable, Hashable, Sendable {
    let path: String
    let title: String
    let folder: String
    let modifiedUnixMs: UInt64
    let createdUnixMs: UInt64?
    let size: UInt64
    let pinned: Bool
    let excluded: Bool
    let hasSecrets: Bool
    let snippet: String

    var id: String { path }

    var modifiedDate: Date {
        Date(timeIntervalSince1970: TimeInterval(modifiedUnixMs) / 1000)
    }

    var displayFolder: String {
        folder.isEmpty ? "Raiz do cofre" : folder
    }
}

/// Folder row with the number of notes it contains (subfolders included).
struct FolderCount: Codable, Identifiable, Hashable, Sendable {
    let path: String
    let count: Int

    var id: String { path }

    var name: String {
        path.split(separator: "/").last.map(String.init) ?? path
    }

    var depth: Int {
        path.split(separator: "/").count - 1
    }
}

/// Note skipped by the index, with the reason surfaced to the reader.
struct SkippedNote: Codable, Hashable, Sendable {
    let path: String
    let reason: String
}

struct ScanResult: Codable, Sendable {
    let ok: Bool
    let notes: [NoteSummary]
    let folders: [FolderCount]
    let skipped: [SkippedNote]
}

struct WikiLink: Codable, Hashable, Sendable {
    let target: String
    let heading: String?
    let alias: String?
    let resolvedPath: String?

    var isResolved: Bool { resolvedPath != nil }

    var display: String {
        alias ?? heading.map { "\(target) § \($0)" } ?? target
    }
}

struct Backlink: Codable, Hashable, Sendable {
    let path: String
    let title: String
    let folder: String
}

/// Secret finding without the matched text: only kind, human label and line.
struct SecretFinding: Codable, Hashable, Sendable {
    let kind: String
    let label: String
    let line: Int
}

struct Heading: Codable, Hashable, Sendable {
    let level: UInt8
    let text: String
    let line: Int
}

struct NoteStats: Codable, Hashable, Sendable {
    let lines: Int
    let words: Int
    let chars: Int
    let readingMinutes: Int
}

struct ReadNote: Codable, Sendable {
    let ok: Bool
    let path: String
    let title: String
    let folder: String
    let text: String
    let pinned: Bool
    let excluded: Bool
    let wikilinks: [WikiLink]
    let backlinks: [Backlink]
    let secrets: [SecretFinding]
    let headings: [Heading]
    let stats: NoteStats
}

struct SaveNote: Codable, Sendable {
    let ok: Bool
    let savedBytes: Int
    let versionRecorded: Bool
    let wikilinks: [WikiLink]
    let secrets: [SecretFinding]
    let headings: [Heading]
    let stats: NoteStats
}

struct CreateNoteResult: Codable, Sendable {
    let ok: Bool
    let path: String
    let title: String
}

struct RenameNoteResult: Codable, Sendable {
    let ok: Bool
    let path: String
    let title: String
    let rewrittenNotes: Int
}

struct OkResult: Codable, Sendable {
    let ok: Bool
}

struct SeedResult: Codable, Sendable {
    let ok: Bool
    let createdNotes: Int
}

struct InspectResult: Codable, Sendable {
    let ok: Bool
    let wikilinks: [WikiLink]
    let secrets: [SecretFinding]
    let headings: [Heading]
    let stats: NoteStats
}

struct VersionEntry: Codable, Identifiable, Hashable, Sendable {
    let savedUnixMs: UInt64
    let bytes: UInt64
    let path: String

    var id: String { path }

    var savedDate: Date {
        Date(timeIntervalSince1970: TimeInterval(savedUnixMs) / 1000)
    }

    enum CodingKeys: String, CodingKey {
        case savedUnixMs
        case bytes
        case path
    }
}

struct ListVersionsResult: Codable, Sendable {
    let ok: Bool
    let versions: [VersionEntry]
}

struct ReadVersionResult: Codable, Sendable {
    let ok: Bool
    let text: String
}
