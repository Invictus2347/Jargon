#if JARGON_SESSION_TESTS
import XCTest
import JargonCore
import JargonRewrite
@testable import Jargon

/// Share > Auto Prompt: what the sheet makes of each shape of share, and the store errors the editors show.
final class ShareTextTests: XCTestCase {
    func testPlainAndAttributedItemsBecomeText() {
        XCTAssertEqual(ShareTextExtractor.decode("hello" as NSString), .text("hello"))
        XCTAssertEqual(
            ShareTextExtractor.decode(NSAttributedString(string: "styled", attributes: [.font: UIFont.boldSystemFont(ofSize: 12)])),
            .text("styled"))
    }

    func testRichTextDataIsDecodedToItsWords() throws {
        let attributed = NSAttributedString(string: "from rich text")
        let rtf = try attributed.data(
            from: NSRange(location: 0, length: attributed.length),
            documentAttributes: [.documentType: NSAttributedString.DocumentType.rtf])
        XCTAssertEqual(ShareTextExtractor.decode(data: rtf), .text("from rich text"))
        XCTAssertEqual(ShareTextExtractor.decode(data: Data("utf8 bytes".utf8)), .text("utf8 bytes"))
    }

    func testAWebLinkIsALinkNotText() {
        let url = URL(string: "https://example.com/page")!
        XCTAssertEqual(ShareTextExtractor.decode(url as NSURL), .link(url))
    }

    func testHugeDataAndHugeFilesAreRefusedUnread() throws {
        XCTAssertEqual(ShareTextExtractor.decode(data: Data(count: ShareTextExtractor.maxBytes + 1)), .tooLarge)
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("share-\(UUID().uuidString).txt")
        try Data(repeating: 0x61, count: ShareTextExtractor.maxBytes + 10).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }
        XCTAssertEqual(ShareTextExtractor.decode(file: file), .tooLarge)
        let small = FileManager.default.temporaryDirectory.appendingPathComponent("share-\(UUID().uuidString).txt")
        try Data("short note".utf8).write(to: small)
        defer { try? FileManager.default.removeItem(at: small) }
        XCTAssertEqual(ShareTextExtractor.decode(file: small), .text("short note"))
    }

    func testBlankTextNeverBeatsRealTextThatFollows() {
        XCTAssertEqual(ShareTextExtractor.choose(from: [.text("  \n"), .text("real")], attributedFallback: []), .text("real"))
        XCTAssertEqual(ShareTextExtractor.choose(from: [.text("")], attributedFallback: ["from the item"]), .text("from the item"))
    }

    func testNothingUsableIsReportedAsWhatItIs() {
        let url = URL(string: "https://example.com")!
        XCTAssertEqual(ShareTextExtractor.choose(from: [], attributedFallback: []), .none)
        XCTAssertEqual(ShareTextExtractor.choose(from: [.link(url)], attributedFallback: []), .link(url))
        XCTAssertEqual(ShareTextExtractor.choose(from: [.link(url), .tooLarge], attributedFallback: []), .tooLarge)
        XCTAssertEqual(ShareTextExtractor.choose(from: [.text("   ")], attributedFallback: []), .text("   "))
    }
}

@MainActor
final class AutoPromptActionModelTests: XCTestCase {
    private func failure(_ shared: SharedText) async -> String? {
        let model = AutoPromptActionModel()
        await model.run(shared)
        if case .failed(let message) = model.phase { return message }
        return nil
    }

    func testEachUnusableShareSaysWhyAndNeverStartsARewrite() async {
        let none = await failure(.none)
        let link = await failure(.link(URL(string: "https://example.com")!))
        let large = await failure(.tooLarge)
        let blank = await failure(.text(" \n"))
        XCTAssertTrue(none?.contains("No text") == true)
        XCTAssertTrue(link?.contains("link") == true)
        XCTAssertTrue(large?.contains("8,000") == true)
        XCTAssertEqual(blank, AutoPromptInput.Refusal.empty.message)
    }

    func testOverLimitTextIsRefusedNotTruncated() async {
        let text = String(repeating: "a", count: AutoPromptInput.maxCharacters + 1)
        let message = await failure(.text(text))
        XCTAssertEqual(message, AutoPromptInput.Refusal.tooLong(count: text.unicodeScalars.count).message)
    }

    func testAnUnreadableCopyIsNotReportedAsNeverOpened() {
        let library = PromptLibrary(mappings: [], customRoles: [])
        XCTAssertEqual(AutoPromptActionModel.loadLibrary { library }.successValue, library)
        XCTAssertEqual(AutoPromptActionModel.loadLibrary { nil }.failureValue, .libraryMissing)
        XCTAssertEqual(AutoPromptActionModel.loadLibrary { throw PromptLibraryFile.Failure.unreadable }.failureValue, .libraryUnreadable)
        XCTAssertEqual(AutoPromptActionModel.loadLibrary { throw PromptLibraryFile.Failure.schemaMismatch(2) }.failureValue, .libraryVersion)
        XCTAssertEqual(AutoPromptActionModel.loadLibrary { throw PromptLibraryFile.Failure.noAppGroup }.failureValue, .libraryMissing)
        let messages = [AutoPromptError.libraryMissing, .libraryUnreadable, .libraryVersion].map(\.reason)
        XCTAssertEqual(Set(messages).count, 3, "each cause says something different")
        XCTAssertEqual(AutoPromptError.libraryUnreadable.reason, "Couldn't read your mappings. Open Jargon and try again.")
        XCTAssertTrue(AutoPromptError.libraryVersion.reason.contains("Update Jargon"))
    }

    func testTheSheetCompletesOnce() {
        let model = AutoPromptActionModel()
        var completions: [String?] = []
        model.finish = { completions.append($0) }
        model.close()
        model.close()
        model.replace()
        XCTAssertEqual(completions.count, 1)
    }
}

private extension Result {
    var successValue: Success? { if case .success(let v) = self { return v }; return nil }
    var failureValue: Failure? { if case .failure(let f) = self { return f }; return nil }
}
#endif
