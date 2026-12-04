import ActivityKit
import Foundation

/// What voice is doing, in words: the Live Activity, the lock screen's Now Playing and the
/// plugin's own checks share it (docs/mobile.md, Voice in the background). Counts and a state
/// only: nothing of the conversation or of a request ever goes here.
enum TwrVoiceStatus {
    /// The states the JS session reports (`setSession`, `liveActivity`); anything else is idle.
    static let states = ["idle", "listening", "thinking", "speaking", "confirming"]

    static func state(_ raw: String?) -> String {
        guard let raw, states.contains(raw) else { return "idle" }
        return raw
    }

    /// "Listening", "Speaking"…: the state alone (Now Playing).
    static func label(_ state: String) -> String {
        switch self.state(state) {
        case "listening": return "Listening"
        case "thinking": return "Thinking"
        case "speaking": return "Speaking"
        case "confirming": return "Confirming"
        default: return "Voice on"
        }
    }

    /// The haptics `haptic` plays: a state changed, listening began, an answer was taken, a
    /// warning (a request waits, voice stopped).
    static let haptics = ["tick", "listening", "confirm", "warning"]

    /// A count of requests waiting, clamped to what a person can read at a glance.
    static func waiting(_ raw: Int?) -> Int { min(max(raw ?? 0, 0), 999) }

    /// What a Live Activity twr stopped renewing says (twr was killed or suspended): voice may
    /// be off, whatever it last showed.
    static let stale = "Voice off"

    /// "3 waiting · Listening", or the state alone with nothing waiting (the Live Activity);
    /// `stale`, "Voice off".
    static func summary(state: String, waiting: Int, stale: Bool = false) -> String {
        if stale { return self.stale }
        let count = self.waiting(waiting)
        return count > 0 ? "\(count) waiting · \(label(state))" : label(state)
    }
}

/// The Live Activity of a hands-free session, shared with the TwrWidgets extension that draws
/// it. It holds a count and a state, never text from the conversation.
struct TwrVoiceAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        /// One of `TwrVoiceStatus.states`.
        var state: String
        /// Requests waiting on the user in the workspace.
        var waiting: Int
    }
}
