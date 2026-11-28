//! twr's own voices in a speaker: [`NeuralEngine`] says a chunk with a local neural voice
//! (`twr_neural`, a voice named `<model>/<voice>`), a sentence at a time through twr's own
//! audio output ([`twr_neural::audio::Output`]); [`AutoEngine`] is `[speech] engine = "auto"`:
//! each chunk goes to twr's own engine when its voice is one of twr's, else to the system's
//! (`say`, `spd-say`), so English can be a macOS voice and Spanish a Kokoro one.
//!
//! - **Sentences.** The model makes a chunk's sentences one after another while the first
//!   plays ([`twr_neural::synth::Synth`]), each queued to the output as it is made, so they
//!   follow each other with no gap. Dropping the chunk's future silences the output at once
//!   and stops what is still being made. Pause and resume are in place.
//! - **The next chunk.** [`Engine::prepare`] starts making the chunk the player says next while
//!   this one plays, so it starts at once.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::anyhow;
use twr_neural::audio::Output;
use twr_neural::synth::{Say, Speech, Synth};

use crate::engine::{Engine, Prefs, SpeakFuture, StopFuture};

/// Why twr's voices can't play on a machine without an output device.
pub const NO_OUTPUT: &str = "no audio output device for twr's voices";

/// The speed a model speaks at for `rate` words per minute (0: its own).
fn speed(rate: u32) -> f32 {
    if rate == 0 {
        1.0
    } else {
        (rate as f32 / twr_core::speech::DEFAULT_WPM as f32).clamp(0.5, 2.0)
    }
}

/// What a voice name asks of twr's models, or why it can't be said.
fn request(chunk: &str, prefs: &Prefs) -> anyhow::Result<Say> {
    let name = prefs.voice.as_deref().unwrap_or_default();
    let (model, voice) = twr_neural::voice(name)
        .ok_or_else(|| anyhow!("voice {name:?}: no such voice of twr's (`twr voices list`)"))?;
    Ok(Say {
        model,
        voice,
        lang: prefs.lang.clone(),
        text: chunk.to_string(),
        speed: speed(prefs.rate),
    })
}

/// A chunk being made ahead ([`Engine::prepare`]), to be said if it is the next one asked.
struct Ahead {
    text: String,
    voice: Option<String>,
    speech: Speech,
}

/// twr's own voices (see the module documentation).
pub struct NeuralEngine {
    synth: Synth,
    output: Output,
    ahead: Option<Ahead>,
}

impl NeuralEngine {
    /// The models installed under `data_dir`, spelled with `espeak` (`None`: only
    /// Supertonic's voices speak), played on the default output device.
    pub fn new(data_dir: &Path, espeak: Option<PathBuf>) -> NeuralEngine {
        NeuralEngine {
            synth: Synth::start(data_dir.to_path_buf(), espeak),
            output: Output::new(),
            ahead: None,
        }
    }

    fn speech(&mut self, chunk: &str, prefs: &Prefs) -> anyhow::Result<Speech> {
        if let Some(a) = self.ahead.take() {
            if a.text == chunk && a.voice == prefs.voice {
                return Ok(a.speech);
            }
        }
        Ok(self.synth.say(request(chunk, prefs)?))
    }
}

impl Engine for NeuralEngine {
    fn name(&self) -> &str {
        "neural"
    }

    fn speak(&mut self, chunk: &str, prefs: &Prefs) -> SpeakFuture {
        let speech = self.speech(chunk, prefs);
        let output = self.output.clone();
        let volume = prefs.volume;
        Box::pin(async move { play(speech?, output, volume).await })
    }

    fn pause(&mut self) -> bool {
        self.output.pause(true);
        true
    }

    fn resume(&mut self) -> bool {
        self.output.pause(false);
        true
    }

    fn after_stop(&mut self) -> StopFuture {
        self.output.pause(false);
        self.output.clear();
        Box::pin(async { Ok(()) })
    }

    fn prepare(&mut self, next: &str, prefs: &Prefs) {
        let Ok(say) = request(next, prefs) else {
            return;
        };
        self.ahead = Some(Ahead {
            text: next.to_string(),
            voice: prefs.voice.clone(),
            speech: self.synth.say(say),
        });
    }
}

/// Silences the output when a chunk's future goes before it was all played.
struct Silence(Output, bool);

impl Drop for Silence {
    fn drop(&mut self) {
        if !self.1 {
            self.0.clear();
        }
    }
}

