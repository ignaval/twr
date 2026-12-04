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

    func testTheLiveActivityStateRoundTrips() throws {
        let state = TwrVoiceAttributes.ContentState(state: "listening", waiting: 2)
        let decoded = try JSONDecoder().decode(TwrVoiceAttributes.ContentState.self, from: JSONEncoder().encode(state))
        XCTAssertEqual(decoded, state)
    }
}
