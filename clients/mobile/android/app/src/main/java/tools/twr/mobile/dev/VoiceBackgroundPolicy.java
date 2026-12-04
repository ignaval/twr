package tools.twr.mobile.dev;

/**
 * When voice goes on as twr leaves the screen (docs/mobile.md, Voice in the background). Plain
 * Java, for the JVM unit tests.
 */
final class VoiceBackgroundPolicy {
    private VoiceBackgroundPolicy() {}

    /** The foreground service runs while the setting is on and a session is (hands-free or reading aloud). */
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
}
