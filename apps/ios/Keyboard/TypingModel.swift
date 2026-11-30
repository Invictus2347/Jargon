import UIKit
import Observation

/// State and actions for the QWERTY. Insertion goes straight to `textDocumentProxy`; nothing is buffered.
@MainActor @Observable
final class TypingModel {
    enum Page { case letters, numbers, symbols }
    enum Shift { case off, once, locked }

    var page: Page = .letters
    private(set) var shift: Shift = .off
    private(set) var pressedRow: Int?
    /// Bumped when the field's traits change so the view re-reads return label and layout hints.
    private(set) var traitsVersion = 0
    /// The system asks every keyboard to draw its own globe key when this is true. It can change after the
    /// view loads (keyboards added or removed, a hardware keyboard attached), so it is re-read, never cached once.
    private(set) var needsGlobe = false

    @ObservationIgnored weak var host: KeyboardHost?
    @ObservationIgnored private var lastShiftTap: Date = .distantPast
    @ObservationIgnored private var lastSpaceTap: Date = .distantPast
    @ObservationIgnored private var cursorAccumulator: CGFloat = 0
    @ObservationIgnored private var cursorMoved = false
    /// The letters page was swapped for numbers because the field is numeric (not because the user asked).
    @ObservationIgnored private var forcedNumbers = false
    @ObservationIgnored private var lastTraits: FieldTraits?

    private var proxy: UITextDocumentProxy? { host?.documentProxy }

    // MARK: Field traits

    var keyboardType: UIKeyboardType { _ = traitsVersion; return proxy?.keyboardType ?? .default }
    var isEmailField: Bool { keyboardType == .emailAddress }
    var isURLField: Bool { keyboardType == .URL || keyboardType == .webSearch }
    var returnTitle: String {
        _ = traitsVersion
        switch proxy?.returnKeyType ?? .default {
        case .go: return "go"
        case .google, .yahoo, .search: return "search"
        case .join: return "join"
        case .next: return "next"
        case .route: return "route"
        case .send: return "send"
        case .done: return "done"
        case .emergencyCall: return "call"
        case .continue: return "continue"
        default: return "return"
        }
    }
    var returnIsAccent: Bool { returnTitle != "return" && returnTitle != "next" }
    var isNumericField: Bool {
        switch keyboardType {
        case .numberPad, .phonePad, .decimalPad, .asciiCapableNumberPad, .numbersAndPunctuation: return true
        default: return false
        }
    }

    private struct FieldTraits: Equatable {
        let keyboardType: UIKeyboardType
        let returnKeyType: UIReturnKeyType
    }

    /// Called from `viewWillAppear` and whenever the host app's text may have changed (every keystroke).
    /// Only a real change of the field's traits invalidates the key views; typing must not redraw the QWERTY.
    func fieldDidChange() {
        refreshGlobe()
        let traits = FieldTraits(
            keyboardType: proxy?.keyboardType ?? .default,
            returnKeyType: proxy?.returnKeyType ?? .default)
        if traits != lastTraits {
            lastTraits = traits
            traitsVersion += 1
            if isNumericField {
                if page == .letters { page = .numbers; forcedNumbers = true }
            } else if forcedNumbers {
                // Leaving a numeric field: the numbers page was ours, so give the letters back.
                forcedNumbers = false
                if page == .numbers { page = .letters }
            }
        }
        refreshAutoShift()
    }

    /// Re-reads whether the system wants the keyboard to draw its own globe key.
    func refreshGlobe() {
        let needs = host?.needsGlobeKey ?? false
        if needs != needsGlobe { needsGlobe = needs }
    }

    // MARK: Touch bookkeeping (for popup stacking)

    func pressed(row: Int) { pressedRow = row }
    func released(row: Int) { if pressedRow == row { pressedRow = nil } }

    // MARK: Typing

    func type(_ character: String) {
        guard let proxy else { return }
        let output = page == .letters && shift != .off ? character.uppercased() : character
        proxy.insertText(output)
        lastSpaceTap = .distantPast
        if shift == .once { shift = .off }
    }

    func space() {
        guard let proxy else { return }
        let now = Date.now
        // Double space becomes ". " after a word, like the system keyboard.
        if now.timeIntervalSince(lastSpaceTap) < 0.45,
            let before = proxy.documentContextBeforeInput, before.hasSuffix(" "),
            let beforeSpace = before.dropLast().last, beforeSpace.isLetter || beforeSpace.isNumber
        {
            proxy.deleteBackward()
            proxy.insertText(". ")
            lastSpaceTap = .distantPast
            if shift != .locked { shift = .once }
            return
        }
        proxy.insertText(" ")
        lastSpaceTap = now
        if shift == .once { shift = .off }
    }

    func returnKey() {
        proxy?.insertText("\n")
        lastSpaceTap = .distantPast
    }

    func deleteBackward() {
        proxy?.deleteBackward()
        lastSpaceTap = .distantPast
    }

    func shiftTapped() {
        let now = Date.now
        let quick = now.timeIntervalSince(lastShiftTap) < 0.35
        switch shift {
        case .off: shift = quick ? .locked : .once
        case .once: shift = quick ? .locked : .off
        case .locked: shift = .off
        }
        lastShiftTap = now
    }

    func setPage(_ new: Page) {
        page = new
        forcedNumbers = false
        if new == .letters { refreshAutoShift() }
    }

    // MARK: Cursor trackpad on the space bar

    func spaceDragBegan() { cursorAccumulator = 0; cursorMoved = false }

    /// Returns true once the drag has turned into cursor movement (so the space must not be typed).
    func spaceDragChanged(deltaX: CGFloat) -> Bool {
        cursorAccumulator += deltaX
        let step: CGFloat = 9
        while abs(cursorAccumulator) >= step {
            let direction = cursorAccumulator > 0 ? 1 : -1
            proxy?.adjustTextPosition(byCharacterOffset: direction)
            cursorAccumulator -= step * CGFloat(direction)
            cursorMoved = true
        }
        return cursorMoved
    }

    // MARK: Auto capitalization

    func refreshAutoShift() {
        guard page == .letters, shift != .locked, let proxy else { return }
        shift =
            Self.shouldAutoCapitalize(
                type: proxy.autocapitalizationType ?? .none,
                before: proxy.documentContextBeforeInput) ? .once : .off
    }

    nonisolated static func shouldAutoCapitalize(type: UITextAutocapitalizationType, before: String?) -> Bool {
        switch type {
        case .none: return false
        case .allCharacters: return true
        case .words:
            guard let last = before?.last else { return true }
            return last.isWhitespace
        case .sentences:
            guard let before, !before.isEmpty else { return true }
            if before.last == "\n" { return true }
            guard before.last == " " else { return false }
            let trimmed = before.trimmingCharacters(in: .whitespaces)
            guard let end = trimmed.last else { return true }
            return end == "." || end == "!" || end == "?" || end == "\n"
        @unknown default: return false
        }
    }
}
