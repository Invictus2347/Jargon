import UIKit
import SwiftUI
import Observation
import UniformTypeIdentifiers
import JargonCore
import JargonRewrite

/// Share > Auto Prompt. Selected text through the Prompt pipeline, in this process:
/// settings and the mappings/roles copy come from the App Group, keys from the keychain group shared with the
/// app. The result is shown with Copy and Replace; nothing goes to the pasteboard unless the user taps Copy,
/// and nothing is sent anywhere by itself.
final class ActionViewController: UIViewController {
    private let model = AutoPromptActionModel()

    override func viewDidLoad() {
        super.viewDidLoad()
        model.finish = { [weak self] returned in self?.complete(returning: returned) }
        let host = UIHostingController(rootView: AutoPromptActionView(model: model))
        addChild(host)
        host.view.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(host.view)
        NSLayoutConstraint.activate([
            host.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            host.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            host.view.topAnchor.constraint(equalTo: view.topAnchor),
            host.view.bottomAnchor.constraint(equalTo: view.bottomAnchor)
        ])
        host.didMove(toParent: self)

        let items = extensionContext?.inputItems as? [NSExtensionItem] ?? []
        let providers = items.flatMap { $0.attachments ?? [] }.map(ProviderBox.init)
        let attributed = items.compactMap { $0.attributedContentText?.string }
        Task { [model] in
            let decoded = await Self.load(from: providers)
            await model.run(ShareTextExtractor.choose(from: decoded, attributedFallback: attributed))
        }
    }

    /// `returned` non-nil: hand the prompt back to the host (Replace). Hosts that accept edited text replace
    /// the selection; others ignore it, which is why the sheet says so and keeps Copy.
    private func complete(returning returned: String?) {
        guard let context = extensionContext else { return }
        guard let returned else { context.completeRequest(returningItems: nil); return }
        let item = NSExtensionItem()
        item.attachments = [NSItemProvider(item: returned as NSString, typeIdentifier: UTType.plainText.identifier)]
        context.completeRequest(returningItems: [item])
    }

    // NSItemProvider's load methods are safe to call from any thread; the box is only used for that.
    private struct ProviderBox: @unchecked Sendable { let provider: NSItemProvider }

    /// Built nonisolated so the item provider's completion handler is never main-actor isolated.
    /// Asks each attachment for text, rich text or a link, and decodes it with bounded reads.
    nonisolated private static func load(from boxes: [ProviderBox]) async -> [SharedText] {
        var decoded: [SharedText] = []
        for box in boxes {
            let provider = box.provider
            guard
                let identifier = ShareTextExtractor.preferredTypeIdentifier(conformingCheck: {
                    provider.hasItemConformingToTypeIdentifier($0.identifier)
                })
            else { continue }
            let item: SharedText = await withCheckedContinuation { continuation in
                provider.loadItem(forTypeIdentifier: identifier, options: nil) { item, _ in
                    continuation.resume(returning: ShareTextExtractor.decode(item))
                }
            }
            decoded.append(item)
        }
        return decoded
    }
}

struct AutoPromptActionView: View {
    let model: AutoPromptActionModel
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: JargonTheme.Space.s4) {
                    content
                }
                .padding(JargonTheme.Space.s4)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .background(scheme == .dark ? Color(hex: 0x141A17) : JargonTheme.chalk)
            .navigationTitle("Auto Prompt")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Done") { model.close() } }
            }
        }
        .tint(scheme == .dark ? Color(hex: 0xA6D1BA) : JargonTheme.forest)
        .onChange(of: model.phase) { _, phase in
            // The sheet changes without a navigation event: tell VoiceOver what happened.
            switch phase {
            case .done: AccessibilityNotification.Announcement("Prompt ready. Copy or Replace.").post()
            case .failed(let message): AccessibilityNotification.Announcement(message).post()
            default: break
            }
        }
    }

    @ViewBuilder private var content: some View {
        switch model.phase {
        case .loading:
            ProgressView("Reading your selection…").frame(maxWidth: .infinity).padding(.top, JargonTheme.Space.s7)
        case .working(let provider):
            HStack(spacing: JargonTheme.Space.s3) {
                ProgressView()
                Text("Rewriting with \(provider.title)…").font(.body)
            }
            .frame(maxWidth: .infinity).padding(.top, JargonTheme.Space.s7)
        case .failed(let message):
            Label {
                Text(message).fixedSize(horizontal: false, vertical: true)
            } icon: {
                Image(systemName: "exclamationmark.triangle")
            }
            .font(.body)
            .foregroundStyle(scheme == .dark ? Color(hex: 0xE6AE78) : JargonTheme.caution)
            .padding(JargonTheme.Space.s4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(card, in: RoundedRectangle(cornerRadius: JargonTheme.Radius.lg, style: .continuous))
        case .done(let out):
            VStack(alignment: .leading, spacing: JargonTheme.Space.s3) {
                HStack(spacing: 6) {
                    Circle().fill(JargonTheme.line(for: .prompt)).frame(width: 8, height: 8).accessibilityHidden(true)
                    Text("Prompt · \(out.provider.title)").font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                }
                Text(out.text).font(.body).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(JargonTheme.Space.s4)
            .background(card, in: RoundedRectangle(cornerRadius: JargonTheme.Radius.lg, style: .continuous))
            HStack(spacing: JargonTheme.Space.s3) {
                Button {
                    model.copy()
                } label: {
                    Label(model.copied ? "Copied" : "Copy", systemImage: model.copied ? "checkmark" : "doc.on.doc")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
                Button {
                    model.replace()
                } label: {
                    Label("Replace", systemImage: "arrow.uturn.left").frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
            }
            .controlSize(.large)
            Text("Replace hands the prompt back to the app you came from. Only some apps put it in place of your selection; if yours doesn't, use Copy.")
                .font(.footnote).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
    }

    private var card: Color { scheme == .dark ? Color(hex: 0x1E2824) : .white }
}
