import Foundation

// Auto Prompt contracts.
//
// Selected text becomes the Prompt-mode `original`. These types are shared by the keyboard (which only
// links JargonCore), the app and the Auto Prompt action extension.

/// Where the text a result was made from came from. Stored on History entries (rule 6).
public enum TextSource: String, Codable, Sendable {
    case speech
    case selection
}

/// Rule 4: what a selection must be before anything is sent anywhere.
public enum AutoPromptInput {
    /// Over this many characters the selection is refused, never truncated: truncating and then replacing
    /// the selection would destroy the text that was cut off.
    public static let maxCharacters = 8000

    public enum Refusal: Equatable, Sendable {
        case empty
        case tooLong(count: Int)

        public var message: String {
            switch self {
            case .empty:
                return "Select some text first. Auto Prompt rewrites the text you select."
            case .tooLong(let count):
                let shown = count.formatted(.number.grouping(.automatic))
                let limit = AutoPromptInput.maxCharacters.formatted(.number.grouping(.automatic))
                return "That selection is \(shown) characters. Auto Prompt takes up to \(limit), so nothing was changed. Select less text."
            }
        }
    }

    /// nil when the selection may be rewritten. Counts Unicode scalars, as the Mac does, so both platforms
    /// accept and refuse the same text.
    public static func check(_ selection: String?) -> Refusal? {
        guard let selection, !selection.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return .empty }
        let count = selection.unicodeScalars.count
        return count > maxCharacters ? .tooLong(count: count) : nil
    }
}

/// Read-only copy of the user's enabled mappings and custom roles, written by the app into the App Group so
/// the Auto Prompt action extension applies the same mappings and role as Prompt mode (rule 1).
/// The app is the only writer. The keyboard never reads it (its Auto Prompt runs in the app).
public struct PromptLibrary: Codable, Equatable, Sendable {
    public static let schemaVersion = 1
    public var schema: Int = PromptLibrary.schemaVersion
    /// Enabled mappings only.
    public var mappings: [Mapping]
    public var customRoles: [RolePreset]
    public var updatedAt: Date

    public init(mappings: [Mapping], customRoles: [RolePreset], updatedAt: Date = .now) {
        self.mappings = mappings.filter(\.enabled)
        self.customRoles = customRoles
        self.updatedAt = updatedAt
    }

    /// Built-in roles first, then the user's custom roles. nil when the id is unknown (never substitute).
    public func role(id: String) -> RolePreset? {
        BuiltInRoles.role(id: id) ?? customRoles.first { $0.id == id }
    }
}

/// `shared/prompt-library.json` in the App Group container (or a test directory).
public final class PromptLibraryFile: Sendable {
    public static let path = "shared/prompt-library.json"
    public enum Failure: Error, Equatable {
        case noAppGroup, schemaMismatch(Int)
        /// The file is there but cannot be read or understood.
        case unreadable
    }

    private let url: URL

    public init(directory: URL? = nil) throws {
        let base: URL
        if let directory {
            base = directory
        } else if let group = FlowIPC.containerURL() {
            base = group
        } else {
            throw Failure.noAppGroup
        }
        url = base.appendingPathComponent(Self.path)
    }

    public func write(_ library: PromptLibrary) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        // Same protection as the app's own mappings file: readable after the first unlock.
        var options: Data.WritingOptions = [.atomic]
        #if os(iOS)
        options.insert(.completeFileProtectionUntilFirstUserAuthentication)
        #endif
        try encoder.encode(library).write(to: url, options: options)
    }

    /// nil when the app has not written a library yet.
    public func read() throws -> PromptLibrary? {
        guard FileManager.default.fileExists(atPath: url.path) else { return nil }
        let data: Data
        do { data = try Data(contentsOf: url) } catch { throw Failure.unreadable }
        // The version is read first: a newer file may not fit this shape, and that is a version problem.
        struct Header: Decodable { var schema: Int }
        guard let header = try? JSONDecoder().decode(Header.self, from: data) else { throw Failure.unreadable }
        guard header.schema == PromptLibrary.schemaVersion else { throw Failure.schemaMismatch(header.schema) }
        guard let library = try? JSONDecoder().decode(PromptLibrary.self, from: data) else { throw Failure.unreadable }
        return library
    }
}
