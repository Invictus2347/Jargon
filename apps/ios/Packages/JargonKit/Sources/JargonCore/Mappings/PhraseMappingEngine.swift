import Foundation

/// Desktop-parity Phrase resolver. Ported from `apps/desktop/crates/jargon-mappings/src/resolver.rs`
/// (`FrozenLibrary::resolve`, `normalized`, `whole_token`, `protected_ranges`) and `lib.rs`
/// (`freeze` eligibility). Rules, in desktop order:
///
/// 1. Only enabled mappings with a non-empty canonical take part.
/// 2. Text and aliases are compared after grapheme-wise NFC and (unless the alias is case sensitive)
///    full case folding. Runs of whitespace match any whitespace run.
/// 3. A match must sit on grapheme boundaries and be a whole token: the neighbours may not be a
///    letter, digit, `_`, apostrophe (`'` or `’`) or a combining mark.
/// 4. A match overlapping a protected span (backtick code, URLs, `www.` hosts, emails) is dropped.
/// 5. Leftmost match wins, the longest at the same start; matches never overlap and an expansion is
///    never rescanned.
/// 6. Two different mappings matching exactly the same span are a conflict: the original words are
///    kept and `Resolution.canAutoInsert` is false (desktop `can_auto_insert`).
///
/// Not ported because the iPhone data model has no field for them: Meaning/Instruction kinds,
/// domains, `allow_protected_whole_span`, locale gating, `literal`/`use_mappings` options.
public struct PhraseMappingEngine: MappingEngine {
    public init() {}

    public static let maxInputBytes = 64 * 1024  // desktop resolver input limit
    public static let maxCandidates = 100_000  // desktop "Too many mapping candidates"

    public enum ResolveError: Error, Equatable, Sendable { case inputTooLarge, tooManyCandidates }

    public struct Conflict: Equatable, Sendable {
        public var matchedText: String
        public var mappingIDs: [UUID]
    }

    public struct Resolution: Equatable, Sendable {
        public var outcome: MappingOutcome
        public var conflicts: [Conflict]
        /// Desktop `can_auto_insert`: false when any span was ambiguous and left unchanged.
        public var canAutoInsert: Bool { conflicts.isEmpty }
    }

    // MARK: MappingEngine

    /// Never throws and never returns a partial result: if desktop would refuse the input, the text
    /// comes back unchanged.
    public func apply(to text: String, mappings: [Mapping]) -> MappingOutcome {
        (try? resolve(text, mappings: mappings).outcome) ?? MappingOutcome(text: text, applied: [])
    }

    public func vocabulary(from mappings: [Mapping], limit: Int) -> [String] {
        guard limit > 0 else { return [] }
        let enabled = mappings.filter(\.enabled)
        let candidates = enabled.map(\.canonical) + enabled.flatMap { $0.aliases.map(\.text) }
        var seen = Set<String>(), out: [String] = []
        for raw in candidates {
            let spelling = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard Self.isValidHint(spelling) else { continue }
            let key = spelling.split(whereSeparator: \.isWhitespace).joined(separator: " ").lowercased()
            guard seen.insert(key).inserted else { continue }
            out.append(spelling)
            if out.count == limit { break }
        }
        return out
    }

    // MARK: Resolution

