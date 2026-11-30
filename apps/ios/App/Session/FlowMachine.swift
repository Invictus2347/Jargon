import Foundation
import JargonCore
import JargonRewrite

// The pure state machine behind DictationSession. No I/O, no audio, no clock: every method takes `now`
// and returns the side effects the session must perform. This is what makes generation, revision,
// dedupe, stale-result and timeout behavior provable in-process (see App/Session/Tests).
//
// Rules this file enforces:
// - `generation` increases by one on every accepted start and never decreases.
// - `revision` increases by one on every state write (`stamp`).
// - A start is accepted only when the session is armed (or a local trigger can arm first).
// - `lastCommandID` is set only by an accepted keyboard start or Auto Prompt (nil for in-app and intent
//   starts), so a refused command can never make the keyboard believe an older result belongs to it.
// - Auto Prompt (selected text, no recording) goes straight to composing. Its failure is `.failed` with no
//   result: the selection is already on screen, so there is nothing to fall back to.
// - Async completions (finish, compose, begin) carry the generation they started under and are dropped
//   unless generation and phase still match.

struct FlowMachineConfig: Equatable, Sendable {
    var armTimeout: TimeInterval = TimeInterval(FlowIPC.defaultArmTimeoutMinutes * 60)
    /// Hard cap on one utterance so a lost keyboard can never leave the session recording forever.
    var maxRecording: TimeInterval = 120
    /// How long an unconsumed result stays published for the keyboard before it is withdrawn.
    var readyHold: TimeInterval = 30
    /// How long a failure stays visible before the session returns to armed.
    var failedHold: TimeInterval = 4
    var transcribeLimit: TimeInterval = 60
    var composeLimit: TimeInterval = 90
    var heartbeatInterval: TimeInterval = 2
    var liveInterval: TimeInterval = 0.1
    /// Keyboard commands older than this are ignored (a replayed file from an earlier moment).
    var commandMaxAge: TimeInterval = 15
    var endCommandMaxAge: TimeInterval = 300
    /// Mirrors settings.readCursorContext; context is dropped here when false.
    var allowCursorContext = false
    var defaultMode: JargonMode = .plain
}

struct StartRequest: Equatable, Sendable {
    var mode: JargonMode
    /// The keyboard command that asked for this start; nil for in-app and intent starts.
    var commandID: UUID?
    var context: CursorContext?
}

enum FlowEffect: Equatable, Sendable {
    case armEngine
    case disarmEngine
    case beginRecording(generation: UInt64, mode: JargonMode)
    case finishRecording(generation: UInt64)
    case cancelRecording
    case cancelPipeline
    case compose(generation: UInt64, mode: JargonMode, original: String, context: CursorContext?)
    /// Auto Prompt: map, then rewrite the selection with the Prompt pipeline.
    case composeSelection(generation: UInt64, selection: String)
    case resultReady(FlowResult)
    case notice(String)
    /// Write `FlowState` to the App Group (the session calls `stamp`).
    case publish
}

enum FlowDisposition: Equatable, Sendable {
    case applied
    case duplicate
    case stale
    case refused(String)
    case ignored
}

/// User-facing wording. Nothing here is a code name.
enum FlowText {
    static let notArmed = "Jargon isn't listening yet. Open Jargon and tap Start session."
    static let stillArming = "Jargon is still getting ready. Try again in a moment."
    static let busy = "Jargon is still working on your last dictation."
    static let lostMicrophone = "Jargon lost the microphone. Open Jargon to start again."
    static let nothingHeard = "Jargon didn't hear anything. Try again."
    static let transcribeTimeout = "Turning your speech into text took too long. Try again."
    static let beginTimeout = "Speech recognition took too long to start. Try again."
    static let composeTimeout = "The rewrite took too long."
    static let composeEmpty = "The rewrite came back empty."
    static let rewriteFallbackNotice = "Rewrite failed, kept your words."
    /// A Command that failed inserts nothing: the spoken instruction is not the text to insert.
    static func commandFailed(_ reason: String) -> String { "Command failed. Nothing was inserted. \(reason)" }
    static let armTimeout = "Couldn't start the microphone. Try again."
    static let promptLibraryNotSaved = "Couldn't update the mappings and roles that Share > Auto Prompt uses. It may use older ones."
    static let mappingsUnreadable = "Couldn't read your mappings. Unlock your iPhone and try again."
    static let sessionTimedOut = "Session ended after a while with no use."
    /// Auto Prompt failure: nothing is inserted and the selection stays as it was.
    static func autoPromptFailed(_ reason: String) -> String { AutoPromptError.failurePrefix + reason }

