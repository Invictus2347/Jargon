import UIKit

enum KeyFeedback { case key, modifier, success, warning }

/// What the SwiftUI layer and the flow logic need from the view controller. Main actor only.
@MainActor
protocol KeyboardHost: AnyObject {
    var hasFullAccess: Bool { get }
    /// Identity of the text field the keyboard is attached to right now.
    /// nil while the host app is switching fields (the system returns nil even though the API says UUID).
    var documentIdentifier: UUID? { get }
    var documentProxy: UITextDocumentProxy { get }
    var needsGlobeKey: Bool { get }
    var inputController: UIInputViewController { get }
    func openURL(_ url: URL) async -> AppOpener.Outcome
    func feedback(_ kind: KeyFeedback)
}
