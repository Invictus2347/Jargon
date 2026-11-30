import Foundation

/// Reduces a model reply to only the text to insert: strips "Here is..." lead-ins, closing offers,
/// a fence or quote wrapped around the whole reply. Conservative on purpose: a lead-in is removed only
/// when it is its own line ending in a colon and names the thing it introduces, so a rewritten prompt that
/// legitimately starts "Here is the data:" is left alone.
public enum OutputCleaner {
    // The three patterns are literals; OutputCleanerTests reaches each one, so an invalid pattern fails
    // the test run instead of trapping in the field.
    private static let leadIn = try! NSRegularExpression(
        pattern:
            #"^\s*(?:(?:sure|certainly|of course|absolutely|okay|ok|great)[\s,!.:;-]*)?(?:here(?:'s|\u2019s| is| are)|below is|i(?:'ve|\u2019ve| have)\s+(?:rewritten|written|revised|improved|polished|drafted|updated|edited|cleaned)|this is)\b[^\n]{0,160}?\b(?:rewritten|revised|improved|polished|edited|updated|cleaned|final|prompt|text|version|result|reply|response|answer|output|message|draft|rewrite|insertion|sentence|paragraph|summary|email)\b[^\n]{0,80}:\s*$"#,
        options: [.caseInsensitive])
    private static let bareAck = try! NSRegularExpression(
        pattern: #"^\s*(?:(?:sure|certainly|of course|absolutely|okay|ok)[\s,!.]*)?(?:here you go|here it is)?[\s,!.:]*$"#,
        options: [.caseInsensitive])
    private static let closing = try! NSRegularExpression(
        pattern:
            #"^\s*(?:let me know\b|i hope (?:this|that) helps|hope this helps|feel free to\b|if you(?:'d| would) like,? i can\b|would you like me to\b)[^\n]*$"#,
        options: [.caseInsensitive])

    public static func clean(_ raw: String) -> String {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        var lines = text.components(separatedBy: "\n")
        // A reply that is only a lead-in has no content to insert.
        if lines.count == 1, matches(leadIn, text) { return "" }

        // Leading lead-in line(s) (at most two: "Sure!" then "Here is ...:"). Only when content follows.
        for _ in 0..<2 {
            guard lines.count > 1, let first = lines.first, matches(leadIn, first) || matches(bareAck, first) else { break }
            lines.removeFirst()
            while let f = lines.first, f.trimmingCharacters(in: .whitespaces).isEmpty { lines.removeFirst() }
        }
        // Trailing offer ("Let me know if...") when content precedes it.
        while lines.count > 1, let last = lines.last, matches(closing, last) {
            lines.removeLast()
            while let l = lines.last, l.trimmingCharacters(in: .whitespaces).isEmpty, lines.count > 1 { lines.removeLast() }
        }
        text = lines.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)

        text = unfence(text)
        text = unquote(text)
        return text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func matches(_ regex: NSRegularExpression, _ s: String) -> Bool {
        regex.firstMatch(in: s, range: NSRange(s.startIndex..., in: s)) != nil
    }

    /// A single fenced block that is the whole reply.
    private static func unfence(_ text: String) -> String {
        guard text.hasPrefix("```"), text.hasSuffix("```"), text.count >= 6 else { return text }
        var lines = text.components(separatedBy: "\n")
        guard lines.count >= 2, let first = lines.first, let last = lines.last,
            first.hasPrefix("```"), last.trimmingCharacters(in: .whitespaces) == "```"
        else { return text }
        let body = lines[1..<(lines.count - 1)]
        if body.contains(where: { $0.hasPrefix("```") }) { return text }
        lines = Array(body)
        return lines.joined(separator: "\n")
    }

    /// One pair of matching quotes around the whole reply, with no same quote inside.
    private static func unquote(_ text: String) -> String {
        let pairs: [(Character, Character)] = [("\"", "\""), ("\u{201C}", "\u{201D}")]
        guard text.count >= 2, let first = text.first, let last = text.last else { return text }
        for (open, close) in pairs where first == open && last == close {
            let inner = text.dropFirst().dropLast()
            if !inner.contains(open) && !inner.contains(close) { return String(inner) }
        }
        return text
    }
}