    static func words(for error: SpeechError) -> String {
        switch error {
        case .microphoneDenied: "Microphone access is off. Turn it on in Settings > Jargon."
        case .speechDenied: "Speech recognition is off. Turn it on in Settings > Jargon."
        case .notArmed: notArmed
        case .alreadyRecording: busy
        case .notRecording: "Jargon wasn't recording."
        case .unavailable(let why): why
        case .audioSession(let why): "Jargon couldn't use the microphone: \(why)"
        case .recognition(let why): "Jargon couldn't turn your speech into text: \(why)"
        case .nothingHeard: nothingHeard
        }
    }

    static func words(for error: Error) -> String {
        if let e = error as? SpeechError { return words(for: e) }
        if let e = error as? ComposeError { return words(for: e, provider: nil) }
        return "Something went wrong: \(error.localizedDescription)"
    }

    /// One wording for every surface (keyboard, app, Auto Prompt extension): `ComposeError.userMessage`.
    static func words(for error: ComposeError, provider: ProviderID?) -> String {
        error.userMessage(provider: provider)
    }
}

struct FlowMachine {
    private(set) var state: FlowState
    var config: FlowMachineConfig
    private(set) var arming = false
    private(set) var starting = false
    private(set) var lastDisposition: FlowDisposition = .ignored
    /// Provider that produced the current/last composed result (for history).
    private(set) var resultProvider: ProviderID?
    /// What the current/last utterance was made from (speech, or an Auto Prompt selection).
    private(set) var activeSource: TextSource = .speech

    private var pendingStart: StartRequest?
    private var seen: [UUID] = []
    private var lastUse: Date
    private var phaseSince: Date
    private var faultSince: Date
    private var lastStamp: Date
    private var lastLive: Date = .distantPast
    private var liveDirty = false
    private var recordingStartedAt: Date?
    private var activeContext: CursorContext?
    private var activeOriginal = ""
    private let makeID: () -> UUID
    private static let seenLimit = 64

    /// `generation`/`revision` restore counters from a previous process so they never go backwards.
    init(
        generation: UInt64 = 0, revision: UInt64 = 0, config: FlowMachineConfig = FlowMachineConfig(),
        now: Date, makeID: @escaping () -> UUID = UUID.init
    ) {
        var s = FlowState()
        s.generation = generation
        s.revision = revision
        s.heartbeat = now
        self.state = s
        self.config = config
        self.lastUse = now; self.phaseSince = now; self.faultSince = now; self.lastStamp = now
        self.makeID = makeID
    }

    var phase: FlowPhase { state.phase }
    /// True when a debounced partial/level update is waiting for the next flush.
    var hasPendingLive: Bool { liveDirty }
    var isIdle: Bool { state.phase == .idle && !arming }

    /// Called by the session for every `.publish`: bumps revision, stamps the heartbeat, fills armedUntil.
    mutating func stamp(now: Date) -> FlowState {
        state.revision &+= 1
        state.heartbeat = now
        state.armedUntil = state.phase == .idle ? nil : lastUse.addingTimeInterval(config.armTimeout)
        lastStamp = now
        liveDirty = false
        return state
    }

    /// Remembers a command id without acting on it (used for the file that was already there at launch).
    mutating func markSeen(_ id: UUID) { _ = remember(id) }

    // MARK: Keyboard commands

    mutating func receive(_ c: FlowCommand, now: Date) -> [FlowEffect] {
        guard remember(c.id) else { return done(.duplicate) }
        state.keyboardLastSeenAt = now
        let limit = c.kind == .end ? config.endCommandMaxAge : config.commandMaxAge
        guard now.timeIntervalSince(c.issuedAt) <= limit else { return done(.stale) }
        switch c.kind {
        case .start:
            return requestStart(StartRequest(mode: c.mode ?? config.defaultMode, commandID: c.id, context: c.context), now: now)
        case .stop: return stop(now: now)
        case .cancel: return cancel(now: now)
        case .consumed: return consumed(c.resultID, now: now)
        case .end: return end(fault: nil, notice: nil, now: now)
        case .autoPrompt: return requestAutoPrompt(commandID: c.id, selection: c.selection, now: now)
        }
    }

    // MARK: Auto Prompt

