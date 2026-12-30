package tools.twr.mobile.dev;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

/** Background voice's rules, the headset's keys and the notification's words (docs/mobile.md). */
public class VoiceBackgroundTest {
    @Test
    public void voiceGoesOnOnlyWithTheSettingASessionAndItsService() {
        assertTrue(VoiceBackgroundPolicy.wantService(true, true));
        assertFalse(VoiceBackgroundPolicy.wantService(false, true));
        assertFalse(VoiceBackgroundPolicy.wantService(true, false));
        assertTrue(VoiceBackgroundPolicy.keepVoice(true, true, true));
        // The service could not start (Android refused it): voice stops with the app.
        assertFalse(VoiceBackgroundPolicy.keepVoice(true, true, false));
        assertFalse(VoiceBackgroundPolicy.keepVoice(false, true, true));
    }

    @Test
    public void theMicrophoneStaysOnOnlyForHandsFreeUnderAMicrophoneService() {
        assertTrue(VoiceBackgroundPolicy.serviceMicrophone(true, true));
        assertFalse(VoiceBackgroundPolicy.serviceMicrophone(true, false));
        assertFalse(VoiceBackgroundPolicy.serviceMicrophone(false, true));
        assertTrue(VoiceBackgroundPolicy.keepMicrophone(true, true, true));
        assertFalse(VoiceBackgroundPolicy.keepMicrophone(true, false, true));
        assertFalse(VoiceBackgroundPolicy.keepMicrophone(true, true, false));
        assertFalse(VoiceBackgroundPolicy.keepMicrophone(false, true, true));
    }

    @Test
    public void theServiceIsOfOneTypeAtATime() {
        assertEquals("microphone", VoiceBackgroundPolicy.serviceType(true, 34));
        assertEquals("microphone", VoiceBackgroundPolicy.serviceType(true, 30));
        // Reading aloud alone, or a hands-free session that stopped listening: media playback.
        assertEquals("mediaPlayback", VoiceBackgroundPolicy.serviceType(false, 34));
        // Android 10 has no microphone type.
        assertEquals("mediaPlayback", VoiceBackgroundPolicy.serviceType(true, 29));
    }

    @Test
    public void aSessionEndedInTheBackgroundDoesNotComeBack() {
        assertTrue(VoiceBackgroundPolicy.sessionOn(true, false, false));
        assertTrue(VoiceBackgroundPolicy.sessionOn(true, true, true));
        // Away, with voice not kept (it ended there, or never went on): a late call takes nothing.
        assertFalse(VoiceBackgroundPolicy.sessionOn(true, true, false));
        assertFalse(VoiceBackgroundPolicy.sessionOn(false, false, false));
        assertFalse(VoiceBackgroundPolicy.sessionOn(false, true, true));
    }

    @Test
    public void aCallEndsVoiceAndOtherBriefLossesDoNot() {
        // AudioManager's modes: normal, ringtone, in call, in communication, call screening.
        assertFalse(VoiceBackgroundPolicy.inCall(0));
        assertTrue(VoiceBackgroundPolicy.inCall(1));
        assertTrue(VoiceBackgroundPolicy.inCall(2));
        assertTrue(VoiceBackgroundPolicy.inCall(3));
        assertTrue(VoiceBackgroundPolicy.inCall(4));
        // MODE_INVALID and MODE_CURRENT are no call.
        assertFalse(VoiceBackgroundPolicy.inCall(-2));
        assertFalse(VoiceBackgroundPolicy.inCall(-1));
        // Another app taking the audio for good ends voice.
        assertTrue(VoiceBackgroundPolicy.focusLossEnds(VoiceBackgroundPolicy.FOCUS_LOSS, false, false));
        assertTrue(VoiceBackgroundPolicy.focusLossEnds(VoiceBackgroundPolicy.FOCUS_LOSS, false, true));
        // Another app taking it for a while (a navigation prompt, a voice message) ends it too.
        assertTrue(VoiceBackgroundPolicy.focusLossEnds(VoiceBackgroundPolicy.FOCUS_LOSS_TRANSIENT, false, false));
        // The recognizer's own brief loss as a pass starts goes on, unless a call is under way.
        assertFalse(VoiceBackgroundPolicy.focusLossEnds(VoiceBackgroundPolicy.FOCUS_LOSS_TRANSIENT, false, true));
        assertTrue(VoiceBackgroundPolicy.focusLossEnds(VoiceBackgroundPolicy.FOCUS_LOSS_TRANSIENT, true, true));
        // Ducking goes on.
        assertFalse(VoiceBackgroundPolicy.focusLossEnds(VoiceBackgroundPolicy.FOCUS_LOSS_TRANSIENT_CAN_DUCK, true, false));
        // Gaining focus is no loss.
        assertFalse(VoiceBackgroundPolicy.focusLossEnds(1, true, false));
    }

    @Test
    public void onlyAPassThatJustStartedExplainsABriefLoss() {
        assertTrue(VoiceBackgroundPolicy.recognizerStarting(true, 0));
        assertTrue(VoiceBackgroundPolicy.recognizerStarting(true, VoiceBackgroundPolicy.RECOGNIZER_FOCUS_MS - 1));
        assertFalse(VoiceBackgroundPolicy.recognizerStarting(true, VoiceBackgroundPolicy.RECOGNIZER_FOCUS_MS));
        // Nothing recognizing (reading aloud alone): any brief loss is another app's.
        assertFalse(VoiceBackgroundPolicy.recognizerStarting(false, 0));
        assertFalse(VoiceBackgroundPolicy.recognizerStarting(true, -5));
    }

