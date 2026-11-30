import SwiftUI
import JargonCore
import JargonRewrite

struct ModesView: View {
    @Environment(DictationSession.self) private var session
    @State private var statuses = ProviderStatusModel()
    @State private var roles = RoleLibrary()

    var body: some View {
        NavigationStack {
            List {
                Section {
                    ForEach(JargonMode.allCases) { mode in
                        Button {
                            session.updateSettings { $0.defaultMode = mode }
                        } label: {
                            HStack(alignment: .top, spacing: Space.s3) {
                                ModeDot(mode: mode).padding(.top, 6)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(mode.title).font(.body.weight(.medium)).foregroundStyle(Forest.text)
                                    Text(mode.blurb).font(.footnote).foregroundStyle(Forest.textSecondary)
                                }
                                Spacer()
                                if session.settings.defaultMode == mode {
                                    Image(systemName: "checkmark").foregroundStyle(Forest.accent).fontWeight(.semibold)
                                        .accessibilityLabel("Default")
                                }
                            }
                        }
                        .forestRow()
                    }
                } header: {
                    Text("Default mode")
                } footer: {
                    Text("Sessions started in the app, from the Action Button or from Control Center use this mode. The keyboard has its own mode switch.")
                }

                Section {
                    NavigationLink {
                        RolePickerView(roles: roles)
                    } label: {
                        LabeledContent("Role", value: roles.name(for: session.settings.selectedRoleID))
                    }
                    .forestRow()
                } header: {
                    Text("Prompt mode")
                } footer: {
                    Text("The role tells the rewriter who you are, so a rough thought comes out as a good prompt.")
                }

                Section {
                    ProviderChoice(title: "Prompt rewrites with", selection: session.binding(\.promptProvider), statuses: statuses)
                    ProviderChoice(title: "Command acts with", selection: session.binding(\.commandProvider), statuses: statuses)
                } header: {
                    Text("Providers")
                } footer: {
                    Text(
                        "If a Prompt rewrite fails, Jargon keeps your words and says so. If a Command fails, nothing is inserted. Plain mode never uses a provider."
                    )
                }

                Section("Accounts and keys") {
                    ForEach(ProviderID.allCases) { provider in
                        NavigationLink {
                            ProviderDetailView(provider: provider, statuses: statuses)
                        } label: {
                            HStack {
                                Text(provider.title).foregroundStyle(Forest.text)
                                Spacer()
                                if let status = statuses.status[provider] {
                                    Text(status.summary).font(.subheadline)
                                        .foregroundStyle(status.isReady ? Forest.positive : Forest.textSecondary)
                                        .lineLimit(1)
                                }
                            }
                        }
                        .forestRow()
                    }
                }
            }
            .forestList()
            .navigationTitle("Modes")
            .task(id: session.settings) {
                roles.reload(using: session)
                await statuses.refresh(using: session)
            }
        }
    }
}

private struct ProviderChoice: View {
    let title: String
    @Binding var selection: ProviderID
    let statuses: ProviderStatusModel

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s1) {
            Picker(title, selection: $selection) {
                ForEach(ProviderID.allCases) { Text($0.title).tag($0) }
            }
            .pickerStyle(.menu)
            if let status = statuses.status[selection], !status.isReady {
                Text(
                    status.id.isRemote && (!status.hasKey || !status.consented)
                        ? "Open \(status.id.title) below to add a key and allow it."
                        : (status.id.isRemote
                            ? "Key saved · not tested yet. Open \(status.id.title) below to test it." : (status.unavailableReason ?? "Unavailable right now."))
                )
                .font(.footnote).foregroundStyle(Forest.caution)
            }
        }
        .forestRow()
    }
}

// MARK: Provider detail, key and consent

struct ProviderDetailView: View {
    let provider: ProviderID
    let statuses: ProviderStatusModel
    @Environment(DictationSession.self) private var session
    @State private var draft = ""
    @State private var hasKey = false
    @State private var keyError: String?
    @State private var confirmRemove = false
    @State private var testing = false
    @State private var testOutcome: String?
    /// True while a key operation (save, remove, test) runs. Only one runs at a time, so a test result can
    /// never be credited to a key that was replaced while it ran.
    @State private var working = false

    private var consented: Binding<Bool> {
        Binding(
            get: { session.settings.hasConsent(for: provider) },
            set: { on in
                session.updateSettings { if on { $0.grantConsent(for: provider) } else { $0.revokeConsent(for: provider) } }
            })
    }

