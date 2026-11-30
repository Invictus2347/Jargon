import SwiftUI
import WidgetKit
import AppIntents

@main
struct JargonWidgets: WidgetBundle {
    var body: some Widget { StartControl() }
}

/// Control Center / Lock Screen / Action Button control. `StartDictationIntent` declares
/// `supportedModes = .foreground(.immediate)`, so tapping it opens Jargon and then starts listening.
struct StartControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "com.jargon.ios.start") {
            ControlWidgetButton(action: StartDictationIntent()) {
                Label("Dictate", systemImage: "waveform")
            }
        }
        .displayName("Jargon dictation")
        .description("Opens Jargon and starts listening in your default mode.")
    }
}
