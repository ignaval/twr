import ActivityKit
import AVFoundation
import Capacitor
import CoreHaptics
import MediaPlayer
import Speech
import UIKit

/// Voice mode on iPhone and iPad (docs/mobile.md, Voice): Speech framework recognition from
/// the microphone, and the utterances the gateway's speaker sends: text AVSpeechSynthesizer
/// says with one of the phone's voices (`speak`), or audio a neural voice on the hub's computer
/// made, played as it arrives (`playAudio`).
///
/// - Recognition is on the device when the recognizer supports it
///   (`requiresOnDeviceRecognition`); otherwise the audio goes to Apple's servers, and
///   `status` says so (`local: false`).
/// - Each utterance has an id (`utterance`) on its `speechStart`, `partial`, `final` and
///   recognition `error`, and every `final` that names one follows its `speechStart`
///   (`status` says so: `utterances: true`). A `final` with no id is text recognized with no
///   start to tie it to (JS never takes it as a spoken confirmation); a pass that heard nothing
///   gives none. `setDeaf` drops every recognition under way, so no `final` comes for an
///   utterance begun before it, and listens again (a new pass) once called with false.
/// - Push mode records until `stop`; hands-free keeps listening, ends an utterance after
///   2 s of silence (shared/voice.ts `PAUSE_MS`), and starts a new recognition task for the next (a task lasts
///   about a minute at most, so a long silence restarts it too).
/// - While it listens the audio session is `.playAndRecord` in `.voiceChat` mode with voice
///   processing on the input: the system's echo cancellation keeps the phone's own voice out
///   of what is heard. Reading aloud alone is `.playback` (`.spokenAudio`): Bluetooth stays on
///   A2DP and nothing records.
/// - Foreground only by default: leaving the app ends recognition and the voice (an `error`
///   event with `background: true`). With "Keep voice on in the background" (`setBackground`,
///   off by default) and a session the JS side reported on (`setSession`), it goes on: a
///   hands-free session begun on screen keeps listening, and the voice keeps reading
///   (`UIBackgroundModes` `audio`), holding the app at most `TwrBackgroundPolicy.holdLimit`
///   between sentences. See `TwrBackgroundPolicy`.
/// - While a session is on, the headset's and the lock screen's play/pause reach JS as
///   `remote` events (`MPRemoteCommandCenter`), and Now Playing says "twr" and the state only.
/// - One utterance at a time, spoken or played: a new one replaces the one still going, with
///   no ack for it.
/// - The session is given back (`.notifyOthersOnDeactivation`) once nothing listens or speaks,
///   so other apps' audio resumes. A call or Siri ends voice altogether (an `error` event with
///   `interrupted: true`), and nothing comes back by itself after it. An audio route change
///   restarts the engine in hands-free on screen and ends a push recording with what it heard;
///   off screen it ends voice (the microphone never opens again there).
/// - Stop from a media control (the lock screen, a watch, a headset) ends voice here at once,
///   whatever the page does next: it may be suspended with the screen locked.
/// - Whatever ends the page that owns a session (a reload, WebKit's process ending) ends voice
///   here too (`pageReset`): nothing listens or plays for a page that isn't there.
/// Every event is one `voice` listener call with a `type`; all state lives on the main queue.
@objc(TwrVoicePlugin)
final class TwrVoicePlugin: CAPPlugin, CAPBridgedPlugin, AVSpeechSynthesizerDelegate {
    let identifier = "TwrVoicePlugin"
    let jsName = "TwrVoice"
    let pluginMethods: [CAPPluginMethod] = [
        "status", "start", "stop", "cancel", "setDeaf", "voices", "speak", "playAudio", "stopSpeaking",
        "capabilities", "setBackground", "setSession", "haptic",
        "liveActivityStart", "liveActivityUpdate", "liveActivityEnd",
    ].map {
        CAPPluginMethod(name: $0, returnType: CAPPluginReturnPromise)
    }

    /// Silence that ends a hands-free utterance (shared/voice.ts `PAUSE_MS`): long enough for a
    /// pause to think mid-sentence.
    private static let endSilence: TimeInterval = 2.0
    /// A sound loud enough to count as speech that brings no words this soon (a cough, a door)
    /// ends its utterance empty: the phone's own voice, paused for it, goes on.
    private static let noWords: TimeInterval = 2.5
    /// A recognition task is restarted before Apple's limit of about a minute.
    private static let taskLimit: TimeInterval = 50
    /// How long a final result may take after the audio ended.
    private static let finalWait: TimeInterval = 2
    /// The largest audio chunk `playAudio` takes, decoded: 2 MB is about 44 s at 24 kHz.
    private static let maxChunk = 2 * 1024 * 1024
    /// Audio queued but not played yet, at most: a gateway that sends faster than it plays
    /// can't fill the phone's memory.
    private static let maxQueued: TimeInterval = 180

    /// One recognition task: what it heard, its utterance (once its `speechStart` was sent),
    /// and whether its `final` was sent.
    private final class Pass {
        let generation: Int
        init(generation: Int) { self.generation = generation }
        let request = SFSpeechAudioBufferRecognitionRequest()
        var task: SFSpeechRecognitionTask?
        var text = ""
        var utterance: Int?
        var delivered = false
        var ending = false
        let started = Date()
    }

    private let audio = AVAudioEngine()
    private var recognizer: SFSpeechRecognizer?
    private var pass: Pass?
    /// Passes whose audio ended, waiting for their final result: kept here until it is sent
    /// (their tasks' callbacks hold them weakly).
    private var endingPasses: [Pass] = []
    /// Cancelling invalidates every unfinished pass, including earlier hands-free utterances.
    private var recognitionGeneration = 0
    /// The last utterance id given (`speechStart`): ids only grow.
    private var lastUtterance = 0
    /// Hands-free hears nothing until `setDeaf(false)`: no pass runs (twr's own voice plays).
    private var deaf = false
    /// Read by the audio thread: the request buffers go to.
    private let bufferLock = NSLock()
    private var bufferTarget: SFSpeechAudioBufferRecognitionRequest?
    private var listening = false {
        didSet {
            // The Live Activity shows a hands-free session: it ends with it, however it ends.
            if oldValue && !listening && mode == "hands-free" { endLiveActivity() }
        }
    }
    private var mode = "push"
    private var hints: [String] = []
    private var silenceTimer: Timer?
    private var limitTimer: Timer?
    private var lastLevel: TimeInterval = 0
    private var quickFailures = 0

    private let synthesizer = AVSpeechSynthesizer()
    private var utterances: [ObjectIdentifier: Int] = [:]
    private var observers: [NSObjectProtocol] = []
    /// This plugin activated the shared audio session and has not given it back yet.
    private var sessionActive = false
    /// Recent engine restarts after configuration changes, to stop a restart loop.
    private var engineRestarts: [Date] = []

    /// One utterance of audio (`playAudio`): its chunks are buffers scheduled back to back on
    /// `player`, and it is `spoken` once the last one has played.
    private final class Clip {
        let id: Int
        let format: AVAudioFormat
        init(id: Int, format: AVAudioFormat) {
            self.id = id
            self.format = format
        }
        var nextSeq = 0
        /// Buffers scheduled and not played back yet, and their frames.
        var scheduled = 0
        var queuedFrames = 0
        var lastQueued = false
    }

