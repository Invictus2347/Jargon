import Foundation
import Testing
@testable import JargonCore

private func tempDir() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("jargon-core-\(UUID().uuidString)", isDirectory: true)
}

@Suite("Stores")
struct StoreTests {

    // MARK: Settings

    @Test func settingsUseTheSharedKeyAsPlainJSON() throws {
        let suite = "jargon.test.\(UUID().uuidString)"
        defer { UserDefaults().removePersistentDomain(forName: suite) }
        let store = AppGroupSettingsStore(suiteName: suite)
        #expect(AppGroupSettingsStore.key == "settings")
        #expect(store.load() == JargonSettings())  // nothing saved yet

        var s = JargonSettings()
        s.defaultMode = .prompt
        s.selectedRoleID = "lawyer"
        s.readCursorContext = true
        s.grantConsent(for: .openAI)
        s.armTimeoutMinutes = 9
        store.save(s)
        #expect(AppGroupSettingsStore(suiteName: suite).load() == s)

        // The keyboard reads exactly this: JSON Data under "settings", default decoder.
        let raw = try #require(UserDefaults(suiteName: suite)?.data(forKey: "settings"))
        #expect(try JSONDecoder().decode(JargonSettings.self, from: raw) == s)
    }

    @Test func settingsSurviveAMissingOrUnknownField() throws {
        let suite = "jargon.test.\(UUID().uuidString)"
        defer { UserDefaults().removePersistentDomain(forName: suite) }
        let defaults = try #require(UserDefaults(suiteName: suite))
        // An older build wrote no keyboardHaptics; consent and provider choices must survive.
        let json = #"{"defaultMode":"command","readCursorContext":true,"consentedProviders":["anthropic"],"future":1}"#
        defaults.set(Data(json.utf8), forKey: AppGroupSettingsStore.key)
        let loaded = AppGroupSettingsStore(suiteName: suite).load()
        #expect(loaded.defaultMode == .command)
        #expect(loaded.readCursorContext)
        #expect(loaded.hasConsent(for: .anthropic, covering: .dictatedText))
        #expect(!loaded.hasConsent(for: .openAI, covering: .dictatedText))
        #expect(loaded.keyboardHaptics == JargonSettings().keyboardHaptics)
        // Garbage falls back to defaults.
        defaults.set(Data("not json".utf8), forKey: AppGroupSettingsStore.key)
        #expect(AppGroupSettingsStore(suiteName: suite).load() == JargonSettings())
    }

    // MARK: History

    @Test func historyRoundTripsNewestFirstAndDeletes() throws {
        let dir = tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
        let store = FileHistoryStore(directory: dir)
        #expect(try store.list().isEmpty)
        let old = HistoryEntry(
            mode: .plain, original: "a", text: "A", provider: nil, fallbackReason: nil,
            createdAt: Date(timeIntervalSince1970: 1_000))
        let new = HistoryEntry(
            mode: .prompt, original: "b", text: "B", provider: .anthropic,
            fallbackReason: "Offline", createdAt: Date(timeIntervalSince1970: 2_000.123456))
        try store.append(old); try store.append(new)
        #expect(try FileHistoryStore(directory: dir).list() == [new, old])  // survives a new instance
        try store.append(new)  // same id: no duplicate
        #expect(try store.list().count == 2)
        try store.delete(id: old.id)
        #expect(try store.list() == [new])
        try store.delete(id: UUID())  // unknown id is harmless
        try store.clear()
        #expect(try store.list().isEmpty)
    }

    @Test func historyIsCappedAtTheNewestEntries() throws {
        let dir = tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
        let store = FileHistoryStore(directory: dir)
        for i in 0..<(FileHistoryStore.maxEntries + 3) {
            try store.append(
                HistoryEntry(
                    mode: .plain, original: "\(i)", text: "\(i)", provider: nil,
                    fallbackReason: nil, createdAt: Date(timeIntervalSince1970: Double(i))))
        }
        let list = try store.list()
        #expect(list.count == FileHistoryStore.maxEntries)
        #expect(list.first?.original == "\(FileHistoryStore.maxEntries + 2)")
    }