/// Queues `speech`'s clips as they come, then waits until the device played the last.
async fn play(mut speech: Speech, output: Output, volume: f32) -> anyhow::Result<()> {
    let mut guard = Silence(output.clone(), false);
    let mut end = output.played();
    while let Some(clip) = speech.clips.recv().await {
        end = output.queue(&clip?, volume)?;
    }
    output.until(end).await?;
    guard.1 = true;
    Ok(())
}

/// One of [`AutoEngine`]'s engines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    System,
    Neural,
}

impl Side {
    const ALL: [Side; 2] = [Side::System, Side::Neural];
}

/// `auto`: twr's own voices for theirs, the system's engine for any other (see the module
/// documentation). Either may be missing: a voice that needs it fails with why.
///
/// Each engine's silence is its own: a chunk of twr's voices said to its end says nothing of
/// speech-dispatcher, which an earlier stop (`spd-say -C`) may have failed to silence. So each
/// side that may still speak is marked (from the moment a chunk starts on it until one is said
/// to its end there or its stop confirms it). Each side can also report earlier unresolved
/// utterances. [`Engine::after_stop`] stops every side that may still speak.
pub struct AutoEngine {
    system: Option<Box<dyn Engine>>,
    neural: Option<Box<dyn Engine>>,
    /// Why there is no neural engine (no output device), for its voices' errors.
    no_neural: &'static str,
    /// The side of the chunk said last (pause and resume go to it).
    active: Option<Side>,
    /// Per side ([`Side::ALL`]'s order): it may still be speaking.
    unsure: [Arc<AtomicBool>; 2],
    /// What the engines' names were reported as.
    name: String,
}

impl AutoEngine {
    /// The system's engine (`None`: none on this machine) and twr's (`None` with why).
    pub fn new(
        system: Option<Box<dyn Engine>>,
        neural: Result<NeuralEngine, &'static str>,
    ) -> AutoEngine {
        Self::with(system, neural.map(|n| Box::new(n) as Box<dyn Engine>))
    }

    /// [`AutoEngine::new`] with any engine for twr's voices (tests).
    fn with(
        system: Option<Box<dyn Engine>>,
        neural: Result<Box<dyn Engine>, &'static str>,
    ) -> AutoEngine {
        // The first line's engine, which `twr speech silence --engine` takes once the speaker
        // is gone: the system's, the only one that can outlive it (twr's voices play inside
        // the speaker's process).
        let name = match &system {
            Some(s) => s.name().to_string(),
            None => "neural".to_string(),
        };
        let (neural, no_neural) = match neural {
            Ok(n) => (Some(n), ""),
            Err(why) => (None, why),
        };
        AutoEngine {
            system,
            neural,
            no_neural,
            active: None,
            unsure: Default::default(),
            name,
        }
    }

    fn side(prefs: &Prefs) -> Side {
        match prefs.voice.as_deref() {
            Some(v) if twr_neural::is_neural(v) => Side::Neural,
            _ => Side::System,
        }
    }

    fn engine(&mut self, side: Side) -> Option<&mut (dyn Engine + 'static)> {
        match side {
            Side::System => self.system.as_deref_mut(),
            Side::Neural => self.neural.as_deref_mut(),
        }
    }

    fn unsure(&self, side: Side) -> &Arc<AtomicBool> {
        &self.unsure[side as usize]
    }
}

impl Engine for AutoEngine {
    fn name(&self) -> &str {
        &self.name
    }

    fn speak(&mut self, chunk: &str, prefs: &Prefs) -> SpeakFuture {
        let side = Self::side(prefs);
        self.active = Some(side);
        let no_neural = self.no_neural;
        let unsure = self.unsure(side).clone();
        match self.engine(side) {
            Some(e) => {
                let speak = e.speak(chunk, prefs);
                unsure.store(true, Ordering::SeqCst);
                Box::pin(async move {
                    let r = speak.await;
                    // Said to its end: nothing of this side is left. Failed: it may be.
                    unsure.store(r.is_err(), Ordering::SeqCst);
                    r
                })
            }
            None => {
                let err = match side {
                    Side::Neural => anyhow!("{no_neural}"),
                    Side::System => anyhow!(crate::engine::NO_ENGINE),
                };
                Box::pin(async move { Err(err) })
            }
        }
    }

    fn prepare(&mut self, next: &str, prefs: &Prefs) {
        if let Some(e) = self.engine(Self::side(prefs)) {
            e.prepare(next, prefs);
        }
    }

