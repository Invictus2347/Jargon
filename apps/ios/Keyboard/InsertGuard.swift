import Foundation
import JargonCore

/// The only place that decides whether dictated text may be inserted (only the keyboard inserts).
///
/// A result is inserted when ALL of these hold:
///   1. this keyboard sent the `.start` (a ticket exists in memory; a re-created keyboard has none),
///   2. the app acknowledged that exact command (`state.lastCommandID == ticket.startID`), which is how
///      the keyboard learns the generation the app assigned to it,
///   3. `result.generation` equals that learned generation and `state.generation` still equals it,
///   4. the text field is the same one that was focused when the mic was tapped (`documentIdentifier`),
///   5. `result.id` has not been consumed before,
///   6. for Auto Prompt, the field's selection is still exactly the text that was sent, because the insert
///      replaces whatever is selected (anything else would overwrite other text).
/// Pure value logic: no UIKit, no I/O, so it can be exercised in isolation.
struct InsertGuard {
    struct Ticket: Equatable {
        let startID: UUID
        let documentID: UUID
        let issuedAt: Date
        /// Learned from the first state whose `lastCommandID` is our start.
        var generation: UInt64?
        /// Our start plus any stop/cancel we sent for it. Anything else accepted means someone took over.
        var ownedCommandIDs: Set<UUID>
        /// The app has been seen recording/transcribing/composing for our generation.
        var sawProgress = false
        /// Auto Prompt: the selected text that was sent. nil for dictation.
        var selection: String? = nil
        var isAutoPrompt: Bool { selection != nil }
    }

    enum DropReason: Equatable {
        case superseded
        case fieldChanged
        case appStopped
        case nothingHeard
        case failed(String?)
        /// The app refused our start (`refusedCommandID == startID`); it never ran.
        case refused(String?)
        /// Auto Prompt finished but the selection is no longer the text that was rewritten.
        case selectionChanged
    }

    enum Verdict: Equatable {
        /// Nothing for this keyboard to do.
        case idle
        /// Our utterance is in flight.
        case waiting
        case insert(FlowResult)
        /// Our utterance is over without an insert. The ticket is cleared.
        case drop(DropReason)
    }

    private(set) var ticket: Ticket?
    private var consumed: [UUID] = []
    private static let consumedLimit = 64

    var hasTicket: Bool { ticket != nil }
    var acknowledged: Bool { ticket?.generation != nil }

    mutating func begin(startID: UUID, documentID: UUID, selection: String? = nil, now: Date = .now) {
        ticket = Ticket(
            startID: startID, documentID: documentID, issuedAt: now,
            generation: nil, ownedCommandIDs: [startID], selection: selection)
    }

    mutating func own(commandID: UUID) {
        ticket?.ownedCommandIDs.insert(commandID)
    }

    /// Cancel or abandon locally: afterwards nothing the app writes can be inserted by this keyboard.
    mutating func clear() { ticket = nil }

    mutating func markConsumed(_ id: UUID) {
        consumed.append(id)
        if consumed.count > Self.consumedLimit { consumed.removeFirst(consumed.count - Self.consumedLimit) }
    }

    func wasConsumed(_ id: UUID) -> Bool { consumed.contains(id) }

    /// Evaluates a freshly read state. `documentID` is the proxy's current document identifier and
    /// `selection` the proxy's current `selectedText` (only consulted for an Auto Prompt ticket).
    mutating func evaluate(state: FlowState, documentID: UUID?, selection: String? = nil) -> Verdict {
        guard var t = ticket else { return .idle }

        // The proxy reports no document identifier while the host is moving between fields. Never insert then.
        guard let documentID else { return .waiting }

        // The field the user tapped the mic in is no longer the active one: never insert.
        if documentID != t.documentID {
            ticket = nil
            return .drop(.fieldChanged)
        }

        // The app refused our start (e.g. idle or busy): it will never produce a result. Do not wait.
        if let refused = state.refusedCommandID, refused == t.startID {
            ticket = nil
            return .drop(.refused(state.fault))
        }

        // Learn our generation from the app's acknowledgement of exactly our start command.
        let generation: UInt64
        if let known = t.generation {
            generation = known
        } else {
            guard state.lastCommandID == t.startID else {
                ticket = t
                return .waiting
            }
            generation = state.generation
            t.generation = generation
        }

        // Another start was accepted, or a command we did not send: this utterance is no longer ours.
        if state.generation != generation { ticket = nil; return .drop(.superseded) }
        if let last = state.lastCommandID, !t.ownedCommandIDs.contains(last) { ticket = nil; return .drop(.superseded) }

        // A failed utterance (e.g. Command rewrite failure) never inserts, even if a result were present.
        if state.phase == .failed {
            ticket = nil
            return .drop(.failed(state.fault))
        }

        if let result = state.result, result.generation == generation, state.phase != .idle {
            if consumed.contains(result.id) { ticket = nil; return .idle }
            if let sent = t.selection, selection != sent { ticket = nil; return .drop(.selectionChanged) }
            ticket = t
            return .insert(result)
        }

        switch state.phase {
        case .recording, .transcribing, .composing:
            t.sawProgress = true
            ticket = t
            return .waiting
        case .failed:
            ticket = nil
            return .drop(.failed(state.fault))
        case .idle:
            ticket = nil
            return .drop(.appStopped)
        case .armed, .ready:
            // Back to armed with nothing for us after we saw it work: the utterance was empty or cancelled.
            if t.sawProgress { ticket = nil; return .drop(.nothingHeard) }
            ticket = t
            return .waiting
        }
    }
}
