import SwiftUI
import JargonCore

struct HistoryView: View {
    @Environment(DictationSession.self) private var session
    @State private var entries: [HistoryEntry] = []
    @State private var error: String?
    @State private var confirmClear = false

    var body: some View {
        Group {
            if entries.isEmpty && !session.settings.historyEnabled {
                ContentUnavailableView(
                    "History is off", systemImage: "clock.arrow.circlepath",
                    description: Text("Turn it on in Privacy if you want Jargon to keep what you dictate on this iPhone."))
            } else if entries.isEmpty {
                ContentUnavailableView(
                    "Nothing here yet", systemImage: "clock.arrow.circlepath",
                    description: Text("Dictations you make from now on appear here."))
            } else {
                List {
                    if let error { Text(error).foregroundStyle(Forest.danger).forestRow() }
                    if !session.settings.historyEnabled {
                        // Turning history off keeps what was saved. It must stay possible to see and clear it.
                        InlineNote(text: "History is off. What you saved earlier is still on this iPhone until you clear it.", tone: .info)
                            .listRowBackground(Color.clear)
                    }
                    ForEach(entries) { entry in
                        NavigationLink {
                            HistoryDetailView(entry: entry)
                        } label: {
                            HistoryRow(entry: entry)
                        }
                        .forestRow()
                    }
                    .onDelete { offsets in
                        // Reloading after each delete would shift the rows the remaining offsets point at.
                        let ids = offsets.map { entries[$0].id }
                        delete(ids)
                    }
                }
                .forestList()
            }
        }
        .background(Forest.bg)
        .navigationTitle("History")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if !entries.isEmpty {
                ToolbarItem(placement: .primaryAction) { Button("Clear", role: .destructive) { confirmClear = true } }
            }
        }
        .confirmationDialog("Clear all history?", isPresented: $confirmClear, titleVisibility: .visible) {
            Button("Clear history", role: .destructive) { clear() }
        } message: {
            Text("This removes every saved dictation from this iPhone. It can't be undone.")
        }
        .task { reload() }
    }

    private func reload() {
        do { entries = try session.historyStore.list().sorted { $0.createdAt > $1.createdAt }; error = nil } catch {
            self.error = "Couldn't read your history."
        }
    }
    private func delete(_ ids: [UUID]) {
        var failed = false
        for id in ids {
            do { try session.historyStore.delete(id: id) } catch { failed = true }
        }
        reload()
        if failed { error = "Couldn't delete that entry." }
    }
    private func clear() {
        do { try session.historyStore.clear() } catch { self.error = "Couldn't clear history." }
        reload()
    }
}

private struct HistoryRow: View {
    let entry: HistoryEntry
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                ModeDot(mode: entry.mode)
                Text(entry.mode.title).font(.footnote.weight(.semibold)).foregroundStyle(Forest.textSecondary)
                if entry.source == .selection {
                    Text("· From selection").font(.footnote).foregroundStyle(Forest.textTertiary)
                }
                Spacer()
                Text(entry.createdAt, format: .dateTime.month(.abbreviated).day().hour().minute())
                    .font(.footnote).foregroundStyle(Forest.textTertiary)
            }
            Text(entry.text).font(.body).foregroundStyle(Forest.text).lineLimit(2)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

struct HistoryDetailView: View {
    let entry: HistoryEntry
    @Environment(DictationSession.self) private var session
    @State private var copied = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.s4) {
                HStack(spacing: Space.s2) {
                    StatusChip(text: entry.mode.title, tone: .accent, dot: entry.mode.tint)
                    if let provider = entry.provider { StatusChip(text: provider.title) }
                    if entry.source == .selection { StatusChip(text: "From selection") }
                    Spacer()
                    Text(entry.createdAt, format: .dateTime.month().day().hour().minute()).font(.footnote).foregroundStyle(Forest.textTertiary)
                }
                if let reason = entry.fallbackReason {
                    InlineNote(text: "Rewrite failed, kept your words.\n\(reason)", tone: .caution)
                }
                ForestCard {
                    VStack(alignment: .leading, spacing: Space.s2) {
                        Eyebrow("Result")
                        Text(entry.text).foregroundStyle(Forest.text).textSelection(.enabled)
                    }
                }
                if entry.original != entry.text {
                    ForestCard {
                        VStack(alignment: .leading, spacing: Space.s2) {
                            Eyebrow("Original")
                            Text(entry.original).foregroundStyle(Forest.textBody).textSelection(.enabled)
                        }
                    }
                }
                HStack(spacing: Space.s3) {
                    Button {
                        session.copyToPasteboard(entry.text); copied = true
                    } label: {
                        Label(copied ? "Copied" : "Copy result", systemImage: copied ? "checkmark" : "doc.on.doc")
                    }.buttonStyle(.forest(.secondary))
                    ShareLink(item: entry.text) { Label("Share", systemImage: "square.and.arrow.up") }.buttonStyle(.forest(.secondary))
                }
            }
            .padding(Space.s4)
        }
        .background(Forest.bg)
        .navigationTitle(entry.source == .selection ? "Auto Prompt" : "Dictation")
        .navigationBarTitleDisplayMode(.inline)
    }
}
