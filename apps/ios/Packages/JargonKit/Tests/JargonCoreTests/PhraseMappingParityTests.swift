import Foundation
import Testing
@testable import JargonCore

/// Ports of the desktop resolver tests that apply to Phrase mappings.
/// Desktop reference: apps/desktop/crates/jargon-mappings/src/tests.rs (line numbers below).
/// Not ported (the iPhone model has no such field): Meaning/Instruction kinds (tests.rs), domains
/// (:129), literal/use_mappings options (:178), locale/approval gating (:200, only `enabled`),
/// explicit protected ranges (:92, second half), frozen snapshots (:254, Swift values are immutable),
/// encrypted repository (:264), preview (:396), result budgets (:457).

private func m(_ alias: String, _ body: String, sensitive: Bool = false, enabled: Bool = true) -> Mapping {
    Mapping(canonical: body, aliases: [MappingAlias(text: alias, caseSensitive: sensitive)], enabled: enabled)
}

private func run(_ mappings: [Mapping], _ text: String) -> MappingOutcome {
    PhraseMappingEngine().apply(to: text, mappings: mappings)
}

@Suite("Phrase mapping engine: desktop parity")
struct PhraseMappingParityTests {

    // tests.rs pinned_unicode_tables_and_full_fold_expansion_preserve_original_utf8
    @Test func unicodeNormalizationAndFullCaseFold() {
        let text = "🙂 Cafe\u{301} STRASSE, straße"
        let mappings = [m("café", "coffee"), m("Straße", "street")]
        let r = run(mappings, text)
        #expect(r.text == "🙂 coffee street, street")
        #expect(r.applied.count == 3)
        // matchedText is the exact original span, including the combining accent.
        #expect(r.applied[0].matchedText == "Cafe\u{301}")
        #expect(r.applied[1].matchedText == "STRASSE")
        #expect(r.applied[2].matchedText == "straße")
        // Output ranges are UTF-16 ranges that slice back to the canonical text.
        let ns = r.text as NSString
        for (application, expected) in zip(r.applied, ["coffee", "street", "street"]) {
            let range = NSRange(location: application.outputRange.lowerBound, length: application.outputRange.count)
            #expect(ns.substring(with: range) == expected)
        }
        #expect(r.applied[0].outputRange == 3..<9)  // 🙂 is two UTF-16 units, then a space
        // "s" must not match inside "ß" (tests.rs).
        #expect(run([m("s", "X")], "ß").text == "ß")
    }

    // tests.rs matching_whitespace_only_changes_matched_original_span
    @Test func whitespaceRunsMatchButOnlyTheMatchedSpanChanges() {
        let r = run([m("bower hall", "Bower Hall")], "  BOWER\t\n hall  party")
        #expect(r.text == "  Bower Hall  party")
        #expect(r.applied.first?.matchedText == "BOWER\t\n hall")
    }

    // tests.rs longest_leftmost_nonoverlapping_once_only_and_literal_body
    @Test func longestLeftmostNonOverlappingOnceOnlyAndLiteralBody() {
        let literal = #"$1\path.*${clipboard}"#
        let r = run([m("a", "b"), m("b", "c"), m("a b", literal)], "a b a bbb b")
        #expect(r.text == literal + " b bbb c")
        // The expansion "b" of "a" is never rescanned as the trigger "b".
        #expect(run([m("a", "b"), m("b", "c")], "a").text == "b")
        let r2 = run([m("x a", "first"), m("a a", "second")], "x a a a")
        #expect(r2.text == "first second")
    }

    // tests.rs exact_tokens_punctuation_apostrophes_and_case_sensitive_aliases
    @Test func exactTokensPunctuationApostrophesAndCaseSensitiveAliases() {
        let r = run(
            [m("API", "interface", sensitive: true), m("C++", "C plus plus"), m("its", "IT IS")],
            "api API APIs C++ C++foo its it's it’s")
        #expect(r.text == "api interface APIs C plus plus C++foo IT IS it's it’s")
    }

    // tests.rs url_email_code_and_explicit_literals_are_protected (without caller-supplied ranges)
    @Test func urlsEmailsAndCodeAreNeverRewritten() {
        let text = "hall https://hall.example hall@example.com `hall` ```hall``` hall"
        let r = run([m("hall", "room")], text)
        #expect(r.text == "room https://hall.example hall@example.com `hall` ```hall``` room")
        // Unclosed backtick protects through the end (tests.rs).
        #expect(run([m("hall", "room")], "`hall").text == "`hall")
    }

