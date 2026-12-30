//! Optional desktop playback over the speaker's private control pipes. Only the
//! desktop holds credentials. One utterance at a time, no speculative requests.
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, ensure};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::json;
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use twr_neural::{audio::Output, synth::Clip};
use twr_speech::{
    engine::{SpeakFuture, StopFuture},
    Engine, Prefs,
};

const LIMIT: usize = 48_000 * 60;
type Frame = Result<Vec<u8>, ()>;

#[derive(Default)]
struct State {
    enabled: bool,
    active: Option<(u64, mpsc::Sender<Frame>)>,
}

#[derive(Clone, Default)]
pub struct Input(Arc<Mutex<State>>);

impl Input {
    // A late packet after a stop must never enter the next utterance.
    pub fn accept(&self, line: &str) -> bool {
        let Some(rest) = line.strip_prefix("replies ") else {
            return false;
        };
        let mut state = self.0.lock().unwrap();
        match rest {
            "on" => state.enabled = true,
            "off" => {
                state.enabled = false;
                state.active = None;
            }
            _ => {
                let Some((id, data)) = rest.split_once(' ') else {
                    return true;
                };
                let Some((current, tx)) = &state.active else {
                    return true;
                };
                if id.parse::<u64>().ok() != Some(*current) {
                    return true;
                }
                let frame = match data {
                    "end" => Ok(Vec::new()),
                    "fail" => Err(()),
                    _ if data.len() <= 65536 => STANDARD.decode(data).map_err(|_| ()),
                    _ => Err(()),
                };
                if tx.try_send(frame).is_err() {
                    state.active = None;
                }
            }
        }
        true
    }
}

struct Desktop {
    local: Arc<Mutex<Box<dyn Engine>>>,
    name: String,
    input: Input,
    output: Option<Output>,
    paused: Option<tokio::sync::watch::Sender<bool>>,
    next: u64,
}

pub fn wrap(local: Box<dyn Engine>, stdio: bool) -> (Box<dyn Engine>, Input) {
    let input = Input::default();
    if !stdio {
        return (local, input);
    }
    (
        Box::new(Desktop {
            name: local.name().into(),
            local: Arc::new(Mutex::new(local)),
            input: input.clone(),
            output: None,
            paused: None,
            next: 0,
        }),
        input,
    )
}

fn emit(value: serde_json::Value) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}")?;
    out.flush()
}

// Dropping a SpeakFuture silences it immediately, including during network I/O.
struct Request {
    id: u64,
    input: Input,
    output: Output,
}
impl Drop for Request {
    fn drop(&mut self) {
        self.output.clear();
        self.output.pause(false);
        self.input.0.lock().unwrap().active = None;
        let _ = emit(json!({"type":"reply-cancel","id":self.id}));
    }
}

fn clip(bytes: &[u8], rate: u32) -> anyhow::Result<Clip> {
    ensure!(
        !bytes.is_empty() && bytes.len().is_multiple_of(2) && bytes.len() <= LIMIT,
        "invalid audio"
    );
    let speed = if rate == 0 {
        1.0
    } else {
        (rate as f32 / twr_core::speech::DEFAULT_WPM as f32).clamp(0.5, 2.0)
    };
    Ok(Clip {
        sample_rate: (24_000.0 * speed) as u32,
        samples: bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
            .collect(),
    })
}

pub async fn preview() -> anyhow::Result<()> {
    let mut bytes = Vec::new();
    tokio::io::stdin()
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    let output = Output::new();
    output.until(output.queue(&clip(&bytes, 0)?, 1.0)?).await
}

impl Request {
    async fn play(&self, text: &str, prefs: &Prefs, started: &mut bool) -> anyhow::Result<()> {
        let (tx, mut rx) = mpsc::channel(1201);
        {
            let mut state = self.input.0.lock().unwrap();
            ensure!(state.enabled, "desktop audio disabled");
            state.active = Some((self.id, tx));
        }
        emit(json!({"type":"reply","id":self.id,"text":text,"lang":prefs.lang}))?;
        let mut total = 0;
        let mut end = None;
        while let Ok(Some(Ok(bytes))) =
            tokio::time::timeout(Duration::from_secs(12), rx.recv()).await
        {
            if bytes.is_empty() {
                if let Some(end) = end {
                    return self.output.until(end).await;
                }
                break;
            }
            total += bytes.len();
            ensure!(total <= LIMIT, "desktop audio too long");
            end = Some(
                self.output
                    .queue(&clip(&bytes, prefs.rate)?, prefs.volume)?,
            );
            *started = true;
        }
        bail!("desktop audio interrupted")
    }
}

impl Engine for Desktop {
    fn name(&self) -> &str {
        &self.name
    }
    fn speak(&mut self, chunk: &str, prefs: &Prefs) -> SpeakFuture {
        self.local.lock().unwrap().speak(chunk, prefs)
    }
    fn speak_reply(&mut self, chunk: &str, prefs: &Prefs) -> SpeakFuture {
        if !self.input.0.lock().unwrap().enabled {
            return self.speak(chunk, prefs);
        }
        self.next += 1;
        let (tx, mut paused) = tokio::sync::watch::channel(false);
        self.paused = Some(tx);
        let req = Request {
            id: self.next,
            input: self.input.clone(),
            output: self.output.get_or_insert_with(Output::new).clone(),
        };
        let local = self.local.clone();
        let (text, prefs) = (chunk.to_owned(), prefs.clone());
        Box::pin(async move {
            let mut started = false;
            let result = req.play(&text, &prefs, &mut started).await;
            drop(req);
            // Never replay a sentence after delivering part of it.
            if started || result.is_ok() {
                return result;
            }
            // If the provider failed while the microphone was open, do not start a
            // local voice until resume. Stop drops the waiter with this future.
            let _ = paused.wait_for(|p| !*p).await;
            drop(paused);
            let fallback = local.lock().unwrap().speak(&text, &prefs);
            fallback.await
        })
    }
    fn prepare(&mut self, next: &str, prefs: &Prefs) {
        if !self.input.0.lock().unwrap().enabled {
            self.local.lock().unwrap().prepare(next, prefs);
        }
    }
    fn pause(&mut self) -> bool {
        if self.paused.as_ref().is_some_and(|p| p.send(true).is_ok()) {
            if let Some(out) = &self.output {
                out.pause(true);
                return true;
            }
        }
        self.local.lock().unwrap().pause()
    }
    fn resume(&mut self) -> bool {
        if let Some(out) = &self.output {
            out.pause(false);
        }
        self.paused.as_ref().is_some_and(|p| p.send(false).is_ok())
            || self.local.lock().unwrap().resume()
    }
    fn after_stop(&mut self) -> StopFuture {
        self.local.lock().unwrap().after_stop()
    }
    fn settled(&mut self) -> StopFuture {
        self.local.lock().unwrap().settled()
    }
    fn unconfirmed(&self) -> bool {
        self.local.lock().unwrap().unconfirmed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_are_scoped_to_the_active_request() {
        let input = Input::default();
        assert!(!input.accept("stop"));
        assert!(!input.0.lock().unwrap().enabled);
        input.accept("replies on");
        let (tx, mut rx) = mpsc::channel(5);
        input.0.lock().unwrap().active = Some((2, tx));
        input.accept("replies 1 fail");
        input.accept("replies 2 AIAAAA==");
        let data = rx.try_recv().unwrap().unwrap();
        assert_eq!(clip(&data, 0).unwrap().samples, vec![-1.0, 0.0]);
        assert!(clip(&data[..3], 0).is_err());
        input.accept("replies off");
        assert!(rx.is_closed());
    }
}