    @Test
    public void theMediaSessionIsPausedWhileVoiceIsIdle() {
        assertFalse(VoiceBackgroundPolicy.mediaPlaying("idle"));
        assertFalse(VoiceBackgroundPolicy.mediaPlaying(null));
        assertFalse(VoiceBackgroundPolicy.mediaPlaying("anything else"));
        assertTrue(VoiceBackgroundPolicy.mediaPlaying("listening"));
        assertTrue(VoiceBackgroundPolicy.mediaPlaying("speaking"));
        assertTrue(VoiceBackgroundPolicy.mediaPlaying("thinking"));
        assertTrue(VoiceBackgroundPolicy.mediaPlaying("confirming"));
    }

    @Test
    public void aPressTogglesAndAHoldTalks() {
        VoiceMediaKeys keys = new VoiceMediaKeys();
        assertNull(keys.onKey(true, VoiceMediaKeys.PLAY_PAUSE, 0, false));
        assertEquals("togglePlayPause", keys.onKey(false, VoiceMediaKeys.PLAY_PAUSE, 0, false));

        assertNull(keys.onKey(true, VoiceMediaKeys.HEADSETHOOK, 0, false));
        assertEquals("talkStart", keys.onKey(true, VoiceMediaKeys.HEADSETHOOK, 1, true));
        // Further repeats while held say nothing more.
        assertNull(keys.onKey(true, VoiceMediaKeys.HEADSETHOOK, 2, false));
        assertEquals("talkEnd", keys.onKey(false, VoiceMediaKeys.HEADSETHOOK, 0, false));

        assertNull(keys.onKey(true, VoiceMediaKeys.PLAY, 0, false));
        assertEquals("play", keys.onKey(false, VoiceMediaKeys.PLAY, 0, false));
        assertNull(keys.onKey(true, VoiceMediaKeys.PAUSE, 0, false));
        assertEquals("pause", keys.onKey(false, VoiceMediaKeys.PAUSE, 0, false));
        assertNull(keys.onKey(true, VoiceMediaKeys.STOP, 0, false));
        assertEquals("stop", keys.onKey(false, VoiceMediaKeys.STOP, 0, false));
    }

    @Test
    public void heldPlayIsNoPushToTalkAndStrayKeysDoNothing() {
        VoiceMediaKeys keys = new VoiceMediaKeys();
        // Only the toggle keys talk when held.
        assertNull(keys.onKey(true, VoiceMediaKeys.PLAY, 0, false));
        assertNull(keys.onKey(true, VoiceMediaKeys.PLAY, 1, true));
        assertEquals("play", keys.onKey(false, VoiceMediaKeys.PLAY, 0, false));
        // A release without its press (voice started mid-press).
        assertNull(keys.onKey(false, VoiceMediaKeys.PLAY_PAUSE, 0, false));
        // Other keys are the system's.
        assertFalse(VoiceMediaKeys.handles(87));
        assertNull(keys.onKey(true, 87, 0, false));
        // Voice ending mid-hold ends the push to talk.
        keys.onKey(true, VoiceMediaKeys.PLAY_PAUSE, 0, false);
        keys.onKey(true, VoiceMediaKeys.PLAY_PAUSE, 1, true);
        assertEquals("talkEnd", keys.reset());
        assertNull(keys.reset());
        assertNull(keys.onKey(false, VoiceMediaKeys.PLAY_PAUSE, 0, false));
    }

    @Test
    public void theNotificationSaysCountsAndStateOnly() {
        assertEquals("twr is listening · 3 waiting", VoiceStatusText.notification("listening", 3));
        assertEquals("twr is speaking", VoiceStatusText.notification("speaking", 0));
        assertEquals("twr is thinking", VoiceStatusText.notification("thinking", null));
        assertEquals("twr is waiting for you to confirm · 1 waiting", VoiceStatusText.notification("confirming", 1));
        assertEquals("twr voice is on · 999 waiting", VoiceStatusText.notification("idle", 5000));
        // Anything else the page sends is idle, never shown as it came.
        assertEquals("twr voice is on", VoiceStatusText.notification("git push --force", -2));
        assertEquals("Listening", VoiceStatusText.label("listening"));
        assertEquals("Voice on", VoiceStatusText.label(null));
    }

    @Test
    public void aFinalNamesTheUtteranceItsStartBegan() {
        // A pass whose speechStart was sent: its final names it, even with nothing in it.
        assertEquals(VoiceUtterancePolicy.NAMED, VoiceUtterancePolicy.finalOf(3, "confirm allow"));
        assertEquals(VoiceUtterancePolicy.NAMED, VoiceUtterancePolicy.finalOf(3, ""));
        // Results with no onBeginningOfSpeech: a message, never a confirmation.
        assertEquals(VoiceUtterancePolicy.UNNAMED, VoiceUtterancePolicy.finalOf(null, "confirm allow"));
        // Nothing began and nothing was heard: no final.
        assertEquals(VoiceUtterancePolicy.NONE, VoiceUtterancePolicy.finalOf(null, ""));
        assertEquals(VoiceUtterancePolicy.NONE, VoiceUtterancePolicy.finalOf(null, null));
    }
}
