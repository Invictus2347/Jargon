import SwiftUI
import UIKit
import JargonCore

struct KeyboardRootView: View {
    let flow: FlowClient
    let typing: TypingModel
    let openSettings: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            JargonBar(flow: flow)
                .frame(height: 54)
                .zIndex(0)
            ZStack {
                KeyGrid()
                    .accessibilityHidden(flow.guidance != nil)
                if let guidance = flow.guidance {
                    GuidanceCard(kind: guidance, onOpenSettings: openSettings, onClose: { flow.guidance = nil })
                }
            }
            .zIndex(1)
        }
        .environment(typing)
        .environment(flow)
        .animation(.easeOut(duration: 0.15), value: flow.guidance)
    }
}
