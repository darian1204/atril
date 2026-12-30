use crate::{ELECTRIC, amp::Amp};
use atril_core::{TPQ, timeline::Timeline};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use std::sync::Arc;

pub enum Command {
    Load(Arc<Timeline>),
    /// Empieza en el punto actual. `count_in` es la cuenta de entrada, en clics.
    /// Con `until` se detiene ahí, sin repetir el tramo: así se oye un solo compás.
    Play { count_in: u32, until: Option<i64> },
    Pause,
    Seek(i64),
    /// Negras por minuto, ya con la velocidad aplicada.
    Tempo(f64),
    Program(i32),
    Loop(Option<(i64, i64)>),
    /// Silencia la mano derecha (0) o la izquierda (1).
    Mute { staff: u8, muted: bool },
    Metronome(bool),
    Volume(f32),
    /// Suena una nota suelta, al tocarla para corregir.
    Preview(u8),
}

/// Lo que se oye en un instante.
#[derive(Clone, Copy, Debug, Default)]
pub struct Position {
    /// En la cuenta de entrada todavía es menor que `from`.
    pub tick: f64,
    /// Desde dónde y hasta dónde suena.
    pub from: f64,
    pub to: f64,
    /// Tramo que se está repitiendo.
    pub region: Option<(i64, i64)>,
    pub playing: bool,
    /// Pulsos por segundo.
    pub rate: f64,
    /// `false` si falta aplicar una orden: la posición todavía es la de antes.
    pub settled: bool,
    wrapped: bool,
}

impl Position {
    /// La posición `seconds` después; negativo si el sonido apenas va hacia la bocina.
    pub fn after(mut self, seconds: f64) -> Self {
        if self.playing {
            self.tick += seconds * self.rate;
            // Al volver al inicio del tramo todavía se oye su final.
            if let Some((from, to)) = self.region
                && self.wrapped
                && self.tick < from as f64
            {
                self.tick += (to - from) as f64;
            }
        }
        self
    }
}

const CLICK_CHANNEL: i32 = 9;
const PREVIEW_CHANNEL: i32 = 2;
const ACOUSTIC: i32 = 25;

pub struct Renderer {
    synth: Synthesizer,
    /// El metrónomo va aparte para no pasar por el amplificador.
    clicks: Synthesizer,
    amp: Option<Amp>,
    click_buffer: [Vec<f32>; 2],
    sample_rate: f64,
    timeline: Arc<Timeline>,
    playing: bool,
    tick: f64,
    /// Dónde empezó a sonar y, si aplica, dónde debe detenerse.
    from: f64,
    until: Option<i64>,
    /// Ya regresó al inicio del tramo.
    wrapped: bool,
    next_event: usize,
    next_click: usize,
    bpm: f64,
    region: Option<(i64, i64)>,
    muted: [bool; 2],
    /// Velocidad de cada tecla activa por canal (0 = apagada).
    active: [[u8; 128]; 2],
    metronome: bool,
    volume: f32,
    program: i32,
    /// Lo que falta de la cuenta de entrada y cada cuánto hace clic.
    lead: f64,
    lead_beat: f64,
    preview: Option<(i32, f64)>,
    /// Sube cada vez que termina la pieza por sí sola.
    pub finished: u32,
}

fn synth(font: &Arc<SoundFont>, sample_rate: u32) -> Result<Synthesizer, String> {
    Synthesizer::new(font, &SynthesizerSettings::new(sample_rate as i32)).map_err(|e| e.to_string())
}

impl Renderer {
    pub fn new(font: &Arc<SoundFont>, sample_rate: u32) -> Result<Self, String> {
        let mut renderer = Self {
            synth: synth(font, sample_rate)?,
            clicks: synth(font, sample_rate)?,
            amp: None,
            click_buffer: Default::default(),
            sample_rate: sample_rate as f64,
            timeline: Arc::default(),
            playing: false,
            tick: 0.0,
            from: 0.0,
            until: None,
            wrapped: false,
            next_event: 0,
            next_click: 0,
            bpm: 80.0,
            region: None,
            muted: [false; 2],
            active: [[0; 128]; 2],
            metronome: false,
            volume: 1.0,
            program: 0,
            lead: 0.0,
            lead_beat: TPQ as f64,
            preview: None,
            finished: 0,
        };
        renderer.configure_program();
        Ok(renderer)
    }