    public func resolve(_ text: String, mappings: [Mapping]) throws -> Resolution {
        if text.utf8.count > Self.maxInputBytes { throw ResolveError.inputTooLarge }
        let original = Array(text.unicodeScalars)
        let active = mappings.filter { $0.enabled && !$0.canonical.isEmpty }
        guard !active.isEmpty, !original.isEmpty else {
            return Resolution(outcome: MappingOutcome(text: text, applied: []), conflicts: [])
        }

        let folded = Self.normalize(text, caseSensitive: false)
        let sensitive = Self.normalize(text, caseSensitive: true)
        let protected = Self.protectedRanges(original)

        struct Candidate { var start: Int; var end: Int; var order: Int; var mapping: Int }
        var candidates: [Candidate] = []
        for (mappingIndex, mapping) in active.enumerated() {
            for alias in mapping.aliases {
                let source = alias.caseSensitive ? sensitive : folded
                let needle = Self.normalize(alias.text, caseSensitive: alias.caseSensitive).text
                guard !needle.isEmpty else { continue }
                var from = 0
                while let hit = Self.find(needle, in: source.text, from: from) {
                    from = hit + 1  // advance one scalar so overlapping occurrences are kept
                    guard let os = source.boundaries[hit], let oe = source.boundaries[hit + needle.count] else { continue }
                    guard Self.wholeToken(original, os, oe),
                        protected.allSatisfy({ !(os < $0.upperBound && $0.lowerBound < oe) })
                    else { continue }
                    candidates.append(Candidate(start: os, end: oe, order: candidates.count, mapping: mappingIndex))
                    if candidates.count > Self.maxCandidates { throw ResolveError.tooManyCandidates }
                }
            }
        }
        // (start asc, end desc), stable by discovery order: leftmost, then longest.
        candidates.sort { ($0.start, -$0.end, $0.order) < ($1.start, -$1.end, $1.order) }

        var out = String.UnicodeScalarView()
        var outUTF16 = 0
        var applied: [MappingApplication] = []
        var conflicts: [Conflict] = []
        func append(_ scalars: ArraySlice<Unicode.Scalar>) {
            out.append(contentsOf: scalars)
            outUTF16 += scalars.reduce(0) { $0 + ($1.value > 0xFFFF ? 2 : 1) }
        }
        var cursor = 0, i = 0
        while i < candidates.count {
            let start = candidates[i].start, end = candidates[i].end
            if start < cursor { i += 1; continue }
            append(original[cursor..<start])
            var j = i + 1
            while j < candidates.count, candidates[j].start == start, candidates[j].end == end { j += 1 }
            // Distinct mappings only: two aliases of one mapping matching one span are not a conflict.
            var chosen: [Int] = []
            for c in candidates[i..<j] where !chosen.contains(c.mapping) { chosen.append(c.mapping) }
            let matched = String(String.UnicodeScalarView(original[start..<end]))
            if chosen.count > 1 {
                conflicts.append(Conflict(matchedText: matched, mappingIDs: chosen.map { active[$0].id }))
                append(original[start..<end])
            } else {
                let mapping = active[chosen[0]]
                let lower = outUTF16
                out.append(contentsOf: mapping.canonical.unicodeScalars)  // literal body, never rescanned
                outUTF16 += mapping.canonical.utf16.count
                applied.append(
                    MappingApplication(
                        mappingID: mapping.id, outputRange: lower..<outUTF16,
                        matchedText: matched))
            }
            cursor = end
            i = j
        }
        append(original[cursor...])
        return Resolution(outcome: MappingOutcome(text: String(out), applied: applied), conflicts: conflicts)
    }

    // MARK: Normalization (resolver.rs `normalized`)

    struct Normalized {
        var text: [Unicode.Scalar]
        /// Normalized scalar offset to original scalar offset, only at grapheme boundaries.
        var boundaries: [Int: Int]
    }

    static func normalize(_ input: String, caseSensitive: Bool) -> Normalized {
        var text: [Unicode.Scalar] = []
        var boundaries: [Int: Int] = [0: 0]
        var lastWhitespace = false
        var offset = 0
        for cluster in input {
            let start = offset
            offset += cluster.unicodeScalars.count
            let end = offset
            if cluster.unicodeScalars.allSatisfy({ $0.properties.isWhitespace }) {
                if !lastWhitespace {
                    boundaries[text.count] = start
                    text.append(" ")
                }
                boundaries[text.count] = end
                lastWhitespace = true
            } else {
                boundaries[text.count] = start
                var piece = String(cluster).precomposedStringWithCanonicalMapping
                if !caseSensitive { piece = fold(piece).precomposedStringWithCanonicalMapping }
                text.append(contentsOf: piece.unicodeScalars)
                boundaries[text.count] = end
                lastWhitespace = false
            }
        }
        return Normalized(text: text, boundaries: boundaries)
    }

    /// Full default case folding (so "ß" matches "SS"). Swift has no public fold, so this is
    /// lowercase(uppercase(x)) to a fixed point, which agrees with CaseFolding.txt C+F entries for
    /// the scripts that have case, with U+0131 (dotless i) kept as desktop folds it.
    static func fold(_ s: String) -> String {
        var current = s
        for _ in 0..<3 {
            var next = String.UnicodeScalarView()
            for scalar in current.unicodeScalars {
                if scalar.value == 0x131 { next.append(scalar); continue }
                for u in scalar.properties.uppercaseMapping.unicodeScalars {
                    next.append(contentsOf: u.properties.lowercaseMapping.unicodeScalars)
                }
            }
            let result = String(next)
            if result == current { break }
            current = result
        }
        return current
    }

