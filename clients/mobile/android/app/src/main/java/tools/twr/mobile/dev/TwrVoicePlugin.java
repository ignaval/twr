package tools.twr.mobile.dev;

import android.Manifest;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioTrack;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.os.VibratorManager;
import android.util.Base64;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.View;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import android.speech.tts.Voice;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebView;
import androidx.core.app.NotificationManagerCompat;
import androidx.lifecycle.Lifecycle;
import com.getcapacitor.*;
import com.getcapacitor.annotation.CapacitorPlugin;
import com.getcapacitor.annotation.Permission;
import com.getcapacitor.annotation.PermissionCallback;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;
import java.util.Set;

/**
 * Voice mode on Android (docs/mobile.md, Voice): SpeechRecognizer for what the user says, and
 * the utterances the gateway's speaker sends: text TextToSpeech says with one of the phone's
 * voices ({@code speak}), or audio a neural voice on the hub's computer made, played on an
 * AudioTrack as it arrives ({@code playAudio}). One utterance at a time, spoken or played: a new
 * one replaces the one still going, with no ack for it.
 *
 * <p>Recognition is on the device with {@code createOnDeviceSpeechRecognizer} (API 31+) when
 * {@code isOnDeviceRecognitionAvailable}; otherwise the default recognizer is asked to prefer
 * offline, and the audio may go to its service ({@code status} says {@code local: false}).
 * Android has no continuous recognition: hands-free restarts the recognizer after each result,
 * no-match or speech timeout, after a short backoff, so a word said in that gap can be missed.
 * Each utterance has an id ({@code utterance}) on its {@code speechStart}, {@code partial},
 * {@code final} and recognition {@code error}, and every {@code final} that names one follows
 * its {@code speechStart} ({@code status} says so: {@code utterances: true}). A {@code final}
 * with no id is text recognized with no start to tie it to (JS never takes it as a spoken
 * confirmation); a pass that heard nothing gives none ({@link VoiceUtterancePolicy}).
 * {@code setDeaf} drops the recognition under way, so no {@code final} comes for an utterance
 * begun before it, and listens again once called with false.
 * Foreground only by default: pausing the app ends recognition and the voice (an {@code error}
 * event with {@code background: true}). With "Keep voice on in the background"
 * ({@code setBackground}, off by default) and a session the JS side reported on
 * ({@code setSession}), {@link TwrVoiceService} keeps it going: a hands-free session begun on
 * screen keeps listening and the voice keeps reading, with an ongoing notification and Stop
 * ({@link VoiceBackgroundPolicy}). While a session is on, a media session takes the headset's
 * buttons ({@link VoiceMediaKeys}) and reports them as {@code remote} events. While it listens
 * or speaks it holds audio focus; a call, or another app taking the audio (for good or for a
 * while), ends voice (an {@code error} with {@code interrupted: true}) and nothing restarts by
 * itself. Stop from a media control or the notification ends voice here too, whatever the page
 * does next. A new page
 * (a reload), the web view's renderer ending, the activity going or twr swiped from Recents
 * end voice too ({@link #endVoice}): nothing listens or plays for a page that isn't there.
 * Every event is one {@code voice} listener call with a {@code type}; recognizer calls and
 * state stay on the main thread, AudioTrack calls on its own thread.
 */
@CapacitorPlugin(
        name = "TwrVoice",
        permissions = {
            @Permission(alias = "microphone", strings = {Manifest.permission.RECORD_AUDIO}),
            @Permission(alias = "notifications", strings = {Manifest.permission.POST_NOTIFICATIONS})
        })
public class TwrVoicePlugin extends Plugin {
    private static final long RESTART_AFTER_RESULT = 250, RESTART_AFTER_SILENCE = 500, RESTART_WHEN_BUSY = 1000;
    private static final long FINAL_WAIT = 3000;
    /** Silence that ends a hands-free utterance (shared/voice.ts {@code PAUSE_MS}). */
    private static final long END_SILENCE = 2000;
    private final Handler main = new Handler(Looper.getMainLooper());
    private SpeechRecognizer recognizer;
    private boolean onDevice;
    private boolean listening;
    /** The utterance under way, once its {@code speechStart} was sent; ids only grow. */
    private Integer utterance;
    private int lastUtterance;
    /** Hands-free hears nothing until {@code setDeaf(false)}: no pass runs (twr's own voice plays). */
    private boolean deaf;
    private String mode = "push";
    private ArrayList<String> hints = new ArrayList<>();
    private String partial = "";
    private int quickFailures;
    private long passStarted;
    private long lastLevel;
    /** Bumped whenever recognition is torn down or restarted: late callbacks are ignored. */
    private int generation;
    /**
     * Bumped by every stop, cancel and end of voice: a start waiting for the microphone
     * permission that was stopped meanwhile never opens it.
     */
    private volatile int stops;
    /** Bumped by every stop of the voice: an utterance waiting for TextToSpeech is dropped. */
    private int voiceGeneration;

    private TextToSpeech tts;
    private boolean ttsReady, ttsFailed;
    private final List<Runnable> waitingForTts = new ArrayList<>();
    private Integer speaking;
    private static final String NO_TTS = "This phone has no text-to-speech voice. Install one in Settings › Accessibility › Text-to-speech.";
    /** How long {@code voices} waits for TextToSpeech to start. */
    private static final long TTS_WAIT = 5000;

    /** The largest audio chunk {@code playAudio} takes, decoded: 2 MB is about 44 s at 24 kHz. */
    private static final int MAX_CHUNK = 2 * 1024 * 1024;
    /** Audio queued but not played yet, at most, in seconds. */
    private static final int MAX_QUEUED = 180;
    /** How often the audio thread writes what is waiting and checks what has played. */
    private static final long PUMP_EVERY = 20, WATCH_EVERY = 50;
    /** A drained track whose position stops moving this long has played all it will. */
    private static final long STALLED = 1500;

    /**
     * One utterance of audio ({@code playAudio}). The main thread owns {@code nextSeq},
     * {@code frames} and {@code last}; the audio thread owns the track and what waits for it.
     */
    private static final class Clip {
        final int id, sampleRate;
        Clip(int id, int sampleRate) { this.id = id; this.sampleRate = sampleRate; }
        int nextSeq;
        /** Frames handed to the audio thread. */
        long frames;
        boolean last;
        /** Frames the track has played, for the main thread's cap on what is queued. */
        volatile long played;

        AudioTrack track;
        final ArrayDeque<byte[]> waiting = new ArrayDeque<>();
        int offset;
        long written;
        boolean ending, closed, pumping;
        long lastHead = -1, movedAt;
    }

    private HandlerThread audioThread;
    private Handler audio;
    private Clip clip;

