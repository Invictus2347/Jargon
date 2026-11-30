import UIKit
import Observation
import JargonCore
import os

/// Keyboard side of the Jargon IPC. Rust-equivalent authority (session, generation, revision) stays in the
/// app; this type only presents the app's actual state and asks for things over `FlowChannel`.
/// Nothing here pretends to record: "listening" is shown only while a fresh state says so.
@MainActor @Observable
final class FlowClient {
    enum Guidance: Equatable { case fullAccess, openFailed }

    enum Presentation: Equatable {
        case noFullAccess
        case offline
        case opening
        case ready
        case starting
        case recording(level: Float, partial: String?)
        case transcribing
        case composing
        /// Our Auto Prompt is being rewritten in the app with this provider.
        case autoPrompting(ProviderID)
        case busyElsewhere
        case inserted
        case notice(String, isError: Bool)
    }

    struct Notice: Equatable { var text: String; var isError: Bool; var until: Date }

    // Presented to the UI.
    var mode: JargonMode { didSet { if mode != oldValue { KeyboardLocalPrefs.setLastMode(mode) } } }
    var guidance: Guidance?
    private(set) var fullAccess = false
    private(set) var state: FlowState?
    private(set) var now: Date = .now
    private(set) var notice: Notice?
    private(set) var settings = JargonSettings()
    /// The host field's current selection (`textDocumentProxy.selectedText`), refreshed on every text/selection
    /// change and once a second. Drives the Auto Prompt button.
    private(set) var selection: String?
    private var openingUntil: Date?
    private var flashUntil: Date?
    private var guardian = InsertGuard()

    @ObservationIgnored weak var host: KeyboardHost?
    /// Lets the typing layer re-evaluate auto-capitalization after dictated text lands.
    @ObservationIgnored var onInserted: (() -> Void)?
    @ObservationIgnored private var channel: FlowChannel?
    @ObservationIgnored private var ticker: Task<Void, Never>?
    @ObservationIgnored private var active = false
    @ObservationIgnored private var lastRevision: UInt64 = 0
    @ObservationIgnored private var lastProgressAt: Date = .now
    @ObservationIgnored private let log = Logger(subsystem: "com.jargon.ios.keyboard", category: "flow")

    static let idleTickInterval: Duration = .seconds(1)
    static let busyTickInterval: Duration = .milliseconds(250)
    static let heartbeatTimeout: TimeInterval = 10
    private static let ackTimeout: TimeInterval = 5
    private static let stallTimeout: TimeInterval = 45

    init() {
        mode = KeyboardLocalPrefs.lastMode() ?? .plain
    }

    // MARK: Lifecycle

    func activate() {
        active = true
        fullAccess = host?.hasFullAccess ?? false
        guard fullAccess else { state = nil; return }
        settings = KeyboardSettings.load(hasFullAccess: true)
        // A default changed in the app reaches a keyboard that was already used; the user's own pick otherwise stays.
        let choice = KeyboardModeChoice.resolve(
            lastMode: KeyboardLocalPrefs.lastMode(),
            basedOnDefault: KeyboardModeChoice.storedBasis(),
            appDefault: settings.defaultMode)
        if mode != choice.mode { mode = choice.mode }
        KeyboardModeChoice.storeBasis(choice.basedOnDefault)
        if channel == nil {
            channel = try? FlowChannel()
            if let channel {
                // Darwin callbacks arrive on an arbitrary thread: hop to the main actor before touching state.
                channel.observe(FlowIPC.stateNotification, handler: Self.notificationHandler(for: self))
            } else {
                log.error("App Group container unavailable")
                show("Can't reach the Jargon app", isError: true)
            }
        }
        refresh()
        ticker?.cancel()
        ticker = Task { [weak self] in
            while !Task.isCancelled {
                // The Darwin notification is the fast path. While our own dictation is in flight, poll the
                // state file four times a second as insurance: a dropped notification then costs at most
                // 250 ms instead of up to a second before the result is inserted.
                let busy = self?.guardian.hasTicket ?? false
                try? await Task.sleep(for: busy ? Self.busyTickInterval : Self.idleTickInterval)
                guard !Task.isCancelled else { return }
                self?.tick()
            }
        }
    }

    func deactivate() {
        active = false
        ticker?.cancel(); ticker = nil
    }

    /// Built in a nonisolated context on purpose: a closure literal formed inside a main-actor method would
    /// be main-actor isolated and trap when the Darwin center calls it from another thread.
    nonisolated private static func notificationHandler(for client: FlowClient) -> @Sendable () -> Void {
        { [weak client] in
            Task { @MainActor in client?.refresh() }
        }
    }

    // MARK: State

    func refresh() {
        updateSelection()
        guard active, fullAccess, let channel else { return }
        now = .now
        do {
            let read = try channel.readState()
            if let read, read.revision != lastRevision || read.generation != state?.generation {
                lastProgressAt = now
                lastRevision = read.revision
            }
            state = read
        } catch FlowChannel.Failure.schemaMismatch(let v) {
            state = nil
            show("Update Jargon (IPC v\(v))", isError: true)
            return
        } catch {
            log.error("state read failed: \(String(describing: error), privacy: .public)")
            return
        }
        if live { openingUntil = nil; if guidance == .openFailed { guidance = nil } }
        evaluateGuard()
    }

