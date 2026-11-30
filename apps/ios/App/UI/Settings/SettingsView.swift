import SwiftUI
import JargonCore

struct SettingsView: View {
    @Environment(DictationSession.self) private var session
    @State private var setup = SetupModel()

    private var keyboardSeen: Bool { session.keyboardLastSeenAt != nil }
    private var needsAttention: Bool { !(setup.accessGranted && setup.speechReady && keyboardSeen) }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    NavigationLink {
                        SetupView(presentation: .health)
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Setup").foregroundStyle(Forest.text)
                                Text("Permissions, speech model, keyboard").font(.footnote).foregroundStyle(Forest.textSecondary)
                            }
                            Spacer()
                            StatusChip(text: needsAttention ? "Needs attention" : "All set", tone: needsAttention ? .caution : .positive)
                        }
                    }.forestRow()
                    NavigationLink {
                        PrivacyView()
                    } label: {
                        Text("Privacy").foregroundStyle(Forest.text)
                    }.forestRow()
                    // Always reachable: with History off, entries saved earlier can only be cleared here.
                    NavigationLink {
                        HistoryView()
                    } label: {
                        Text("History").foregroundStyle(Forest.text)
                    }.forestRow()
                }
                Section("Keyboard") {
                    Toggle("Haptic feedback", isOn: session.binding(\.keyboardHaptics)).forestRow()
                }
                Section {
                    LabeledContent("Version", value: Self.version).forestRow()
                } footer: {
                    Text("Jargon turns speech into text on this iPhone. Nothing is sent anywhere unless you add a provider key and allow it.")
                }
            }
            .forestList()
            .navigationTitle("Settings")
            .task { await setup.refresh(using: session) }
        }
    }

    private static var version: String {
        let info = Bundle.main.infoDictionary
        let version = info?["CFBundleShortVersionString"] as? String ?? "—"
        let build = info?["CFBundleVersion"] as? String ?? "—"
        return "\(version) (\(build))"
    }
}

struct PrivacyView: View {
    @Environment(DictationSession.self) private var session

    private static let timeouts = [1, 2, 5, 10, 15, 30]

    var body: some View {
        List {
            Section {
                Toggle("Let Jargon read text around the cursor", isOn: session.binding(\.readCursorContext)).forestRow()
            } footer: {
                Text(
                    "Used only by Command mode, never by Plain or Prompt. When on, the keyboard shares up to \(CursorContext.maxBefore) characters before the cursor, \(CursorContext.maxSelected) of any selection and \(CursorContext.maxAfter) after it with Jargon, and the provider you chose for Command sees them. Off by default. There is no screen reading on iPhone."
                )
            }
            Section {
                Toggle("Keep a history", isOn: session.binding(\.historyEnabled)).forestRow()
            } footer: {
                Text(
                    "Stored on this iPhone, included in iCloud or computer backups of this iPhone. Off by default. Turning it off doesn't delete what's already saved; clear that in History."
                )
            }
            Section {
                Picker("End idle sessions after", selection: session.binding(\.armTimeoutMinutes)) {
                    ForEach(Self.timeouts, id: \.self) { Text("\($0) min").tag($0) }
                }.forestRow()
            } footer: {
                Text(
                    "While a session is armed the microphone is on and the orange dot shows, but audio is thrown away until you tap the mic. An unused session ends by itself after this long."
                )
            }
            Section("What stays on this iPhone") {
                Label("Audio is never saved or uploaded", systemImage: "waveform").forestRow()
                Label("Speech recognition runs on the device", systemImage: "iphone").forestRow()
                Label("API keys live in this iPhone's Keychain", systemImage: "key").forestRow()
            }
            .foregroundStyle(Forest.textBody)
        }
        .forestList()
        .navigationTitle("Privacy")
        .navigationBarTitleDisplayMode(.inline)
    }
}
