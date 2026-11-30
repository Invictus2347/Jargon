import Foundation
import Synchronization

/// File + Darwin-notification transport for `FlowState` / `FlowCommand` in the App Group.
/// The app writes state and observes commands; the keyboard does the reverse.
public final class FlowChannel: Sendable {
    public enum Failure: Error, Equatable { case noAppGroup, schemaMismatch(Int) }

    private let directory: URL
    private let encoder = JSONEncoder()  // default date strategy: exact round trip
    private let decoder = JSONDecoder()
    private let observers = Mutex<[String: @Sendable () -> Void]>([:])

    /// `directory` override is for tests; production uses the App Group container.
    public init(directory: URL? = nil) throws {
        if let directory {
            self.directory = directory
        } else if let group = FlowIPC.containerURL() {
            self.directory = group
        } else {
            throw Failure.noAppGroup
        }
        try FileManager.default.createDirectory(
            at: self.directory.appendingPathComponent("flow"), withIntermediateDirectories: true)
    }

    // MARK: State (app writes)

    public func writeState(_ state: FlowState) throws {
        try write(state, to: FlowIPC.stateFile)
        post(FlowIPC.stateNotification)
    }

    public func readState() throws -> FlowState? {
        let state: FlowState? = try read(FlowIPC.stateFile)
        if let state, state.schema != FlowIPC.schemaVersion { throw Failure.schemaMismatch(state.schema) }
        return state
    }

    // MARK: Commands (keyboard writes)

    public func send(_ command: FlowCommand) throws {
        try write(command, to: FlowIPC.commandFile)
        post(FlowIPC.commandNotification)
    }

    /// The app calls this right after reading a command: cursor context must not stay at rest.
    public func clearCommand() {
        try? FileManager.default.removeItem(at: directory.appendingPathComponent(FlowIPC.commandFile))
    }

    public func readCommand() throws -> FlowCommand? {
        let command: FlowCommand? = try read(FlowIPC.commandFile)
        if let command, command.schema != FlowIPC.schemaVersion { throw Failure.schemaMismatch(command.schema) }
        return command
    }

    // MARK: Notifications

    /// Calls `handler` on every post of `name` (from any process). One handler per name.
    public func observe(_ name: String, handler: @escaping @Sendable () -> Void) {
        let first = observers.withLock { handlers in
            defer { handlers[name] = handler }
            return handlers[name] == nil
        }
        guard first else { return }
        let center = CFNotificationCenterGetDarwinNotifyCenter()
        CFNotificationCenterAddObserver(
            center, Unmanaged.passUnretained(self).toOpaque(),
            { _, observer, cfName, _, _ in
                guard let observer, let cfName else { return }
                let channel = Unmanaged<FlowChannel>.fromOpaque(observer).takeUnretainedValue()
                channel.fire(cfName.rawValue as String)
            }, name as CFString, nil, .deliverImmediately)
    }

    deinit {
        CFNotificationCenterRemoveEveryObserver(
            CFNotificationCenterGetDarwinNotifyCenter(),
            Unmanaged.passUnretained(self).toOpaque())
    }

    private func fire(_ name: String) {
        let handler = observers.withLock { $0[name] }
        handler?()
    }

    private func post(_ name: String) {
        CFNotificationCenterPostNotification(
            CFNotificationCenterGetDarwinNotifyCenter(),
            CFNotificationName(name as CFString), nil, nil, true)
    }

    private func write<T: Encodable>(_ value: T, to path: String) throws {
        let data = try encoder.encode(value)
        // completeUnlessOpen: new files can still be written while locked (armed session, screen off),
        // but closed files are unreadable until the next unlock.
        var options: Data.WritingOptions = [.atomic]
        #if os(iOS)
        options.insert(.completeFileProtectionUnlessOpen)
        #endif
        try data.write(to: directory.appendingPathComponent(path), options: options)
    }

    private func read<T: Decodable>(_ path: String) throws -> T? {
        let url = directory.appendingPathComponent(path)
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try decoder.decode(T.self, from: data)
    }
}