    fn pause(&mut self) -> bool {
        match self.active {
            Some(side) => self.engine(side).is_some_and(|e| e.pause()),
            None => false,
        }
    }

    fn resume(&mut self) -> bool {
        match self.active {
            Some(side) => self.engine(side).is_some_and(|e| e.resume()),
            None => false,
        }
    }

    /// Stops every side that may still speak: the chunk's, and one whose stop failed before.
    /// An error when any could not confirm it (that side stays marked, to be tried again).
    fn after_stop(&mut self) -> StopFuture {
        let mut stops = Vec::new();
        for side in Side::ALL {
            let unsure = self.unsure(side).clone();
            if let Some(e) = self
                .engine(side)
                .filter(|e| unsure.load(Ordering::SeqCst) || e.unconfirmed())
            {
                stops.push((e.after_stop(), unsure));
            }
        }
        Box::pin(async move {
            let mut failed = Vec::new();
            for (stop, unsure) in stops {
                let r = stop.await;
                unsure.store(r.is_err(), Ordering::SeqCst);
                if let Err(e) = r {
                    failed.push(format!("{e:#}"));
                }
            }
            if failed.is_empty() {
                Ok(())
            } else {
                Err(anyhow!("{}", failed.join("; ")))
            }
        })
    }

    fn unconfirmed(&self) -> bool {
        self.unsure.iter().any(|u| u.load(Ordering::SeqCst))
            || self
                .system
                .iter()
                .chain(&self.neural)
                .any(|e| e.unconfirmed())
    }
}

/// Whether any of twr's models is installed under `data_dir`.
pub fn any_installed(data_dir: &Path) -> bool {
    twr_neural::MODELS
        .iter()
        .any(|m| twr_neural::install::installed(data_dir, m).is_some())
}