    /// The audio the gateway sends plays on an engine of its own: the recognition engine
    /// starts and stops with listening.
    private let playback = AVAudioEngine()
    private let player = AVAudioPlayerNode()
    /// The format `player` is connected with (Float32 mono at the utterance's sample rate).
    private var playbackFormat: AVAudioFormat?
    private var clip: Clip?

    /// Settings › Voice › Keep voice on in the background, kept on the phone (off by default).
    static let backgroundKey = "twr.voice.background"
    private var backgroundEnabled: Bool { UserDefaults.standard.bool(forKey: Self.backgroundKey) }
    /// A hands-free session or reading aloud is on, as the JS session last said (`setSession`).
    private var voiceOn = false
    private var voiceState = "idle"
    /// twr is in the background and voice went on there.
    private var keptInBackground = false
    /// The remote commands registered while voice is on, to remove when it ends.
    private var commandTargets: [(MPRemoteCommand, Any)] = []
    /// The silent engine holding twr in the background between sentences ends voice there
    /// once it has held `TwrBackgroundPolicy.holdLimit` with nothing to say.
    private var holdTimer: Timer?
    /// The Live Activity this run started: its state, and the timer that keeps it from going
    /// stale while the session lasts (it goes stale on its own if twr is killed or suspended).
    private var activityState: TwrVoiceAttributes.ContentState?
    private var activityTimer: Timer?
    private static let activityStale: TimeInterval = 5 * 60
    private static let activityRefresh: TimeInterval = 2 * 60
    /// ActivityKit's calls, one after another (a start must not race the end before it).
    private static var activityTail: Task<Void, Never>?