    /** Settings › Voice › Keep voice on in the background, kept on the phone (off by default). */
    private static final String PREFS = "twr-voice", BACKGROUND = "background";
    /** A hands-free session or reading aloud is on, as the JS session last said ({@code setSession}). */
    private boolean voiceOn;
    private String voiceState = "idle";
    private int waiting;
    /** twr is in the background and voice went on there. */
    private boolean keptInBackground;
    /** The headset's buttons, while voice is on. */
    private MediaSession media;
    private final VoiceMediaKeys keys = new VoiceMediaKeys();
    /** One of this plugin's permission prompts is up: the pause it brings is no leaving. */
    private boolean asking;
    /** Audio focus, held while voice listens or speaks. */
    private AudioFocusRequest focusRequest;
    private boolean hasFocus;
    private final AudioManager.OnAudioFocusChangeListener focusListener = change -> main.post(() -> focusChanged(change));
    /** Android 12+: the phone's audio mode (a call ringing or answered). */
    private Object modeListener;
    /** The page and the service: what ends voice when they go. */
    private WebViewListener pageListener;
    private final TwrVoiceService.Listener serviceListener = new TwrVoiceService.Listener() {
        @Override public void stopTapped() { main.post(TwrVoicePlugin.this::stopFromNotification); }
        // On screen voice goes on without it (and stops on leaving, as without the setting).
        @Override public void lost() {
            main.post(() -> {
                if (keptInBackground) endVoice("Voice stopped: Android ended its background service", false);
            });
        }
        @Override public void removed() { main.post(() -> endVoice(null, false)); }
    };

    private void emit(JSObject data) {
        notifyListeners("voice", data);
    }

    private static JSObject event(String type) {
        return new JSObject().put("type", type);
    }