    private func tick() {
        guard active else { return }
        now = .now
        if let n = notice, n.until <= now { notice = nil }
        if let f = flashUntil, f <= now { flashUntil = nil }
        if let o = openingUntil, o <= now { openingUntil = nil }
        refresh()
        if let ticket = guardian.ticket {
            if !live {
                guardian.clear()
                show("Jargon stopped. Tap the mic to start it again.", isError: true)
            } else if ticket.generation == nil, now.timeIntervalSince(ticket.issuedAt) > Self.ackTimeout {
                guardian.clear()
                show("Jargon didn't answer. Check the session in the app.", isError: true)
            } else if now.timeIntervalSince(lastProgressAt) > Self.stallTimeout {
                guardian.clear()
                show("Dictation timed out.", isError: true)
            }
        }
    }

    /// True only for a state the app wrote recently while armed or working.
    var live: Bool {
        guard let s = state, s.phase != .idle else { return false }
        if now.timeIntervalSince(s.heartbeat) > Self.heartbeatTimeout { return false }
        if s.phase == .armed, let until = s.armedUntil, until < now { return false }
        return true
    }

    var presentation: Presentation {
        guard fullAccess else { return .noFullAccess }
        if let f = flashUntil, f > now { return .inserted }
        if let n = notice, n.until > now { return .notice(n.text, isError: n.isError) }
        if let o = openingUntil, o > now, !live { return .opening }
        guard live, let s = state else { return .offline }
        if guardian.hasTicket {
            guard guardian.acknowledged else { return .starting }
            if guardian.ticket?.isAutoPrompt == true {
                return s.phase == .composing || s.phase == .ready ? .autoPrompting(settings.promptProvider) : .starting
            }
            switch s.phase {
            case .recording: return .recording(level: s.level, partial: s.partialText)
            case .transcribing: return .transcribing
            case .composing, .ready: return .composing
            default: return .starting
            }
        }
        switch s.phase {
        case .armed, .ready: return .ready
        case .failed: return s.fault.map { .notice($0, isError: true) } ?? .ready
        case .recording, .transcribing, .composing: return .busyElsewhere
        case .idle: return .offline
        }
    }

    /// The mic can be tapped in these presentations.
    var micEnabled: Bool {
        switch presentation {
        case .starting, .transcribing, .composing, .autoPrompting, .busyElsewhere, .opening: false
        default: true
        }
    }

    var modePickerEnabled: Bool {
        switch presentation {
        case .recording, .starting, .transcribing, .composing, .autoPrompting: false
        default: true
        }
    }

    /// Shown in place of the status pill when text is selected and nothing of ours is in flight.
    var showsAutoPrompt: Bool {
        guard let selection, !selection.isEmpty, !guardian.hasTicket else { return false }
        switch presentation {
        case .ready, .offline, .noFullAccess: return true
        default: return false
        }
    }

    // MARK: Auto Prompt

    func updateSelection() {
        let current = host?.documentProxy.selectedText
        if current != selection { selection = current }
    }

    /// Sends the selection to the armed app for the Prompt pipeline. The result replaces the selection only
    /// through the insert guard, and only if the selection is still exactly what was sent.
    func autoPromptTapped() {
        guard let host else { return }
        fullAccess = host.hasFullAccess
        guard fullAccess else { guidance = .fullAccess; host.feedback(.warning); return }
        let selected = host.documentProxy.selectedText
        if let refusal = AutoPromptInput.check(selected) {
            show(refusal.message, isError: true, seconds: 6)
            host.feedback(.warning)
            return
        }
        guard !guardian.hasTicket else { return }
        if channel == nil { activate() }
        refresh()
        host.feedback(.modifier)
        // Composition runs in the app (keys, consent, mappings and History live there): it must be armed.
        guard live, let phase = state?.phase else { Task { await openApp() }; return }
        guard phase == .armed || phase == .ready || phase == .failed, let channel, let selected else {
            show(FlowTextKeyboard.busy, isError: false)
            return
        }
        guard let documentID = host.documentIdentifier else {
            show("Tap the text field again, then Auto Prompt.", isError: false)
            return
        }
        settings = KeyboardSettings.load(hasFullAccess: true)
        let command = FlowCommand(kind: .autoPrompt, selection: selected)
        guardian.begin(startID: command.id, documentID: documentID, selection: selected)
        lastProgressAt = now
        do { try channel.send(command) } catch {
            guardian.clear()
            show("Couldn't reach Jargon", isError: true)
        }
    }

    // MARK: Mic

    func micTapped() {
        guard let host else { return }
        fullAccess = host.hasFullAccess
        guard fullAccess else { guidance = .fullAccess; host.feedback(.warning); return }
        if channel == nil { activate() }
        refresh()
        host.feedback(.modifier)
        if guardian.hasTicket {
            if live, state?.phase == .recording, guardian.acknowledged { sendControl(.stop) }
            return
        }
        guard live, let phase = state?.phase else { Task { await openApp() }; return }
        switch phase {
        case .armed, .ready, .failed: startUtterance()
        default: break
        }
    }

