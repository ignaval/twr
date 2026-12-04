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
                Image(systemName: Self.symbol(context.state.state, stale: context.isStale))
                    .font(.title2)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("twr").font(.headline)
                    Text(Self.summary(context))
                        .font(.subheadline)
                }
                Spacer()
            }
            .padding()
            .accessibilityElement(children: .combine)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    Image(systemName: Self.symbol(context.state.state, stale: context.isStale)).accessibilityHidden(true)
                }
                DynamicIslandExpandedRegion(.center) {
                    Text(Self.summary(context))
                }
            } compactLeading: {
                Image(systemName: Self.symbol(context.state.state, stale: context.isStale))
                    .accessibilityLabel(Self.label(context))
            } compactTrailing: {
                Text(context.state.waiting > 0 && !context.isStale ? "\(TwrVoiceStatus.waiting(context.state.waiting))" : "")
                    .accessibilityLabel("\(TwrVoiceStatus.waiting(context.state.waiting)) waiting")
            } minimal: {
                Image(systemName: Self.symbol(context.state.state, stale: context.isStale))
                    .accessibilityLabel(Self.label(context))
            }
        }
    }

    /// twr renews the activity while the session lasts: a stale one (twr was killed or
    /// suspended) says "Voice off" rather than what it last showed.
    static func summary(_ context: ActivityViewContext<TwrVoiceAttributes>) -> String {
        TwrVoiceStatus.summary(state: context.state.state, waiting: context.state.waiting, stale: context.isStale)
    }

    static func label(_ context: ActivityViewContext<TwrVoiceAttributes>) -> String {
        context.isStale ? TwrVoiceStatus.stale : TwrVoiceStatus.label(context.state.state)
    }

    /// A shape per state, so it reads without colour (as the voice dock's states do); stale, a
    /// crossed-out microphone.
    static func symbol(_ state: String, stale: Bool = false) -> String {
        if stale { return "mic.slash" }
        switch TwrVoiceStatus.state(state) {
        case "listening": return "waveform"
        case "thinking": return "ellipsis.circle"
        case "speaking": return "speaker.wave.2.fill"
        case "confirming": return "exclamationmark.circle"
        default: return "mic.circle"
        }
    }
}
