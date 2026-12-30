package tools.twr.mobile.dev;

/**
 * What a recognition pass's {@code final} is (TwrVoicePlugin {@code emitFinal}): every final
 * that names an utterance follows its {@code speechStart}, so spoken approvals can tell when
 * it began (shared/voice.ts {@code VoiceCaptureStatus.utterances}). Plain Java, for the JVM
 * unit tests.
 */
final class VoiceUtterancePolicy {
    private VoiceUtterancePolicy() {}

    /** No {@code final}: nothing began and nothing was heard. */
    static final int NONE = 0;
    /** A {@code final} named by the utterance its {@code speechStart} began. */
    static final int NAMED = 1;
    /**
     * A {@code final} with no id: words recognized with no start to tie them to (some
     * recognizers give results without {@code onBeginningOfSpeech}). JS takes it as a message,
     * never as a spoken confirmation.
     */
    static final int UNNAMED = 2;

    static int finalOf(Integer utterance, String text) {
        if (utterance != null) return NAMED;
        return text == null || text.isEmpty() ? NONE : UNNAMED;
    }
}