    var body: some View {
        List {
            Section {
                LabeledContent("Status") {
                    if let status = statuses.status[provider] {
                        Text(status.summary).foregroundStyle(status.isReady ? Forest.positive : Forest.caution)
                    } else {
                        ProgressView()
                    }
                }.forestRow()
                if let reason = statuses.status[provider]?.unavailableReason, statuses.status[provider]?.available == false {
                    Text(reason).font(.footnote).foregroundStyle(Forest.textSecondary).forestRow()
                }
            }

            if provider.isRemote {
                Section {
                    if hasKey {
                        Label("Key saved on this iPhone", systemImage: "key.fill").foregroundStyle(Forest.text).forestRow()
                        Button("Remove key", role: .destructive) { confirmRemove = true }.disabled(working).forestRow()
                    }
                    SecureField(hasKey ? "Paste a new key to replace it" : "Paste your API key", text: $draft)
                        .textContentType(.password)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .forestRow()
                    Button("Save key") { save() }
                        .disabled(working || draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        .forestRow()
                    if hasKey { testRow }
                    if let keyError { Text(keyError).font(.footnote).foregroundStyle(Forest.danger).forestRow() }
                } header: {
                    Text("API key")
                } footer: {
                    Text(
                        "Kept in this iPhone's Keychain, available after the first unlock. It isn't synced to iCloud or other devices, and Jargon never shows it again."
                    )
                }

                Section {
                    Toggle("Send text to \(provider.title)", isOn: consented).forestRow()
                } header: {
                    Text("Permission")
                } footer: {
                    Text(ConsentReceipt.disclosure(for: provider))
                }
            } else {
                Section {
                    Text(
                        "Runs on this iPhone with Apple Intelligence. Your words are not sent anywhere. If Apple Intelligence is off or still preparing, the status above says why."
                    )
                    .font(.subheadline).foregroundStyle(Forest.textSecondary).forestRow()
                }
            }
        }
        .forestList()
        .navigationTitle(provider.title)
        .navigationBarTitleDisplayMode(.inline)
        .task { await reloadKey() }
        .confirmationDialog("Remove the \(provider.title) key?", isPresented: $confirmRemove, titleVisibility: .visible) {
            Button("Remove key", role: .destructive) { remove() }
        } message: {
            Text("Prompt and Command won't use \(provider.title) until you add a key again.")
        }
    }

    @ViewBuilder private var testRow: some View {
        HStack {
            Button(testing ? "Testing…" : "Test key") { perform { await testKey() } }
                .disabled(working || !consented.wrappedValue)
            Spacer()
            if testing {
                ProgressView()
            } else if KeyVerification.shared.isVerified(provider) {
                Label("Key works", systemImage: "checkmark.circle.fill").font(.subheadline).foregroundStyle(Forest.positive)
            }
        }
        .forestRow()
        if !consented.wrappedValue {
            Text("Turn on permission below to test. The test sends one short fixed message, none of your words.")
                .font(.footnote).foregroundStyle(Forest.textSecondary).forestRow()
        } else if let testOutcome {
            Text(testOutcome).font(.footnote).foregroundStyle(Forest.danger).forestRow()
        } else if !KeyVerification.shared.isVerified(provider) {
            Text("Key saved · not tested yet. Testing sends one short fixed message to \(provider.title), none of your words.")
                .font(.footnote).foregroundStyle(Forest.textSecondary).forestRow()
        }
    }

    /// Runs a key operation unless one is already running.
    private func perform(_ operation: @escaping () async -> Void) {
        guard !working else { return }
        working = true
        Task {
            await operation(); working = false
        }
    }

    private func testKey() async {
        guard let composer = session.composer as? RewriteComposer else {
            testOutcome = "Testing isn't available right now."; return
        }
        testing = true; testOutcome = nil
        let result = await composer.verify(provider)
        testing = false
        switch result {
        case .success:
            KeyVerification.shared.markWorks(provider)
        case .failure(let error):
            KeyVerification.shared.reset(provider)
            testOutcome = error.connectionTestMessage(provider: provider)
        }
        await statuses.refresh(using: session)
    }

    // The Keychain can block, so it is read and written off the main actor.
    private func reloadKey() async { hasKey = await session.keychain.hasKey(for: provider) }

    private func save() {
        let key = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        draft = ""
        perform {
            do {
                try await session.keychain.saveKey(key, for: provider)
                keyError = nil; testOutcome = nil; KeyVerification.shared.reset(provider)
            } catch { keyError = KeychainError.message(for: error) }
            await reloadKey()
            await statuses.refresh(using: session)
        }
    }

    private func remove() {
        perform {
            do {
                try await session.keychain.deleteKey(for: provider)
                keyError = nil; testOutcome = nil; KeyVerification.shared.reset(provider)
            } catch { keyError = "Couldn't remove the key. Try again." }
            await reloadKey()
            await statuses.refresh(using: session)
        }
    }
}