/// The neural engine for `data_dir` with `espeak`, or why there is none (no output device).
pub fn neural_engine(
    data_dir: &Path,
    espeak: &str,
    path: Option<&OsStr>,
) -> Result<NeuralEngine, &'static str> {
    if !twr_neural::audio::has_output() {
        return Err(NO_OUTPUT);
    }
    let espeak = twr_neural::phonemes::find_espeak(espeak, path);
    Ok(NeuralEngine::new(data_dir, espeak))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{FakeEngine, FakeEvent};

    fn prefs(voice: &str) -> Prefs {
        Prefs {
            voice: Some(voice.to_string()),
            ..Prefs::default()
        }
    }

    #[tokio::test]
    async fn auto_sends_twrs_voices_to_its_own_engine_and_others_to_the_system() {
        let (system, h) = FakeEngine::timed(std::time::Duration::from_millis(1));
        let mut auto = AutoEngine::new(Some(Box::new(system)), Err(NO_OUTPUT));
        assert_eq!(auto.name(), "fake");
        auto.speak("Hello.", &prefs("Ava (Premium)")).await.unwrap();
        assert_eq!(h.spoken(), vec!["Hello."]);
        // twr's voice without a neural engine: why, and the system never gets it.
        let e = auto
            .speak("Hola.", &prefs("kokoro/ef_dora"))
            .await
            .unwrap_err();
        assert_eq!(e.to_string(), NO_OUTPUT);
        assert_eq!(h.spoken(), vec!["Hello."]);
        assert!(h
            .events()
            .iter()
            .all(|e| !matches!(e, FakeEvent::Speak { chunk, .. } if chunk == "Hola.")));
    }

    #[tokio::test]
    async fn auto_without_a_system_engine_says_so_for_its_voices() {
        let dir = tempfile::tempdir().unwrap();
        let neural = NeuralEngine::new(dir.path(), None);
        let mut auto = AutoEngine::new(None, Ok(neural));
        assert_eq!(auto.name(), "neural");
        let e = auto.speak("Hello.", &prefs("Ava")).await.unwrap_err();
        assert_eq!(e.to_string(), crate::engine::NO_ENGINE);
        // An unknown voice of twr's, and a model that isn't installed: what to do.
        let e = auto
            .speak("Hello.", &prefs("kokoro/nobody"))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("twr voices list"), "{e}");
        let e = auto
            .speak("Hello.", &prefs("supertonic/F1"))
            .await
            .unwrap_err();
        assert!(
            e.to_string().contains("twr voices install supertonic"),
            "{e}"
        );
    }

    /// `auto` with a system engine (`spd`'s stand-in) and one for twr's voices, both fakes,
    /// in a player; the system's stops failing (`spd-say -C`).
    fn auto_player() -> (
        crate::player::Player,
        crate::engine::FakeHandle,
        crate::engine::FakeHandle,
    ) {
        let (system, sh) = FakeEngine::manual();
        let (neural, nh) = FakeEngine::manual();
        let auto = AutoEngine::with(
            Some(Box::new(system.with_failing_stop("spd-say -C failed"))),
            Ok(Box::new(neural)),
        );
        let mut p = crate::player::Player::new(Box::new(auto), Prefs::default());
        p.machine.set_live("w", true);
        (p, sh, nh)
    }

    fn live(seq: u64, chunk: &str) -> crate::player::Msg {
        crate::player::Msg::new(
            "w",
            "T",
            seq,
            vec![chunk.to_string()],
            twr_core::speech::Origin::Live,
        )
    }

    /// A system chunk stopped, its stop failing (speech-dispatcher may still speak), then a
    /// chunk of twr's voices: neither that chunk said to its end nor its own stop that worked
    /// silences the system's engine. A quit stops it again, and is silent only once that is
    /// confirmed.
    #[tokio::test(start_paused = true)]
    async fn auto_is_silent_only_once_every_engine_that_spoke_is() {
        // twr's chunk said to its end.
        let (mut p, sh, nh) = auto_player();
        p.machine.push(live(1, "One."));
        p.sync().await;
        assert_eq!(sh.spoken(), vec!["One."]);
        p.machine.stop();
        p.sync().await;
        assert_eq!(sh.stops(), 1);
        p.machine.set_voice(Some("kokoro/ef_dora".into()));
        p.machine.push(live(2, "Dos."));
        p.sync().await;
        assert_eq!(nh.spoken(), vec!["Dos."]);
        nh.finish();
        p.next_done().await;
        p.sync().await;
        assert_eq!(nh.finished(), vec!["Dos."]);
        assert_eq!(nh.stops(), 0, "said to its end: nothing of twr's to stop");
        // The quit tries the system's stop again: still failing, not silent.
        let e = p.silence().await.unwrap_err();
        assert!(e.to_string().contains("spd-say -C failed"), "{e}");
        assert_eq!((sh.stops(), nh.stops()), (2, 0));
        // Once it works, silent; and then nothing is left to run.
        sh.fail_stops(None);
        p.silence().await.unwrap();
        assert_eq!(sh.stops(), 3);
        p.silence().await.unwrap();
        assert_eq!((sh.stops(), nh.stops()), (3, 0));

        // twr's chunk stopped, its own stop working: the system's is tried too, and fails.
        let (mut p, sh, nh) = auto_player();
        p.machine.push(live(1, "One."));
        p.sync().await;
        p.machine.stop();
        p.sync().await;
        p.machine.set_voice(Some("kokoro/ef_dora".into()));
        p.machine.push(live(2, "Dos."));
        p.sync().await;
        assert_eq!(nh.spoken().len(), 1);
        p.machine.stop();
        p.sync().await;
        assert_eq!((sh.stops(), nh.stops()), (2, 1));
        assert!(p.silence().await.is_err());
        assert_eq!(
            (sh.stops(), nh.stops()),
            (3, 1),
            "twr's, confirmed, isn't run again"
        );
        sh.fail_stops(None);
        p.silence().await.unwrap();

        // Only twr's voices spoke: the system's stop (failing) is never run.
        let (mut p, sh, nh) = auto_player();
        p.machine.set_voice(Some("kokoro/ef_dora".into()));
        p.machine.push(live(1, "Uno."));
        p.sync().await;
        assert_eq!(nh.spoken().len(), 1);
        p.silence().await.unwrap();
        assert_eq!((sh.stops(), nh.stops()), (0, 1));

        // A system chunk said to its end after its stop failed: that engine is silent again.
        let (mut p, sh, _nh) = auto_player();
        p.machine.push(live(1, "One."));
        p.sync().await;
        p.machine.stop();
        p.sync().await;
        p.machine.push(live(2, "Two."));
        p.sync().await;
        sh.finish();
        p.next_done().await;
        p.sync().await;
        p.silence().await.unwrap();
        assert_eq!(sh.stops(), 1);
    }

    #[test]
    fn rates_become_speeds() {
        assert_eq!(speed(0), 1.0);
        assert_eq!(speed(175), 1.0);
        assert_eq!(speed(500), 2.0);
        assert_eq!(speed(80), 0.5);
    }
}
