import SwiftUI
import UIKit
import JargonCore
import JargonRewrite

/// Home card: where the user finds Auto Prompt and the two ways to use it outside the app.
struct AutoPromptEntryCard: View {
    @Environment(DictationSession.self) private var session

    var body: some View {
        ForestCard {
            VStack(alignment: .leading, spacing: Space.s3) {
                HStack {
                    Eyebrow("Auto Prompt")
                    Spacer()
                    HStack(spacing: 6) {
                        ModeDot(mode: .prompt)
                        Text(session.settings.promptProvider.title).font(.footnote.weight(.semibold)).foregroundStyle(Forest.textSecondary)
                    }
                }
                Text("Turn text you already have into a prompt, the same way Prompt mode rewrites speech.")
                    .font(.subheadline).foregroundStyle(Forest.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                VStack(alignment: .leading, spacing: Space.s2) {
                    tip("keyboard", "Select text with the Jargon keyboard up, then tap Auto Prompt. It needs a running session.")
                    tip("square.and.arrow.up", "Or select text, tap Share…, then Auto Prompt.")
                }
                NavigationLink {
                    AutoPromptScreen()
                } label: {
                    Label("Paste text to rewrite", systemImage: "wand.and.sparkles")
                }
                .buttonStyle(.forest(.secondary))
            }
        }
    }

    private func tip(_ symbol: String, _ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.s2) {
            Image(systemName: symbol).font(.footnote).foregroundStyle(Forest.textTertiary).frame(width: 18).accessibilityHidden(true)
            Text(text).font(.footnote).foregroundStyle(Forest.textSecondary).fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// Paste text, rewrite it with the Prompt pipeline, copy the result. Nothing reaches the pasteboard
/// unless the user taps Copy (rule 2).
struct AutoPromptScreen: View {
    @Environment(DictationSession.self) private var session
    @State private var text = ""
    @State private var running = false
    @State private var output: AutoPrompter.Output?
    @State private var failure: String?
    @State private var copied = false
    @FocusState private var editing: Bool

    private var count: Int { text.unicodeScalars.count }  // the same count the limit uses
    private var refusal: AutoPromptInput.Refusal? { AutoPromptInput.check(text) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.s4) {
                ForestCard {
                    VStack(alignment: .leading, spacing: Space.s3) {
                        HStack {
                            Eyebrow("Your text")
                            Spacer()
                            Text("\(count.formatted()) / \(AutoPromptInput.maxCharacters.formatted())")
                                .font(.footnote.monospacedDigit())
                                .foregroundStyle(count > AutoPromptInput.maxCharacters ? Forest.danger : Forest.textTertiary)
                        }
                        TextEditor(text: $text)
                            .focused($editing)
                            .frame(minHeight: 140)
                            .scrollContentBackground(.hidden)
                            .padding(Space.s2)
                            .background(Forest.sunken, in: RoundedRectangle(cornerRadius: Radius.lg, style: .continuous))
                            .accessibilityLabel("Text to rewrite")
                        HStack(spacing: Space.s3) {
                            Button {
                                paste()
                            } label: {
                                Label("Paste", systemImage: "doc.on.clipboard")
                            }
                            .buttonStyle(.forest(.quiet))
                            if !text.isEmpty {
                                Button("Clear") {
                                    text = ""; output = nil; failure = nil
                                }.buttonStyle(.forest(.quiet))
                            }
                        }
                        if let refusal, case .tooLong = refusal { InlineNote(text: refusal.message, tone: .caution) }
                        Button {
                            Task { await rewrite() }
                        } label: {
                            if running {
                                HStack(spacing: Space.s2) {
                                    ProgressView(); Text("Rewriting with \(session.settings.promptProvider.title)…")
                                }
                            } else {
                                Label("Auto Prompt", systemImage: "wand.and.sparkles")
                            }
                        }
                        .buttonStyle(.forest)
                        .disabled(running || refusal != nil)
                        Text("Uses your mappings, the \(roleName) role and \(session.settings.promptProvider.title), like Prompt mode.")
                            .font(.footnote).foregroundStyle(Forest.textTertiary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                if let failure { InlineNote(text: failure, tone: .danger) }
                if let output { resultCard(output) }
            }
            .padding(.horizontal, Space.s4)
            .padding(.vertical, Space.s4)
        }
        .background(Forest.bg)
        .navigationTitle("Auto Prompt")
        .navigationBarTitleDisplayMode(.inline)
        .onChange(of: text) { _, _ in copied = false }
    }

    private var roleName: String {
        session.roleStore.role(id: session.settings.selectedRoleID)?.name ?? "selected"
    }

    private func resultCard(_ output: AutoPrompter.Output) -> some View {
        ForestCard {
            VStack(alignment: .leading, spacing: Space.s3) {
                HStack {
                    Eyebrow("Prompt")
                    Spacer()
                    StatusChip(text: output.provider.title, tone: .accent, dot: JargonMode.prompt.tint)
                }
                Text(output.text).font(.body).foregroundStyle(Forest.text).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button {
                    session.copyToPasteboard(output.text)
                    copied = true
                } label: {
                    Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
                }
                .buttonStyle(.forest(.secondary))
            }
        }
    }

    private func paste() {
        // Reading the pasteboard is the user's explicit tap (the system may show its paste prompt).
        if let pasted = UIPasteboard.general.string { text = pasted }
    }

    private func rewrite() async {
        editing = false
        running = true
        failure = nil
        output = nil
        copied = false
        defer { running = false }
        switch await session.autoPrompt(text) {
        case .success(let out): output = out
        case .failure(let error): failure = error.message
        }
    }
}
