import UIKit
import SwiftUI
import JargonCore
import os

/// `UIInputView` that opts into input clicks (the user's "Keyboard Clicks" setting) and self-sizes.
final class JargonInputView: UIInputView, UIInputViewAudioFeedback {
    var enableInputClicksWhenVisible: Bool { true }
}

/// The keyboard cannot record; it types, and it drives the armed Jargon app over the App Group.
/// Memory: no models, no audio, no images. One SwiftUI tree and a few small observable objects.
final class KeyboardViewController: UIInputViewController, KeyboardHost {
    private let log = Logger(subsystem: "com.jargon.ios.keyboard", category: "controller")
    private let flow = FlowClient()
    private let typing = TypingModel()
    private var hosting: UIHostingController<KeyboardRootView>?
    private var heightConstraint: NSLayoutConstraint?
    /// Created on the first haptic, dropped on a memory warning: most sessions never need them at launch.
    private var impactGenerator: UIImpactFeedbackGenerator?
    private var notifyGenerator: UINotificationFeedbackGenerator?
    private var hapticsEnabled = true
    private var refreshScheduled = false

    private var impact: UIImpactFeedbackGenerator {
        if let impactGenerator { return impactGenerator }
        let generator = UIImpactFeedbackGenerator(style: .light)
        impactGenerator = generator
        return generator
    }

    private var notify: UINotificationFeedbackGenerator {
        if let notifyGenerator { return notifyGenerator }
        let generator = UINotificationFeedbackGenerator()
        notifyGenerator = generator
        return generator
    }

    // MARK: KeyboardHost

    /// `UITextDocumentProxy.documentIdentifier` is declared non-optional but is nil during field changes;
    /// reading it through the typed getter traps. KVC returns the NSUUID? safely.
    var documentIdentifier: UUID? {
        (textDocumentProxy as AnyObject).value(forKey: "documentIdentifier") as? UUID
    }
    var documentProxy: UITextDocumentProxy { textDocumentProxy }
    var inputController: UIInputViewController { self }
    var needsGlobeKey: Bool { needsInputModeSwitchKey }

    func openURL(_ url: URL) async -> AppOpener.Outcome {
        let outcome = await AppOpener.open(url, from: self)
        if outcome == .opened { return outcome }
        // Last resort: the extension context only works for a few extension types, but costs nothing to try.
        var viaContext = false
        if let context = extensionContext {
            viaContext = await withCheckedContinuation { continuation in
                context.open(url, completionHandler: Self.completion(resuming: continuation))
            }
        }
        return viaContext ? .opened : .unavailable
    }

    /// The completion handler is built in a nonisolated function on purpose. Built inside a main-actor
    /// method it would be main-actor isolated and trap if the system calls it from another queue.
    nonisolated private static func completion(resuming continuation: CheckedContinuation<Bool, Never>) -> @Sendable (Bool) -> Void {
        { continuation.resume(returning: $0) }
    }

    func feedback(_ kind: KeyFeedback) {
        UIDevice.current.playInputClick()
        guard hapticsEnabled, hasFullAccess else { return }
        switch kind {
        case .key: impact.impactOccurred(intensity: 0.6)
        case .modifier: impact.impactOccurred(intensity: 0.9)
        case .success: notify.notificationOccurred(.success)
        case .warning: notify.notificationOccurred(.warning)
        }
    }

    // MARK: Lifecycle

    override func loadView() {
        let inputView = JargonInputView(frame: .zero, inputViewStyle: .keyboard)
        inputView.allowsSelfSizing = true
        view = inputView
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        flow.host = self
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: Self, _) in self.applyAppearance() }
        typing.host = self
        flow.onInserted = { [weak self] in
            self?.typing.refreshAutoShift()
            Task { @MainActor [weak self] in
                try? await Task.sleep(for: .milliseconds(200))
                self?.typing.refreshAutoShift()
            }
        }

        // The root view must not hold this controller strongly: the controller owns the hosting controller
        // that owns the root view. The globe key reaches the controller through `typing.host` (weak).
        let root = KeyboardRootView(
            flow: flow, typing: typing,
            openSettings: { [weak self] in self?.openSettings() }
        )
        let host = UIHostingController(rootView: root)
        host.view.backgroundColor = .clear
        host.safeAreaRegions = []
        host.view.translatesAutoresizingMaskIntoConstraints = false
        addChild(host)
        view.addSubview(host.view)
        NSLayoutConstraint.activate([
            host.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            host.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            host.view.topAnchor.constraint(equalTo: view.topAnchor),
            host.view.bottomAnchor.constraint(equalTo: view.bottomAnchor)
        ])
        host.didMove(toParent: self)
        hosting = host

        // Priority below required: the system's own encapsulated height can win without a constraint conflict.
        let height = view.heightAnchor.constraint(equalToConstant: Self.height(forWidth: view.bounds.width))
        height.priority = UILayoutPriority(999)
        height.isActive = true
        heightConstraint = height
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        applyAppearance()
        let settings = KeyboardSettings.load(hasFullAccess: hasFullAccess)
        hapticsEnabled = settings.keyboardHaptics
        if hasFullAccess { impact.prepare() }
        typing.fieldDidChange()
        flow.activate()
        // Full Access may have been granted while the instructions were up: they no longer apply.
        if hasFullAccess, flow.guidance == .fullAccess { flow.guidance = nil }
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        // A result may have arrived while the keyboard was hidden; the guard decides if it is still ours.
        flow.refresh()
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        flow.deactivate()
    }

    override func viewWillLayoutSubviews() {
        super.viewWillLayoutSubviews()
        typing.refreshGlobe()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let target = Self.height(forWidth: view.bounds.width)
        if heightConstraint?.constant != target { heightConstraint?.constant = target }
    }

    override func didReceiveMemoryWarning() {
        super.didReceiveMemoryWarning()
        log.error("memory warning")
        // Everything else is a few small objects. Drop the haptic engines; they come back on the next key.
        impactGenerator = nil
        notifyGenerator = nil
    }

    override func textWillChange(_ textInput: UITextInput?) {}

    override func selectionDidChange(_ textInput: UITextInput?) {
        super.selectionDidChange(textInput)
        scheduleRefresh()
    }

    override func textDidChange(_ textInput: UITextInput?) {
        applyAppearance()
        typing.fieldDidChange()
        scheduleRefresh()
    }

    /// Every keystroke raises both callbacks. One state read per turn of the run loop is enough: the read
    /// decodes the IPC file and queries the text proxy, and it ran twice per key before.
    private func scheduleRefresh() {
        guard !refreshScheduled else { return }
        refreshScheduled = true
        Task { @MainActor [weak self] in
            guard let self else { return }
            refreshScheduled = false
            flow.refresh()
        }
    }

    // MARK: Helpers

    /// Portrait phones get a roomy keyboard, landscape a short one. The width is the cue because the
    /// extension does not own the interface orientation.
    private static func height(forWidth width: CGFloat) -> CGFloat {
        width > 560 ? 208 : 286
    }

    /// Follows the host field's `keyboardAppearance` (dark text fields get the dark keyboard).
    private func applyAppearance() {
        let style: UIUserInterfaceStyle
        switch textDocumentProxy.keyboardAppearance ?? .default {
        case .dark: style = .dark
        case .light: style = .light
        default: style = .unspecified
        }
        if overrideUserInterfaceStyle != style {
            overrideUserInterfaceStyle = style
            hosting?.overrideUserInterfaceStyle = style
        }
    }

    private func openSettings() {
        guard let url = URL(string: UIApplication.openSettingsURLString) else { return }
        Task { _ = await AppOpener.open(url, from: self) }
    }
}
