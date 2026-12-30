package tools.twr.mobile.dev;

import java.util.Arrays;
import java.util.List;

/**
 * What voice is doing, in words: the background notification's title and the media session's
 * Now Playing (docs/mobile.md, Voice in the background). Counts and a state only: nothing of
 * the conversation or of a request ever goes here. Plain Java, for the JVM unit tests.
 */
final class VoiceStatusText {
    private VoiceStatusText() {}

    /** The states the JS session reports ({@code setSession}); anything else is idle. */
    static final List<String> STATES = Arrays.asList("idle", "listening", "thinking", "speaking", "confirming");
    /** The haptics {@code haptic} plays. */
    static final List<String> HAPTICS = Arrays.asList("tick", "listening", "confirm", "warning");

    static String state(String raw) {
        return raw != null && STATES.contains(raw) ? raw : "idle";
    }

    /** A count of requests waiting, clamped to what a person can read at a glance. */
    static int waiting(Integer raw) {
        return raw == null ? 0 : Math.max(0, Math.min(999, raw));
    }

    /** "Listening", "Speaking"…: the state alone (Now Playing). */
    static String label(String state) {
        switch (state(state)) {
            case "listening": return "Listening";
            case "thinking": return "Thinking";
            case "speaking": return "Speaking";
            case "confirming": return "Confirming";
            default: return "Voice on";
        }
    }

    /** "twr is listening · 3 waiting": the ongoing notification while voice goes on. */
    static String notification(String state, Integer waiting) {
        String text;
        switch (state(state)) {
            case "listening": text = "twr is listening"; break;
            case "thinking": text = "twr is thinking"; break;
            case "speaking": text = "twr is speaking"; break;
            case "confirming": text = "twr is waiting for you to confirm"; break;
            default: text = "twr voice is on"; break;
        }
        int count = waiting(waiting);
        return count > 0 ? text + " · " + count + " waiting" : text;
    }
}
