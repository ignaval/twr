package tools.twr.mobile.dev;

/**
 * When voice goes on as twr leaves the screen, and what ends it (docs/mobile.md, Voice in the
 * background). Plain Java, for the JVM unit tests.
 */
final class VoiceBackgroundPolicy {
    private VoiceBackgroundPolicy() {}

    /** {@code AudioManager}'s focus changes. */
    static final int FOCUS_LOSS = -1, FOCUS_LOSS_TRANSIENT = -2, FOCUS_LOSS_TRANSIENT_CAN_DUCK = -3;
    /** {@code AudioManager.MODE_NORMAL}: every mode above it is a call, ringing or a voice chat. */
    static final int MODE_NORMAL = 0;

    /**
     * The foreground service runs while the setting is on and a session is (hands-free listening
     * or a reply being read).
     */
    static boolean wantService(boolean enabled, boolean voiceOn) {
        return enabled && voiceOn;
    }

    /**
     * The service is of type microphone only for a hands-free session that listens, with the
     * microphone granted; otherwise it is media playback only.
     */
    static boolean serviceMicrophone(boolean handsFreeListening, boolean microphoneGranted) {
        return handsFreeListening && microphoneGranted;
    }

    /**
     * The service's one type: {@code microphone} while it listens (Android 11 and later have
     * it), else {@code mediaPlayback}. Never both: listening alone is no media playback.
     */
    static String serviceType(boolean microphone, int sdk) {
        return microphone && sdk >= 30 ? "microphone" : "mediaPlayback";
    }

    /** Voice goes on in the background: the setting, a session, and its service running. */
    static boolean keepVoice(boolean enabled, boolean voiceOn, boolean serviceRunning) {
        return wantService(enabled, voiceOn) && serviceRunning;
    }

    /**
     * The microphone stays on only for a hands-free session that was listening as twr left the
     * screen (it can only begin on screen), under a service of type microphone. A push recording
     * ends there; nothing starts recording in the background.
     */
    static boolean keepMicrophone(boolean keepVoice, boolean handsFreeListening, boolean serviceMicrophone) {
        return keepVoice && handsFreeListening && serviceMicrophone;
    }

    /**
     * A session the page reports is taken on screen, and away from it only while voice goes on
     * there: one that ended in the background never comes back from a late call.
     */
    static boolean sessionOn(boolean active, boolean away, boolean kept) {
        return active && (!away || kept);
    }

    /** A call is ringing or under way, or another app holds a voice chat: voice can't go on. */
    static boolean inCall(int audioMode) {
        return audioMode > MODE_NORMAL;
    }

    /**
     * Losing audio focus ends voice when another app takes it for good, or for a while during a
     * call. A brief loss otherwise (the speech recognizer's own, a navigation prompt) and
     * ducking go on.
     */
    static boolean focusLossEnds(int change, boolean inCall) {
        if (change == FOCUS_LOSS) return true;
        return change == FOCUS_LOSS_TRANSIENT && inCall;
    }

    /** The media session plays while voice does something, and is paused while it is idle. */
    static boolean mediaPlaying(String state) {
        return !"idle".equals(VoiceStatusText.state(state));
    }
}