    /// Accepted like a keyboard start (new generation, `lastCommandID`), so the keyboard's insert guard and
    /// the stale-completion rules apply unchanged. Needs an armed session: the app is what can run a provider.
    mutating func requestAutoPrompt(commandID: UUID, selection: String?, now: Date) -> [FlowEffect] {
        switch state.phase {
        case .idle:
            return refuse(arming ? FlowText.stillArming : FlowText.notArmed, commandID: commandID, now: now)
        case .recording, .transcribing, .composing:
            return refuse(FlowText.busy, commandID: commandID, now: now)
        case .armed where starting:
            return refuse(FlowText.busy, commandID: commandID, now: now)
        case .armed, .ready, .failed:
            break
        }
        if let refusal = AutoPromptInput.check(selection) { return refuse(refusal.message, commandID: commandID, now: now) }
        let text = selection ?? ""
        state.generation &+= 1
        state.lastCommandID = commandID
        state.refusedCommandID = nil
        state.mode = .prompt
        state.result = nil
        clearLive()
        state.fault = nil
        activeContext = nil
        activeOriginal = text
        activeSource = .selection
        resultProvider = nil
        recordingStartedAt = nil
        lastUse = now
        setPhase(.composing, now: now)
        return done(.applied, [.publish, .composeSelection(generation: state.generation, selection: text)])
    }

    // MARK: Arm / start / stop / cancel / end

    mutating func requestArm(now: Date) -> [FlowEffect] {
        if state.phase == .idle {
            if arming { return done(.ignored) }
            arming = true
            return done(.applied, [.armEngine])
        }
        lastUse = now
        return done(.applied, [.publish])
    }

    mutating func armFinished(error: String?, now: Date) -> [FlowEffect] {
        guard arming else {
            // We no longer want it (ended while the permission sheet was up): release the engine.
            return error == nil ? done(.stale, [.disarmEngine]) : done(.stale)
        }
        arming = false
        if let error {
            pendingStart = nil
            setPhase(.idle, now: now)
            state.fault = error
            faultSince = now
            return done(.applied, [.disarmEngine, .publish])
        }
        setPhase(.armed, now: now)
        lastUse = now
        if let queued = pendingStart {
            pendingStart = nil
            return accept(queued, now: now)
        }
        return done(.applied, [.publish])
    }

    mutating func requestStart(_ req: StartRequest, now: Date) -> [FlowEffect] {
        switch state.phase {
        case .idle:
            if req.commandID != nil {
                return refuse(arming ? FlowText.stillArming : FlowText.notArmed, commandID: req.commandID, now: now)
            }
            // A local trigger (in-app button, Action Button, Control Center) can arm first.
            pendingStart = req
            if arming { return done(.applied) }
            arming = true
            return done(.applied, [.armEngine])
        case .recording, .transcribing, .composing:
            return refuse(FlowText.busy, commandID: req.commandID, now: now)
        case .armed:
            return starting ? refuse(FlowText.busy, commandID: req.commandID, now: now) : accept(req, now: now)
        case .ready, .failed:
            return accept(req, now: now)
        }
    }

    mutating func stop(now: Date) -> [FlowEffect] {
        switch state.phase {
        case .recording:
            setPhase(.transcribing, now: now)
            state.level = 0
            lastUse = now
            return done(.applied, [.publish, .finishRecording(generation: state.generation)])
        case .armed where starting:
            return cancel(now: now)  // stop before recording even began: nothing to transcribe
        default:
            return done(.ignored)
        }
    }

    mutating func cancel(now: Date) -> [FlowEffect] {
        switch state.phase {
        case .armed where starting:
            starting = false
            clearLive()
            return done(.applied, [.cancelRecording, .publish])
        case .recording:
            setPhase(.armed, now: now)
            clearLive(); lastUse = now
            return done(.applied, [.cancelRecording, .publish])
        case .transcribing, .composing:
            setPhase(.armed, now: now)
            clearLive(); lastUse = now
            return done(.applied, [.cancelPipeline, .cancelRecording, .publish])
        case .ready:
            setPhase(.armed, now: now)
            state.result = nil; lastUse = now
            return done(.applied, [.publish])
        case .failed:
            setPhase(.armed, now: now)
            lastUse = now
            return done(.applied, [.publish])
        case .idle, .armed:
            return done(.ignored)
        }
    }

    /// The keyboard inserted the result. Only the currently published result id counts, once.
    mutating func consumed(_ resultID: UUID?, now: Date) -> [FlowEffect] {
        guard state.phase == .ready, let current = state.result, current.id == resultID else { return done(.ignored) }
        state.result = nil
        setPhase(.armed, now: now)
        lastUse = now
        return done(.applied, [.publish])
    }