    @Override
    public void load() {
        TwrVoiceService.listener = serviceListener;
        // Voice belongs to the page that started it: a new page (a reload; the first load too,
        // when nothing runs) or the renderer ending leaves nobody to own it.
        pageListener = new WebViewListener() {
            @Override public void onPageStarted(WebView webView) { main.post(() -> endVoice(null, false)); }
            @Override public boolean onRenderProcessGone(WebView webView, RenderProcessGoneDetail detail) {
                endVoice(null, false);
                return false;
            }
        };
        if (getBridge() != null) getBridge().addWebViewListener(pageListener);
        AudioManager manager = audioManager();
        if (Build.VERSION.SDK_INT >= 31 && manager != null) {
            AudioManager.OnModeChangedListener listener = mode -> main.post(() -> {
                if (VoiceBackgroundPolicy.inCall(mode) && (voiceOn || !silent())) {
                    endVoice("Voice mode stopped for a call", true);
                }
            });
            manager.addOnModeChangedListener(getContext().getMainExecutor(), listener);
            modeListener = listener;
        }
        audioThread = new HandlerThread("twr-voice-audio");
        audioThread.start();
        audio = new Handler(audioThread.getLooper());
        tts = new TextToSpeech(getContext(), status -> main.post(() -> {
            ttsReady = status == TextToSpeech.SUCCESS;
            ttsFailed = !ttsReady;
            if (ttsReady) {
                tts.setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_ASSISTANT)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build());
                tts.setOnUtteranceProgressListener(new UtteranceProgressListener() {
                    @Override public void onStart(String id) {}
                    @Override public void onDone(String id) { main.post(() -> finished(id, null)); }
                    @Override public void onError(String id) { main.post(() -> finished(id, "The phone's voice failed")); }
                    @Override public void onError(String id, int code) { main.post(() -> finished(id, "The phone's voice failed (" + code + ")")); }
                    @Override public void onStop(String id, boolean interrupted) { main.post(() -> stopped(id)); }
                });
            }
            for (Runnable r : waitingForTts) r.run();
            waitingForTts.clear();
        }));
    }

    // ---- Status and permission

    private boolean onDeviceAvailable() {
        return Build.VERSION.SDK_INT >= 31 && SpeechRecognizer.isOnDeviceRecognitionAvailable(getContext());
    }

    @PluginMethod
    public void status(PluginCall call) {
        main.post(() -> {
            boolean local = onDeviceAvailable();
            boolean available = local || SpeechRecognizer.isRecognitionAvailable(getContext());
            JSObject result = new JSObject()
                    .put("available", available)
                    .put("local", local)
                    .put("engine", local ? "Android speech recognition (on this device)" : "Android speech recognition (its service may use the network)")
                    // Each final names the utterance its speechStart began, and setDeaf drops
                    // recognition under way (spoken approvals take a confirmation only so).
                    .put("utterances", true);
            if (!available) result.put("problem", "This phone has no speech recognition service. Install or enable one (Google's speech services) in Settings.");
            call.resolve(result);
        });
    }

    private static final String STOPS = "twrStops";

    @PluginMethod
    public void start(PluginCall call) {
        call.getData().put(STOPS, stops);
        main.post(() -> {
            // Off screen nothing starts, and no prompt comes up (`begin` checks again after one).
            if (!resumed()) {
                call.reject("Voice mode works while twr is open");
                return;
            }
            if (getPermissionState("microphone") != PermissionState.GRANTED) {
                asking = true;
                requestPermissionForAlias("microphone", call, "microphoneAnswered");
                return;
            }
            begin(call);
        });
    }

    @PermissionCallback
    private void microphoneAnswered(PluginCall call) {
        main.post(() -> {
            answered();
            if (getPermissionState("microphone") != PermissionState.GRANTED) {
                call.reject("Voice mode needs the microphone. Allow it in Settings › Apps › twr › Permissions.");
                return;
            }
            begin(call);
        });
    }

    /** A prompt of this plugin's was answered (leaving while it was up is `handleOnStop`'s). */
    private void answered() {
        asking = false;
    }

    // ---- Recognition

    private void begin(PluginCall call) {
        // The prompt takes time: the microphone opens only on screen, for the page that asked,
        // and not once it was stopped meanwhile.
        if (!resumed()) {
            call.reject("Voice mode works while twr is open");
            return;
        }
        if (call.getInt(STOPS, stops) != stops) {
            call.reject("Voice mode was stopped");
            return;
        }
        if (inCall()) {
            call.reject("Voice mode can't listen during a call");
            return;
        }
        if (!onDeviceAvailable() && !SpeechRecognizer.isRecognitionAvailable(getContext())) {
            call.reject("This phone has no speech recognition service. Install or enable one (Google's speech services) in Settings.");
            return;
        }
        teardown();
        mode = "hands-free".equals(call.getString("mode")) ? "hands-free" : "push";
        hints = new ArrayList<>();
        JSArray hint = call.getArray("hint", new JSArray());
        for (int i = 0; i < hint.length() && hints.size() < 64; i++) {
            String word = hint.optString(i, "");
            if (!word.isEmpty() && word.length() <= 64) hints.add(word);
        }
        quickFailures = 0;
        listening = true;
        try {
            listen();
        } catch (RuntimeException e) {
            teardown();
            call.reject("Speech recognition could not start: " + e.getMessage());
            return;
        }
        if ("push".equals(mode)) speechStarted();
        // A hands-free session under a service of media playback only: now of type microphone.
        syncService();
        syncFocus();
        call.resolve();
    }

    private Intent intent() {
        Intent intent = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH);
        intent.putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM);
        intent.putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag());
        intent.putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true);
        intent.putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true);
        intent.putExtra(RecognizerIntent.EXTRA_CALLING_PACKAGE, getContext().getPackageName());
        intent.putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1);
        if ("hands-free".equals(mode)) {
            // Hints (shared/voice.ts `PAUSE_MS`): recognizers may keep their own endpointing.
            intent.putExtra(RecognizerIntent.EXTRA_SPEECH_INPUT_COMPLETE_SILENCE_LENGTH_MILLIS, END_SILENCE);
            intent.putExtra(RecognizerIntent.EXTRA_SPEECH_INPUT_POSSIBLY_COMPLETE_SILENCE_LENGTH_MILLIS, END_SILENCE);
        } else {
            intent.putExtra(RecognizerIntent.EXTRA_SPEECH_INPUT_COMPLETE_SILENCE_LENGTH_MILLIS, 10000L);
            intent.putExtra(RecognizerIntent.EXTRA_SPEECH_INPUT_POSSIBLY_COMPLETE_SILENCE_LENGTH_MILLIS, 10000L);
        }
        if (Build.VERSION.SDK_INT >= 33 && !hints.isEmpty())
            intent.putStringArrayListExtra(RecognizerIntent.EXTRA_BIASING_STRINGS, hints);
        return intent;
    }

    /** A recognizer listening for one utterance. */
    private void listen() {
        if (recognizer == null) {
            onDevice = onDeviceAvailable();
            recognizer = onDevice && Build.VERSION.SDK_INT >= 31
                    ? SpeechRecognizer.createOnDeviceSpeechRecognizer(getContext())
                    : SpeechRecognizer.createSpeechRecognizer(getContext());
        }
        final int pass = ++generation;
        partial = "";
        passStarted = System.currentTimeMillis();
        recognizer.setRecognitionListener(new RecognitionListener() {
            @Override public void onReadyForSpeech(Bundle params) {}
            @Override public void onBeginningOfSpeech() { if (pass == generation) speechStarted(); }
            @Override public void onRmsChanged(float rms) { if (pass == generation) level(rms); }
            @Override public void onBufferReceived(byte[] buffer) {}
            @Override public void onEndOfSpeech() {}
            @Override public void onError(int error) { if (pass == generation) failed(error); }
            @Override public void onResults(Bundle results) { if (pass == generation) result(text(results)); }
            @Override public void onPartialResults(Bundle results) {
                if (pass != generation) return;
                String text = text(results);
                if (!text.isEmpty() && !text.equals(partial)) {
                    partial = text;
                    quickFailures = 0;
                    speechStarted();
                    emit(event("partial").put("text", text).put("utterance", (int) utterance));
                }
            }
            @Override public void onEvent(int type, Bundle params) {}
        });
        recognizer.startListening(intent());
    }

    private static String text(Bundle results) {
        ArrayList<String> found = results == null ? null : results.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
        return found == null || found.isEmpty() || found.get(0) == null ? "" : found.get(0).trim();
    }

    /** The utterance under way begins ({@code speechStart} with its id), once. */
    private void speechStarted() {
        if (utterance != null) return;
        utterance = ++lastUtterance;
        emit(event("speechStart").put("utterance", (int) utterance));
    }

    /**
     * Sends the utterance's {@code final} and ends it: named by its id after its
     * {@code speechStart}; unnamed for words recognized with no start; none when nothing began
     * and nothing was heard.
     */
    private void emitFinal(String text) {
        Integer id = utterance;
        utterance = null;
        partial = "";
        switch (VoiceUtterancePolicy.finalOf(id, text)) {
            case VoiceUtterancePolicy.NAMED:
                emit(event("final").put("text", text).put("utterance", (int) id));
                break;
            case VoiceUtterancePolicy.UNNAMED:
                emit(event("final").put("text", text));
                break;
            default:
                break;
        }
    }

    private void level(float rms) {
        long now = System.currentTimeMillis();
        if (now - lastLevel < 100) return;
        lastLevel = now;
        emit(event("level").put("level", Math.max(0, Math.min(1, (rms + 2) / 12))));
    }

    /** One utterance recognized: its `final`, then (hands-free) the next one. */
    private void result(String text) {
        emitFinal(text.isEmpty() ? partial : text);
        next(RESTART_AFTER_RESULT);
    }

    private void next(long delay) {
        final int pass = ++generation;
        if ("hands-free".equals(mode) && listening) {
            main.postDelayed(() -> {
                if (pass != generation || !listening || deaf) return;
                // A call came: the microphone stays off, and voice ends.
                if (inCall()) {
                    endVoice("Voice mode stopped for a call", true);
                    return;
                }
                try { listen(); } catch (RuntimeException e) { stopWith("Speech recognition stopped: " + e.getMessage()); }
            }, delay);
        } else {
            listening = false;
            destroyRecognizer();
            syncService();
            syncFocus();
        }
    }

    private void failed(int error) {
        boolean silent = error == SpeechRecognizer.ERROR_NO_MATCH || error == SpeechRecognizer.ERROR_SPEECH_TIMEOUT;
        if (silent) {
            // Heard nothing usable: what partial text there was is the utterance; hands-free
            // listening goes on.
            if (utterance != null || "push".equals(mode)) result(partial);
            else next(RESTART_AFTER_SILENCE);
            return;
        }
        if (error == SpeechRecognizer.ERROR_CLIENT && !listening) return;
        if ("hands-free".equals(mode) && (error == SpeechRecognizer.ERROR_RECOGNIZER_BUSY || error == SpeechRecognizer.ERROR_CLIENT)) {
            // Recognizers that were just restarted may be busy: three quick failures end it.
            if (System.currentTimeMillis() - passStarted < 1000 && ++quickFailures >= 3) {
                stopWith(describe(error));
                return;
            }
            if (utterance != null) result(partial);
            else next(RESTART_WHEN_BUSY);
            return;
        }
        String message = describe(error);
        Integer ended = utterance;
        if (ended != null || "push".equals(mode)) emitFinal(partial);
        stopWith(message, ended);
    }

    private static String describe(int error) {
        switch (error) {
            case SpeechRecognizer.ERROR_NETWORK:
            case SpeechRecognizer.ERROR_NETWORK_TIMEOUT:
            case SpeechRecognizer.ERROR_SERVER:
                return "Speech recognition needs its service's network here and could not reach it";
            case SpeechRecognizer.ERROR_AUDIO:
                return "The microphone could not record";
            case SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS:
                return "Voice mode needs the microphone. Allow it in Settings › Apps › twr › Permissions.";
            case SpeechRecognizer.ERROR_RECOGNIZER_BUSY:
                return "Speech recognition is busy with another app";
            case 12: // ERROR_LANGUAGE_NOT_SUPPORTED
            case 13: // ERROR_LANGUAGE_UNAVAILABLE
                return "Speech recognition does not have this phone's language; download it in Settings";
            default:
                return "Speech recognition stopped (error " + error + ")";
        }
    }

    private void stopWith(String message) {
        stopWith(message, utterance);
    }

    /** Recognition failed for good: it stops, and the error names the utterance it ended. */
    private void stopWith(String message, Integer ended) {
        teardown();
        JSObject error = event("error").put("message", message);
        if (ended != null) error.put("utterance", (int) ended);
        emit(error);
    }

    @PluginMethod
    public void stop(PluginCall call) {
        stops++;
        main.post(() -> {
            if (recognizer == null || !listening) {
                boolean was = listening;
                teardown();
                if (was) emit(event("final").put("text", ""));
                call.resolve();
                return;
            }
            final boolean push = "push".equals(mode);
            listening = false;
            final int pass = generation;
            recognizer.stopListening();
            syncService();
            if (push) {
                // Its result follows; a recognizer that never answers still ends the utterance.
                main.postDelayed(() -> { if (pass == generation) result(partial); }, FINAL_WAIT);
            } else {
                main.postDelayed(() -> { if (pass == generation) { if (utterance != null) result(partial); else teardown(); } }, FINAL_WAIT);
            }
            call.resolve();
        });
    }

    @PluginMethod
    public void cancel(PluginCall call) {
        stops++;
        main.post(() -> {
            teardown();
            call.resolve();
        });
    }

    /**
     * Hands-free stops hearing while twr's own voice plays (shared/voice.ts
     * {@code NativeVoice.setDeaf}): the recognition under way is cancelled and its late results
     * dropped, so no {@code final} comes for an utterance begun before; the next pass starts
     * once it is called with false.
     */
    @PluginMethod
    public void setDeaf(PluginCall call) {
        final boolean on = Boolean.TRUE.equals(call.getBoolean("deaf", false));
        main.post(() -> {
            deafen(on);
            call.resolve();
        });
    }

    private void deafen(boolean on) {
        if (on == deaf) return;
        deaf = on;
        // A push recording is the user's, held: it is never cut (JS goes deaf in hands-free).
        if (!handsFreeListening()) return;
        if (on) {
            generation++;
            utterance = null;
            partial = "";
            if (recognizer != null) {
                try { recognizer.cancel(); } catch (RuntimeException ignored) {}
            }
        } else {
            next(0);
        }
    }

    private void destroyRecognizer() {
        if (recognizer != null) {
            try { recognizer.cancel(); } catch (RuntimeException ignored) {}
            recognizer.destroy();
            recognizer = null;
        }
    }

    /** Stops listening and drops what was not recognized yet; the service follows. */
    private void teardown() {
        generation++;
        listening = false;
        utterance = null;
        deaf = false;
        partial = "";
        destroyRecognizer();
        syncService();
        syncFocus();
    }

    /** Nothing listens or speaks. */
    private boolean silent() {
        return !listening && recognizer == null && speaking == null && clip == null;
    }

    /**
     * Ends everything voice does here, at once: listening, the voice, audio focus, the
     * headset's buttons and the background service. JS hears it when it had a session:
     * {@code error} with {@code message} (first, with {@code background} off screen), then
     * {@code background} with {@code kept: false} off screen, so the page's session and its
     * speaker end too. Main thread.
     */
    private void endVoice(String message, boolean interrupted) {
        boolean wasOn = voiceOn || !silent();
        boolean wasKept = keptInBackground;
        boolean away = !resumed() && !asking;
        stops++;
        keptInBackground = false;
        voiceOn = false;
        releaseMedia();
        teardown();
        stopVoice();
        syncFocus();
        TwrVoiceService.stop(getContext());
        if (message != null && (wasOn || wasKept)) {
            JSObject error = event("error").put("message", message);
            if (away || wasKept) error.put("background", true);
            if (interrupted) error.put("interrupted", true);
            emit(error);
        }
        if (away || wasKept) emit(event("background").put("background", true).put("kept", false));
    }

    @Override
    protected void handleOnPause() {
        main.post(() -> {
            // Our own permission prompt pauses twr without it leaving (twr stays visible).
            if (!asking) leftScreen();
        });
    }

    /** twr is no longer visible: with a prompt of ours up, this is when it left. */
    @Override
    protected void handleOnStop() {
        main.post(() -> {
            if (!asking) return;
            asking = false;
            leftScreen();
        });
    }

    /** twr left the screen: voice goes on there if the setting, a session and the service say so. */
    private void leftScreen() {
        // Back already (a quick switch): nothing to do.
        if (resumed()) return;
        boolean keep = VoiceBackgroundPolicy.keepVoice(backgroundEnabled(), voiceOn, TwrVoiceService.running);
        if (!keep) {
            endVoice("Voice mode stops while twr is in the background", false);
            return;
        }
        keptInBackground = true;
        // The microphone stays on only for a hands-free session begun on screen, under a
        // service of type microphone; a push recording ends here with what it heard.
        if (!VoiceBackgroundPolicy.keepMicrophone(true, handsFreeListening(), TwrVoiceService.microphone)) {
            // A push recording ends with what it heard, before recognition is dropped.
            if ("push".equals(mode) && listening) emitFinal(partial);
            teardown();
        }
        emit(event("background").put("background", true).put("kept", true));
    }

    @Override
    protected void handleOnResume() {
        main.post(() -> {
            keptInBackground = false;
            emit(event("background").put("background", false).put("kept", false));
            // A service that could not start while twr was away starts now.
            syncService();
        });
    }

    /**
     * The activity goes (and with it the page): voice ends now, on this thread, before a new
     * activity's plugin loads; the service's and the page's hooks are cleared only if still
     * this plugin's.
     */
    @Override
    protected void handleOnDestroy() {
        if (TwrVoiceService.listener == serviceListener) TwrVoiceService.listener = null;
        if (getBridge() != null && pageListener != null) getBridge().removeWebViewListener(pageListener);
        AudioManager manager = audioManager();
        if (Build.VERSION.SDK_INT >= 31 && manager != null && modeListener != null) {
            manager.removeOnModeChangedListener((AudioManager.OnModeChangedListener) modeListener);
            modeListener = null;
        }
        keptInBackground = false;
        voiceOn = false;
        releaseMedia();
        teardown();
        stopVoice();
        syncFocus();
        TwrVoiceService.stop(getContext());
        if (audioThread != null) audioThread.quitSafely();
        if (tts != null) tts.shutdown();
        tts = null;
    }

    // ---- Calls and audio focus

    private AudioManager audioManager() {
        return (AudioManager) getContext().getSystemService(Context.AUDIO_SERVICE);
    }

    /** A call rings or is under way (or another app's voice chat). */
    private boolean inCall() {
        AudioManager manager = audioManager();
        return manager != null && VoiceBackgroundPolicy.inCall(manager.getMode());
    }

    /** Holds audio focus while voice listens or speaks, and gives it back once it doesn't. */
    private void syncFocus() {
        AudioManager manager = audioManager();
        if (manager == null) return;
        boolean want = !silent();
        if (want == hasFocus) return;
        if (want) {
            int result;
            if (Build.VERSION.SDK_INT >= 26) {
                if (focusRequest == null) {
                    focusRequest = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK)
                            .setAudioAttributes(new AudioAttributes.Builder()
                                    .setUsage(AudioAttributes.USAGE_ASSISTANT)
                                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
                            .setOnAudioFocusChangeListener(focusListener, main)
                            .build();
                }
                result = manager.requestAudioFocus(focusRequest);
            } else {
                result = manager.requestAudioFocus(focusListener, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK);
            }
            // Refused (a call holds it): voice goes on as it can; a call ends it anyway.
            hasFocus = result == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
        } else {
            if (Build.VERSION.SDK_INT >= 26) {
                if (focusRequest != null) manager.abandonAudioFocusRequest(focusRequest);
            } else {
                manager.abandonAudioFocus(focusListener);
            }
            hasFocus = false;
        }
    }

    /**
     * Another app took the audio, for good or for a while (a call, a navigation prompt, a voice
     * message): voice ends, and nothing restarts by itself when the audio comes back. The one
     * brief loss that goes on is the recognizer's own as a pass starts (it takes the audio to
     * listen), checked again in a moment in case it was a call ringing.
     */
    private void focusChanged(int change) {
        if (!hasFocus) return;
        boolean recognizerStarting = VoiceBackgroundPolicy.recognizerStarting(
                recognizer != null && listening, System.currentTimeMillis() - passStarted);
        if (VoiceBackgroundPolicy.focusLossEnds(change, inCall(), recognizerStarting)) {
            if (change == VoiceBackgroundPolicy.FOCUS_LOSS) hasFocus = false;
            endVoice("Voice mode stopped for a call or another app's audio", true);
        } else if (change == VoiceBackgroundPolicy.FOCUS_LOSS_TRANSIENT) {
            main.postDelayed(() -> {
                if (inCall() && (voiceOn || !silent())) endVoice("Voice mode stopped for a call", true);
            }, 500);
        }
    }

    // ---- The phone's voice

    /** Runs {@code ready} once TextToSpeech has started, or rejects {@code call}. */
    private void withTts(PluginCall call, Runnable ready) {
        if (ttsReady && tts != null) { ready.run(); return; }
        if (ttsFailed || tts == null) { call.reject(NO_TTS); return; }
        final boolean[] done = {false};
        waitingForTts.add(() -> {
            if (done[0]) return;
            done[0] = true;
            if (ttsReady && tts != null) ready.run();
            else call.reject(NO_TTS);
        });
        main.postDelayed(() -> {
            if (done[0]) return;
            done[0] = true;
            call.reject("The phone's text-to-speech did not start in time");
        }, TTS_WAIT);
    }

    private static int rank(Voice voice) {
        if (voice.getQuality() >= Voice.QUALITY_VERY_HIGH) return 0;
        if (voice.getQuality() >= Voice.QUALITY_HIGH) return 1;
        return 2;
    }

    private static boolean installed(Voice voice) {
        Set<String> features = voice.getFeatures();
        return features == null || !features.contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED);
    }

    /**
     * What to show for a voice: its locale in the phone's language, and the short name the
     * engine tells its voices apart by ("en-us-x-iol-local" is "English (United States) · IOL").
     * A local voice and its network twin have the same name: {@code network} tells them apart.
     */
    private static String readableName(Voice voice) {
        String name = voice.getLocale().getDisplayName();
        String raw = voice.getName();
        String tag = null;
        int x = raw.indexOf("-x-");
        if (x >= 0) {
            String rest = raw.substring(x + 3);
            int dash = rest.indexOf('-');
            tag = dash >= 0 ? rest.substring(0, dash) : rest;
        } else if (!raw.endsWith("-language") && !raw.equalsIgnoreCase(voice.getLocale().toLanguageTag())) {
            tag = raw;
        }
        return tag == null || tag.isEmpty() ? name : name + " · " + tag.toUpperCase(Locale.ROOT);
    }

    /**
     * The phone's voices a reply may be read with, best first: very high, high, then the
     * other qualities, each by name. Voices that need the network (the text goes to the
     * engine's servers) or are not downloaded yet are listed and marked.
     */
    @PluginMethod
    public void voices(PluginCall call) {
        main.post(() -> withTts(call, () -> {
            List<Voice> found = new ArrayList<>();
            try {
                Set<Voice> all = tts.getVoices();
                if (all != null) for (Voice voice : all) if (voice != null && voice.getLocale() != null) found.add(voice);
            } catch (RuntimeException e) {
                call.reject("The phone's voices could not be listed: " + e.getMessage());
                return;
            }
            List<JSObject> entries = new ArrayList<>();
            List<String> names = new ArrayList<>();
            for (Voice voice : found) names.add(readableName(voice));
            List<Integer> order = new ArrayList<>();
            for (int i = 0; i < found.size(); i++) order.add(i);
            Collections.sort(order, (a, b) -> {
                int byRank = Integer.compare(rank(found.get(a)), rank(found.get(b)));
                if (byRank != 0) return byRank;
                int byName = names.get(a).compareToIgnoreCase(names.get(b));
                return byName != 0 ? byName : found.get(a).getName().compareTo(found.get(b).getName());
            });
            JSArray voices = new JSArray();
            for (int i : order) {
                Voice voice = found.get(i);
                int rank = rank(voice);
                voices.put(new JSObject()
                        .put("id", voice.getName())
                        .put("name", names.get(i))
                        .put("language", voice.getLocale().toLanguageTag())
                        .put("quality", rank == 0 ? "premium" : rank == 1 ? "enhanced" : "default")
                        .put("network", voice.isNetworkConnectionRequired())
                        .put("installed", installed(voice)));
            }
            call.resolve(new JSObject().put("voices", voices));
        }));
    }

    /**
     * The locale for {@code lang} ("en", "es", or a tag with its region like "es-MX"): a bare
     * language takes the phone's own region when the phone speaks it; none is the phone's own.
     */
    private static Locale locale(String lang) {
        Locale phone = Locale.getDefault();
        if (lang == null || lang.trim().isEmpty()) return phone;
        Locale wanted = Locale.forLanguageTag(lang.trim().replace('_', '-'));
        if (wanted.getLanguage().isEmpty()) return phone;
        if (wanted.getCountry().isEmpty() && wanted.getLanguage().equals(phone.getLanguage())) return phone;
        return wanted;
    }

    /**
     * Sets the voice for the next utterance every time, so one an earlier utterance named does
     * not stay: {@code voiceName} when the phone has it, else the default voice of {@code lang},
     * else of the phone's language.
     */
    private void chooseVoice(String voiceName, String lang) {
        if (voiceName != null && !voiceName.isEmpty()) {
            try {
                Set<Voice> all = tts.getVoices();
                if (all != null) for (Voice voice : all)
                    if (voice != null && voice.getName().equals(voiceName) && tts.setVoice(voice) == TextToSpeech.SUCCESS) return;
            } catch (RuntimeException ignored) {}
        }
        // setLanguage also picks that language's default voice.
        int set;
        try { set = tts.setLanguage(locale(lang)); } catch (RuntimeException e) { set = TextToSpeech.LANG_NOT_SUPPORTED; }
        if (set < TextToSpeech.LANG_AVAILABLE) {
            try { tts.setLanguage(Locale.getDefault()); } catch (RuntimeException ignored) {}
        }
    }

    /**
     * Stops what the phone says or plays, at once and with no ack: it was replaced or dropped.
     * An utterance still waiting for TextToSpeech to start is dropped too.
     */
    private void stopVoice() {
        voiceGeneration++;
        speaking = null;
        if (tts != null && ttsReady) tts.stop();
        stopPlayback();
        syncFocus();
    }

    /** The voice may start an utterance: on screen (or our own prompt over it), or kept on in the background. */
    private boolean mayPlay() {
        return resumed() || asking || keptInBackground;
    }

    @PluginMethod
    public void speak(PluginCall call) {
        Integer id = call.getInt("id");
        String text = call.getString("text");
        if (id == null || text == null || text.isEmpty() || text.length() > 4096) {
            call.reject("An utterance needs an id and its text");
            return;
        }
        String voiceName = call.getString("voice");
        String lang = call.getString("lang");
        int rate = call.getInt("rate", 0);
        main.post(() -> {
            final int at = voiceGeneration;
            // Checked when it would start, which may be once TextToSpeech has started.
            Runnable say = () -> {
                // Stopped meanwhile (barge-in, voice ended): dropped, with no ack, as a stopped one.
                if (at != voiceGeneration) {
                    call.resolve();
                    return;
                }
                if (!mayPlay()) {
                    call.reject("Voice mode works while twr is open");
                    return;
                }
                if (inCall()) {
                    call.reject("The phone is on a call");
                    return;
                }
                if (!ttsReady || tts == null) {
                    call.reject(NO_TTS);
                    return;
                }
                // One utterance at a time: a new one replaces what is still said or played.
                stopPlayback();
                chooseVoice(voiceName, lang);
                // About 180 words per minute is TextToSpeech's normal rate.
                tts.setSpeechRate(rate > 0 ? Math.max(0.3f, Math.min(3f, rate / 180f)) : 1f);
                speaking = id;
                int queued = tts.speak(text, TextToSpeech.QUEUE_FLUSH, null, String.valueOf(id));
                if (queued != TextToSpeech.SUCCESS) {
                    speaking = null;
                    syncFocus();
                    call.reject("The phone's voice could not start");
                    return;
                }
                syncFocus();
                call.resolve();
            };
            if (ttsReady || ttsFailed) say.run();
            else waitingForTts.add(say);
        });
    }

    @PluginMethod
    public void stopSpeaking(PluginCall call) {
        Integer id = call.getInt("id");
        main.post(() -> {
            // Everything: an utterance still waiting for TextToSpeech is dropped too.
            if (id == null) voiceGeneration++;
            if (id == null || id.equals(speaking)) {
                speaking = null;
                if (tts != null && ttsReady) tts.stop();
            }
            if (clip != null && (id == null || id == clip.id)) stopPlayback();
            syncFocus();
            call.resolve();
        });
    }

    private void finished(String utterance, String error) {
        Integer id;
        try { id = Integer.valueOf(utterance); } catch (NumberFormatException e) { return; }
        if (!id.equals(speaking)) return;
        speaking = null;
        syncFocus();
        emit(error == null ? event("spoken").put("id", id) : event("speakError").put("id", id).put("message", error));
    }

    private void stopped(String utterance) {
        // Stopped on purpose: the gateway dropped it already, nothing is acked.
        if (String.valueOf(speaking).equals(utterance)) speaking = null;
        syncFocus();
    }

    // ---- The hub's voice

    /**
     * A chunk of an utterance a neural voice on the hub's computer made: {@code pcm} is base64
     * of signed 16-bit little-endian mono samples at {@code sampleRate}, {@code seq} its
     * position from 0, and {@code last} marks the utterance's final chunk. Chunks play back to
     * back; {@code spoken} follows once the last one has played, {@code speakError} when one is
     * missing or the audio fails.
     *
     * <p>A first chunk ({@code seq} 0) replaces whatever is said or played, with no ack for it,
     * and needs twr in the foreground. A later chunk of an utterance that was replaced or
     * stopped is ignored. A chunk that can't be played (malformed, over 2 MB, a new sample rate,
     * more than 3 minutes queued) is rejected, and its utterance stops without an event: the
     * rejection is its error. Decoding happens on the plugin's thread, writing on the audio
     * thread: the main thread never waits for audio.
     */
    @PluginMethod
    public void playAudio(PluginCall call) {
        Integer id = call.getInt("id");
        Integer seq = call.getInt("seq");
        if (id == null || seq == null || seq < 0) {
            call.reject("An audio chunk needs its utterance's id and its position");
            return;
        }
        int sampleRate = call.getInt("sampleRate", 0);
        if (sampleRate < 8000 || sampleRate > 96000) {
            call.reject("An audio chunk needs a sample rate from 8000 to 96000 Hz");
            return;
        }
        boolean last = Boolean.TRUE.equals(call.getBoolean("last", false));
        String encoded = call.getString("pcm", "");
        if (encoded == null) encoded = "";
        // Base64 is 4 characters for 3 bytes: refuse a chunk too big before decoding it.
        if (encoded.length() > (MAX_CHUNK / 3 + 1) * 4) {
            call.reject("An audio chunk may hold 2 MB at most");
            return;
        }
        final byte[] data;
        try {
            data = encoded.isEmpty() ? new byte[0] : Base64.decode(encoded, Base64.NO_WRAP);
        } catch (IllegalArgumentException e) {
            call.reject("The audio chunk is not base64");
            return;
        }
        if (data.length > MAX_CHUNK) {
            call.reject("An audio chunk may hold 2 MB at most");
            return;
        }
        if (data.length % 2 != 0) {
            call.reject("An audio chunk holds whole 16-bit samples");
            return;
        }
        main.post(() -> queueAudio(call, id, seq, sampleRate, data, last));
    }

    private boolean resumed() {
        return getActivity() != null && getActivity().getLifecycle().getCurrentState().isAtLeast(Lifecycle.State.RESUMED);
    }

    private void queueAudio(PluginCall call, int id, int seq, int sampleRate, byte[] data, boolean last) {
        long frames = data.length / 2;
        long limit = (long) MAX_QUEUED * sampleRate;
        final Clip c;
        if (seq == 0) {
            if (!mayPlay()) {
                call.reject("Voice mode works while twr is open");
                return;
            }
            if (inCall()) {
                call.reject("The phone is on a call");
                return;
            }
            if (frames > limit) {
                call.reject("An utterance may queue 3 minutes of audio at most");
                return;
            }
            // One utterance at a time: this one replaces what is still said or played.
            stopVoice();
            c = new Clip(id, sampleRate);
            clip = c;
            syncFocus();
            audio.post(() -> open(c));
        } else {
            // A chunk of an utterance that was replaced, stopped or has ended.
            if (clip == null || clip.id != id || clip.last) {
                call.resolve();
                return;
            }
            c = clip;
            if (seq != c.nextSeq) {
                fail(c, "A piece of the audio went missing");
                call.resolve();
                return;
            }
            if (sampleRate != c.sampleRate) {
                stopPlayback();
                call.reject("An utterance's audio keeps one sample rate");
                return;
            }
            if (c.frames - c.played + frames > limit) {
                stopPlayback();
                call.reject("An utterance may queue 3 minutes of audio at most");
                return;
            }
        }
        c.nextSeq = seq + 1;
        c.frames += frames;
        c.last = last;
        audio.post(() -> feed(c, data, last));
        call.resolve();
    }

    /** Stops the audio utterance at once, with no ack. */
    private void stopPlayback() {
        final Clip c = clip;
        clip = null;
        if (c != null && audio != null) audio.post(() -> close(c));
        if (c != null) syncFocus();
    }

    private void fail(Clip c, String message) {
        if (c != clip) return;
        stopPlayback();
        emit(event("speakError").put("id", c.id).put("message", message));
    }

    /** From the audio thread: {@code c} failed, unless it was replaced or stopped already. */
    private void failed(Clip c, String message) {
        close(c);
        main.post(() -> fail(c, message));
    }

    // Audio thread from here on.

    private void open(Clip c) {
        if (c.closed) return;
        try {
            int min = AudioTrack.getMinBufferSize(c.sampleRate, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT);
            // About a quarter second: a small buffer starts playing sooner.
            int size = Math.max(min > 0 ? min : 0, c.sampleRate / 2);
            c.track = new AudioTrack.Builder()
                    .setAudioAttributes(new AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_ASSISTANT)
                            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
                    .setAudioFormat(new AudioFormat.Builder()
                            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                            .setSampleRate(c.sampleRate)
                            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .setBufferSizeInBytes(size)
                    .build();
            if (c.track.getState() != AudioTrack.STATE_INITIALIZED) throw new IllegalStateException("not initialized");
            c.track.play();
        } catch (RuntimeException e) {
            failed(c, "The phone's audio could not start: " + e.getMessage());
        }
    }

    private void feed(Clip c, byte[] data, boolean last) {
        if (c.closed) return;
        if (data.length > 0) c.waiting.add(data);
        if (last) c.ending = true;
        // A pump already waiting for room in the track writes this too.
        if (!c.pumping) pump(c);
    }

    /**
     * Writes what fits without blocking, and comes back for the rest. Once the last chunk is
     * written, {@code stop} makes the track play out what it holds (a stream track that holds
     * less than its start threshold would never start), and {@code watch} waits for the end.
     */
    private void pump(Clip c) {
        c.pumping = false;
        if (c.closed || c.track == null) return;
        while (!c.waiting.isEmpty()) {
            byte[] chunk = c.waiting.peek();
            int n = c.track.write(chunk, c.offset, chunk.length - c.offset, AudioTrack.WRITE_NON_BLOCKING);
            if (n < 0) {
                failed(c, "The phone's audio failed (" + n + ")");
                return;
            }
            c.offset += n;
            c.written += n;
            if (c.offset < chunk.length) break;
            c.waiting.poll();
            c.offset = 0;
        }
        progress(c);
        if (!c.waiting.isEmpty()) {
            c.pumping = true;
            audio.postDelayed(() -> pump(c), PUMP_EVERY);
        } else if (c.ending) {
            try { c.track.stop(); } catch (IllegalStateException e) {
                failed(c, "The phone's audio failed: " + e.getMessage());
                return;
            }
            c.movedAt = System.currentTimeMillis();
            watch(c);
        }
    }

    private long head(Clip c) {
        return c.track.getPlaybackHeadPosition() & 0xFFFFFFFFL;
    }

    private void progress(Clip c) {
        c.played = Math.min(c.written / 2, head(c));
    }

    /** Waits until the track has played every frame written, then the utterance is spoken. */
    private void watch(Clip c) {
        if (c.closed) return;
        long head = head(c);
        long total = c.written / 2;
        long now = System.currentTimeMillis();
        if (head != c.lastHead) { c.lastHead = head; c.movedAt = now; }
        c.played = Math.min(total, head);
        boolean played = head >= total;
        // Some tracks reset their position once drained: a position that stops moving is the end,
        // unless it never moved for a clip long enough to have been heard.
        boolean stalled = now - c.movedAt > STALLED;
        if (!played && stalled && head == 0 && total > c.sampleRate / 2) {
            failed(c, "The phone's audio did not play");
            return;
        }
        if (played || stalled) {
            close(c);
            main.post(() -> {
                if (c != clip) return;
                clip = null;
                syncFocus();
                emit(event("spoken").put("id", c.id));
            });
            return;
        }
        audio.postDelayed(() -> watch(c), WATCH_EVERY);
    }

    private void close(Clip c) {
        if (c.closed) return;
        c.closed = true;
        c.waiting.clear();
        if (c.track != null) {
            try {
                c.track.pause();
                c.track.flush();
            } catch (IllegalStateException ignored) {}
            c.track.release();
            c.track = null;
        }
    }

    // ---- Background, headset controls, haptics

    private SharedPreferences prefs() {
        return getContext().getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    private boolean backgroundEnabled() {
        return prefs().getBoolean(BACKGROUND, false);
    }

    private boolean handsFreeListening() {
        return listening && "hands-free".equals(mode);
    }

    private String notificationsState() {
        return NotificationManagerCompat.from(getContext()).areNotificationsEnabled() ? "granted" : "denied";
    }

    private boolean hasVibrator() {
        Vibrator vibrator = vibrator();
        return vibrator != null && vibrator.hasVibrator();
    }

    private Vibrator vibrator() {
        if (Build.VERSION.SDK_INT >= 31) {
            VibratorManager manager = getContext().getSystemService(VibratorManager.class);
            return manager == null ? null : manager.getDefaultVibrator();
        }
        return (Vibrator) getContext().getSystemService(Context.VIBRATOR_SERVICE);
    }

    @PluginMethod
    public void capabilities(PluginCall call) {
        main.post(() -> call.resolve(new JSObject()
                .put("background", true)
                .put("backgroundEnabled", backgroundEnabled())
                .put("backgroundActive", keptInBackground)
                .put("headsetControls", true)
                .put("headsetLongPress", true)
                .put("haptics", hasVibrator())
                // Android's equivalent is the background notification.
                .put("liveActivity", false)
                .put("notifications", notificationsState())));
    }

    /**
     * Settings › Voice › Keep voice on in the background. Turning it on asks for notifications
     * on Android 13+ (the service's notification; voice goes on without it, unseen in the
     * shade). It applies at once to a session that is on: turned off, the service stops, and
     * on screen voice goes on without it until twr leaves ({@code leftScreen}); voice kept on
     * off screen ends at once.
     */
    @PluginMethod
    public void setBackground(PluginCall call) {
        boolean enabled = Boolean.TRUE.equals(call.getBoolean("enabled", false));
        prefs().edit().putBoolean(BACKGROUND, enabled).apply();
        main.post(() -> {
            if (!enabled && keptInBackground) {
                endVoice("Voice stopped: Keep voice on in the background was turned off", false);
            }
            // The service starts now for a session that is on; the prompt below pauses twr
            // without ending it (`asking`).
            syncService();
            if (enabled && Build.VERSION.SDK_INT >= 33 && getPermissionState("notifications") != PermissionState.GRANTED) {
                asking = true;
                requestPermissionForAlias("notifications", call, "notificationsAnswered");
                return;
            }
            call.resolve(new JSObject().put("enabled", enabled).put("notifications", notificationsState()));
        });
    }

    @PermissionCallback
    private void notificationsAnswered(PluginCall call) {
        main.post(() -> {
            answered();
            syncService();
            call.resolve(new JSObject().put("enabled", backgroundEnabled()).put("notifications", notificationsState()));
        });
    }

    /**
     * What the JS session does: {@code active} while a hands-free session or reading aloud is on
     * (what may go on in the background, and what the headset's buttons control), {@code state}
     * and {@code waiting}, the requests waiting on the user (the notification's words).
     */
    @PluginMethod
    public void setSession(PluginCall call) {
        boolean active = Boolean.TRUE.equals(call.getBoolean("active", false));
        String state = VoiceStatusText.state(call.getString("state"));
        int count = VoiceStatusText.waiting(call.getInt("waiting"));
        main.post(() -> {
            voiceState = state;
            waiting = count;
            // Away from the screen a session is taken only if voice went on there: one that
            // ended there doesn't come back from a late call.
            boolean on = VoiceBackgroundPolicy.sessionOn(active, !resumed() && !asking, keptInBackground);
            if (!on && keptInBackground) {
                // Voice ended while twr was away: nothing goes on listening or playing.
                endVoice(null, false);
                call.resolve();
                return;
            }
            voiceOn = on;
            if (on) registerMedia();
            else releaseMedia();
            syncService();
            call.resolve();
        });
    }

    /**
     * Runs, retypes, updates or stops {@link TwrVoiceService} as the setting and the session
     * say. It starts (or gains the microphone type) only while twr is on screen.
     */
    private void syncService() {
        Context context = getContext();
        if (!VoiceBackgroundPolicy.wantService(backgroundEnabled(), voiceOn)) {
            // Also when it was asked for and has not started yet: it must not start after.
            if (TwrVoiceService.wanted || TwrVoiceService.running) TwrVoiceService.stop(context);
            return;
        }
        String text = VoiceStatusText.notification(voiceState, waiting);
        boolean mic = VoiceBackgroundPolicy.serviceMicrophone(handsFreeListening(),
                getPermissionState("microphone") == PermissionState.GRANTED);
        if (resumed() && (!TwrVoiceService.wanted || !TwrVoiceService.running || (mic && !TwrVoiceService.microphone))) {
            TwrVoiceService.start(context, text, mic);
        } else {
            // In the background it only drops the microphone type, never gains it.
            TwrVoiceService.update(context, text, mic);
        }
    }

    /** The notification's Stop: voice ends now, whatever JS does next. */
    private void stopFromNotification() {
        emit(event("remote").put("command", "stop").put("source", "notification"));
        endVoice("Voice stopped from its notification", false);
    }

    /**
     * The headset's buttons (and a watch's, the lock screen's media controls) while voice is on,
     * as {@code remote} events: JS decides what they do. Released when voice ends, so twr never
     * takes the media keys otherwise. Android sends them to the app that played audio last.
     */
    private void registerMedia() {
        if (media == null) {
            MediaSession session = new MediaSession(getContext(), "twr-voice");
            session.setCallback(new MediaSession.Callback() {
                @Override
                public boolean onMediaButtonEvent(Intent intent) {
                    KeyEvent key = Build.VERSION.SDK_INT >= 33
                            ? intent.getParcelableExtra(Intent.EXTRA_KEY_EVENT, KeyEvent.class)
                            : intent.getParcelableExtra(Intent.EXTRA_KEY_EVENT);
                    if (key == null || !VoiceMediaKeys.handles(key.getKeyCode())) return super.onMediaButtonEvent(intent);
                    remote(keys.onKey(key.getAction() == KeyEvent.ACTION_DOWN, key.getKeyCode(), key.getRepeatCount(),
                            (key.getFlags() & KeyEvent.FLAG_LONG_PRESS) != 0));
                    return true;
                }
                @Override public void onPlay() { remote("play"); }
                @Override public void onPause() { remote("pause"); }
                @Override public void onStop() { remote("stop"); }
            }, main);
            session.setActive(true);
            media = session;
        }
        // Playing while voice does something, paused while it is idle (the system and other
        // apps' players read it).
        boolean playing = VoiceBackgroundPolicy.mediaPlaying(voiceState);
        media.setPlaybackState(new PlaybackState.Builder()
                .setActions(PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE
                        | PlaybackState.ACTION_PLAY_PAUSE | PlaybackState.ACTION_STOP)
                .setState(playing ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED,
                        PlaybackState.PLAYBACK_POSITION_UNKNOWN, playing ? 1f : 0f)
                .build());
        // Now Playing says "twr" and the state, nothing else.
        media.setMetadata(new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, "twr")
                .putString(MediaMetadata.METADATA_KEY_ARTIST, VoiceStatusText.label(voiceState))
                .build());
    }

    private void releaseMedia() {
        remote(keys.reset());
        if (media == null) return;
        media.setActive(false);
        media.release();
        media = null;
    }

    private void remote(String command) {
        // A press that comes after the session ended is nobody's.
        if (command == null || !(voiceOn || "talkEnd".equals(command))) return;
        emit(event("remote").put("command", command).put("source", "media"));
        // Stop ends voice here, whatever the page does next (it may not run with the screen
        // locked); JS stops the gateway's speaker on the event. After this callback: ending
        // voice releases the media session that called it.
        if ("stop".equals(command)) main.post(() -> endVoice(null, false));
    }

    @PluginMethod
    public void haptic(PluginCall call) {
        String kind = call.getString("kind", "");
        if (!VoiceStatusText.HAPTICS.contains(kind)) {
            call.reject("A haptic is one of " + String.join(", ", VoiceStatusText.HAPTICS));
            return;
        }
        main.post(() -> {
            View view = getBridge() == null ? null : getBridge().getWebView();
            int feedback;
            switch (kind) {
                case "tick": feedback = HapticFeedbackConstants.CLOCK_TICK; break;
                case "listening": feedback = Build.VERSION.SDK_INT >= 30 ? HapticFeedbackConstants.GESTURE_START : HapticFeedbackConstants.VIRTUAL_KEY; break;
                case "confirm": feedback = Build.VERSION.SDK_INT >= 30 ? HapticFeedbackConstants.CONFIRM : HapticFeedbackConstants.LONG_PRESS; break;
                default: feedback = Build.VERSION.SDK_INT >= 30 ? HapticFeedbackConstants.REJECT : HapticFeedbackConstants.LONG_PRESS; break;
            }
            // The web view's haptics follow the phone's touch feedback setting while it is on
            // screen and focused; otherwise (locked, another app, a prompt over it) the view
            // stays attached but its haptics do nothing: the vibrator's own short effects.
            if (view != null && resumed() && view.hasWindowFocus()) view.performHapticFeedback(feedback);
            else vibrate(kind);
            call.resolve();
        });
    }

    private void vibrate(String kind) {
        Vibrator vibrator = vibrator();
        if (vibrator == null || !vibrator.hasVibrator()) return;
        try {
            if (Build.VERSION.SDK_INT >= 29) {
                int effect = "tick".equals(kind) ? VibrationEffect.EFFECT_TICK
                        : "listening".equals(kind) ? VibrationEffect.EFFECT_CLICK
                        : "confirm".equals(kind) ? VibrationEffect.EFFECT_DOUBLE_CLICK : VibrationEffect.EFFECT_HEAVY_CLICK;
                vibrator.vibrate(VibrationEffect.createPredefined(effect));
            } else if (Build.VERSION.SDK_INT >= 26) {
                vibrator.vibrate(VibrationEffect.createOneShot(20, VibrationEffect.DEFAULT_AMPLITUDE));
            } else {
                vibrator.vibrate(20);
            }
        } catch (RuntimeException ignored) {}
    }

    /** iOS's Live Activity; Android's equivalent is the background notification. */
    @PluginMethod
    public void liveActivityStart(PluginCall call) {
        call.resolve(new JSObject().put("started", false));
    }

    @PluginMethod
    public void liveActivityUpdate(PluginCall call) {
        call.resolve();
    }

    @PluginMethod
    public void liveActivityEnd(PluginCall call) {
        call.resolve();
    }
}