    // A mapping rewriting a URL breaks the link, so this is spelled out beyond the desktop test.
    @Test func aMappingNeverEditsInsideALink() {
        let e = [m("example", "EXAMPLE"), m("docs", "Docs")]
        for s in [
            "https://example.com/docs",
            "see https://example.com/docs, then docs",
            "(https://example.com) example",
            "HTTP://EXAMPLE.COM/docs",
            "www.example.com/docs now",
            "mail docs@example.com about it",
            "ftp://example.com"
        ] {
            let out = run(e, s).text
            let urlToken =
                s.split(whereSeparator: \.isWhitespace).first { t in
                    let l = t.lowercased()
                    return l.contains("://") || l.contains("www.") || l.contains("@")
                }.map { String($0).trimmingCharacters(in: CharacterSet(charactersIn: "(),")) } ?? ""
            #expect(out.contains(urlToken), "link altered: \(s) -> \(out)")
        }
        #expect(run(e, "see https://example.com/docs, then docs").text == "see https://example.com/docs, then Docs")
    }

    // tests.rs conflict_stays_unchanged_and_blocks_auto_insert_but_other_spans_preview
    @Test func conflictKeepsOriginalAndBlocksAutoInsert() throws {
        let one = m("one", "1"), uno = m("one", "ONE"), two = m("two", "2")
        let r = try PhraseMappingEngine().resolve("one two", mappings: [one, uno, two])
        #expect(r.outcome.text == "one 2")
        #expect(r.conflicts.count == 1)
        #expect(!r.canAutoInsert)
        #expect(r.conflicts[0].mappingIDs == [one.id, uno.id])
        #expect(r.outcome.applied.count == 1)
    }

    @Test func twoAliasesOfOneMappingOnTheSameSpanAreNotAConflict() throws {
        let both = Mapping(canonical: "street", aliases: [MappingAlias(text: "Straße"), MappingAlias(text: "strasse")])
        let r = try PhraseMappingEngine().resolve("straße", mappings: [both])
        #expect(r.outcome.text == "street")
        #expect(r.canAutoInsert)
    }

    // tests.rs disabled_draft_revoked_and_unvalidated_locales_are_ineligible (the enabled flag)
    @Test func disabledMappingsAreIgnored() {
        #expect(run([m("a", "b", enabled: false)], "a").text == "a")
        #expect(run([m("a", "b", enabled: false), m("a", "c")], "a").text == "c")
    }

    // tests.rs invalid_offsets_cancellation_and_oversize_fail_without_partial_output
    @Test func oversizeInputFailsWithoutPartialOutput() {
        let big = String(repeating: "a", count: 65_537)
        #expect(throws: PhraseMappingEngine.ResolveError.inputTooLarge) {
            try PhraseMappingEngine().resolve(big, mappings: [m("a", "b")])
        }
        // apply() hands the text back untouched rather than a half-mapped version.
        #expect(run([m("a", "b")], big).text == big)
        #expect(run([m("a", "b")], String(repeating: "a ", count: 100)).applied.count == 100)
    }

    @Test func deterministicAndEmptyInputs() {
        let ms = [m("one", "1"), m("two", "2")]
        #expect(run(ms, "one two") == run(ms, "one two"))
        #expect(run(ms, "").text == "")
        #expect(run([], "one two").text == "one two")
        // A mapping with an empty canonical never deletes the user's words.
        #expect(run([m("one", "")], "one two").text == "one two")
    }

    @Test func overlappingOccurrencesAreRetainedBeforeSelection() {
        // "a a a" with trigger "a a": leftmost wins, then the remaining lone "a" is untouched.
        #expect(run([m("a a", "X")], "a a a").text == "X a")
    }

    // MARK: vocabulary

    @Test func vocabularyCanonicalsThenAliasesDedupedAndCapped() {
        let a = Mapping(canonical: "Bower Hall", aliases: [MappingAlias(text: "bauer hall"), MappingAlias(text: "bower hall")])
        let b = Mapping(canonical: "Parakeet", aliases: [MappingAlias(text: "parrot keet")])
        let off = Mapping(canonical: "Disabled", aliases: [MappingAlias(text: "nope")], enabled: false)
        let engine = PhraseMappingEngine()
        #expect(engine.vocabulary(from: [a, off, b], limit: 10) == ["Bower Hall", "Parakeet", "bauer hall", "parrot keet"])
        #expect(engine.vocabulary(from: [a, b], limit: 3) == ["Bower Hall", "Parakeet", "bauer hall"])
        #expect(engine.vocabulary(from: [a, b], limit: 0).isEmpty)
        // Desktop hint rules (jargon-speech hints.rs): over 64 bytes or odd characters are dropped.
        let junk = Mapping(canonical: String(repeating: "x", count: 65), aliases: [MappingAlias(text: "<token>")])
        #expect(engine.vocabulary(from: [junk], limit: 10).isEmpty)
    }
}
