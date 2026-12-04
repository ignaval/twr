import ActivityKit
import SwiftUI
import WidgetKit

/// The app's widget extension: only the Live Activity of a hands-free session
/// (TwrVoiceActivity.swift, docs/mobile.md). It shows how many requests wait and what voice is
/// doing, never what they say.
@main
struct TwrWidgets: WidgetBundle {
    var body: some Widget {
        TwrVoiceLiveActivity()
    }
}

struct TwrVoiceLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: TwrVoiceAttributes.self) { context in
            HStack(spacing: 12) {
                Image(systemName: Self.symbol(context.state.state))
                    .font(.title2)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("twr").font(.headline)
                    Text(TwrVoiceStatus.summary(state: context.state.state, waiting: context.state.waiting))
                        .font(.subheadline)
                }
                Spacer()
            }
            .padding()
            .accessibilityElement(children: .combine)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    Image(systemName: Self.symbol(context.state.state)).accessibilityHidden(true)
                }
                DynamicIslandExpandedRegion(.center) {
                    Text(TwrVoiceStatus.summary(state: context.state.state, waiting: context.state.waiting))
                }
            } compactLeading: {
                Image(systemName: Self.symbol(context.state.state)).accessibilityLabel(TwrVoiceStatus.label(context.state.state))
            } compactTrailing: {
                Text(context.state.waiting > 0 ? "\(TwrVoiceStatus.waiting(context.state.waiting))" : "")
                    .accessibilityLabel("\(TwrVoiceStatus.waiting(context.state.waiting)) waiting")
            } minimal: {
                Image(systemName: Self.symbol(context.state.state)).accessibilityLabel(TwrVoiceStatus.label(context.state.state))
            }
        }
    }

    /// A shape per state, so it reads without colour (as the voice dock's states do).
    static func symbol(_ state: String) -> String {
        switch TwrVoiceStatus.state(state) {
        case "listening": return "waveform"
        case "thinking": return "ellipsis.circle"
        case "speaking": return "speaker.wave.2.fill"
        case "confirming": return "exclamationmark.circle"
        default: return "mic.circle"
        }
    }
}
