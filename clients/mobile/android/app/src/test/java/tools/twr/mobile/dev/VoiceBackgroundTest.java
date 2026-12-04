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
}
