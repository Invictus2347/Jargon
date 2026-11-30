import SwiftUI
import Observation
import JargonCore

/// Built-in roles plus the user's custom roles, read through the session's role store.
@MainActor @Observable
final class RoleLibrary {
    private(set) var builtIns: [RolePreset] = []
    private(set) var custom: [RolePreset] = []
    private(set) var error: String?

    func reload(using session: DictationSession) {
        builtIns = session.roleStore.builtIns()
        do { custom = try session.roleStore.custom(); error = nil } catch { self.error = "Couldn't read your custom roles." }
    }

    func name(for id: String) -> String {
        (builtIns + custom).first { $0.id == id }?.name ?? (id == "auto" ? "General prompt engineer" : "Custom role")
    }

    /// nil when saved. Otherwise the reason in the user's words, so the editor can stay open.
    @discardableResult
    func save(_ roles: [RolePreset], using session: DictationSession) -> String? {
        var problem: String?
        do { try session.roleStore.saveCustom(roles); error = nil } catch {
            problem = (error as? StoreError)?.errorDescription ?? "Couldn't save your roles. Try again."
            self.error = problem
        }
        reload(using: session)
        return problem
    }
}

struct RolePickerView: View {
    let roles: RoleLibrary
    @Environment(DictationSession.self) private var session
    @State private var editing: RolePreset?
    @State private var creating = false

    private var atLimit: Bool { roles.custom.count >= RolePreset.maxCustom }

    var body: some View {
        List {
            Section {
                ForEach(roles.builtIns) { role in
                    Button {
                        select(role.id)
                    } label: {
                        row(role, showPrompt: true)
                    }.forestRow()
                }
                if roles.builtIns.isEmpty { Text("No built-in roles found.").foregroundStyle(Forest.textTertiary).forestRow() }
            } header: {
                Text("Built in")
            } footer: {
                Text("Tap a role to use it. Built-in roles can't be edited; add a custom one to write your own.")
            }
            Section {
                ForEach(roles.custom) { role in
                    Button {
                        editing = role
                    } label: {
                        row(role)
                    }.forestRow()
                }
                .onDelete { offsets in
                    var next = roles.custom
                    let removed = offsets.map { next[$0].id }
                    next.remove(atOffsets: offsets)
                    roles.save(next, using: session)
                    if removed.contains(session.settings.selectedRoleID) { session.updateSettings { $0.selectedRoleID = "auto" } }
                }
                Button {
                    creating = true
                } label: {
                    Label("Add a custom role", systemImage: "plus.circle.fill")
                }
                .disabled(atLimit).forestRow()
            } header: {
                Text("Custom")
            } footer: {
                Text(
                    atLimit
                        ? "You've reached the limit of \(RolePreset.maxCustom) custom roles."
                        : "Up to \(RolePreset.maxCustom) roles. Name up to \(RolePreset.nameLimit) characters, instructions up to \(RolePreset.promptLimit).")
            }
            if let error = roles.error {
                Section { Text(error).foregroundStyle(Forest.danger).forestRow() }
            }
        }
        .forestList()
        .navigationTitle("Role")
        .navigationBarTitleDisplayMode(.inline)
        .sheet(isPresented: $creating) {
            RoleEditor(existing: nil) { new in
                // Only a role that was saved can become the selected one.
                let problem = roles.save(roles.custom + [new], using: session)
                if problem == nil { select(new.id) }
                return problem
            }
        }
        .sheet(item: $editing) { role in
            RoleEditor(existing: role) { updated in
                roles.save(roles.custom.map { $0.id == updated.id ? updated : $0 }, using: session)
            }
        }
    }

    private func select(_ id: String) { session.updateSettings { $0.selectedRoleID = id } }

    private func row(_ role: RolePreset, showPrompt: Bool = false) -> some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                Text(role.name).foregroundStyle(Forest.text)
                if showPrompt {
                    Text(role.systemPrompt).font(.footnote).foregroundStyle(Forest.textSecondary).lineLimit(2)
                }
            }
            Spacer()
            if session.settings.selectedRoleID == role.id {
                Image(systemName: "checkmark").fontWeight(.semibold).foregroundStyle(Forest.accent).accessibilityLabel("Selected")
            }
        }
        .contentShape(Rectangle())
    }
}

struct RoleEditor: View {
    let existing: RolePreset?
    /// Returns why it could not be saved, or nil once it is.
    var save: (RolePreset) -> String?
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var prompt = ""
    @State private var saveError: String?

    private var trimmedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var trimmedPrompt: String { prompt.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var canSave: Bool { !trimmedName.isEmpty && !trimmedPrompt.isEmpty }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Name", text: $name).forestRow()
                } header: {
                    Text("Name")
                } footer: {
                    Text("\(name.count) of \(RolePreset.nameLimit)").monospacedDigit()
                }
                Section {
                    TextEditor(text: $prompt).frame(minHeight: 200).scrollContentBackground(.hidden).forestRow()
                } header: {
                    Text("Instructions")
                } footer: {
                    VStack(alignment: .leading, spacing: Space.s1) {
                        Text("Describe who you are and how prompts should read. \(prompt.count) of \(RolePreset.promptLimit)").monospacedDigit()
                        if let saveError { Text(saveError).foregroundStyle(Forest.danger) }
                    }
                }
            }
            .forestList()
            .navigationTitle(existing == nil ? "New role" : "Edit role")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        let id = existing?.id ?? "custom:\(UUID().uuidString.lowercased())"
                        let problem = save(RolePreset(id: id, name: trimmedName, systemPrompt: trimmedPrompt, isBuiltIn: false))
                        if let problem { saveError = problem } else { dismiss() }
                    }.disabled(!canSave)
                }
            }
            .onChange(of: name) { _, v in if v.count > RolePreset.nameLimit { name = String(v.prefix(RolePreset.nameLimit)) } }
            .onChange(of: prompt) { _, v in if v.count > RolePreset.promptLimit { prompt = String(v.prefix(RolePreset.promptLimit)) } }
            .onAppear { if let existing { name = existing.name; prompt = existing.systemPrompt } }
        }
        .presentationDetents([.large])
    }
}