    static func find(_ needle: [Unicode.Scalar], in hay: [Unicode.Scalar], from: Int) -> Int? {
        guard !needle.isEmpty, hay.count >= needle.count, from <= hay.count - needle.count else { return nil }
        var i = from
        let last = hay.count - needle.count
        while i <= last {
            if hay[i] == needle[0] {
                var k = 1
                while k < needle.count, hay[i + k] == needle[k] { k += 1 }
                if k == needle.count { return i }
            }
            i += 1
        }
        return nil
    }

    // MARK: Tokens and protected spans

    static func isAlphanumeric(_ s: Unicode.Scalar) -> Bool {
        let p = s.properties
        if p.isAlphabetic { return true }
        switch p.generalCategory {
        case .decimalNumber, .letterNumber, .otherNumber: return true
        default: return false
        }
    }

    static func isToken(_ s: Unicode.Scalar) -> Bool {
        if isAlphanumeric(s) || s == "_" || s == "'" || s == "\u{2019}" { return true }
        switch s.properties.generalCategory {
        case .nonspacingMark, .spacingMark, .enclosingMark: return true
        default: return false
        }
    }

    static func wholeToken(_ text: [Unicode.Scalar], _ start: Int, _ end: Int) -> Bool {
        if start > 0, isToken(text[start - 1]) { return false }
        if end < text.count, isToken(text[end]) { return false }
        return true
    }

    /// resolver.rs `protected_ranges`: backtick spans (unclosed ones run to the end) and
    /// whitespace-delimited tokens that are URLs, `www.` hosts or emails; offsets in scalars.
    static func protectedRanges(_ text: [Unicode.Scalar]) -> [Range<Int>] {
        var ranges: [Range<Int>] = []
        let tick: Unicode.Scalar = "`"
        var cursor = 0
        while cursor < text.count, let start = text[cursor...].firstIndex(of: tick) {
            var width = 0
            while start + width < text.count, text[start + width] == tick { width += 1 }
            let after = start + width
            let delimiter = [Unicode.Scalar](repeating: tick, count: width)
            let end = find(delimiter, in: text, from: after).map { $0 + width } ?? text.count
            ranges.append(start..<end)
            cursor = end
            if cursor == text.count { break }
        }

        let trimSet = Set("()[]{}<>\",;!?".unicodeScalars)
        func trimmable(_ s: Unicode.Scalar) -> Bool { s.properties.isWhitespace || trimSet.contains(s) }
        var partStart = 0
        while partStart < text.count {
            var partEnd = partStart
            while partEnd < text.count {
                partEnd += 1
                if text[partEnd - 1].properties.isWhitespace { break }  // split_inclusive
            }
            var lo = partStart, hi = partEnd
            while lo < hi, trimmable(text[lo]) { lo += 1 }
            while hi > lo, trimmable(text[hi - 1]) { hi -= 1 }
            if lo < hi {
                let token = String(String.UnicodeScalarView(text[lo..<hi]))
                let lower = token.asciiLowercased()
                let host = token.split(separator: "@", omittingEmptySubsequences: false).last.map(String.init) ?? ""
                if lower.contains("://") || lower.hasPrefix("www.") || (token.contains("@") && host.contains(".")) {
                    ranges.append(lo..<hi)
                }
            }
            partStart = partEnd
        }
        return Array(Set(ranges)).sorted { ($0.lowerBound, $0.upperBound) < ($1.lowerBound, $1.upperBound) }
    }

    /// jargon-speech hints.rs `validate_spellings`, applied to one spelling.
    static func isValidHint(_ spelling: String) -> Bool {
        guard !spelling.isEmpty, spelling.utf8.count <= 64 else { return false }
        let allowed = Set(" '-.\u{2019}/+&_".unicodeScalars)
        var hasAlnum = false
        for s in spelling.unicodeScalars {
            if isAlphanumeric(s) { hasAlnum = true } else if !allowed.contains(s) { return false }
        }
        return hasAlnum
    }
}

private extension String {
    /// Rust `to_ascii_lowercase`: only A-Z change.
    func asciiLowercased() -> String {
        String(
            String.UnicodeScalarView(
                unicodeScalars.map { scalar in
                    (65...90).contains(scalar.value) ? Unicode.Scalar(scalar.value + 32) ?? scalar : scalar
                }))
    }
}