    mutating func end(fault: String?, notice: String?, now: Date) -> [FlowEffect] {
        let wasActive = state.phase != .idle || arming
        guard wasActive || fault != nil else { return done(.ignored) }
        arming = false; starting = false; pendingStart = nil
        setPhase(.idle, now: now)
        state.result = nil
        clearLive()
        state.fault = fault
        faultSince = now
        var fx: [FlowEffect] = [.cancelPipeline, .cancelRecording, .disarmEngine, .publish]
        if let notice { fx.append(.notice(notice)) }
        return done(.applied, fx)
    }

    // MARK: Engine and pipeline completions

    mutating func recordingBegan(generation: UInt64, now: Date) -> [FlowEffect] {
        guard starting, state.phase == .armed, generation == state.generation else {
            return done(.stale, [.cancelRecording])  // a late begin for a start that no longer exists
        }
        starting = false
        setPhase(.recording, now: now)
        recordingStartedAt = now
        lastUse = now
        return done(.applied, [.publish])
    }

    mutating func recordingFailed(generation: UInt64, reason: String, now: Date) -> [FlowEffect] {
        guard starting, state.phase == .armed, generation == state.generation else { return done(.stale) }
        starting = false
        return fail(reason, now: now)
    }

    mutating func partial(_ text: String, generation: UInt64, now: Date) -> [FlowEffect] {
        guard generation == state.generation, state.phase == .recording || state.phase == .transcribing else {
            return done(.stale)
        }
        state.partialText = text.isEmpty ? nil : text
        return live(now: now)
    }

    mutating func level(_ value: Float, generation: UInt64, now: Date) -> [FlowEffect] {
        guard generation == state.generation, state.phase == .recording else { return done(.stale) }
        state.level = min(max(value.isFinite ? value : 0, 0), 1)
        return live(now: now)
    }

    /// Publishes a partial/level that was throttled away, if one is still waiting.
    mutating func flushLive(now: Date) -> [FlowEffect] {
        guard liveDirty, state.phase == .recording || state.phase == .transcribing else { return [] }
        lastLive = now
        return [.publish]
    }