    /// Long press on the mic cancels our own utterance. It never touches anyone else's.
    func micLongPressed() {
        guard guardian.hasTicket, fullAccess else { return }
        host?.feedback(.warning)
        sendControl(.cancel)
        guardian.clear()
        show("Cancelled", isError: false, seconds: 1.5)
    }

    private func startUtterance() {
        guard let host, let channel else { return }
        settings = KeyboardSettings.load(hasFullAccess: true)
        var context: CursorContext?
        if settings.readCursorContext {
            let proxy = host.documentProxy
            if mode == .command {
                context = CursorContext(
                    before: proxy.documentContextBeforeInput ?? "",
                    selected: proxy.selectedText,
                    after: proxy.documentContextAfterInput ?? "")
            }
        }
        let command = FlowCommand(kind: .start, mode: mode, context: context)
        guard let documentID = host.documentIdentifier else {
            show("Tap the text field again, then the mic.", isError: false)
            return
        }
        guardian.begin(startID: command.id, documentID: documentID)
        lastProgressAt = now
        do { try channel.send(command) } catch {
            guardian.clear()
            show("Couldn't reach Jargon", isError: true)
        }
    }

    private func sendControl(_ kind: FlowCommandKind) {
        guard let channel else { return }
        let command = FlowCommand(kind: kind)
        guardian.own(commandID: command.id)
        do { try channel.send(command) } catch { show("Couldn't reach Jargon", isError: true) }
    }

    private func openApp() async {
        guidance = nil
        openingUntil = now.addingTimeInterval(8)
        let outcome = await host?.openURL(FlowIPC.url(.arm)) ?? .unavailable
        log.info("open arm url outcome: \(String(describing: outcome), privacy: .public)")
        switch outcome {
        case .opened: break
        case .refused, .unavailable:
            openingUntil = nil
            if !live { guidance = .openFailed }
        }
    }

    func dismissNotice() { notice = nil }

    func show(_ text: String, isError: Bool, seconds: TimeInterval = 4) {
        notice = Notice(text: text, isError: isError, until: Date.now.addingTimeInterval(seconds))
    }

    // MARK: Insert guard

    private func evaluateGuard() {
        guard let host else { return }
        switch guardian.evaluate(
            state: state ?? FlowState(), documentID: host.documentIdentifier,
            selection: host.documentProxy.selectedText)
        {
        case .idle, .waiting:
            break
        case .insert(let result):
            commit(result, host: host)
        case .drop(let reason):
            switch reason {
            case .fieldChanged: show("Field changed. Your text is kept in Jargon.", isError: false, seconds: 5)
            case .superseded: show("Another dictation took over.", isError: false)
            case .appStopped: show("Jargon stopped. Tap the mic to start it again.", isError: true)
            case .nothingHeard: show("Didn't catch that.", isError: false, seconds: 2)
            case .failed(let why): show(why ?? "Dictation failed.", isError: true, seconds: 6)
            case .refused(let why): show(why ?? "Jargon couldn't start that.", isError: true, seconds: 5)
            case .selectionChanged:
                show("Selection changed, so nothing was replaced. The prompt is in Jargon.", isError: false, seconds: 6)
            }
        }
    }

    private func commit(_ result: FlowResult, host: KeyboardHost) {
        // Mark first: whatever happens next, this id can never be inserted a second time.
        guardian.markConsumed(result.id)
        guardian.clear()
        let text = Self.insertionText(result.text, proxy: host.documentProxy)
        defer { onInserted?() }
        guard !text.isEmpty else {
            show("Didn't catch that.", isError: false, seconds: 2)
            sendConsumed(result.id)
            return
        }
        host.documentProxy.insertText(text)
        sendConsumed(result.id)
        if let reason = result.fallbackReason {
            // The rewrite failed and the user's own words were inserted. Say so; never show success.
            show(reason, isError: true, seconds: 7)
            host.feedback(.warning)
        } else {
            updateSelection()
            flashUntil = Date.now.addingTimeInterval(1.4)
            host.feedback(.success)
        }
    }

    private func sendConsumed(_ id: UUID) {
        try? channel?.send(FlowCommand(kind: .consumed, resultID: id))
    }

    /// Dictated text follows a word with a space, like system dictation. Never when replacing a selection.
    nonisolated static func insertionText(_ text: String, needsSpaceAfter before: String?, hasSelection: Bool) -> String {
        guard !hasSelection, let last = before?.last, let first = text.first else { return text }
        let afterWord = last.isLetter || last.isNumber || ".,!?;:".contains(last)
        return afterWord && (first.isLetter || first.isNumber) ? " " + text : text
    }

    private static func insertionText(_ text: String, proxy: UITextDocumentProxy) -> String {
        insertionText(text, needsSpaceAfter: proxy.documentContextBeforeInput, hasSelection: proxy.selectedText != nil)
    }
}

/// Keyboard-side wording that mirrors the app's FlowText (the keyboard does not link the app).
enum FlowTextKeyboard {
    static let busy = "Jargon is still working on your last dictation."
}
