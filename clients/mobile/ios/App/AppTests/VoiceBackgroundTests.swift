import XCTest
@testable import App

/// Background voice's rules and the words the Live Activity and Now Playing show
/// (TwrVoicePlugin.swift `TwrBackgroundPolicy`, TwrVoiceActivity.swift).
final class VoiceBackgroundTests: XCTestCase {
    func testVoiceGoesOnOnlyWithTheSettingAndASession() {
        XCTAssertTrue(TwrBackgroundPolicy.keepVoice(enabled: true, voiceOn: true))
        XCTAssertFalse(TwrBackgroundPolicy.keepVoice(enabled: false, voiceOn: true))
        XCTAssertFalse(TwrBackgroundPolicy.keepVoice(enabled: true, voiceOn: false))
    }

    func testTheMicrophoneStaysOnOnlyForHandsFreeAlreadyListening() {
        XCTAssertTrue(TwrBackgroundPolicy.keepMicrophone(enabled: true, voiceOn: true, mode: "hands-free", listening: true))
        // A push recording ends as twr leaves the screen.
        XCTAssertFalse(TwrBackgroundPolicy.keepMicrophone(enabled: true, voiceOn: true, mode: "push", listening: true))
        // Reading aloud alone never turns the microphone on.
        XCTAssertFalse(TwrBackgroundPolicy.keepMicrophone(enabled: true, voiceOn: true, mode: "hands-free", listening: false))
        XCTAssertFalse(TwrBackgroundPolicy.keepMicrophone(enabled: false, voiceOn: true, mode: "hands-free", listening: true))
        XCTAssertFalse(TwrBackgroundPolicy.keepMicrophone(enabled: true, voiceOn: false, mode: "hands-free", listening: true))
    }

    func testASessionEndedInTheBackgroundDoesNotComeBack() {
        XCTAssertTrue(TwrBackgroundPolicy.sessionOn(active: true, inBackground: false, kept: false))
        XCTAssertTrue(TwrBackgroundPolicy.sessionOn(active: true, inBackground: true, kept: true))
        // Voice ended in the background (or never went on there): a late call takes nothing.
        XCTAssertFalse(TwrBackgroundPolicy.sessionOn(active: true, inBackground: true, kept: false))
        XCTAssertFalse(TwrBackgroundPolicy.sessionOn(active: false, inBackground: false, kept: false))
        XCTAssertFalse(TwrBackgroundPolicy.sessionOn(active: false, inBackground: true, kept: true))
    }

    func testARouteChangeOffScreenNeverReopensTheMicrophone() {
        XCTAssertTrue(TwrBackgroundPolicy.mayRestartMicrophone(inBackground: false, kept: false))
        // A headset disconnected with the phone locked: voice ends instead.
        XCTAssertFalse(TwrBackgroundPolicy.mayRestartMicrophone(inBackground: true, kept: true))
        XCTAssertFalse(TwrBackgroundPolicy.mayRestartMicrophone(inBackground: true, kept: false))
        // Kept on and not yet marked back on screen (`willEnterForeground` clears it).
        XCTAssertFalse(TwrBackgroundPolicy.mayRestartMicrophone(inBackground: false, kept: true))
    }

    func testTheCallRouteIsOnlyForTheMicrophone() {
        XCTAssertTrue(TwrBackgroundPolicy.recordCategory(recording: true, playing: false, currentlyRecord: false))
        // Reading aloud alone plays as media (AirPods stay on A2DP).
        XCTAssertFalse(TwrBackgroundPolicy.recordCategory(recording: false, playing: false, currentlyRecord: true))
        XCTAssertFalse(TwrBackgroundPolicy.recordCategory(recording: false, playing: true, currentlyRecord: false))
        // An utterance under way finishes where it started.
        XCTAssertTrue(TwrBackgroundPolicy.recordCategory(recording: false, playing: true, currentlyRecord: true))
    }

    func testTheBackgroundHoldIsBounded() {
        XCTAssertGreaterThan(TwrBackgroundPolicy.holdLimit, 0)
        // Longer than the page's own reading grace (READING_GRACE_MS, 15 s), which ends it first.
        XCTAssertGreaterThan(TwrBackgroundPolicy.holdLimit, 15)
        XCTAssertLessThanOrEqual(TwrBackgroundPolicy.holdLimit, 30)
    }

    func testAStaleLiveActivitySaysVoiceOff() {
        XCTAssertEqual(TwrVoiceStatus.summary(state: "listening", waiting: 3, stale: true), "Voice off")
        XCTAssertEqual(TwrVoiceStatus.summary(state: "listening", waiting: 3, stale: false), "3 waiting · Listening")
    }

    func testStatusWordsCarryCountsAndStateOnly() {
        XCTAssertEqual(TwrVoiceStatus.summary(state: "listening", waiting: 3), "3 waiting · Listening")
        XCTAssertEqual(TwrVoiceStatus.summary(state: "speaking", waiting: 0), "Speaking")
        XCTAssertEqual(TwrVoiceStatus.summary(state: "confirming", waiting: 1), "1 waiting · Confirming")
        XCTAssertEqual(TwrVoiceStatus.summary(state: "thinking", waiting: -4), "Thinking")
        XCTAssertEqual(TwrVoiceStatus.summary(state: "idle", waiting: 5000), "999 waiting · Voice on")
        // Anything else the page sends is idle, never shown as it came.
        XCTAssertEqual(TwrVoiceStatus.state("rm -rf /"), "idle")
        XCTAssertEqual(TwrVoiceStatus.state(nil), "idle")
        XCTAssertEqual(TwrVoiceStatus.label("<b>Listening</b>"), "Voice on")
        XCTAssertEqual(TwrVoiceStatus.haptics, ["tick", "listening", "confirm", "warning"])
    }

    func testAFinalNamesTheUtteranceItsStartBegan() {
        // A pass whose speechStart was sent: its final names it, even with nothing in it (the
        // noise that ended it held no words).
        XCTAssertEqual(TwrUtterancePolicy.final(utterance: 3, text: "confirm allow"), .named(3))
        XCTAssertEqual(TwrUtterancePolicy.final(utterance: 3, text: ""), .named(3))
        // Words with no start to tie them to: a message, never a confirmation.
        XCTAssertEqual(TwrUtterancePolicy.final(utterance: nil, text: "confirm allow"), .unnamed)
        // A pass that heard nothing (silence, "no speech detected", its time running out): no final.
        XCTAssertEqual(TwrUtterancePolicy.final(utterance: nil, text: ""), .nothing)
    }

    func testTheLiveActivityStateRoundTrips() throws {
        let state = TwrVoiceAttributes.ContentState(state: "listening", waiting: 2)
        let decoded = try JSONDecoder().decode(TwrVoiceAttributes.ContentState.self, from: JSONEncoder().encode(state))
        XCTAssertEqual(decoded, state)
    }
}
