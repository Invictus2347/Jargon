import Foundation
import UniformTypeIdentifiers
import JargonCore

/// What the share sheet handed the Auto Prompt action. Pure value logic so each shape can be tested.
enum SharedText: Equatable {
    case text(String)
    /// Only a web link came along: there is no text to rewrite.
    case link(URL)
    /// A file or blob far larger than Auto Prompt accepts. Never read in full inside an extension.
    case tooLarge
    case none
}

enum ShareTextExtractor {
    /// Auto Prompt takes 8,000 characters (4 bytes each at most). Anything past this is refused unread, so a
    /// huge file shared by mistake cannot exhaust the extension's memory.
    static let maxBytes = AutoPromptInput.maxCharacters * 4 * 2

    /// The shape of one decoded attachment.
    static func decode(_ item: NSSecureCoding?) -> SharedText {
        switch item {
        case let string as String:
            return .text(string)
        case let attributed as NSAttributedString:
            return .text(attributed.string)
        case let data as Data:
            return decode(data: data)
        case let url as URL:
            return url.isFileURL ? decode(file: url) : .link(url)
        default:
            return .none
        }
    }

    static func decode(data: Data) -> SharedText {
        guard data.count <= maxBytes else { return .tooLarge }
        if data.starts(with: Data("{\\rtf".utf8)),
            let attributed = try? NSAttributedString(
                data: data, options: [.documentType: NSAttributedString.DocumentType.rtf],
                documentAttributes: nil)
        {
            return .text(attributed.string)
        }
        return String(data: data, encoding: .utf8).map(SharedText.text) ?? .none
    }

    static func decode(file url: URL) -> SharedText {
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize
        if let size, size > maxBytes { return .tooLarge }
        guard let handle = try? FileHandle(forReadingFrom: url) else { return .none }
        defer { try? handle.close() }
        // Read one byte past the cap so a file that grew (or reported no size) is still refused.
        guard let data = try? handle.read(upToCount: maxBytes + 1) else { return .none }
        return decode(data: data)
    }

    /// Picks what to rewrite from every decoded attachment. Blank text never wins over real text that
    /// follows it, and the attributed `contentText` of the item is the last resort.
    static func choose(from decoded: [SharedText], attributedFallback: [String]) -> SharedText {
        for case .text(let text) in decoded where !isBlank(text) { return .text(text) }
        if let fallback = attributedFallback.first(where: { !isBlank($0) }) { return .text(fallback) }
        if decoded.contains(.tooLarge) { return .tooLarge }
        for case .link(let url) in decoded { return .link(url) }
        // Text that is only whitespace: let the caller's own check say "select some text first".
        for case .text(let text) in decoded { return .text(text) }
        return .none
    }

    private static func isBlank(_ text: String) -> Bool {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// Which registered type of an attachment to ask for, in order of preference.
    static func preferredTypeIdentifier(conformingCheck has: (UTType) -> Bool) -> String? {
        if has(.plainText) { return UTType.plainText.identifier }
        if has(.rtf) { return UTType.rtf.identifier }
        if has(.url) { return UTType.url.identifier }
        return nil
    }
}