    override func load() {
        synthesizer.delegate = self
        playback.attach(player)
        recognizer = SFSpeechRecognizer(locale: Locale.current) ?? SFSpeechRecognizer(locale: Locale(identifier: "en-US"))
        let center = NotificationCenter.default
        observers = [
            center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
                self?.enteredBackground()
            },
            center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
                self?.enteredForeground()
            },
            center.addObserver(forName: UIApplication.willTerminateNotification, object: nil, queue: .main) { _ in
                Self.endActivities()
            },
            center.addObserver(forName: AVAudioSession.interruptionNotification, object: AVAudioSession.sharedInstance(), queue: .main) { [weak self] note in
                self?.interrupted(note)
            },
            center.addObserver(forName: .AVAudioEngineConfigurationChange, object: audio, queue: .main) { [weak self] _ in
                self?.engineConfigurationChanged()
            },
            center.addObserver(forName: .AVAudioEngineConfigurationChange, object: playback, queue: .main) { [weak self] _ in
                self?.playbackConfigurationChanged()
            },
        ]
        // A Live Activity an earlier run of the app left (it was killed) has no session behind it.
        Self.endActivities()
    }

    deinit {
        observers.forEach { NotificationCenter.default.removeObserver($0) }
        // MPRemoteCommandCenter and Now Playing belong to the main queue.
        let targets = commandTargets
        DispatchQueue.main.async {
            for (command, target) in targets {
                command.removeTarget(target)
                command.isEnabled = false
            }
            if !targets.isEmpty { MPNowPlayingInfoCenter.default().nowPlayingInfo = nil }
            TwrVoicePlugin.endActivities()
        }
    }

    private func emit(_ data: [String: Any]) {
        notifyListeners("voice", data: data)
    }

    // MARK: Status and permissions

    private func problem() -> String? {
        switch SFSpeechRecognizer.authorizationStatus() {
        case .denied: return "Speech recognition is off for twr. Allow it in Settings › Privacy & Security › Speech Recognition."
        case .restricted: return "Speech recognition is restricted on this device."
        default: break
        }
        if AVAudioApplication.shared.recordPermission == .denied {
            return "The microphone is off for twr. Allow it in Settings › Privacy & Security › Microphone."
        }
        guard let recognizer else { return "Speech recognition does not support this device's language." }
        if !recognizer.isAvailable { return "Speech recognition is not available right now." }
        return nil
    }

    @objc func status(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            let local = self.recognizer?.supportsOnDeviceRecognition ?? false
            var result: [String: Any] = [
                "available": self.problem() == nil,
                "local": local,
                "engine": local ? "iOS Speech (on this device)" : "iOS Speech (Apple's servers)",
                // Each final names the utterance its speechStart began, and setDeaf drops
                // recognition under way (spoken approvals take a confirmation only so).
                "utterances": true,
            ]
            if let problem = self.problem() { result["problem"] = problem }
            call.resolve(result)
        }
    }

    /// Asks for speech recognition and the microphone the first time, with clear errors.
    private func authorize(_ done: @escaping (String?) -> Void) {
        SFSpeechRecognizer.requestAuthorization { status in
            guard status == .authorized else {
                DispatchQueue.main.async {
                    done(status == .restricted
                        ? "Speech recognition is restricted on this device."
                        : "Voice mode needs speech recognition. Allow it in Settings › Privacy & Security › Speech Recognition.")
                }
                return
            }
            AVAudioApplication.requestRecordPermission { granted in
                DispatchQueue.main.async {
                    done(granted ? nil : "Voice mode needs the microphone. Allow it in Settings › Privacy & Security › Microphone.")
                }
            }
        }
    }

    /// The audio session for what voice does now: `.playAndRecord` while the microphone is
    /// used (`recording`), `.playback` for the voice alone, so Bluetooth headsets and AirPods
    /// stay on A2DP and nothing else's audio is held in a call route. An utterance playing in
    /// `.playAndRecord` finishes there: a category change would cut it.
    private func configureSession(recording: Bool) throws {
        let session = AVAudioSession.sharedInstance()
        let record = TwrBackgroundPolicy.recordCategory(
            recording: recording,
            playing: synthesizer.isSpeaking || clip != nil,
            currentlyRecord: session.category == .playAndRecord)
        if record {
            // Bluetooth headsets and AirPods: HFP for the microphone, A2DP for output when no
            // input is used; the speaker when nothing is plugged in.
            let options: AVAudioSession.CategoryOptions = [.defaultToSpeaker, .allowBluetoothHFP, .allowBluetoothA2DP]
            if session.category != .playAndRecord || session.mode != .voiceChat || !session.categoryOptions.contains(.defaultToSpeaker)
                || !session.categoryOptions.contains(.allowBluetoothA2DP) {
                try session.setCategory(.playAndRecord, mode: .voiceChat, options: options)
            }
            // Haptic ticks (`haptic`) still play while the microphone records.
            if !session.allowHapticsAndSystemSoundsDuringRecording {
                try? session.setAllowHapticsAndSystemSoundsDuringRecording(true)
            }
        } else if session.category != .playback || session.mode != .spokenAudio {
            // The change stops the playback engine; stop it first so nothing half-plays.
            if playback.isRunning && clip == nil { playback.stop() }
            try session.setCategory(.playback, mode: .spokenAudio, options: [])
        }
        try session.setActive(true)
        sessionActive = true
    }

    /// Gives the audio session back once nothing listens or speaks, so the music or podcast
    /// voice mode interrupted resumes (`.notifyOthersOnDeactivation`).
    /// Nothing listens, records or speaks.
    private var idle: Bool {
        !listening && pass == nil && !audio.isRunning && !synthesizer.isSpeaking && utterances.isEmpty && clip == nil
    }

    private func releaseSessionIfIdle() {
        guard sessionActive, idle else { return }
        if keptInBackground && voiceOn {
            holdInBackground()
            return
        }
        cancelHold()
        // A running engine would keep the session busy.
        if playback.isRunning { playback.stop() }
        sessionActive = false
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    /// In the background the app runs only while its audio does: an engine that runs (silent)
    /// keeps it here for the reply's next sentence, which comes over the network. Only for so
    /// long: then voice in the background ends.
    private func holdInBackground() {
        guard holdTimer == nil else { return }
        do { try holdPlayback() } catch {
            endVoice("The phone's audio stopped in the background: \(error.localizedDescription)")
            return
        }
        holdTimer = Timer.scheduledTimer(withTimeInterval: TwrBackgroundPolicy.holdLimit, repeats: false) { [weak self] _ in
            guard let self else { return }
            self.holdTimer = nil
            if self.keptInBackground && self.idle { self.endVoice(nil) }
        }
    }

    private func cancelHold() {
        holdTimer?.invalidate()
        holdTimer = nil
    }

    /// The synthesizer reports `isSpeaking` a moment after it was stopped, and a reply's next
    /// sentence arrives over the network: check again after `delay`.
    private func scheduleRelease(after delay: TimeInterval = 0.5) {
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in self?.releaseSessionIfIdle() }
    }

    // MARK: Interruptions and route changes

    /// A call, Siri or another app's audio took the session: the engine has stopped, so voice
    /// ends altogether (listening, the voice, the engine holding twr in the background, the
    /// headset's buttons, the Live Activity), and the page hears it as an `error`
    /// (`interrupted: true`). Nothing comes back when the interruption ends: starting voice
    /// again is the user's, on screen.
    private func interrupted(_ note: Notification) {
        guard let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
              let type = AVAudioSession.InterruptionType(rawValue: raw),
              type == .began else { return }
        // The system deactivated the session.
        sessionActive = false
        guard voiceOn || keptInBackground || !idle || playback.isRunning else { return }
        endVoice("Voice mode stopped for a call or another app's audio", interrupted: true)
    }

    /// The input or output route changed (headphones, Bluetooth, a dock) and the engine stopped
    /// itself. What the current pass heard is delivered; hands-free starts the engine again with
    /// the new input format, push mode ends its recording there. Off screen (a headset
    /// disconnected with the phone locked) the microphone never opens again: voice ends there
    /// (`error`, then `background` with `kept: false`), the gateway's speaker with it.
    private func engineConfigurationChanged() {
        guard listening, !audio.isRunning else { return }
        guard TwrBackgroundPolicy.mayRestartMicrophone(inBackground: UIApplication.shared.applicationState == .background,
                                                       kept: keptInBackground) else {
            endVoice("The microphone stopped after the audio route changed")
            return
        }
        let now = Date()
        engineRestarts = engineRestarts.filter { now.timeIntervalSince($0) < 10 } + [now]
        guard mode == "hands-free", engineRestarts.count <= 3 else {
            let handsFree = mode == "hands-free"
            listening = false
            if let pass { endPass(pass) } else { teardown() }
            stopAudio()
            if handsFree {
                emit(["type": "error", "message": "The microphone stopped after the audio route changed"])
            }
            scheduleRelease()
            return
        }
        bufferLock.lock()
        bufferTarget = nil
        bufferLock.unlock()
        audio.inputNode.removeTap(onBus: 0)
        if let pass { endPass(pass) } else { beginPass() }
        do {
            try configureSession(recording: true)
            try startAudio()
        } catch {
            teardown()
            emit(["type": "error", "message": "The microphone could not start again: \(error.localizedDescription)"])
        }
    }

    // MARK: Recognition

    @objc func start(_ call: CAPPluginCall) {
        let mode = call.getString("mode") == "hands-free" ? "hands-free" : "push"
        let hints = (call.getArray("hint", String.self) ?? []).prefix(64).filter { $0.count <= 64 }
        DispatchQueue.main.async {
            guard UIApplication.shared.applicationState == .active else {
                call.reject("Voice mode works while twr is open")
                return
            }
            let generation = self.recognitionGeneration
            self.authorize { problem in
                // The prompts take time: twr may have left the screen, or voice been stopped,
                // meanwhile. The microphone opens only on screen, for the page that asked.
                guard UIApplication.shared.applicationState == .active else {
                    call.reject("Voice mode works while twr is open")
                    return
                }
                guard generation == self.recognitionGeneration else {
                    call.reject("Voice mode was stopped")
                    return
                }
                if let problem { call.reject(problem); return }
                if let problem = self.problem() { call.reject(problem); return }
                do {
                    self.teardown(release: false)
                    self.cancelHold()
                    self.engineRestarts = []
                    self.deaf = false
                    self.mode = mode
                    self.hints = Array(hints)
                    self.quickFailures = 0
                    try self.configureSession(recording: true)
                    try self.startAudio()
                    self.listening = true
                    self.beginPass()
                    if mode == "push", let pass = self.pass { self.speechStarted(pass) }
                    call.resolve()
                } catch {
                    self.teardown()
                    call.reject("The microphone could not start: \(error.localizedDescription)")
                }
            }
        }
    }

    private func startAudio() throws {
        let input = audio.inputNode
        // The system's echo cancellation: the phone's own voice is taken out of the input.
        try? input.setVoiceProcessingEnabled(true)
        let format = input.outputFormat(forBus: 0)
        input.removeTap(onBus: 0)
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self] buffer, _ in
            guard let self else { return }
            self.bufferLock.lock()
            let target = self.bufferTarget
            self.bufferLock.unlock()
            target?.append(buffer)
            let level = Self.rms(buffer)
            DispatchQueue.main.async { self.heard(level: level) }
        }
        audio.prepare()
        try audio.start()
    }

    private static func rms(_ buffer: AVAudioPCMBuffer) -> Float {
        guard let data = buffer.floatChannelData?[0], buffer.frameLength > 0 else { return 0 }
        var sum: Float = 0
        for i in 0..<Int(buffer.frameLength) { sum += data[i] * data[i] }
        return (sum / Float(buffer.frameLength)).squareRoot()
    }

    /// The input level: `level` events a few times a second, and `speechStart` the first time
    /// it is loud enough in an utterance (louder while the phone's own voice plays).
    private func heard(level: Float) {
        guard listening else { return }
        let now = Date().timeIntervalSince1970
        if now - lastLevel > 0.1 {
            lastLevel = now
            emit(["type": "level", "level": Double(min(1, level * 4))])
        }
        let threshold: Float = synthesizer.isSpeaking || clip != nil ? 0.08 : 0.025
        // By loudness alone, a new utterance begins only once the last one's final is out (the
        // end of the last one, still loud); words heard begin one at once (`recognized`).
        if let pass, !pass.ending, pass.utterance == nil, endingPasses.isEmpty, level > threshold {
            speechStarted(pass)
        }
    }

    /// `pass` heard speech: its utterance begins (`speechStart` with its id), once.
    private func speechStarted(_ pass: Pass) {
        guard pass.utterance == nil, pass.generation == recognitionGeneration, !pass.delivered else { return }
        lastUtterance += 1
        pass.utterance = lastUtterance
        emit(["type": "speechStart", "utterance": lastUtterance])
        // Words re-arm this with the shorter end-of-speech silence (`recognized`).
        if mode == "hands-free", pass === self.pass, pass.text.isEmpty {
            silenceTimer?.invalidate()
            silenceTimer = Timer.scheduledTimer(withTimeInterval: Self.noWords, repeats: false) { [weak self, weak pass] _ in
                guard let self, let pass, pass === self.pass, pass.text.isEmpty else { return }
                self.endPass(pass)
            }
        }
    }

    private func beginPass() {
        guard let recognizer, listening, !deaf else { return }
        let pass = Pass(generation: recognitionGeneration)
        pass.request.shouldReportPartialResults = true
        pass.request.requiresOnDeviceRecognition = recognizer.supportsOnDeviceRecognition
        pass.request.contextualStrings = hints
        pass.request.taskHint = .dictation
        pass.request.addsPunctuation = true
        self.pass = pass
        bufferLock.lock()
        bufferTarget = pass.request
        bufferLock.unlock()
        pass.task = recognizer.recognitionTask(with: pass.request) { [weak self, weak pass] result, error in
            DispatchQueue.main.async {
                guard let self, let pass else { return }
                self.recognized(pass, result: result, error: error)
            }
        }
        limitTimer?.invalidate()
        limitTimer = Timer.scheduledTimer(withTimeInterval: Self.taskLimit, repeats: false) { [weak self, weak pass] _ in
            guard let self, let pass, pass === self.pass else { return }
            self.endPass(pass)
        }
    }

    private func recognized(_ pass: Pass, result: SFSpeechRecognitionResult?, error: Error?) {
        guard pass.generation == recognitionGeneration, !pass.delivered else { return }
        if let result {
            let text = result.bestTranscription.formattedString
            if !pass.ending && text != pass.text {
                pass.text = text
                if !text.isEmpty {
                    quickFailures = 0
                    speechStarted(pass)
                    if let utterance = pass.utterance {
                        emit(["type": "partial", "text": text, "utterance": utterance])
                    }
                }
                if mode == "hands-free" && !text.isEmpty {
                    silenceTimer?.invalidate()
                    silenceTimer = Timer.scheduledTimer(withTimeInterval: Self.endSilence, repeats: false) { [weak self, weak pass] _ in
                        guard let self, let pass, pass === self.pass else { return }
                        self.endPass(pass)
                    }
                }
            }
            if result.isFinal {
                if pass.ending || text.count >= pass.text.count { pass.text = text }
                deliver(pass)
                return
            }
        }
        if let error {
            if pass.delivered { return }
            // A task that heard nothing ends with an error ("no speech detected", code 1110):
            // what it heard is the utterance, and hands-free listening goes on. Any other
            // error of a push recording that heard nothing is the user's to see.
            let code = (error as NSError).code
            if mode == "hands-free" && pass.text.isEmpty && Date().timeIntervalSince(pass.started) < 1 {
                // Tasks failing as they start would restart forever: three in a row end it.
                quickFailures += 1
                if quickFailures >= 3 {
                    let utterance = pass.utterance
                    teardown()
                    emit(recognitionError(error, utterance: utterance))
                    return
                }
            }
            let report = pass.text.isEmpty && mode == "push" && pass === self.pass && code != 1110 && code != 216
            let utterance = pass.utterance
            deliver(pass)
            if report { emit(recognitionError(error, utterance: utterance)) }
        }
    }

    private func recognitionError(_ error: Error, utterance: Int?) -> [String: Any] {
        var event: [String: Any] = ["type": "error", "message": "Speech recognition stopped: \(error.localizedDescription)"]
        if let utterance { event["utterance"] = utterance }
        return event
    }

    /// Ends `pass`'s audio; its final result follows (or what it heard, after a moment).
    private func endPass(_ pass: Pass) {
        guard pass.generation == recognitionGeneration, !pass.ending else { return }
        pass.ending = true
        silenceTimer?.invalidate()
        pass.request.endAudio()
        if !endingPasses.contains(where: { $0 === pass }) { endingPasses.append(pass) }
        if self.pass === pass {
            bufferLock.lock()
            bufferTarget = nil
            bufferLock.unlock()
            // Hands-free: the next utterance has a task of its own, listening already.
            if mode == "hands-free" && listening { beginPass() }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.finalWait) { [weak self, weak pass] in
            guard let self, let pass else { return }
            self.deliver(pass)
        }
    }

    /// Sends `pass`'s `final` once: named by its utterance, after its `speechStart`; unnamed
    /// for words recognized with no start; none for a pass that heard nothing
    /// (`TwrUtterancePolicy`).
    private func deliver(_ pass: Pass) {
        guard pass.generation == recognitionGeneration, !pass.delivered else { return }
        pass.delivered = true
        pass.task?.cancel()
        endingPasses.removeAll { $0 === pass }
        let text = pass.text.trimmingCharacters(in: .whitespacesAndNewlines)
        switch TwrUtterancePolicy.final(utterance: pass.utterance, text: text) {
        case .named(let utterance): emit(["type": "final", "text": text, "utterance": utterance])
        case .unnamed: emit(["type": "final", "text": text])
        case .nothing: break
        }
        if pass === self.pass {
            if mode == "hands-free" && listening {
                beginPass()
            } else {
                self.pass = nil
                if !listening || mode == "push" {
                    stopAudio()
                    releaseSessionIfIdle()
                }
            }
        }
    }

    @objc func stop(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            guard let pass = self.pass else {
                // Nothing to recognize: the composer still hears the end of the utterance (a
                // final of no utterance, with nothing in it).
                let wasListening = self.listening
                self.teardown()
                if wasListening { self.emit(["type": "final", "text": ""]) }
                call.resolve()
                return
            }
            self.listening = false
            self.endPass(pass)
            call.resolve()
        }
    }

    @objc func cancel(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            self.teardown()
            call.resolve()
        }
    }

    /// Hands-free stops hearing while twr's own voice plays (shared/voice.ts
    /// `NativeVoice.setDeaf`): every recognition under way is dropped, the current pass and
    /// those waiting for their final alike, so no `final` comes for an utterance begun before.
    /// The engine stays on (levels go on); a new pass starts once it is called with false.
    @objc func setDeaf(_ call: CAPPluginCall) {
        let on = call.getBool("deaf") ?? false
        DispatchQueue.main.async {
            self.deafen(on)
            call.resolve()
        }
    }

    private func deafen(_ on: Bool) {
        guard on != deaf else { return }
        deaf = on
        // A push recording is the user's, held: it is never cut (JS goes deaf in hands-free).
        guard listening, mode == "hands-free" else { return }
        if on {
            silenceTimer?.invalidate()
            limitTimer?.invalidate()
            for dropped in endingPasses + [pass].compactMap({ $0 }) {
                dropped.delivered = true
                dropped.task?.cancel()
            }
            endingPasses = []
            pass = nil
            bufferLock.lock()
            bufferTarget = nil
            bufferLock.unlock()
        } else if pass == nil {
            beginPass()
        }
    }

    private func stopAudio() {
        bufferLock.lock()
        bufferTarget = nil
        bufferLock.unlock()
        if audio.isRunning { audio.stop() }
        audio.inputNode.removeTap(onBus: 0)
    }

    /// Stops listening and drops what was not recognized yet; with `release`, gives the audio
    /// session back unless the phone's voice is still speaking.
    private func teardown(release: Bool = true) {
        recognitionGeneration += 1
        listening = false
        silenceTimer?.invalidate()
        limitTimer?.invalidate()
        for dropped in endingPasses + [pass].compactMap({ $0 }) {
            dropped.delivered = true
            dropped.task?.cancel()
        }
        endingPasses = []
        pass = nil
        deaf = false
        stopAudio()
        if release { releaseSessionIfIdle() }
    }

    private func enteredBackground() {
        guard TwrBackgroundPolicy.keepVoice(enabled: backgroundEnabled, voiceOn: voiceOn) else {
            endVoice("Voice mode stops while twr is in the background")
            return
        }
        keptInBackground = true
        // The microphone stays on only for a hands-free session begun on screen; a push
        // recording ends here with what it heard, as if released, its input off at once.
        if !TwrBackgroundPolicy.keepMicrophone(enabled: backgroundEnabled, voiceOn: voiceOn, mode: mode, listening: listening) {
            if mode == "push", listening, let pass {
                listening = false
                endPass(pass)
                stopAudio()
            } else {
                teardown(release: false)
            }
        }
        do {
            try configureSession(recording: listening)
            releaseSessionIfIdle()
        } catch {
            endVoice("The phone's audio could not stay on in the background: \(error.localizedDescription)")
            return
        }
        emit(["type": "background", "background": true, "kept": true])
    }

    private func enteredForeground() {
        cancelHold()
        keptInBackground = false
        emit(["type": "background", "background": false, "kept": false])
        // The engine that held the app in the background goes once nothing plays.
        scheduleRelease()
    }

    /// Ends everything voice does here, at once: listening, the voice, the engine holding twr
    /// in the background, the headset's buttons, Now Playing and the Live Activity; the audio
    /// session goes back and the app may be suspended. JS hears it when it had a session:
    /// `error` with `message` (first, with `background` off screen), then `background` with
    /// `kept: false` off screen, so the page's session and its speaker end too.
    private func endVoice(_ message: String?, interrupted: Bool = false, notify: Bool = true) {
        let wasOn = voiceOn || !idle
        let wasKept = keptInBackground
        let away = UIApplication.shared.applicationState == .background
        keptInBackground = false
        voiceOn = false
        cancelHold()
        teardown(release: false)
        stopVoice()
        if playback.isRunning { playback.stop() }
        unregisterRemoteCommands()
        endLiveActivity()
        if sessionActive {
            sessionActive = false
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
        guard notify else { return }
        if let message, wasOn || wasKept {
            var event: [String: Any] = ["type": "error", "message": message]
            if away || wasKept { event["background"] = true }
            if interrupted { event["interrupted"] = true }
            emit(event)
        }
        if away || wasKept { emit(["type": "background", "background": true, "kept": false]) }
    }

    /// The page that owned the session is gone (a reload, or WebKit's process ended):
    /// TwrViewController calls this before the next page starts. Nothing is told: the next
    /// page starts with no session.
    func pageReset() {
        endVoice(nil, notify: false)
    }

    /// Keeps the playback engine running with nothing scheduled: what keeps an app with
    /// `UIBackgroundModes` `audio` running between two sentences.
    private func holdPlayback() throws {
        if playbackFormat == nil,
           let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 24000, channels: 1, interleaved: false) {
            playback.connect(player, to: playback.mainMixerNode, format: format)
            playbackFormat = format
        }
        if !playback.isRunning {
            playback.prepare()
            try playback.start()
        }
    }

    // MARK: Background, headset controls, haptics, Live Activity

    @objc func capabilities(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            let modes = Bundle.main.object(forInfoDictionaryKey: "UIBackgroundModes") as? [String] ?? []
            call.resolve([
                "background": modes.contains("audio"),
                "backgroundEnabled": self.backgroundEnabled,
                "backgroundActive": self.keptInBackground,
                "headsetControls": true,
                // iOS gives apps no long press of a headset's button.
                "headsetLongPress": false,
                "haptics": CHHapticEngine.capabilitiesForHardware().supportsHaptics,
                "liveActivity": ActivityAuthorizationInfo().areActivitiesEnabled,
            ])
        }
    }

    /// Settings › Voice › Keep voice on in the background. It applies from the next time twr
    /// leaves the screen: on screen, voice goes on without it (`enteredBackground` reads the
    /// setting as twr leaves). Voice kept on off screen ends at once.
    @objc func setBackground(_ call: CAPPluginCall) {
        let enabled = call.getBool("enabled") ?? false
        DispatchQueue.main.async {
            UserDefaults.standard.set(enabled, forKey: Self.backgroundKey)
            if !enabled && self.keptInBackground {
                self.endVoice("Voice stopped: Keep voice on in the background was turned off")
            }
            call.resolve(["enabled": enabled])
        }
    }

    /// What the JS session does: `active` while hands-free listens or a reply is being read
    /// (what may go on in the background, and what the headset's buttons control), `state`
    /// (`TwrVoiceStatus.states`) and `waiting`, the requests waiting on the user (unused here:
    /// Now Playing says the state only). With twr in the background a session is taken only
    /// if voice went on there: one that ended there doesn't come back from a late call.
    @objc func setSession(_ call: CAPPluginCall) {
        let active = call.getBool("active") ?? false
        let state = TwrVoiceStatus.state(call.getString("state"))
        DispatchQueue.main.async {
            self.voiceState = state
            let on = TwrBackgroundPolicy.sessionOn(
                active: active,
                inBackground: UIApplication.shared.applicationState == .background,
                kept: self.keptInBackground)
            if on {
                self.voiceOn = true
                self.registerRemoteCommands()
                self.updateNowPlaying()
            } else if self.keptInBackground {
                // Voice ended while twr was away: nothing goes on listening or holding audio.
                self.endVoice(nil)
            } else {
                self.voiceOn = false
                self.unregisterRemoteCommands()
            }
            call.resolve()
        }
    }

    /// The headset's button, the lock screen's and Control Center's play/pause: each is a
    /// `remote` event, and JS decides (Quiet while speaking, else hands-free on or off).
    /// Registered only while voice is on, so twr never takes the media keys otherwise.
    private func registerRemoteCommands() {
        guard commandTargets.isEmpty else { return }
        let center = MPRemoteCommandCenter.shared()
        let commands: [(MPRemoteCommand, String)] = [
            (center.togglePlayPauseCommand, "togglePlayPause"),
            (center.playCommand, "play"),
            (center.pauseCommand, "pause"),
            (center.stopCommand, "stop"),
        ]
        for (command, name) in commands {
            command.isEnabled = true
            let target = command.addTarget { [weak self] _ in
                guard let self else { return .commandFailed }
                // MediaPlayer calls this on the main queue; the session's state lives there.
                if Thread.isMainThread { return self.remoteCommand(name) }
                return DispatchQueue.main.sync { self.remoteCommand(name) }
            }
            commandTargets.append((command, target))
        }
    }

    /// A press while a session is on goes to JS; one that comes after it ended is refused.
    /// Stop ends voice here too (listening, the voice, the hold, the Live Activity), so it works
    /// with the page suspended; JS stops the gateway's speaker on the event.
    private func remoteCommand(_ name: String) -> MPRemoteCommandHandlerStatus {
        guard voiceOn, !commandTargets.isEmpty else { return .commandFailed }
        emit(["type": "remote", "command": name, "source": "media"])
        if name == "stop" {
            // After this handler returns: ending voice removes the command's own target.
            DispatchQueue.main.async { [weak self] in self?.endVoice(nil) }
        }
        return .success
    }

    private func unregisterRemoteCommands() {
        guard !commandTargets.isEmpty else { return }
        for (command, target) in commandTargets {
            command.removeTarget(target)
            command.isEnabled = false
        }
        commandTargets = []
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
    }

    /// Now Playing (lock screen, Control Center, a watch): "twr" and the state, nothing else.
    private func updateNowPlaying() {
        MPNowPlayingInfoCenter.default().nowPlayingInfo = [
            MPMediaItemPropertyTitle: "twr",
            MPMediaItemPropertyArtist: TwrVoiceStatus.label(voiceState),
            MPNowPlayingInfoPropertyIsLiveStream: true,
            MPNowPlayingInfoPropertyPlaybackRate: voiceState == "idle" ? 0.0 : 1.0,
        ]
    }

    @objc func haptic(_ call: CAPPluginCall) {
        let kind = call.getString("kind") ?? ""
        guard TwrVoiceStatus.haptics.contains(kind) else {
            call.reject("A haptic is one of \(TwrVoiceStatus.haptics.joined(separator: ", "))")
            return
        }
        DispatchQueue.main.async {
            switch kind {
            case "tick": UIImpactFeedbackGenerator(style: .light).impactOccurred()
            case "listening": UIImpactFeedbackGenerator(style: .medium).impactOccurred()
            case "confirm": UINotificationFeedbackGenerator().notificationOccurred(.success)
            default: UINotificationFeedbackGenerator().notificationOccurred(.warning)
            }
            call.resolve()
        }
    }

    /// The Live Activity of a hands-free session (TwrWidgets): started on screen, as iOS
    /// requires, while hands-free listens, with a count and a state only. It ends with
    /// hands-free however that ends (`listening`), and with voice (`endVoice`). `started:
    /// false` when Live Activities are off or no hands-free session listens.
    @objc func liveActivityStart(_ call: CAPPluginCall) {
        let state = Self.activityState(call)
        DispatchQueue.main.async {
            guard ActivityAuthorizationInfo().areActivitiesEnabled else {
                call.resolve(["started": false])
                return
            }
            guard UIApplication.shared.applicationState == .active else {
                call.resolve(["started": false, "problem": "A Live Activity starts while twr is open"])
                return
            }
            guard self.handsFreeListening else {
                call.resolve(["started": false, "problem": "A Live Activity shows a hands-free session"])
                return
            }
            Self.activityOp {
                // One at a time: a new session's replaces what an earlier one left.
                for activity in Activity<TwrVoiceAttributes>.activities {
                    await activity.end(nil, dismissalPolicy: .immediate)
                }
                // Hands-free may have ended meanwhile.
                guard self.handsFreeListening else {
                    call.resolve(["started": false])
                    return
                }
                do {
                    _ = try Activity.request(attributes: TwrVoiceAttributes(), content: Self.activityContent(state), pushType: nil)
                    self.activityState = state
                    self.scheduleActivityRefresh()
                    call.resolve(["started": true])
                } catch {
                    call.resolve(["started": false, "problem": error.localizedDescription])
                }
            }
        }
    }

    @objc func liveActivityUpdate(_ call: CAPPluginCall) {
        let state = Self.activityState(call)
        DispatchQueue.main.async {
            guard self.activityState != nil else { call.resolve(); return }
            guard self.handsFreeListening else {
                self.endLiveActivity()
                call.resolve()
                return
            }
            self.activityState = state
            Self.updateActivities(state)
            Self.activityOp { call.resolve() }
        }
    }

    @objc func liveActivityEnd(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            self.endLiveActivity()
            Self.activityOp { call.resolve() }
        }
    }

    private var handsFreeListening: Bool { listening && mode == "hands-free" }

    private func endLiveActivity() {
        activityTimer?.invalidate()
        activityTimer = nil
        activityState = nil
        Self.endActivities()
    }

    /// While the session lasts the Live Activity is renewed before it goes stale; if twr is
    /// killed or suspended it shows as stale ("Voice off") rather than listening.
    private func scheduleActivityRefresh() {
        activityTimer?.invalidate()
        activityTimer = Timer.scheduledTimer(withTimeInterval: Self.activityRefresh, repeats: true) { [weak self] _ in
            guard let self else { return }
            guard let state = self.activityState, self.handsFreeListening else {
                self.endLiveActivity()
                return
            }
            Self.updateActivities(state)
        }
    }

    private static func activityState(_ call: CAPPluginCall) -> TwrVoiceAttributes.ContentState {
        TwrVoiceAttributes.ContentState(
            state: TwrVoiceStatus.state(call.getString("state")),
            waiting: TwrVoiceStatus.waiting(call.getInt("waiting")))
    }

    private static func activityContent(_ state: TwrVoiceAttributes.ContentState) -> ActivityContent<TwrVoiceAttributes.ContentState> {
        ActivityContent(state: state, staleDate: Date().addingTimeInterval(activityStale))
    }

    /// Runs ActivityKit's calls one after another on the main actor. Called on the main queue.
    private static func activityOp(_ op: @escaping () async -> Void) {
        let previous = activityTail
        activityTail = Task { @MainActor in
            await previous?.value
            await op()
        }
    }

    private static func updateActivities(_ state: TwrVoiceAttributes.ContentState) {
        activityOp {
            for activity in Activity<TwrVoiceAttributes>.activities {
                await activity.update(activityContent(state))
            }
        }
    }

    /// Ends every Live Activity of twr's (this run's, or one a killed run left). Main queue.
    static func endActivities() {
        activityOp {
            for activity in Activity<TwrVoiceAttributes>.activities {
                await activity.end(nil, dismissalPolicy: .immediate)
            }
        }
    }

    /// Whether the voice may start an utterance now: on screen, or kept on in the background
    /// (and, as the screen locks, with the setting on and voice on).
    private var mayPlay: Bool {
        switch UIApplication.shared.applicationState {
        case .active: return true
        case .background: return keptInBackground
        default: return backgroundEnabled && voiceOn
        }
    }

    // MARK: The phone's voice

    private static func quality(_ voice: AVSpeechSynthesisVoice) -> String {
        switch voice.quality {
        case .premium: return "premium"
        case .enhanced: return "enhanced"
        default: return "default"
        }
    }

    private static func rank(_ voice: AVSpeechSynthesisVoice) -> Int {
        switch voice.quality {
        case .premium: return 0
        case .enhanced: return 1
        default: return 2
        }
    }

    /// The phone's voices a reply may be read with, best first: premium, enhanced, then the
    /// default ones, each by name. Novelty voices and the user's Personal Voice are left out.
    private static func phoneVoices() -> [AVSpeechSynthesisVoice] {
        AVSpeechSynthesisVoice.speechVoices()
            .filter { !$0.voiceTraits.contains(.isNoveltyVoice) && !$0.voiceTraits.contains(.isPersonalVoice) }
            .sorted { a, b in
                if rank(a) != rank(b) { return rank(a) < rank(b) }
                let byName = a.name.localizedCaseInsensitiveCompare(b.name)
                return byName == .orderedSame ? a.language < b.language : byName == .orderedAscending
            }
    }

    @objc func voices(_ call: CAPPluginCall) {
        let voices = Self.phoneVoices().map { voice -> [String: Any] in
            ["id": voice.identifier, "name": voice.name, "language": voice.language, "quality": Self.quality(voice)]
        }
        call.resolve(["voices": voices])
    }

    /// A voice of `lang` ("en", "es", or a tag with its region like "es-MX"). A bare language
    /// takes the phone's own region when it speaks that language (an en-GB phone reads "en" in
    /// en-GB); without `lang`, or with one the phone has no voice for, the phone's language.
    private static func voice(forLanguage lang: String?) -> AVSpeechSynthesisVoice? {
        let current = AVSpeechSynthesisVoice.currentLanguageCode()
        let tag = (lang ?? "").trimmingCharacters(in: .whitespaces).replacingOccurrences(of: "_", with: "-")
        guard !tag.isEmpty else { return AVSpeechSynthesisVoice(language: current) }
        let base = String(tag.split(separator: "-").first ?? Substring(tag)).lowercased()
        if tag.contains("-"), let voice = AVSpeechSynthesisVoice(language: tag) { return voice }
        if current.lowercased().hasPrefix(base + "-"), let voice = AVSpeechSynthesisVoice(language: current) { return voice }
        if let region = Locale.current.region?.identifier, let voice = AVSpeechSynthesisVoice(language: "\(base)-\(region)") {
            return voice
        }
        if let voice = AVSpeechSynthesisVoice(language: base) { return voice }
        let any = phoneVoices().first {
            let language = $0.language.lowercased()
            return language == base || language.hasPrefix(base + "-")
        }
        return any ?? AVSpeechSynthesisVoice(language: current)
    }

    /// `voice` by its identifier (what `voices` lists), else by name, in `lang` when a name is
    /// used in several languages.
    private static func voice(named name: String, lang: String?) -> AVSpeechSynthesisVoice? {
        let all = AVSpeechSynthesisVoice.speechVoices()
        if let voice = all.first(where: { $0.identifier == name }) { return voice }
        let named = all.filter { $0.name == name }
        let base = (lang ?? "").split(whereSeparator: { $0 == "-" || $0 == "_" }).first.map { $0.lowercased() } ?? ""
        return named.first(where: { !base.isEmpty && $0.language.lowercased().hasPrefix(base) }) ?? named.first
    }

    /// Stops what the phone says or plays, at once and with no ack: it was replaced or dropped.
    private func stopVoice() {
        if synthesizer.isSpeaking || !utterances.isEmpty {
            utterances.removeAll()
            synthesizer.stopSpeaking(at: .immediate)
        }
        stopPlayback()
    }

    @objc func speak(_ call: CAPPluginCall) {
        guard let id = call.getInt("id"), let text = call.getString("text"), !text.isEmpty, text.count <= 4096 else {
            call.reject("An utterance needs an id and its text")
            return
        }
        let voiceName = call.getString("voice")
        let lang = call.getString("lang")
        let rate = call.getInt("rate") ?? 0
        DispatchQueue.main.async {
            guard self.mayPlay else {
                call.reject("Voice mode works while twr is open")
                return
            }
            self.cancelHold()
            do { try self.configureSession(recording: self.listening || self.pass != nil) } catch {
                call.reject("The phone's audio could not start: \(error.localizedDescription)")
                return
            }
            let utterance = AVSpeechUtterance(string: text)
            if let voiceName, !voiceName.isEmpty, let voice = Self.voice(named: voiceName, lang: lang) {
                utterance.voice = voice
            } else {
                utterance.voice = Self.voice(forLanguage: lang)
            }
            if rate > 0 {
                // AVSpeechUtteranceDefaultSpeechRate is about 180 words per minute.
                let scaled = AVSpeechUtteranceDefaultSpeechRate * Float(rate) / 180
                utterance.rate = min(max(scaled, AVSpeechUtteranceMinimumSpeechRate), AVSpeechUtteranceMaximumSpeechRate)
            }
            // One utterance at a time: a new one replaces what is still said or played.
            self.stopVoice()
            self.utterances[ObjectIdentifier(utterance)] = id
            self.synthesizer.speak(utterance)
            call.resolve()
        }
    }

    @objc func stopSpeaking(_ call: CAPPluginCall) {
        let id = call.getInt("id")
        DispatchQueue.main.async {
            if id == nil || self.utterances.values.contains(id!) {
                self.utterances.removeAll()
                self.synthesizer.stopSpeaking(at: .immediate)
            }
            if let clip = self.clip, id == nil || clip.id == id {
                self.stopPlayback()
            }
            self.scheduleRelease()
            call.resolve()
        }
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        DispatchQueue.main.async {
            if let id = self.utterances.removeValue(forKey: ObjectIdentifier(utterance)) {
                self.emit(["type": "spoken", "id": id])
            }
            guard self.utterances.isEmpty else { return }
            if self.keptInBackground && self.voiceOn {
                // Off screen nothing else plays now: the silent engine holds twr at once, or
                // iOS may suspend it before the reply's next sentence arrives.
                self.holdInBackground()
            } else {
                // The next sentence usually follows at once; the session goes back if none does.
                self.scheduleRelease(after: 2)
            }
        }
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        DispatchQueue.main.async {
            // Stopped on purpose: the gateway dropped it already, nothing is acked.
            self.utterances.removeValue(forKey: ObjectIdentifier(utterance))
        }
    }

    // MARK: The hub's voice

    /// A chunk of an utterance a neural voice on the hub's computer made: `pcm` is base64 of
    /// signed 16-bit little-endian mono samples at `sampleRate`, `seq` its position from 0, and
    /// `last` marks the utterance's final chunk. Chunks play back to back; `spoken` follows once
    /// the last one has played, `speakError` when one is missing or the audio stops.
    ///
    /// A first chunk (`seq` 0) replaces whatever is said or played, with no ack for it, and
    /// needs twr in the foreground. A later chunk of an utterance that was replaced or stopped
    /// is ignored. A chunk that can't be played (malformed, over 2 MB, a new sample rate, more
    /// than 3 minutes queued) is rejected, and its utterance stops without an event: the
    /// rejection is its error.
    @objc func playAudio(_ call: CAPPluginCall) {
        guard let id = call.getInt("id"), let seq = call.getInt("seq"), seq >= 0 else {
            call.reject("An audio chunk needs its utterance's id and its position")
            return
        }
        let sampleRate = call.getInt("sampleRate") ?? 0
        guard (8000...96000).contains(sampleRate),
              let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: Double(sampleRate), channels: 1, interleaved: false) else {
            call.reject("An audio chunk needs a sample rate from 8000 to 96000 Hz")
            return
        }
        let last = call.getBool("last") ?? false
        let encoded = call.getString("pcm") ?? ""
        // Base64 is 4 characters for 3 bytes: refuse a chunk too big before decoding it.
        guard encoded.utf8.count <= (Self.maxChunk / 3 + 1) * 4 else {
            call.reject("An audio chunk may hold 2 MB at most")
            return
        }
        guard let data = encoded.isEmpty ? Data() : Data(base64Encoded: encoded) else {
            call.reject("The audio chunk is not base64")
            return
        }
        guard data.count <= Self.maxChunk else {
            call.reject("An audio chunk may hold 2 MB at most")
            return
        }
        guard data.count % 2 == 0 else {
            call.reject("An audio chunk holds whole 16-bit samples")
            return
        }
        var buffer: AVAudioPCMBuffer?
        if !data.isEmpty {
            guard let converted = Self.pcmBuffer(data, format: format) else {
                call.reject("The audio chunk could not be read")
                return
            }
            buffer = converted
        }
        DispatchQueue.main.async {
            self.queueAudio(call, id: id, seq: seq, format: format, buffer: buffer, last: last)
        }
    }

    /// Signed 16-bit little-endian samples as the player's Float32.
    private static func pcmBuffer(_ data: Data, format: AVAudioFormat) -> AVAudioPCMBuffer? {
        let frames = data.count / 2
        guard let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(frames)),
              let samples = buffer.floatChannelData?[0] else { return nil }
        data.withUnsafeBytes { (raw: UnsafeRawBufferPointer) in
            for i in 0..<frames {
                samples[i] = Float(Int16(littleEndian: raw.loadUnaligned(fromByteOffset: i * 2, as: Int16.self))) / 32768
            }
        }
        buffer.frameLength = AVAudioFrameCount(frames)
        return buffer
    }

    private func queueAudio(_ call: CAPPluginCall, id: Int, seq: Int, format: AVAudioFormat, buffer: AVAudioPCMBuffer?, last: Bool) {
        let frames = Int(buffer?.frameLength ?? 0)
        let limit = Int(format.sampleRate * Self.maxQueued)
        let clip: Clip
        if seq == 0 {
            guard mayPlay else {
                call.reject("Voice mode works while twr is open")
                return
            }
            guard frames <= limit else {
                call.reject("An utterance may queue 3 minutes of audio at most")
                return
            }
            cancelHold()
            do { try configureSession(recording: listening || pass != nil) } catch {
                call.reject("The phone's audio could not start: \(error.localizedDescription)")
                return
            }
            // One utterance at a time: this one replaces what is still said or played.
            stopVoice()
            clip = Clip(id: id, format: format)
            self.clip = clip
            do { try startPlayback(format) } catch {
                self.clip = nil
                scheduleRelease()
                call.reject("The phone's audio could not start: \(error.localizedDescription)")
                return
            }
        } else {
            // A chunk of an utterance that was replaced, stopped or has ended.
            guard let current = self.clip, current.id == id, !current.lastQueued else {
                call.resolve()
                return
            }
            guard seq == current.nextSeq else {
                fail(current, "A piece of the audio went missing")
                call.resolve()
                return
            }
            guard current.format.sampleRate == format.sampleRate else {
                stopPlayback()
                scheduleRelease()
                call.reject("An utterance's audio keeps one sample rate")
                return
            }
            guard current.queuedFrames + frames <= limit else {
                stopPlayback()
                scheduleRelease()
                call.reject("An utterance may queue 3 minutes of audio at most")
                return
            }
            clip = current
        }
        clip.nextSeq = seq + 1
        if let buffer {
            clip.scheduled += 1
            clip.queuedFrames += frames
            player.scheduleBuffer(buffer, completionCallbackType: .dataPlayedBack) { [weak self, weak clip] _ in
                DispatchQueue.main.async {
                    guard let self, let clip, clip === self.clip else { return }
                    // A stopped engine calls this too: `playbackConfigurationChanged` ends it.
                    guard self.playback.isRunning else { return }
                    clip.scheduled -= 1
                    clip.queuedFrames -= frames
                    self.finishIfPlayed(clip)
                }
            }
        }
        if last {
            clip.lastQueued = true
            finishIfPlayed(clip)
        }
        call.resolve()
    }

    /// Connects `player` for `format` (a new sample rate reconnects it) and starts it.
    private func startPlayback(_ format: AVAudioFormat) throws {
        if playbackFormat?.sampleRate != format.sampleRate {
            if playback.isRunning { playback.stop() }
            playback.disconnectNodeOutput(player)
            playback.connect(player, to: playback.mainMixerNode, format: format)
            playbackFormat = format
        }
        if !playback.isRunning {
            playback.prepare()
            try playback.start()
        }
        player.play()
    }

    /// Stops the audio utterance at once, with no ack. The engine stays up for the next one
    /// until the session is given back.
    private func stopPlayback() {
        clip = nil
        // Its buffers' completion handlers run now and find no clip.
        if playbackFormat != nil { player.stop() }
    }

    private func finishIfPlayed(_ clip: Clip) {
        guard clip === self.clip, clip.lastQueued, clip.scheduled == 0 else { return }
        self.clip = nil
        emit(["type": "spoken", "id": clip.id])
        // The next sentence usually follows at once; the session goes back if none does.
        scheduleRelease(after: 2)
    }

    private func fail(_ clip: Clip, _ message: String) {
        guard clip === self.clip else { return }
        stopPlayback()
        emit(["type": "speakError", "id": clip.id, "message": message])
        scheduleRelease()
    }

    /// The audio route changed (headphones, Bluetooth) and the playback engine stopped itself,
    /// dropping what it had queued: the utterance can't go on.
    private func playbackConfigurationChanged() {
        guard !playback.isRunning else { return }
        if let clip {
            fail(clip, "The phone's audio stopped when the audio route changed")
        } else if holdTimer != nil {
            // The engine that held the app in the background stopped: start it again.
            do { try holdPlayback() } catch {
                endVoice("The phone's audio stopped in the background: \(error.localizedDescription)")
            }
        }
    }
}

