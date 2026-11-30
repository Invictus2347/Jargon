import SwiftUI
import Observation
import JargonCore

@MainActor @Observable
final class MappingLibrary {
    private(set) var items: [Mapping] = []
    private(set) var error: String?

    func reload(using session: DictationSession) {
        do {
            items = try session.mappingStore.list().sorted { $0.canonical.localizedCaseInsensitiveCompare($1.canonical) == .orderedAscending }; error = nil
        } catch { self.error = "Couldn't read your mappings." }
    }
    /// nil when saved. Otherwise the reason in the user's words (a trigger phrase another mapping already uses,
    /// a rule the mapping breaks), so the editor can stay open with the user's input instead of closing as
    /// if it had worked.
    @discardableResult
    func upsert(_ mapping: Mapping, using session: DictationSession) -> String? {
        var problem: String?
        do { try session.mappingStore.upsert(mapping); error = nil } catch {
            problem = Self.message(for: error)
            self.error = problem
        }
        reload(using: session)
        return problem
    }

    nonisolated static func message(for error: Error) -> String {
        (error as? StoreError)?.errorDescription ?? "Couldn't save that mapping. Try again."
    }
    func delete(_ id: UUID, using session: DictationSession) {
        do { try session.mappingStore.delete(id: id); error = nil } catch { self.error = "Couldn't delete that mapping. Try again." }
        reload(using: session)
    }
}

struct MappingsView: View {
    @Environment(DictationSession.self) private var session
    @State private var library = MappingLibrary()
    @State private var search = ""
    @State private var editing: Mapping?
    @State private var creating = false

    private var filtered: [Mapping] {
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return library.items }
        return library.items.filter { m in
            m.canonical.localizedCaseInsensitiveContains(query) || m.aliases.contains { $0.text.localizedCaseInsensitiveContains(query) }
        }
    }

    var body: some View {
        NavigationStack {
            Group {
                if library.items.isEmpty { empty } else { list }
            }
            .background(Forest.bg)
            .navigationTitle("Mappings")
            .toolbar {
                ToolbarItem(placement: .primaryAction) {
                    Button {
                        creating = true
                    } label: {
                        Label("Add mapping", systemImage: "plus")
                    }
                }
            }
            .searchable(text: $search, prompt: "Search mappings")
            .sheet(isPresented: $creating) {
                MappingEditor(existing: nil) { library.upsert($0, using: session) }
            }
            .sheet(item: $editing) { mapping in
                MappingEditor(existing: mapping) { library.upsert($0, using: session) }
            }
            .task { library.reload(using: session) }
        }
    }

    private var empty: some View {
        ContentUnavailableView {
            Label("No mappings yet", systemImage: "character.cursor.ibeam")
        } description: {
            Text("Teach Jargon how you say things. Say \"jay son\" and get \"JSON\", or a name it keeps mishearing.")
        } actions: {
            Button("Add a mapping") { creating = true }.buttonStyle(.forest).frame(maxWidth: 260)
        }
        .foregroundStyle(Forest.textSecondary)
    }

    private var list: some View {
        List {
            if let error = library.error { Text(error).foregroundStyle(Forest.danger).forestRow() }
            ForEach(filtered) { mapping in
                Button {
                    editing = mapping
                } label: {
                    MappingRow(mapping: mapping)
                }
                .forestRow()
                .swipeActions(edge: .trailing) {
                    Button("Delete", role: .destructive) { library.delete(mapping.id, using: session) }
                    Button(mapping.enabled ? "Turn off" : "Turn on") {
                        var m = mapping; m.enabled.toggle(); m.updatedAt = .now; _ = library.upsert(m, using: session)
                    }.tint(Forest.switchOn)
                }
            }
            if filtered.isEmpty && !search.isEmpty {
                Text("No mappings match \"\(search)\".").foregroundStyle(Forest.textTertiary).forestRow()
            }
        }
        .forestList()
    }
}

