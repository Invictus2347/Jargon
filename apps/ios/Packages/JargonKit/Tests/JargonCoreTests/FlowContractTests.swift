import Foundation
import Testing
@testable import JargonCore

@Test func routesRoundTrip() {
    for route in [FlowRoute.arm, .end, .start(.plain), .start(.prompt), .start(.command)] {
        #expect(FlowRoute(url: FlowIPC.url(route)) == route)
    }
    #expect(FlowRoute(url: URL(string: "jargon://other/arm")!) == nil)
}

@Test func contextIsCappedNearCursor() {
    let c = CursorContext(before: String(repeating: "a", count: 5000) + "END", selected: nil, after: "START" + String(repeating: "b", count: 5000))
    #expect(c.before.count == 4000 && c.before.hasSuffix("END"))
    #expect(c.after.count == 2000 && c.after.hasPrefix("START"))
}

@Test func channelRoundTripsAndRejectsSchema() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let channel = try FlowChannel(directory: dir)
    var state = FlowState(); state.phase = .armed; state.generation = 3
    try channel.writeState(state)
    #expect(try channel.readState()?.generation == 3)
    let cmd = FlowCommand(kind: .start, mode: .command, context: CursorContext(before: "x", selected: nil, after: ""))
    try channel.send(cmd)
    #expect(try channel.readCommand() == cmd)
    state.schema = 99
    try channel.writeState(state)
    #expect(throws: FlowChannel.Failure.schemaMismatch(99)) { try channel.readState() }
}

// MARK: Auto Prompt (rules 4 and 6)

@Test func autoPromptInputLimits() {
    #expect(AutoPromptInput.check(nil) == .empty)
    #expect(AutoPromptInput.check("") == .empty)
    #expect(AutoPromptInput.check(" \n\t") == .empty)
    #expect(AutoPromptInput.check("a") == nil)
    #expect(AutoPromptInput.check(String(repeating: "a", count: 8000)) == nil)
    #expect(AutoPromptInput.check(String(repeating: "a", count: 8001)) == .tooLong(count: 8001))
    // Unicode scalars, matching the Mac: one family emoji is 7 scalars (4 people + 3 joiners).
    let family = "👨‍👩‍👧‍👦"
    #expect(family.unicodeScalars.count == 7)
    #expect(AutoPromptInput.check(String(repeating: family, count: 1142)) == nil)  // 7,994
    #expect(AutoPromptInput.check(String(repeating: family, count: 1143)) == .tooLong(count: 8001))
    #expect(AutoPromptInput.check("\u{E9}" + String(repeating: "a", count: 7999)) == nil)  // precomposed é: 1 scalar
    #expect(AutoPromptInput.check("e\u{301}" + String(repeating: "a", count: 7999)) == .tooLong(count: 8001))
}

@Test func autoPromptCommandRoundTripsAndOldCommandsStillDecode() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let channel = try FlowChannel(directory: dir)
    let cmd = FlowCommand(kind: .autoPrompt, selection: "make this a prompt")
    try channel.send(cmd)
    #expect(try channel.readCommand() == cmd)
    #expect(try channel.readCommand()?.kind == .autoPrompt)

    let old = #"{"schema":1,"id":"6F9619FF-8B86-D011-B42D-00C04FC964FF","kind":"start","mode":"plain","issuedAt":0}"#
    let decoded = try JSONDecoder().decode(FlowCommand.self, from: Data(old.utf8))
    #expect(decoded.selection == nil && decoded.kind == .start)
}

@Test func historyEntriesWithoutSourceStillDecode() throws {
    let entry = HistoryEntry(mode: .prompt, original: "a", text: "b", provider: nil, fallbackReason: nil, source: .selection)
    let data = try JSONEncoder().encode(entry)
    #expect(try JSONDecoder().decode(HistoryEntry.self, from: data).source == .selection)
    var object = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    object.removeValue(forKey: "source")
    let legacy = try JSONDecoder().decode(HistoryEntry.self, from: JSONSerialization.data(withJSONObject: object))
    #expect(legacy.source == nil)
}

@Test func promptLibraryKeepsEnabledMappingsAndResolvesRoles() throws {
    let on = Mapping(canonical: "Jargon", aliases: [MappingAlias(text: "jar gone")])
    let off = Mapping(canonical: "Off", aliases: [MappingAlias(text: "off")], enabled: false)
    let custom = RolePreset(id: "custom:1", name: "Editor", systemPrompt: "Edit.", isBuiltIn: false)
    let library = PromptLibrary(mappings: [on, off], customRoles: [custom], updatedAt: Date(timeIntervalSince1970: 1))
    #expect(library.mappings == [on])
    #expect(library.role(id: "custom:1") == custom)
    #expect(library.role(id: "auto")?.isBuiltIn == true)
    #expect(library.role(id: "custom:missing") == nil)

    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let file = try PromptLibraryFile(directory: dir)
    #expect(try file.read() == nil)
    try file.write(library)
    #expect(try file.read() == library)
    var future = library; future.schema = 2
    try file.write(future)
    #expect(throws: PromptLibraryFile.Failure.schemaMismatch(2)) { try file.read() }
}

@Test func aLibraryFileThatCannotBeReadIsNotReportedAsMissing() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    // A directory where the file should be: it exists, and its bytes cannot be read.
    try FileManager.default.createDirectory(at: dir.appendingPathComponent(PromptLibraryFile.path), withIntermediateDirectories: true)
    #expect(throws: PromptLibraryFile.Failure.unreadable) { try PromptLibraryFile(directory: dir).read() }
}

@Test func aDamagedLibraryIsUnreadableAndANewerOneIsAVersionProblem() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let file = try PromptLibraryFile(directory: dir)
    try FileManager.default.createDirectory(at: dir.appendingPathComponent("shared"), withIntermediateDirectories: true)
    let url = dir.appendingPathComponent(PromptLibraryFile.path)
    try Data("not json".utf8).write(to: url)
    #expect(throws: PromptLibraryFile.Failure.unreadable) { try file.read() }
    try Data(#"{"schema":1,"mappings":"damaged"}"#.utf8).write(to: url)
    #expect(throws: PromptLibraryFile.Failure.unreadable) { try file.read() }
    // A later version may have changed the shape; its version is read before anything else.
    try Data(#"{"schema":2,"entries":[]}"#.utf8).write(to: url)
    #expect(throws: PromptLibraryFile.Failure.schemaMismatch(2)) { try file.read() }
}
