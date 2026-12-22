use crate::renderer::{Command, Position, Renderer};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use rustysynth::SoundFont;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

struct Clock {
    position: Position,
    /// Momento en que se oye `position.tick`.
    heard_at: Instant,
    /// Órdenes ya aplicadas en esta posición.
    applied: u64,
}

/// Órdenes por aplicar y cuántas se han aplicado.
struct Inbox {
    commands: mpsc::Receiver<Command>,
    applied: u64,
}

pub struct Player {
    commands: mpsc::Sender<Command>,
    sent: AtomicU64,
    clock: Arc<Mutex<Clock>>,
    failed: Arc<AtomicBool>,
}

impl Player {
    pub fn new(font: &Path) -> Result<Self, String> {
        let mut file = std::io::BufReader::new(
            std::fs::File::open(font).map_err(|e| format!("No se pudo abrir el banco de sonidos: {e}"))?,
        );
        let font = Arc::new(SoundFont::new(&mut file).map_err(|e| e.to_string())?);
        let clock = Arc::new(Mutex::new(Clock { position: Position::default(), heard_at: Instant::now(), applied: 0 }));
        let failed = Arc::new(AtomicBool::new(false));
        let (commands, receiver) = mpsc::channel();
        let (thread_clock, thread_failed) = (clock.clone(), failed.clone());
        std::thread::Builder::new()
            .name("atril-audio".into())
            .spawn(move || run(font, receiver, thread_clock, thread_failed))
            .map_err(|e| e.to_string())?;
        Ok(Self { commands, sent: AtomicU64::new(0), clock, failed })
    }

    pub fn send(&self, command: Command) {
        // Se cuenta antes de mandarla: así una posición vieja nunca pasa por nueva.
        self.sent.fetch_add(1, Ordering::SeqCst);
        let _ = self.commands.send(command);
    }

    /// `true` si no hay salida de audio disponible.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    pub fn position(&self) -> Position {
        let clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        // Positivo si ya se oyó, negativo si todavía está en camino a la bocina.
        let ahead = now.saturating_duration_since(clock.heard_at).as_secs_f64().min(0.25)
            - clock.heard_at.saturating_duration_since(now).as_secs_f64().min(0.5);
        let mut p = clock.position.after(ahead);
        p.settled = clock.applied == self.sent.load(Ordering::SeqCst);
        p
    }
}

/// Mantiene viva la salida y la vuelve a abrir si cambian las bocinas o audífonos.
fn run(
    font: Arc<SoundFont>,
    commands: mpsc::Receiver<Command>,
    clock: Arc<Mutex<Clock>>,
    failed: Arc<AtomicBool>,
) {
    let commands = Arc::new(Mutex::new(Inbox { commands, applied: 0 }));
    let mut renderer = None;
    loop {
        let broken = Arc::new(AtomicBool::new(false));
        match open(&font, &commands, &clock, &broken, &mut renderer) {
            Ok(_stream) => {
                failed.store(false, Ordering::Relaxed);
                while !broken.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
            Err(e) => {
                eprintln!("audio: {e}");
                failed.store(true, Ordering::Relaxed);
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    }
}

fn open(
    font: &Arc<SoundFont>,
    commands: &Arc<Mutex<Inbox>>,
    clock: &Arc<Mutex<Clock>>,
    broken: &Arc<AtomicBool>,
    renderer: &mut Option<Arc<Mutex<Renderer>>>,
) -> Result<cpal::Stream, String> {
    let device = cpal::default_host().default_output_device().ok_or("no hay salida de audio")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let rate = config.sample_rate;
    let shared = match renderer {
        Some(shared) => {
            shared.lock().unwrap_or_else(|e| e.into_inner()).set_sample_rate(font, rate)?;
            shared.clone()
        }
        None => renderer.insert(Arc::new(Mutex::new(Renderer::new(font, rate)?))).clone(),
    };
    let context = Context { renderer: shared, commands: commands.clone(), clock: clock.clone(), broken: broken.clone() };
    let stream = match format {
        SampleFormat::F32 => stream::<f32>(&device, config, context),
        SampleFormat::I16 => stream::<i16>(&device, config, context),
        SampleFormat::I32 => stream::<i32>(&device, config, context),
        SampleFormat::U16 => stream::<u16>(&device, config, context),
        other => Err(format!("formato de audio no soportado: {other}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

struct Context {
    renderer: Arc<Mutex<Renderer>>,
    commands: Arc<Mutex<Inbox>>,
    clock: Arc<Mutex<Clock>>,
    broken: Arc<AtomicBool>,
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    context: Context,
) -> Result<cpal::Stream, String> {
    let channels = config.channels as usize;
    let Context { renderer, commands, clock, broken } = context;
    let (mut left, mut right) = (vec![0f32; 4096], vec![0f32; 4096]);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                let frames = data.len() / channels;
                if left.len() < frames {
                    left.resize(frames, 0.0);
                    right.resize(frames, 0.0);
                }
                let mut renderer = renderer.lock().unwrap_or_else(|e| e.into_inner());
                let mut inbox = commands.lock().unwrap_or_else(|e| e.into_inner());
                while let Ok(command) = inbox.commands.try_recv() {
                    renderer.apply(command);
                    inbox.applied += 1;
                }
                let stamp = info.timestamp();
                let latency = stamp.playback.duration_since(stamp.callback);
                if let Ok(mut clock) = clock.try_lock() {
                    *clock = Clock {
                        position: renderer.position(),
                        heard_at: Instant::now() + latency,
                        applied: inbox.applied,
                    };
                }
                drop(inbox);
                renderer.render(&mut left[..frames], &mut right[..frames]);
                for (i, frame) in data.chunks_mut(channels).enumerate() {
                    for (c, sample) in frame.iter_mut().enumerate() {
                        *sample = T::from_sample(match c {
                            0 => left[i],
                            1 => right[i],
                            _ => 0.0,
                        });
                    }
                }
            },
            move |error: cpal::Error| {
                eprintln!("audio: {error}");
                if !matches!(error.kind(), cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied) {
                    broken.store(true, Ordering::Relaxed);
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}