    mutating func transcribed(generation: UInt64, original: String, now: Date) -> [FlowEffect] {
        guard state.phase == .transcribing, generation == state.generation else { return done(.stale) }
        let text = original.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return fail(FlowText.nothingHeard, now: now) }
        activeOriginal = text
        guard state.mode.usesProvider else { return ready(text: text, fallback: nil, provider: nil, now: now) }
        setPhase(.composing, now: now)
        return done(.applied, [.publish, .compose(generation: generation, mode: state.mode, original: text, context: activeContext)])
    }

    mutating func transcriptionFailed(generation: UInt64, reason: String, now: Date) -> [FlowEffect] {
        guard state.phase == .transcribing, generation == state.generation else { return done(.stale) }
        return fail(reason, now: now)
    }

    mutating func composed(generation: UInt64, text: String, provider: ProviderID, now: Date) -> [FlowEffect] {
        guard state.phase == .composing, generation == state.generation else { return done(.stale) }
        let out = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !out.isEmpty else { return composeFailure(FlowText.composeEmpty, now: now) }
        return ready(text: out, fallback: nil, provider: provider, now: now)
    }

    mutating func composeFailed(generation: UInt64, reason: String, now: Date) -> [FlowEffect] {
        guard state.phase == .composing, generation == state.generation else { return done(.stale) }
        return composeFailure(reason, now: now)
    }

    /// Prompt: publish the mapped original, labelled. Command: the transcript is an instruction, not text to
    /// insert (and may already have been sent to a provider), so a failure is `.failed` with no result.
    private mutating func composeFailure(_ reason: String, now: Date) -> [FlowEffect] {
        if activeSource == .selection { return fail(FlowText.autoPromptFailed(reason), now: now) }
        if state.mode == .command { return fail(FlowText.commandFailed(reason), now: now) }
        return ready(text: activeOriginal, fallback: reason, provider: nil, now: now)
    }

    // MARK: Time

    /// Called about once a second while the session is not idle.
    mutating func tick(now: Date, engineArmed: Bool) -> [FlowEffect] {
        guard state.phase != .idle else { return [] }
        if !engineArmed && !arming {
            return end(fault: FlowText.lostMicrophone, notice: nil, now: now)
        }
        var fx: [FlowEffect] = []
        switch state.phase {
        case .recording:
            lastUse = now
            if let started = recordingStartedAt, now.timeIntervalSince(started) >= config.maxRecording {
                fx += stop(now: now)
                fx.append(.notice("Stopped listening after \(Int(config.maxRecording)) seconds."))
            }
        case .transcribing:
            lastUse = now
            if now.timeIntervalSince(phaseSince) >= config.transcribeLimit {
                fx += [.cancelPipeline, .cancelRecording]
                fx += fail(FlowText.transcribeTimeout, now: now)
            }
        case .composing:
            lastUse = now
            if now.timeIntervalSince(phaseSince) >= config.composeLimit {
                fx.append(.cancelPipeline)
                fx += composeFailure(FlowText.composeTimeout, now: now)
            }
        case .ready:
            if now.timeIntervalSince(phaseSince) >= config.readyHold {
                state.result = nil
                setPhase(.armed, now: now)
                fx.append(.publish)
            }
        case .failed:
            if now.timeIntervalSince(phaseSince) >= config.failedHold {
                setPhase(.armed, now: now)
                fx.append(.publish)
            }
        case .armed:
            if !starting, now.timeIntervalSince(lastUse) >= config.armTimeout {
                return end(fault: nil, notice: FlowText.sessionTimedOut, now: now)
            }
        case .idle:
            break
        }
        if state.fault != nil, state.phase != .failed, state.phase != .idle,
            now.timeIntervalSince(faultSince) >= config.failedHold
        {
            state.fault = nil
            fx.append(.publish)
        }
        if !fx.contains(.publish), now.timeIntervalSince(lastStamp) >= config.heartbeatInterval - 0.05 {
            fx.append(.publish)
        }
        lastDisposition = .applied
        return fx
    }

    // MARK: Internals

    private mutating func accept(_ req: StartRequest, now: Date) -> [FlowEffect] {
        state.generation &+= 1
        state.lastCommandID = req.commandID
        state.refusedCommandID = nil
        state.mode = req.mode
        state.result = nil
        clearLive()
        state.fault = nil
        activeContext = gate(req)
        activeOriginal = ""
        activeSource = .speech
        resultProvider = nil
        starting = true
        setPhase(.armed, now: now)
        recordingStartedAt = nil
        lastUse = now
        return done(.applied, [.publish, .beginRecording(generation: state.generation, mode: req.mode)])
    }

    /// Context leaves the keyboard only with consent, only for Command, capped.
    private func gate(_ req: StartRequest) -> CursorContext? {
        guard config.allowCursorContext, req.mode == .command, let c = req.context else { return nil }
        return CursorContext(before: c.before, selected: c.selected, after: c.after)  // re-applies the caps
    }

    private mutating func refuse(_ message: String, commandID: UUID? = nil, now: Date) -> [FlowEffect] {
        state.fault = message
        state.refusedCommandID = commandID
        faultSince = now
        return done(.refused(message), [.publish])
    }

    private mutating func fail(_ reason: String, now: Date) -> [FlowEffect] {
        setPhase(.failed, now: now)
        clearLive()
        state.fault = reason
        faultSince = now
        return done(.applied, [.publish])
    }

    private mutating func ready(text: String, fallback: String?, provider: ProviderID?, now: Date) -> [FlowEffect] {
        let result = FlowResult(
            id: makeID(), generation: state.generation, mode: state.mode, original: activeOriginal,
            text: text, fallbackReason: fallback, createdAt: now)
        state.result = result
        resultProvider = provider
        setPhase(.ready, now: now)
        state.partialText = nil
        state.level = 0
        lastUse = now
        return done(.applied, [.publish, .resultReady(result)])
    }

    private mutating func setPhase(_ phase: FlowPhase, now: Date) {
        if phase != state.phase { state.fault = nil }
        state.phase = phase
        phaseSince = now
    }

    private mutating func clearLive() {
        state.partialText = nil
        state.level = 0
        liveDirty = false
    }

    private mutating func live(now: Date) -> [FlowEffect] {
        lastDisposition = .applied
        if now.timeIntervalSince(lastLive) >= config.liveInterval {
            lastLive = now
            return [.publish]
        }
        liveDirty = true
        return []
    }

    private mutating func remember(_ id: UUID) -> Bool {
        if seen.contains(id) { return false }
        seen.append(id)
        if seen.count > Self.seenLimit { seen.removeFirst(seen.count - Self.seenLimit) }
        return true
    }

    private mutating func done(_ disposition: FlowDisposition, _ effects: [FlowEffect] = []) -> [FlowEffect] {
        lastDisposition = disposition
        return effects
    }
}
