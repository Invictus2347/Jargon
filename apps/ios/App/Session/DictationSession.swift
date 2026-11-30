import Foundation
import Observation
import SwiftUI
import UIKit
import UniformTypeIdentifiers
import JargonCore
import JargonSpeech
import JargonRewrite

/// The single authority for session/generation/revision on iPhone (the desktop Rust role).
/// The UI reads this surface only.
///
/// All decisions live in `FlowMachine` (pure, tested). This class owns the I/O around it: the App Group
/// channel, the speech engine, mappings, the composer, history and timers.
@MainActor @Observable
public final class DictationSession {
    public private(set) var state = FlowState()
    public private(set) var settings: JargonSettings
    /// Transient UI notice ("Copied", "Rewrite failed, kept your words").
    public private(set) var notice: String?
    /// Last finished result, kept in the app (Copy/Share) even after the keyboard consumed or the hold expired.
    public private(set) var lastResult: FlowResult?
    /// True while microphone/speech permission or audio session start is in flight.
    public private(set) var isArming = false
    /// True after the keyboard opened Jargon to arm: show "swipe back to your app".
    public private(set) var swipeBackPrompt = false
    /// When a keyboard command last reached the app (persisted; drives Setup "keyboard has connected").
    public private(set) var keyboardLastSeenAt: Date?
    /// False when the App Group is unavailable (unsigned simulator build): the app works, the keyboard cannot.
    public let keyboardLinkAvailable: Bool

    public let settingsStore: SettingsStore
    public let mappingStore: MappingStore
    public let roleStore: RoleStore
    public let historyStore: HistoryStore
    public let keychain: KeychainStore
    public let composer: Composer
    public let speech: SpeechEngine

    @ObservationIgnored private var machine: FlowMachine
    @ObservationIgnored private let channel: FlowChannel?
    /// App Group copy of mappings and custom roles for the Auto Prompt action extension (nil in tests/unsigned).
    @ObservationIgnored private let promptLibrary: PromptLibraryFile?
    @ObservationIgnored private let mappingEngine: MappingEngine
    @ObservationIgnored private let clock: () -> Date
    @ObservationIgnored private let tickerEnabled: Bool
    @ObservationIgnored private let defaults: UserDefaults?
    @ObservationIgnored private var routeTask: Task<Void, Never>?
    @ObservationIgnored private var armTask: Task<Void, Never>?
    @ObservationIgnored private var beginTask: Task<Void, Never>?
    @ObservationIgnored private var pipelineTask: Task<Void, Never>?
    /// The pipeline task most recently cancelled, kept so `settled()` can wait for it to unwind.
    @ObservationIgnored private var cancelledPipelineTask: Task<Void, Never>?
    @ObservationIgnored private var prewarmTask: Task<Void, Never>?
    @ObservationIgnored private var tickerTask: Task<Void, Never>?
    @ObservationIgnored private var flushTask: Task<Void, Never>?
    @ObservationIgnored private var noticeTask: Task<Void, Never>?
    @ObservationIgnored private var terminateObserver: NSObjectProtocol?
    @ObservationIgnored private var warnedSchema = false
    /// Starts true so a session created before the first scene callback still receives parked routes.
    @ObservationIgnored private var sceneActive = true
    /// Last mappings/roles that were read successfully, used when a store throws (phone locked, file protection).
    @ObservationIgnored private var lastGoodMappings: [Mapping]?
    @ObservationIgnored private var lastGoodRoles: [String: RolePreset] = [:]
    /// Upper bound for permission prompts plus audio session start; `arming` can never stick past it.
    @ObservationIgnored var armDeadline: TimeInterval = 45
    /// Drives the arm deadline's timer; tests substitute a clock they advance by hand.
    @ObservationIgnored var deadlineClock: any Clock<Duration> = ContinuousClock()

    private static let keyboardSeenKey = "keyboardLastSeenAt"
    private static let beginDeadline: TimeInterval = 15
    private static let finishDeadline: TimeInterval = 30
    private static let composeDeadline: TimeInterval = 45
    private static let vocabularyLimit = 100

    /// Production initializer: App Group channel when available.
    public convenience init(
        settingsStore: SettingsStore, mappingStore: MappingStore, roleStore: RoleStore,
        historyStore: HistoryStore, keychain: KeychainStore, composer: Composer, speech: SpeechEngine
    ) {
        self.init(
            settingsStore: settingsStore, mappingStore: mappingStore, roleStore: roleStore,
            historyStore: historyStore, keychain: keychain, composer: composer, speech: speech,
            channel: try? FlowChannel(), mappingEngine: PhraseMappingEngine(), clock: { Date() }, tickerEnabled: true,
            defaults: UserDefaults(suiteName: FlowIPC.appGroup), promptLibrary: try? PromptLibraryFile())
    }