    /// Cambia de frecuencia, por ejemplo al conectar audífonos, y sigue donde iba.
    pub fn set_sample_rate(&mut self, font: &Arc<SoundFont>, sample_rate: u32) -> Result<(), String> {
        if self.sample_rate != sample_rate as f64 {
            self.synth = synth(font, sample_rate)?;
            self.clicks = synth(font, sample_rate)?;
            self.amp = None;
            self.sample_rate = sample_rate as f64;
            self.preview = None;
            self.configure_program();
            if self.playing && self.lead <= 0.0 {
                self.replay_active();
            }
        }
        Ok(())
    }

    pub fn tick(&self) -> f64 {
        self.tick
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn position(&self) -> Position {
        Position {
            tick: self.tick - self.lead,
            from: self.from,
            to: self.until.unwrap_or(self.timeline.end) as f64,
            region: self.repeating(),
            playing: self.playing,
            rate: self.rate(),
            settled: true,
            wrapped: self.wrapped,
        }
    }

    fn repeating(&self) -> Option<(i64, i64)> {
        self.region.filter(|_| self.until.is_none())
    }

    /// Pulsos por segundo al tempo actual.
    pub fn rate(&self) -> f64 {
        self.bpm / 60.0 * TPQ as f64
    }

    fn configure_program(&mut self) {
        let program = self.program;
        for channel in [0, 1, PREVIEW_CHANNEL] {
            self.synth.process_midi_message(channel, 0xC0, program, 0);
            // El eco del sintetizador ensucia la distorsión; el amplificador pone el suyo.
            self.synth.process_midi_message(channel, 0xB0, 91, if program == ELECTRIC { 0 } else { 40 });
            // La guitarra acústica suena baja; 127 la acerca al resto.
            self.synth.process_midi_message(channel, 0xB0, 7, if program == ACOUSTIC { 127 } else { 100 });
        }
        if program != ELECTRIC {
            self.amp = None;
        } else if self.amp.is_none() {
            self.amp = Some(Amp::new(self.sample_rate as u32));
        }
    }

    fn silence(&mut self) {
        for channel in 0..2 {
            self.synth.note_off_all_channel(channel, false);
            self.active[channel as usize].fill(0);
        }
    }

    fn replay_active(&mut self) {
        for channel in 0..2 {
            if self.muted[channel] {
                continue;
            }
            for key in 0..128 {
                let velocity = self.active[channel][key];
                if velocity > 0 {
                    self.synth.note_on(channel as i32, key as i32, velocity as i32);
                }
            }
        }
    }

    /// Teclas que deben sonar justo antes de `until_event`, solo de notas que empezaron en `from` o después.
    fn wanted_active(&self, from: i64, until_event: usize) -> [[u8; 128]; 2] {
        let mut wanted = [[0u8; 128]; 2];
        let start = self.timeline.events.partition_point(|e| e.tick < from);
        if start >= until_event {
            return wanted;
        }
        for e in &self.timeline.events[start..until_event] {
            let channel = e.staff.min(1) as usize;
            let key = e.key as usize;
            if key >= 128 {
                continue;
            }
            if e.velocity == 0 {
                wanted[channel][key] = 0;
            } else if !self.muted[channel] {
                wanted[channel][key] = e.velocity;
            }
        }
        wanted
    }

    fn seek(&mut self, tick: f64) {
        self.silence();
        self.tick = tick.clamp(0.0, self.timeline.end as f64);
        (self.from, self.wrapped) = (self.tick, false);
        let at = self.tick.ceil() as i64;
        self.next_event = self.timeline.events.partition_point(|e| e.tick < at);
        self.next_click = self.timeline.clicks.partition_point(|c| c.tick < at);
    }

    pub fn apply(&mut self, command: Command) {
        match command {
            Command::Load(timeline) => {
                self.timeline = timeline;
                self.tick = self.tick.clamp(0.0, self.timeline.end as f64);
                self.from = self.from.min(self.tick);
                let at = self.tick.ceil() as i64;
                self.next_event = self.timeline.events.partition_point(|e| e.tick < at);
                self.next_click = self.timeline.clicks.partition_point(|c| c.tick < at);
                let stop = self.until.or(self.repeating().map(|r| r.1)).unwrap_or(self.timeline.end) as f64;
                if self.playing && self.lead <= 0.0 && self.tick < stop {
                    let wanted = self.wanted_active(self.from.ceil() as i64, self.next_event);
                    for channel in 0..2 {
                        for key in 0..128 {
                            let was = self.active[channel][key];
                            let now = wanted[channel][key];
                            if was > 0 && now == 0 {
                                self.synth.note_off(channel as i32, key as i32);
                            } else if was == 0 && now > 0 {
                                self.synth.note_on(channel as i32, key as i32, now as i32);
                            }
                            self.active[channel][key] = now;
                        }
                    }
                } else {
                    self.silence();
                }
            }
            Command::Play { count_in, until } => {
                self.until = until;
                let last = self.region.map_or(self.timeline.end, |r| r.1) as f64;
                if until.is_none() && self.tick >= last - 1.0 {
                    self.seek(self.region.map_or(0.0, |r| r.0 as f64));
                } else {
                    self.seek(self.tick);
                }
                // El clic dura lo mismo que un tiempo del compás donde empieza.
                let clicks = &self.timeline.clicks;
                let i = self.next_click.min(clicks.len().saturating_sub(2));
                self.lead_beat = match (clicks.get(i), clicks.get(i + 1)) {
                    (Some(a), Some(b)) if b.tick > a.tick => (b.tick - a.tick) as f64,
                    _ => TPQ as f64,
                };
                self.lead = self.lead_beat * count_in as f64;
                self.playing = self.timeline.end > 0;
            }
            Command::Pause => {
                self.playing = false;
                self.lead = 0.0;
                self.until = None;
                self.seek(self.tick);
            }
            Command::Seek(tick) => {
                self.lead = 0.0;
                self.until = None;
                self.seek(tick as f64);
            }
            Command::Tempo(bpm) => self.bpm = bpm.clamp(5.0, 600.0),
            Command::Program(program) => {
                if program == self.program {
                    return;
                }
                self.program = program;
                for channel in 0..2 {
                    self.synth.note_off_all_channel(channel, false);
                }
                self.configure_program();
                if self.playing && self.lead <= 0.0 {
                    self.replay_active();
                }
            }
            Command::Loop(region) => {
                self.region = region.filter(|r| r.1 > r.0);
                if let Some((from, to)) = self.region
                    && !(from as f64..to as f64).contains(&self.tick)
                {
                    self.seek(from as f64);
                }
            }
            Command::Mute { staff, muted } => {
                let staff = staff.min(1);
                self.muted[staff as usize] = muted;
                if muted {
                    self.synth.note_off_all_channel(staff as i32, false);
                    self.active[staff as usize].fill(0);
                }
            }
            Command::Metronome(on) => self.metronome = on,
            Command::Volume(volume) => self.volume = volume.clamp(0.0, 1.0),
            Command::Preview(key) => {
                if let Some((old, _)) = self.preview.take() {
                    self.synth.note_off(PREVIEW_CHANNEL, old);
                }
                self.synth.note_on(PREVIEW_CHANNEL, key as i32, 90);
                self.preview = Some((key as i32, 0.5 * self.sample_rate));
            }
        }
    }

    fn click(&mut self, strong: bool) {
        self.clicks.note_on(CLICK_CHANNEL, if strong { 76 } else { 77 }, if strong { 120 } else { 90 });
    }

    fn fire(&mut self) {
        let now = self.tick + 1e-6;
        let timeline = self.timeline.clone();
        while let Some(e) = timeline.events.get(self.next_event).filter(|e| e.tick as f64 <= now) {
            let channel = e.staff.min(1) as usize;
            let key = e.key as usize;
            if e.velocity == 0 {
                self.synth.note_off(channel as i32, e.key as i32);
                if key < 128 {
                    self.active[channel][key] = 0;
                }
            } else if !self.muted[channel] {
                self.synth.note_on(channel as i32, e.key as i32, e.velocity as i32);
                if key < 128 {
                    self.active[channel][key] = e.velocity;
                }
            }
            self.next_event += 1;
        }
        while let Some(c) = timeline.clicks.get(self.next_click).filter(|c| c.tick as f64 <= now) {
            if self.metronome {
                self.click(c.strong);
            }
            self.next_click += 1;
        }
    }

    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut done = 0;
        while done < left.len() {
            let mut frames = (left.len() - done) as f64;
            let per_frame = self.rate() / self.sample_rate;
            if self.playing && self.lead > 0.0 {
                // Cuenta de entrada: un clic en cada tiempo exacto.
                let beats_left = self.lead / self.lead_beat;
                let whole = beats_left.round();
                if (beats_left - whole).abs() * self.lead_beat < per_frame / 2.0 {
                    self.lead = whole * self.lead_beat;
                    self.click(false);
                    frames = frames.min((self.lead_beat / per_frame).round());
                } else {
                    frames = frames.min(((self.lead - beats_left.floor() * self.lead_beat) / per_frame).round());
                }
                frames = frames.max(1.0);
                self.lead -= frames * per_frame;
                if self.lead < per_frame / 2.0 {
                    self.lead = 0.0;
                }
            } else if self.playing {
                let region = self.repeating();
                let stop = self.until.or(region.map(|r| r.1)).unwrap_or(self.timeline.end) as f64;
                if self.tick >= stop - per_frame / 2.0 {
                    match region {
                        Some((from, _)) => {
                            self.seek(from as f64);
                            self.wrapped = true;
                        }
                        None => {
                            self.playing = false;
                            if self.until.take().is_none() {
                                self.finished += 1;
                            }
                            self.silence();
                            continue;
                        }
                    }
                }
                self.fire();
                // Avanza justo hasta el siguiente evento para no perder precisión.
                let next = [
                    self.timeline.events.get(self.next_event).map(|e| e.tick as f64),
                    self.timeline.clicks.get(self.next_click).map(|c| c.tick as f64),
                    Some(stop),
                ]
                .into_iter()
                .flatten()
                .fold(f64::MAX, f64::min);
                frames = frames.min(((next - self.tick) / per_frame).ceil()).max(1.0);
                self.tick += frames * per_frame;
            }
            if let Some((key, remaining)) = self.preview {
                if remaining <= 0.0 {
                    self.synth.note_off(PREVIEW_CHANNEL, key);
                    self.preview = None;
                } else {
                    self.preview = Some((key, remaining - frames));
                }
            }
            let end = done + frames as usize;
            let (left, right) = (&mut left[done..end], &mut right[done..end]);
            self.synth.render(left, right);
            if let Some(amp) = &mut self.amp {
                amp.process(left, right);
            }
            let [click_left, click_right] = &mut self.click_buffer;
            if click_left.len() < left.len() {
                click_left.resize(left.len(), 0.0);
                click_right.resize(left.len(), 0.0);
            }
            let (click_left, click_right) = (&mut click_left[..left.len()], &mut click_right[..left.len()]);
            self.clicks.render(click_left, click_right);
            left.iter_mut().zip(click_left).for_each(|(s, c)| *s += *c);
            right.iter_mut().zip(click_right).for_each(|(s, c)| *s += *c);
            done = end;
        }
        for s in left.iter_mut().chain(right.iter_mut()) {
            // Limita suave: los acordes fuertes no deben tronar.
            *s = (*s * self.volume * 5.0).tanh();
        }
    }
}