/// When voice goes on as twr leaves the screen (docs/mobile.md, Voice in the background).
/// What a recognition pass's `final` is (TwrVoicePlugin `deliver`).
enum TwrUtterancePolicy {
    enum Final: Equatable {
        /// Named by the utterance its `speechStart` began.
        case named(Int)
        /// Words recognized with no `speechStart` to tie them to: sent without an id, so JS
        /// takes them as a message but never as a spoken confirmation.
        case unnamed
        /// Nothing began and nothing was heard: no `final`.
        case nothing
    }

    static func final(utterance: Int?, text: String) -> Final {
        if let utterance { return .named(utterance) }
        return text.isEmpty ? .nothing : .unnamed
    }
}

enum TwrBackgroundPolicy {
    /// The silent engine keeps twr running between sentences in the background this long at
    /// most; then voice in the background ends (the page's reading grace is shorter).
    static let holdLimit: TimeInterval = 20

    /// The setting is on and the JS session said hands-free listens or a reply is being read.
    static func keepVoice(enabled: Bool, voiceOn: Bool) -> Bool { enabled && voiceOn }

    /// A session the page reports is taken on screen, and in the background only while voice
    /// goes on there: one that ended there never comes back from a late call.
    static func sessionOn(active: Bool, inBackground: Bool, kept: Bool) -> Bool {
        active && (!inBackground || kept)
    }

    /// A capture engine the system stopped (an audio route change) starts again only on screen:
    /// off screen the microphone never opens again, even for a session kept on there (it stayed
    /// open as twr left; nothing reopens it).
    static func mayRestartMicrophone(inBackground: Bool, kept: Bool) -> Bool {
        !inBackground && !kept
    }

    /// `.playAndRecord` while the microphone is used; otherwise `.playback`, except that an
    /// utterance playing in `.playAndRecord` finishes there (a category change would cut it).
    static func recordCategory(recording: Bool, playing: Bool, currentlyRecord: Bool) -> Bool {
        recording || (currentlyRecord && playing)
    }

    /// The microphone stays on only for a hands-free session that was listening as twr left the
    /// screen (it can only begin on screen: `start` refuses otherwise), with the setting on.
    /// A push recording ends there; nothing starts recording in the background.
    static func keepMicrophone(enabled: Bool, voiceOn: Bool, mode: String, listening: Bool) -> Bool {
        keepVoice(enabled: enabled, voiceOn: voiceOn) && mode == "hands-free" && listening
    }
}