    /// Full initializer. Tests inject a temp-directory `FlowChannel`, fake engines and a controllable clock.
    init(
        settingsStore: SettingsStore, mappingStore: MappingStore, roleStore: RoleStore,
        historyStore: HistoryStore, keychain: KeychainStore, composer: Composer, speech: SpeechEngine,
        channel: FlowChannel?, mappingEngine: MappingEngine, clock: @escaping () -> Date, tickerEnabled: Bool,
        defaults: UserDefaults?, promptLibrary: PromptLibraryFile? = nil
    ) {
        self.settingsStore = settingsStore; self.mappingStore = mappingStore; self.roleStore = roleStore
        self.historyStore = historyStore; self.keychain = keychain; self.composer = composer; self.speech = speech
        self.channel = channel; self.mappingEngine = mappingEngine; self.clock = clock; self.tickerEnabled = tickerEnabled
        self.defaults = defaults
        self.promptLibrary = promptLibrary
        self.keyboardLinkAvailable = channel != nil
        let loaded = settingsStore.load()
        self.settings = loaded

        // Counters continue from whatever the previous process published, so a keyboard never sees them go backwards.
        let previous = (try? channel?.readState()) ?? nil
        var machine = FlowMachine(
            generation: previous?.generation ?? 0, revision: previous?.revision ?? 0,
            config: FlowMachineConfig(), now: clock())
        if let old = (try? channel?.readCommand()) ?? nil { machine.markSeen(old.id) }  // never replay the file left on disk
        channel?.clearCommand()  // and never leave a command (maybe with cursor context) at rest
        self.machine = machine
        self.keyboardLastSeenAt = defaults?.object(forKey: Self.keyboardSeenKey) as? Date
        applySettingsToMachine()

        channel?.observe(FlowIPC.commandNotification) { [weak self] in
            Task { @MainActor in self?.pollCommand() }
        }
        // An intent that ran in another process (widget extension) parks its route and posts this.
        channel?.observe(IntentRouter.parkedNotification) { [weak self] in
            Task { @MainActor in
                guard let self, self.sceneActive else { return }  // otherwise delivered when the scene turns active
                IntentRouter.shared.drainPending()
            }
        }
        terminateObserver = NotificationCenter.default.addObserver(
            forName: UIApplication.willTerminateNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.appWillTerminate() }
        }
        run([.publish])  // a stale "armed" file from a killed process must not survive this launch
        exportPromptLibrary()
    }

    /// One session per process. The App scene, App Intents and tests of the real wiring all use this.
    public static let shared: DictationSession = {
        let session = live()
        // Intents are a trusted trigger (the user pressed the Action Button / control): they may start recording.
        IntentRouter.shared.attach { [weak session] route in session?.handleTrusted(route) }
        return session
    }()

    public static func live() -> DictationSession {
        let docs = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let settings = AppGroupSettingsStore()
        // Shared with the Auto Prompt action extension (not the keyboard). Older keys move in on first use.
        let keychain = KeychainStore(accessGroup: KeychainStore.sharedAccessGroup())
        return DictationSession(
            settingsStore: settings, mappingStore: FileMappingStore(directory: docs),
            roleStore: FileRoleStore(directory: docs), historyStore: FileHistoryStore(directory: docs),
            keychain: keychain, composer: RewriteComposer(settings: settings, keychain: keychain),
            speech: LiveSpeechEngine())
    }

    // MARK: Public commands

    /// URL routes (any app or web page can open `jargon://`): `.arm` and `.start` only arm, `.end` ends.
    /// A URL never begins recording; starts come from keyboard commands, in-app taps or App Intents.
    public func handle(_ route: FlowRoute) {
        routeTask = Task { await perform(route, trusted: false) }
    }

    /// Routes from App Intents (Action Button, Shortcuts, Control Center): `.start(mode)` arms and starts.
    func handleTrusted(_ route: FlowRoute) {
        routeTask = Task { await perform(route, trusted: true) }
    }

    func perform(_ route: FlowRoute, trusted: Bool) async {
        switch route {
        case .arm:
            await arm()
            if state.phase == .armed { swipeBackPrompt = true }
        case .start(let mode):
            guard trusted else { await perform(.arm, trusted: false); return }
            swipeBackPrompt = false
            await start(mode: mode)
        case .end:
            end()
        }
    }

    public func arm() async {
        run(machine.requestArm(now: clock()))
        await armTask?.value
    }

    public func end() {
        run(machine.end(fault: nil, notice: nil, now: clock()))
    }

    /// In-app start (no keyboard). Keyboard starts arrive as FlowCommand.
    public func start(mode: JargonMode) async {
        run(machine.requestStart(StartRequest(mode: mode, commandID: nil, context: nil), now: clock()))
        if case .refused(let why) = machine.lastDisposition { postNotice(why) }
        await armTask?.value
        await beginTask?.value
    }

    /// Stops listening and waits until the result is ready, failed or cancelled (transcribe, then compose).
    public func stop() async {
        run(machine.stop(now: clock()))
        await finishPipeline()
    }

    /// Waits for the route, arm, begin, transcribe/compose and prewarm work already scheduled (including a pipeline
    /// that was cancelled and is still unwinding), so tests need not sleep.
    func settled() async {
        await routeTask?.value
        await armTask?.value
        await beginTask?.value
        await finishPipeline()
        await cancelledPipelineTask?.value
        await prewarmTask?.value
    }

    private func finishPipeline() async {
        while let task = pipelineTask {
            await task.value
            if pipelineTask == task { break }  // no follow-up stage was scheduled
        }
    }

    public func cancel() {
        run(machine.cancel(now: clock()))
    }

    public func updateSettings(_ change: (inout JargonSettings) -> Void) {
        change(&settings); settingsStore.save(settings)
        applySettingsToMachine()
        if machine.phase != .idle { run([.publish]) }  // armedUntil may have moved
    }

    public func dismissNotice() { notice = nil; noticeTask?.cancel() }

    /// Puts the last result on the pasteboard (results from intents with no keyboard stay in the app).
    public func copyLastResult() {
        guard let text = lastResult?.text else { return }
        copyToPasteboard(text)
    }

    /// Dictated text can be private: keep it off Universal Clipboard and let it expire.
    public func copyToPasteboard(_ text: String) {
        guard !text.isEmpty else { return }
        UIPasteboard.general.setItems(
            [[UTType.utf8PlainText.identifier: text]],
            options: [
                .localOnly: true,
                .expirationDate: Date().addingTimeInterval(120)
            ])
        postNotice("Copied")
    }

    // MARK: Scene lifecycle

    public func scenePhaseChanged(_ phase: ScenePhase) {
        switch phase {
        case .active:
            sceneActive = true
            IntentRouter.shared.drainPending()
            refreshSettings()
            pollCommand()
            tick()
            exportPromptLibrary()
        case .background:
            sceneActive = false
            exportPromptLibrary()  // mappings/roles edited in this visit reach Share > Auto Prompt
            if machine.phase != .idle { run([.publish]) }  // fresh heartbeat as the app leaves the screen
        case .inactive:
            break
        @unknown default:
            break
        }
    }

    // MARK: Keyboard commands

    /// Reads `flow/command.json` and applies it. Safe to call any number of times: ids are deduped.
    func pollCommand() {
        guard let channel else { return }
        let command: FlowCommand
        do {
            guard let c = try channel.readCommand() else { return }
            command = c
            // Cursor context must not stay on disk. Skip the delete if the keyboard already wrote a newer command.
            if (try? channel.readCommand())?.id == c.id { channel.clearCommand() }
        } catch {
            channel.clearCommand()
            if !warnedSchema {
                warnedSchema = true
                postNotice("Jargon Keyboard is a different version. Update both together.")
            }
            return
        }
        let effects = machine.receive(command, now: clock())
        switch machine.lastDisposition {
        case .duplicate, .stale: break
        default: noteKeyboardSeen()
        }
        if case .refused(let why) = machine.lastDisposition { postNotice(why) }
        run(effects)
    }

    // MARK: Time

    func tick() {
        guard machine.phase != .idle else { return }
        run(machine.tick(now: clock(), engineArmed: speech.isArmed))
    }

    private func ensureTicker() {
        guard tickerEnabled else { return }
        if machine.phase == .idle {
            tickerTask?.cancel(); tickerTask = nil
            return
        }
        guard tickerTask == nil else { return }
        tickerTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard let self, !Task.isCancelled else { return }
                self.tick()
                if self.machine.phase == .idle { self.tickerTask = nil; return }
            }
        }
    }

    // MARK: Effects

    private func run(_ effects: [FlowEffect]) {
        for effect in effects {
            switch effect {
            case .publish: publish()
            case .armEngine: armTask = Task { await performArm() }
            case .disarmEngine: speech.disarm()
            case .cancelRecording: speech.cancel()
            case .cancelPipeline:
                pipelineTask?.cancel()
                cancelledPipelineTask = pipelineTask ?? cancelledPipelineTask
                pipelineTask = nil
            case .beginRecording(let generation, let mode):
                let previous = beginTask  // begins are serialized so a stale one cannot cancel a newer one
                beginTask = Task {
                    await previous?.value; await performBegin(generation: generation, mode: mode)
                }
            case .finishRecording(let generation):
                pipelineTask = Task { await performFinish(generation: generation) }
            case .compose(let generation, let mode, let original, let context):
                pipelineTask = Task { await performCompose(generation: generation, mode: mode, original: original, context: context) }
            case .composeSelection(let generation, let selection):
                pipelineTask = Task { await performComposeSelection(generation: generation, selection: selection) }
            case .resultReady(let result): resultReady(result)
            case .notice(let text): postNotice(text)
            }
        }
        isArming = machine.arming
        if machine.phase != .armed || machine.starting { swipeBackPrompt = false }
        ensureTicker()
        scheduleLiveFlushIfNeeded()
    }

    private func publish() {
        let stamped = machine.stamp(now: clock())
        state = stamped
        guard let channel else { return }
        do { try channel.writeState(stamped) } catch {
            postNotice("Jargon couldn't reach the keyboard. Try ending and restarting the session.")
        }
    }

    private func scheduleLiveFlushIfNeeded() {
        guard machine.hasPendingLive, flushTask == nil else { return }
        flushTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(100))
            guard let self, !Task.isCancelled else { return }
            self.flushTask = nil
            self.run(self.machine.flushLive(now: self.clock()))
        }
    }

    // MARK: Pipeline

    private func performArm() async {
        do {
            if let live = speech as? LiveSpeechEngine {
                live.armLocale = Locale(identifier: settings.localeIdentifier)
                // The recognizer is prepared during arm for exactly the vocabulary the first utterance will
                // pass to `begin`, so the first mic tap does not wait for the model to load.
                live.armVocabulary = loadMappings().map { mappingEngine.vocabulary(from: $0, limit: Self.vocabularyLimit) } ?? []
            }
            try await withDeadline(seconds: armDeadline, clock: deadlineClock) { [speech] in try await speech.arm() }
            run(machine.armFinished(error: nil, now: clock()))
            // On-device model only: a remote provider sees no connection from a user who has not dictated yet.
            prewarmRewrite(mode: .prompt, onDeviceOnly: true)
        } catch is DeadlineExceeded {
            speech.disarm()  // release anything a late arm may have taken
            run(machine.armFinished(error: FlowText.armTimeout, now: clock()))
        } catch is CancellationError {
            return
        } catch {
            run(machine.armFinished(error: FlowText.words(for: error), now: clock()))
        }
    }

    private func performBegin(generation: UInt64, mode: JargonMode) async {
        guard let mappings = loadMappings() else {
            run(machine.recordingFailed(generation: generation, reason: FlowText.mappingsUnreadable, now: clock()))
            return
        }
        let vocabulary = mappingEngine.vocabulary(from: mappings, limit: Self.vocabularyLimit)
        let locale = Locale(identifier: settings.localeIdentifier)
        // The rewrite's slow first steps (model load, TLS) run while the user speaks instead of after they stop.
        prewarmRewrite(mode: mode)
        do {
            try await withDeadline(seconds: Self.beginDeadline) { [speech] in
                try await speech.begin(
                    locale: locale, vocabulary: vocabulary,
                    onPartial: { [weak self] text in Task { @MainActor in self?.partial(text, generation: generation) } },
                    onLevel: { [weak self] level in Task { @MainActor in self?.level(level, generation: generation) } })
            }
            run(machine.recordingBegan(generation: generation, now: clock()))
        } catch is DeadlineExceeded {
            speech.cancel()
            run(machine.recordingFailed(generation: generation, reason: FlowText.beginTimeout, now: clock()))
        } catch is CancellationError {
            speech.cancel()
        } catch {
            run(machine.recordingFailed(generation: generation, reason: FlowText.words(for: error), now: clock()))
        }
    }

    private func partial(_ text: String, generation: UInt64) {
        run(machine.partial(text, generation: generation, now: clock()))
    }

    private func level(_ value: Float, generation: UInt64) {
        run(machine.level(value, generation: generation, now: clock()))
    }

    private func performFinish(generation: UInt64) async {
        let transcript: Transcript
        do {
            transcript = try await withDeadline(seconds: Self.finishDeadline) { [speech] in try await speech.finish() }
        } catch is CancellationError {
            return
        } catch is DeadlineExceeded {
            speech.cancel()
            run(machine.transcriptionFailed(generation: generation, reason: FlowText.transcribeTimeout, now: clock()))
            return
        } catch {
            run(machine.transcriptionFailed(generation: generation, reason: FlowText.words(for: error), now: clock()))
            return
        }
        guard !Task.isCancelled else { return }
        // `loadMappings` falls back to the copy read when this utterance began; it cannot be nil after a successful begin.
        guard let mappings = loadMappings() else {
            run(machine.transcriptionFailed(generation: generation, reason: FlowText.mappingsUnreadable, now: clock()))
            return
        }
        let mapped = mappingEngine.apply(to: transcript.text, mappings: mappings).text
        run(machine.transcribed(generation: generation, original: mapped, now: clock()))
    }

    private func performCompose(generation: UInt64, mode: JargonMode, original: String, context: CursorContext?) async {
        let provider = mode == .prompt ? settings.promptProvider : settings.commandProvider
        var role: RolePreset?
        if mode == .prompt {
            role = resolveRole(id: settings.selectedRoleID)
            if role == nil {
                // Never swap in a different role silently.
                run(
                    machine.composeFailed(
                        generation: generation,
                        reason: "Your selected role couldn't be loaded.", now: clock()))
                return
            }
        }
        let request = ComposeRequest(mode: mode, original: original, role: role, context: context)
        let composer = composer
        do {
            let out = try await withDeadline(seconds: Self.composeDeadline) { try await composer.compose(request, using: provider) }
            guard !Task.isCancelled else { return }
            run(machine.composed(generation: generation, text: out.text, provider: out.provider, now: clock()))
            prewarmRewrite(mode: mode)  // the on-device session is single use; ready the next one
        } catch is CancellationError {
            return
        } catch is DeadlineExceeded {
            run(machine.composeFailed(generation: generation, reason: FlowText.composeTimeout, now: clock()))
        } catch let error as ComposeError {
            if error == .cancelled, Task.isCancelled { return }
            run(
                machine.composeFailed(
                    generation: generation,
                    reason: FlowText.words(for: error, provider: provider), now: clock()))
        } catch {
            run(machine.composeFailed(generation: generation, reason: FlowText.words(for: error), now: clock()))
        }
    }

    /// Keyboard Auto Prompt: the selection through the Prompt pipeline (mappings, selected role, Prompt
    /// provider). Every failure becomes `.failed` with no result, so the keyboard inserts nothing.
    private func performComposeSelection(generation: UInt64, selection: String) async {
        guard let mappings = loadMappings() else {
            run(machine.composeFailed(generation: generation, reason: FlowText.mappingsUnreadable, now: clock()))
            return
        }
        let provider = settings.promptProvider
        let prompter = AutoPrompter(composer: composer, mappingEngine: mappingEngine, deadline: .seconds(Self.composeDeadline))
        do {
            let out = try await prompter.run(
                selection: selection, mappings: mappings,
                role: resolveRole(id: settings.selectedRoleID), provider: provider)
            guard !Task.isCancelled else { return }
            run(machine.composed(generation: generation, text: out.text, provider: out.provider, now: clock()))
            prewarmRewrite(mode: .prompt)
        } catch {
            if case .composeFailed(.cancelled, _) = error, Task.isCancelled { return }
            run(machine.composeFailed(generation: generation, reason: error.reason, now: clock()))
        }
    }

    /// In-app Auto Prompt (pasted text). Same pipeline as the keyboard; the result stays in the app for Copy.
    /// Nothing goes to the pasteboard here.
    public func autoPrompt(_ text: String) async -> Result<AutoPrompter.Output, AutoPromptError> {
        if let refusal = AutoPromptInput.check(text) { return .failure(.refused(refusal)) }
        guard let mappings = loadMappings() else { return .failure(.mappingsUnreadable) }
        refreshSettings()
        let provider = settings.promptProvider
        let prompter = AutoPrompter(composer: composer, mappingEngine: mappingEngine, deadline: .seconds(Self.composeDeadline))
        do {
            let out = try await prompter.run(
                selection: text, mappings: mappings,
                role: resolveRole(id: settings.selectedRoleID), provider: provider)
            if settings.historyEnabled {
                let entry = HistoryEntry(
                    mode: .prompt, original: out.original, text: out.text, provider: out.provider,
                    fallbackReason: nil, createdAt: clock(), source: .selection)
                do { try historyStore.append(entry) } catch { postNotice("Couldn't save this to History.") }
            }
            return .success(out)
        } catch {
            return .failure(error)
        }
    }

    /// Writes enabled mappings and custom roles to the App Group for Share > Auto Prompt. A store that cannot
    /// be read (locked phone) leaves the previous copy in place rather than publishing an empty one. A copy
    /// that cannot be written is reported, because Share > Auto Prompt would go on using the old one.
    func exportPromptLibrary() {
        guard let promptLibrary,
            let mappings = try? mappingStore.list(),
            let roles = try? roleStore.custom()
        else { return }
        do { try promptLibrary.write(PromptLibrary(mappings: mappings, customRoles: roles, updatedAt: clock())) } catch {
            postNotice(FlowText.promptLibraryNotSaved)
        }
    }

    private func resultReady(_ result: FlowResult) {
        lastResult = result
        if result.fallbackReason != nil { postNotice(FlowText.rewriteFallbackNotice) }
        guard settings.historyEnabled else { return }
        let entry = HistoryEntry(
            id: result.id, mode: result.mode, original: result.original, text: result.text,
            provider: machine.resultProvider, fallbackReason: result.fallbackReason,
            createdAt: result.createdAt, source: machine.activeSource)
        do { try historyStore.append(entry) } catch { postNotice("Couldn't save this to History.") }
    }

    // MARK: Helpers

    /// Starts the chosen provider's slow first steps for `mode` without waiting for them: the Foundation
    /// Models session, or the TLS connection to a remote provider that is consented and keyed. Plain and
    /// composers that cannot prewarm do nothing. The composer applies the consent and key gates itself.
    ///
    /// A remote provider is contacted only by use: at a mic tap, or after a rewrite while the session is
    /// still armed. Never at arm (`onDeviceOnly`) and never once the session has ended.
    private func prewarmRewrite(mode: JargonMode, onDeviceOnly: Bool = false) {
        guard mode.usesProvider, machine.phase != .idle, let composer = composer as? ComposerPrewarming else { return }
        let role: RolePreset? = mode == .prompt ? resolveRole(id: settings.selectedRoleID) : nil
        if mode == .prompt, role == nil { return }
        let provider = mode == .prompt ? settings.promptProvider : settings.commandProvider
        if onDeviceOnly, provider.isRemote { return }
        prewarmTask = Task.detached(priority: .utility) { await composer.prewarm(mode: mode, role: role, provider: provider) }
    }

    /// Enabled mappings; on a store error the last good copy, and nil only when there has never been one.
    private func loadMappings() -> [Mapping]? {
        do {
            let all = try mappingStore.list().filter(\.enabled)
            lastGoodMappings = all
            return all
        } catch {
            return lastGoodMappings
        }
    }

    private func resolveRole(id: String) -> RolePreset? {
        if let role = roleStore.role(id: id) ?? roleStore.builtIns().first(where: { $0.id == id }) {
            lastGoodRoles[id] = role
            return role
        }
        return lastGoodRoles[id]
    }

    private func refreshSettings() {
        settings = settingsStore.load()
        applySettingsToMachine()
    }

    private func applySettingsToMachine() {
        machine.config.armTimeout = TimeInterval(min(max(settings.armTimeoutMinutes, 1), 60) * 60)
        machine.config.allowCursorContext = settings.readCursorContext
        machine.config.defaultMode = settings.defaultMode
    }

    private func noteKeyboardSeen() {
        let now = clock()
        keyboardLastSeenAt = now
        defaults?.set(now, forKey: Self.keyboardSeenKey)
    }

    private func postNotice(_ text: String) {
        notice = text
        noticeTask?.cancel()
        noticeTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(6))
            guard !Task.isCancelled else { return }
            self?.notice = nil
        }
    }

    private func appWillTerminate() {
        // Best effort: tell the keyboard the session is gone instead of leaving a stale armed file.
        run(machine.end(fault: nil, notice: nil, now: clock()))
    }
}