private struct MappingRow: View {
    let mapping: Mapping
    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack {
                Text(mapping.canonical).font(.body.weight(.semibold)).foregroundStyle(Forest.text)
                if !mapping.enabled { StatusChip(text: "Off") }
            }
            Text("Heard as " + mapping.aliases.map(\.text).joined(separator: ", "))
                .font(.subheadline).foregroundStyle(Forest.textSecondary).lineLimit(2)
        }
        .opacity(mapping.enabled ? 1 : 0.6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

// MARK: Editor

struct MappingEditor: View {
    struct AliasDraft: Identifiable { var id = UUID(); var text = ""; var caseSensitive = false }

    let existing: Mapping?
    /// Returns why it could not be saved, or nil once it is.
    var save: (Mapping) -> String?
    @Environment(\.dismiss) private var dismiss
    @State private var saveError: String?
    @State private var canonical = ""
    @State private var aliases: [AliasDraft] = [AliasDraft()]
    @State private var enabled = true
    @State private var note = ""

    private var cleanAliases: [MappingAlias] {
        aliases.compactMap { a in
            let t = a.text.trimmingCharacters(in: .whitespacesAndNewlines)
            return t.isEmpty ? nil : MappingAlias(text: t, caseSensitive: a.caseSensitive)
        }
    }
    private var canSave: Bool { !canonical.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !cleanAliases.isEmpty }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("What Jargon should write", text: $canonical).forestRow()
                } header: {
                    Text("Write")
                }
                Section {
                    ForEach($aliases) { $alias in
                        HStack(spacing: Space.s3) {
                            TextField("What you say", text: $alias.text)
                            Button {
                                alias.caseSensitive.toggle()
                            } label: {
                                Text("Aa").font(.footnote.weight(.semibold))
                                    .padding(.horizontal, 10).padding(.vertical, 6)
                                    .foregroundStyle(alias.caseSensitive ? Forest.onAccent : Forest.textSecondary)
                                    .background(alias.caseSensitive ? Forest.accent : Forest.sunken, in: Capsule())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Match case")
                            .accessibilityValue(alias.caseSensitive ? "On" : "Off")
                        }.forestRow()
                    }
                    .onDelete {
                        aliases.remove(atOffsets: $0); if aliases.isEmpty { aliases = [AliasDraft()] }
                    }
                    Button {
                        aliases.append(AliasDraft())
                    } label: {
                        Label("Add another way to say it", systemImage: "plus.circle.fill")
                    }
                    .forestRow()
                } header: {
                    Text("When Jargon hears")
                } footer: {
                    Text("Matches whole words and ignores case unless Aa is on. URLs, emails and code are left alone.")
                }
                Section {
                    Toggle("Use this mapping", isOn: $enabled).forestRow()
                    TextField("Note (optional)", text: $note).forestRow()
                } footer: {
                    if let saveError { Text(saveError).foregroundStyle(Forest.danger) }
                }
            }
            .forestList()
            .navigationTitle(existing == nil ? "New mapping" : "Edit mapping")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        let trimmedNote = note.trimmingCharacters(in: .whitespacesAndNewlines)
                        let problem = save(
                            Mapping(
                                id: existing?.id ?? UUID(),
                                canonical: canonical.trimmingCharacters(in: .whitespacesAndNewlines),
                                aliases: cleanAliases, enabled: enabled,
                                note: trimmedNote.isEmpty ? nil : trimmedNote))
                        if let problem { saveError = problem } else { dismiss() }
                    }.disabled(!canSave)
                }
            }
            .onAppear {
                guard let existing else { return }
                canonical = existing.canonical
                aliases = existing.aliases.map { AliasDraft(text: $0.text, caseSensitive: $0.caseSensitive) }
                if aliases.isEmpty { aliases = [AliasDraft()] }
                enabled = existing.enabled; note = existing.note ?? ""
            }
        }
        .presentationDetents([.large])
    }
}
