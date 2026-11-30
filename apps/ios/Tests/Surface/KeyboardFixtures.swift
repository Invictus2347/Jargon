#if JARGON_SESSION_TESTS
import UIKit
@testable import Jargon

/// A text proxy with just enough behaviour for the keyboard's own logic.
final class FakeProxy: NSObject, UITextDocumentProxy {
    var before: String?
    var after: String?
    var selection: String?
    var inserted: [String] = []
    var keyboardType: UIKeyboardType = .default
    var returnKeyType: UIReturnKeyType = .default
    var autocapitalizationType: UITextAutocapitalizationType = .sentences

    var documentContextBeforeInput: String? { before }
    var documentContextAfterInput: String? { after }
    var selectedText: String? { selection }
    var documentInputMode: UITextInputMode? { nil }
    var documentIdentifier: UUID { UUID() }
    var hasText: Bool { !(before ?? "").isEmpty }

    func adjustTextPosition(byCharacterOffset offset: Int) {}
    func setMarkedText(_ markedText: String, selectedRange: NSRange) {}
    func unmarkText() {}
    func insertText(_ text: String) { inserted.append(text); before = (before ?? "") + text }
    func deleteBackward() { before = before.map { String($0.dropLast()) } }
}

@MainActor
final class FakeHost: KeyboardHost {
    let proxy = FakeProxy()
    let controller = UIInputViewController()
    var hasFullAccess = true
    var documentIdentifier: UUID? = UUID()
    var documentProxy: UITextDocumentProxy { proxy }
    var needsGlobeKey = false
    var inputController: UIInputViewController { controller }
    var feedbacks: [KeyFeedback] = []
    func openURL(_ url: URL) async -> AppOpener.Outcome { .unavailable }
    func feedback(_ kind: KeyFeedback) { feedbacks.append(kind) }
}
#endif