    @Test func aCorruptFileIsReportedAndNeverOverwritten() throws {
        let dir = tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let file = dir.appendingPathComponent("mappings.json")
        try Data("{ torn".utf8).write(to: file)
        let store = FileMappingStore(directory: dir)
        #expect(throws: StoreError.corrupt(file: "mappings.json")) { try store.list() }
        #expect(throws: StoreError.corrupt(file: "mappings.json")) {
            try store.upsert(Mapping(canonical: "x", aliases: [MappingAlias(text: "y")]))
        }
        #expect(try Data(contentsOf: file) == Data("{ torn".utf8))
    }

    @Test func writesAreAtomicAndLeaveNoTemporaryFiles() throws {
        let dir = tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
        let store = FileMappingStore(directory: dir)
        for i in 0..<20 { try store.upsert(Mapping(canonical: "c\(i)", aliases: [MappingAlias(text: "t\(i)")])) }
        let files = try FileManager.default.contentsOfDirectory(atPath: dir.path)
        #expect(files == ["mappings.json"])
    }

    // MARK: Mappings

    @Test func mappingsRoundTripUpdateInPlaceAndDelete() throws {
        let dir = tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
        let store = FileMappingStore(directory: dir)
        var a = Mapping(
            canonical: "Bower Hall", aliases: [MappingAlias(text: "bauer hall"), MappingAlias(text: "API", caseSensitive: true)],
            note: "venue", updatedAt: Date(timeIntervalSince1970: 123.5))
        let b = Mapping(canonical: "Parakeet", aliases: [MappingAlias(text: "parrot keet")], enabled: false)
        try store.upsert(a); try store.upsert(b)
        #expect(try FileMappingStore(directory: dir).list() == [a, b])
        a.canonical = "Bower Hall (venue)"
        try store.upsert(a)
        #expect(try store.list() == [a, b])  // position kept
        try store.delete(id: a.id)
        #expect(try store.list() == [b])
    }

    // jargon-mappings tests.rs authoring_rejects_duplicates_limits...
    @Test func mappingAuthoringRulesMatchDesktop() throws {
        let dir = tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
        let store = FileMappingStore(directory: dir)
        func invalid(_ m: Mapping) -> Bool {
            do { try store.upsert(m); return false } catch StoreError.invalidMapping { return true } catch { return false }
        }
        let dup = Mapping(canonical: "x", aliases: [MappingAlias(text: "straße"), MappingAlias(text: "STRASSE")])
        #expect(invalid(dup))
        for bad in ["", " ", String(repeating: "a", count: 129), " padded", "padded "] {
            #expect(invalid(Mapping(canonical: "x", aliases: [MappingAlias(text: bad)])), "\(bad.count)")
        }
        #expect(invalid(Mapping(canonical: String(repeating: "x", count: 8193), aliases: [MappingAlias(text: "a")])))
        #expect(invalid(Mapping(canonical: "", aliases: [MappingAlias(text: "a")])))
        #expect(invalid(Mapping(canonical: "x", aliases: [])))
        #expect(invalid(Mapping(canonical: "x", aliases: (0..<21).map { MappingAlias(text: "a\($0)") })))
        // Boundaries that are allowed.
        try store.upsert(Mapping(canonical: String(repeating: "x", count: 8192), aliases: [MappingAlias(text: String(repeating: "a", count: 128))]))
        try store.upsert(Mapping(canonical: "x", aliases: (0..<20).map { MappingAlias(text: "b\($0)") }))
        // Case-sensitive twins are distinct triggers (aliases_collide needs both sensitive).
        try store.upsert(Mapping(canonical: "x", aliases: [MappingAlias(text: "Ab", caseSensitive: true), MappingAlias(text: "aB", caseSensitive: true)]))
    }

    // jargon-mappings tests.rs collisions_and_stale_writers_are_atomic
    @Test func collidingTriggersAreRejectedWithoutChangingAnything() throws {
        let dir = tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
        let store = FileMappingStore(directory: dir)
        let first = Mapping(canonical: "street", aliases: [MappingAlias(text: "Straße")])
        try store.upsert(first)
        let clash = Mapping(canonical: "road", aliases: [MappingAlias(text: "STRASSE")])
        #expect(throws: StoreError.mappingCollision(with: [first.id])) { try store.upsert(clash) }
        #expect(try store.list() == [first])
        // Editing a mapping never collides with itself.
        var edited = first; edited.canonical = "street address"
        try store.upsert(edited)
        // A disabled mapping may share a trigger; it cannot be enabled while the clash exists.
        var off = clash; off.enabled = false
        try store.upsert(off)
        off.enabled = true
        #expect(throws: StoreError.self) { try store.upsert(off) }
    }

    @Test func storedMappingsDriveTheEngine() throws {
        let dir = tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
        let store = FileMappingStore(directory: dir)
        try store.upsert(Mapping(canonical: "Bower Hall", aliases: [MappingAlias(text: "bauer hall")]))
        let out = PhraseMappingEngine().apply(to: "meet at Bauer Hall, https://bauer.hall/x", mappings: try store.list())
        #expect(out.text == "meet at Bower Hall, https://bauer.hall/x")
    }

    // MARK: Roles

    @Test func rolesRoundTripAndResolveByID() throws {
        let dir = tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
        let store = FileRoleStore(directory: dir)
        #expect(store.builtIns() == BuiltInRoles.all)
        #expect(try store.custom().isEmpty)
        let tax = RolePreset(
            id: "custom:\(UUID().uuidString)", name: "Tax advisor",
            systemPrompt: "Name the tax year.\nAsk for filing status.", isBuiltIn: false)
        try store.saveCustom([tax])
        #expect(try FileRoleStore(directory: dir).custom() == [tax])
        #expect(store.role(id: tax.id) == tax)
        #expect(store.role(id: "lawyer")?.name == "Lawyer")
        #expect(store.role(id: "custom:missing") == nil)
        try store.saveCustom([])
        #expect(store.role(id: tax.id) == nil)
    }

    // vault tests.rs custom_roles_persist_with_bounds
    @Test func roleLimitsAreEnforcedOnSave() throws {
        let dir = tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
        let store = FileRoleStore(directory: dir)
        func role(_ i: Int, name: String = "Role", prompt: String = "Be careful.") -> RolePreset {
            RolePreset(id: "custom:r\(i)", name: name, systemPrompt: prompt, isBuiltIn: false)
        }
        try store.saveCustom((0..<24).map { role($0) })  // exactly 24 is fine
        #expect(throws: StoreError.tooManyRoles) { try store.saveCustom((0..<25).map { role($0) }) }
        #expect(throws: StoreError.duplicateRole("custom:r1")) { try store.saveCustom([role(1), role(1)]) }
        #expect(throws: StoreError.self) { try store.saveCustom([role(1, name: " ")]) }
        #expect(throws: StoreError.self) { try store.saveCustom([role(1, name: String(repeating: "x", count: 61))]) }
        #expect(throws: StoreError.self) { try store.saveCustom([role(1, prompt: String(repeating: "x", count: 2001))]) }
        #expect(throws: StoreError.self) { try store.saveCustom([role(1, prompt: "x</user_role_brief>")]) }
        #expect(throws: StoreError.self) { try store.saveCustom([RolePreset(id: "lawyer", name: "L", systemPrompt: "p", isBuiltIn: false)]) }
        #expect(throws: StoreError.self) { try store.saveCustom([RolePreset(id: "custom:b", name: "L", systemPrompt: "p", isBuiltIn: true)]) }
        #expect(try store.custom().count == 24)  // failed saves changed nothing
    }
}
