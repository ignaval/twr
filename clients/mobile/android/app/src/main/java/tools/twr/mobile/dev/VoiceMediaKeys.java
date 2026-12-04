package tools.twr.mobile.dev;

/**
 * A headset's media buttons as the commands JS hears ({@code remote} events): a press of
 * play/pause (or a wired headset's hook) is {@code togglePlayPause}; held, it is push to talk,
 * {@code talkStart} once the key repeats and {@code talkEnd} when it is let go. Play, pause and
 * stop keys are themselves. Nothing is decided here: JS does (Quiet while speaking, else
 * hands-free on or off). Plain Java on key codes, for the JVM unit tests.
 *
 * <p>Android's media session service keeps a wired headset hook's long press for the voice
 * assistant, and many Bluetooth headsets keep theirs: push to talk works where the key's repeats
 * reach the app.
 */
final class VoiceMediaKeys {
    /** {@code KeyEvent}'s key codes. */
    static final int HEADSETHOOK = 79, PLAY_PAUSE = 85, STOP = 86, PLAY = 126, PAUSE = 127;

    private boolean down, talking;

    static boolean handles(int code) {
        return code == HEADSETHOOK || code == PLAY_PAUSE || code == STOP || code == PLAY || code == PAUSE;
    }

    /**
     * One key event: {@code isDown} for {@code ACTION_DOWN}, its repeat count and whether it has
     * {@code FLAG_LONG_PRESS}. Returns the command it makes, or null.
     */
    String onKey(boolean isDown, int code, int repeatCount, boolean longPress) {
        if (!handles(code)) return null;
        boolean toggle = code == HEADSETHOOK || code == PLAY_PAUSE;
        if (isDown) {
            if (repeatCount == 0 && !longPress) {
                down = true;
                return null;
            }
            if (toggle && down && !talking) {
                talking = true;
                return "talkStart";
            }
            return null;
        }
        if (talking) {
            talking = false;
            down = false;
            return "talkEnd";
        }
        // A release without its press (the session started mid-press) does nothing.
        if (!down) return null;
        down = false;
        switch (code) {
            case PLAY: return "play";
            case PAUSE: return "pause";
            case STOP: return "stop";
            default: return "togglePlayPause";
        }
    }

    /** Forgets a press under way (the session ended). A push to talk under way ends. */
    String reset() {
        boolean wasTalking = talking;
        down = false;
        talking = false;
        return wasTalking ? "talkEnd" : null;
    }
}
