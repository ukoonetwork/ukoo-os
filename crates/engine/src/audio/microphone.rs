//! The microphone: the Mac's default input, closed while Fren is muted so macOS's microphone light goes off.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// What comes from the microphone, in order.
pub(crate) enum Input {
    /// It opened at this rate, which the sound after it is at: opened again, it can be another microphone.
    Opened(u32),
    /// Sound, mono.
    Sound(Vec<f32>),
}

/// Opening and closing the microphone, which waits for it to be done.
type Order = (bool, mpsc::Sender<Result<()>>);

/// The microphone, held on a thread of its own: cpal's stream can't move between threads.
pub(crate) struct Microphone {
    /// What macOS calls it.
    pub(crate) name: String,
    orders: mpsc::Sender<Order>,
}

impl Microphone {
    /// The default microphone, open from the start unless `closed`: what it hears comes out of the receiver.
    pub(crate) fn start(closed: bool, dropped: Arc<AtomicU64>) -> Result<(Microphone, mpsc::Receiver<Input>)> {
        let name = named(&default()?);
        let (to_ears, input) = mpsc::channel();
        let (orders, taken) = mpsc::channel::<Order>();
        std::thread::spawn(move || {
            let mut stream = None;
            for (open, done) in taken {
                let result = match (open, stream.is_some()) {
                    (true, false) => {
                        let sound = to_ears.clone();
                        let heard = move |piece| drop(sound.send(Input::Sound(piece)));
                        built(heard, dropped.clone()).and_then(|(built, rate, _)| {
                            // Before its first sound, so none of it is taken at the rate of the microphone before.
                            to_ears.send(Input::Opened(rate)).ok();
                            play(&built)?;
                            stream = Some(built);
                            Ok(())
                        })
                    }
                    (false, true) => {
                        stream = None;
                        Ok(())
                    }
                    _ => Ok(()),
                };
                done.send(result).ok();
            }
        });
        let microphone = Microphone { name, orders };
        if !closed {
            microphone.open()?;
        }
        Ok((microphone, input))
    }

    /// Opens the default microphone, which may not be the one it closed.
    pub(crate) fn open(&self) -> Result<()> {
        self.order(true)
    }

    pub(crate) fn close(&self) -> Result<()> {
        self.order(false)
    }

    fn order(&self, open: bool) -> Result<()> {
        let (done, result) = mpsc::channel();
        self.orders.send((open, done)).map_err(|_| anyhow!("the microphone's thread stopped"))?;
        result.recv().context("the microphone's thread stopped")?
    }
}

fn default() -> Result<cpal::Device> {
    cpal::default_host().default_input_device().context("no microphone found")
}

fn named(device: &cpal::Device) -> String {
    device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "the microphone".to_string())
}

/// Opens the default microphone: each piece it hears goes to `chunks` as mono, at the rate returned with its name.
pub(crate) fn open(chunks: mpsc::Sender<Vec<f32>>, dropped: Arc<AtomicU64>) -> Result<(cpal::Stream, u32, String)> {
    let (stream, rate, name) = built(move |piece| drop(chunks.send(piece)), dropped)?;
    play(&stream)?;
    Ok((stream, rate, name))
}

fn play(stream: &cpal::Stream) -> Result<()> {
    stream.play().map_err(|e| anyhow!("the microphone wouldn't start: {e}"))
}

/// The default microphone's stream, not yet started: `heard` takes each piece, and `dropped` counts the times sound went
/// missing because the Mac was too busy to take it.
fn built(mut heard: impl FnMut(Vec<f32>) + Send + 'static, dropped: Arc<AtomicU64>) -> Result<(cpal::Stream, u32, String)> {
    let device = default()?;
    let supported = device.default_input_config()?;
    if supported.sample_format() != cpal::SampleFormat::F32 {
        bail!("the microphone gives {} samples; only f32 is handled", supported.sample_format());
    }
    let config = supported.config();
    let channels = config.channels as usize;
    let rate = config.sample_rate;
    let mut last: Option<(cpal::StreamInstant, usize)> = None;
    let stream = device.build_input_stream(
        config,
        move |data: &[f32], info: &cpal::InputCallbackInfo| {
            let (at, frames) = (info.timestamp().capture, data.len() / channels);
            // A piece arriving later than the last one's length means sound in between never reached us.
            if let Some((before, length)) = last
                && at.duration_since(before) > Duration::from_secs_f64(length as f64 / rate as f64) + Duration::from_millis(5)
            {
                dropped.fetch_add(1, Ordering::SeqCst);
            }
            last = Some((at, frames));
            heard(data.chunks(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32).collect());
        },
        |e| {
            if e.kind() != cpal::ErrorKind::Xrun {
                eprintln!("microphone: {e}");
            }
        },
        None,
    )?;
    Ok((stream, rate, named(&device)))
}
