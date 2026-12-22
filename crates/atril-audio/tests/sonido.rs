//! Pruebas sin bocinas: se genera el audio y se mide.

use atril_audio::{Command, INSTRUMENTS, Renderer};
use atril_core::{TPQ, timeline};
use std::sync::{Arc, OnceLock};

const RATE: u32 = 44100;

fn font() -> &'static Arc<rustysynth::SoundFont> {
    static FONT: OnceLock<Arc<rustysynth::SoundFont>> = OnceLock::new();
    FONT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/GeneralUser-GS.sf2");
        Arc::new(rustysynth::SoundFont::new(&mut std::fs::File::open(path).unwrap()).unwrap())
    })
}

/// Melodía de 120 tiempos con acordes acentuados, como una pieza de violín. Empieza con un re5 de dos tiempos.
fn melody() -> Arc<timeline::Timeline> {
    let keys = [74, 76, 78, 79, 81, 79, 78, 76];
    let mut events = Vec::new();
    let mut note = |from: i64, to: i64, key: u8, velocity: u8| {
        events.push(timeline::Event { tick: from, velocity, key, staff: 0 });
        events.push(timeline::Event { tick: to, velocity: 0, key, staff: 0 });
    };
    note(0, 2 * TPQ, 74, 90);
    for beat in 2..120 {
        let (from, to) = (beat * TPQ, (beat + 1) * TPQ);
        note(from, to, keys[beat as usize % keys.len()], 90);
        if beat % 4 == 0 {
            [57, 62, 66].map(|key| note(from, to, key, 106));
        }
    }
    events.sort_by_key(|e| (e.tick, e.velocity));
    let clicks = (0..120).map(|beat| timeline::Click { tick: beat * TPQ, strong: beat % 3 == 0 }).collect();
    Arc::new(timeline::Timeline { events, clicks, end: 120 * TPQ, ..Default::default() })
}

fn renderer(program: i32) -> Renderer {
    let mut r = Renderer::new(font(), RATE).unwrap();
    r.apply(Command::Load(melody()));
    r.apply(Command::Tempo(60.0));
    r.apply(Command::Program(program));
    r
}

fn render(r: &mut Renderer, seconds: f64) -> Vec<f32> {
    let n = (RATE as f64 * seconds) as usize;
    let (mut l, mut rr) = (vec![0.0; n], vec![0.0; n]);
    for (a, b) in l.chunks_mut(480).zip(rr.chunks_mut(480)) {
        r.render(a, b);
    }
    l
}

fn rms(s: &[f32]) -> f32 {
    (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt()
}

/// Energía en una frecuencia (Goertzel).
fn energy(s: &[f32], hz: f64) -> f64 {
    let k = 2.0 * (2.0 * std::f64::consts::PI * hz / RATE as f64).cos();
    let (mut a, mut b) = (0.0, 0.0);
    for v in s {
        (a, b) = (*v as f64 + k * a - b, a);
    }
    a * a + b * b - k * a * b
}

#[test]
fn every_instrument_plays_the_right_note() {
    for (name, program, _) in INSTRUMENTS {
        let mut r = renderer(program);
        r.apply(Command::Play { count_in: 0, until: None });
        let s = render(&mut r, 0.8);
        assert!(rms(&s) > 0.005, "{name} no suena");
        // re5 = 587.33 Hz contra sus vecinas
        let s = &s[8000..30000];
        let (right, low, high) = (energy(s, 587.33), energy(s, 554.37), energy(s, 622.25));
        assert!(right > 5.0 * low && right > 5.0 * high, "{name}: {right} {low} {high}");
    }
}

#[test]
fn time_is_exact() {
    let mut r = renderer(40);
    r.apply(Command::Play { count_in: 0, until: None });
    render(&mut r, 10.0);
    assert!((r.tick() - 10.0 * TPQ as f64).abs() < 10.0, "{}", r.tick());
    // Cambiar la velocidad a media pieza no mueve la posición.
    r.apply(Command::Tempo(120.0));
    render(&mut r, 5.0);
    assert!((r.tick() - 20.0 * TPQ as f64).abs() < 20.0, "{}", r.tick());
}

#[test]
fn count_in_waits_a_measure() {
    let mut r = renderer(40);
    r.apply(Command::Play { count_in: 3, until: None });
    let s = render(&mut r, 2.9);
    // Falta una décima de segundo para que empiece la música.
    let p = r.position();
    assert!((p.tick + 0.1 * TPQ as f64).abs() < 10.0 && p.from == 0.0 && p.playing, "{p:?}");
    // Un clic al inicio de cada tiempo.
    for beat in 0..3 {
        let at = beat * RATE as usize;
        assert!(rms(&s[at..at + 4000]) > 3.0 * rms(&s[at + 25000..at + 35000]), "clic {beat}");
    }
    render(&mut r, 1.1);
    assert!((r.tick() - TPQ as f64).abs() < 10.0, "{}", r.tick());
}

#[test]
fn loops_and_stops() {
    let q = TPQ;
    let mut r = renderer(40);
    r.apply(Command::Loop(Some((3 * q, 6 * q))));
    r.apply(Command::Play { count_in: 0, until: None });
    render(&mut r, 7.5); // dos vueltas y media
    assert!((r.tick() - 4.5 * q as f64).abs() < 20.0, "{}", r.tick());
    r.apply(Command::Loop(None));
    r.apply(Command::Tempo(600.0));
    render(&mut r, 14.0);
    assert!(!r.playing());
    assert_eq!(r.finished, 1);
}

/// Oír un compás se detiene justo al final, aunque haya un tramo, y no deja nada pendiente.
#[test]
fn hears_a_single_measure() {
    let q = TPQ;
    for region in [None, Some((8 * q, 12 * q))] {
        let mut r = renderer(40);
        r.apply(Command::Loop(region));
        let hear = |r: &mut Renderer| {
            r.apply(Command::Seek(2 * q));
            r.apply(Command::Play { count_in: 0, until: Some(4 * q) });
        };
        hear(&mut r);
        render(&mut r, 1.0);
        assert_eq!((r.position().to, r.position().region), (4.0 * q as f64, None));
        render(&mut r, 2.0);
        assert!(!r.playing());
        assert!((r.tick() - 4.0 * q as f64).abs() < 1.0, "{}", r.tick());
        assert_eq!(r.finished, 0);
        // Si se pausa a la mitad, tocar después sigue de largo.
        hear(&mut r);
        render(&mut r, 1.0);
        r.apply(Command::Pause);
        r.apply(Command::Play { count_in: 0, until: None });
        render(&mut r, 3.0);
        assert!(r.playing());
        assert!((r.tick() - 6.0 * q as f64).abs() < 20.0, "{}", r.tick());
    }
}

/// La línea sigue al sonido que sale de la bocina, no al que apenas se genera.
#[test]
fn position_follows_the_speaker() {
    let q = TPQ as f64;
    let mut r = renderer(40);
    r.apply(Command::Loop(Some((3 * TPQ, 6 * TPQ))));
    r.apply(Command::Play { count_in: 0, until: None });
    // Recién empezado, no se adelanta ni aparece al final del tramo.
    let p = r.position().after(-0.1);
    assert!((p.tick - 2.9 * q).abs() < 1.0 && p.from == 3.0 * q, "{p:?}");
    // Recién repetido, todavía se oye el final.
    render(&mut r, 3.05);
    let p = r.position().after(-0.1);
    assert!((p.tick - 5.95 * q).abs() < 20.0, "{p:?}");
}

#[test]
fn keeps_playing_on_other_speakers() {
    let mut r = renderer(40);
    let region = (0, 8 * TPQ);
    r.apply(Command::Loop(Some(region)));
    r.apply(Command::Play { count_in: 0, until: None });
    render(&mut r, 2.0);
    // Unos audífonos a otra frecuencia: misma pieza, mismo punto y mismo tramo.
    r.set_sample_rate(font(), 48000).unwrap();
    assert!(r.playing());
    assert_eq!(r.position().region, Some(region));
    assert!((r.tick() - 2.0 * TPQ as f64).abs() < 10.0, "{}", r.tick());
    let (mut left, mut right) = (vec![0.0; 48000], vec![0.0; 48000]);
    r.render(&mut left, &mut right);
    assert!(rms(&left) > 0.005, "se quedó mudo");
    assert!((r.tick() - 3.0 * TPQ as f64).abs() < 10.0, "{}", r.tick());
    // Y con el mismo instrumento: idéntico a empezar ahí con esa frecuencia.
    let mut fresh = Renderer::new(font(), 48000).unwrap();
    fresh.apply(Command::Program(40));
    let mut moved = renderer(40);
    moved.set_sample_rate(font(), 48000).unwrap();
    for r in [&mut fresh, &mut moved] {
        r.apply(Command::Preview(74));
    }
    let (mut a, mut b, mut skip) = (vec![0.0; 24000], vec![0.0; 24000], vec![0.0; 24000]);
    fresh.render(&mut a, &mut skip);
    moved.render(&mut b, &mut skip);
    assert!(rms(&a) > 0.001 && a == b, "cambió de instrumento");
}

#[test]
fn muted_hand_is_silent() {
    let mut r = renderer(0);
    r.apply(Command::Mute { staff: 0, muted: true });
    r.apply(Command::Play { count_in: 0, until: None });
    assert!(rms(&render(&mut r, 2.0)) < 1e-4);
    r.apply(Command::Mute { staff: 0, muted: false });
    assert!(rms(&render(&mut r, 2.0)) > 0.005);
}

/// Pausar corta el sonido en menos de un segundo.
#[test]
fn pause_goes_quiet() {
    let mut r = renderer(40);
    r.apply(Command::Play { count_in: 0, until: None });
    render(&mut r, 1.5);
    r.apply(Command::Pause);
    let at = r.tick();
    let s = render(&mut r, 2.0);
    assert!(rms(&s[RATE as usize..]) < 0.01);
    assert_eq!(r.tick(), at);
}

/// Debe sobrar tiempo de cómputo o habría cortes.
#[test]
fn renders_much_faster_than_real_time() {
    let mut r = renderer(0);
    r.apply(Command::Play { count_in: 0, until: None });
    let start = std::time::Instant::now();
    render(&mut r, 20.0);
    let spent = start.elapsed().as_secs_f64();
    println!("20 s de audio en {spent:.3} s");
    assert!(spent < 5.0);
}

#[test]
fn every_instrument_is_loud_enough() {
    for (name, program, _) in INSTRUMENTS {
        let mut r = renderer(program);
        r.apply(Command::Play { count_in: 0, until: None });
        let peak = render(&mut r, 15.0).iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((0.15..0.95).contains(&peak), "{name}: {peak}");
    }
}

/// La eléctrica sostiene la nota y trae los armónicos de la distorsión; la acústica se apaga.
#[test]
fn electric_guitar_sings_and_acoustic_decays() {
    let held = |name: &str| {
        let program = INSTRUMENTS.iter().find(|i| i.0 == name).unwrap().1;
        let end = 8 * TPQ;
        let events = [(0, 95), (end, 0)].map(|(tick, velocity)| timeline::Event { tick, velocity, key: 64, staff: 0 });
        let mut r = Renderer::new(font(), RATE).unwrap();
        r.apply(Command::Load(Arc::new(timeline::Timeline { events: events.to_vec(), end, ..Default::default() })));
        r.apply(Command::Tempo(120.0));
        r.apply(Command::Program(program));
        r.apply(Command::Play { count_in: 0, until: None });
        let s = render(&mut r, 6.0);
        let at = |t: f64| &s[(t * RATE as f64) as usize..((t + 0.4) * RATE as f64) as usize];
        let bright: f64 = (4..9).map(|k| energy(at(1.5), 329.63 * k as f64)).sum::<f64>() / energy(at(1.5), 329.63);
        assert!(rms(at(5.5)) < 0.002, "{name} zumba al soltar: {}", rms(at(5.5)));
        (rms(at(2.0)) / rms(at(0.3)), bright)
    };
    let (electric, acoustic) = (held("guitarra-electrica"), held("guitarra-acustica"));
    println!("eléctrica {electric:?}, acústica {acoustic:?}");
    assert!(electric.0 > 0.6 && electric.0 > 2.0 * acoustic.0, "{electric:?} {acoustic:?}");
    assert!(electric.1 > 10.0 * acoustic.1, "{electric:?} {acoustic:?}");
}

/// El metrónomo se oye igual con cualquier instrumento.
#[test]
fn metronome_skips_the_amplifier() {
    let clicks = |program| {
        let mut r = Renderer::new(font(), RATE).unwrap();
        let clicks = vec![timeline::Click { tick: 0, strong: true }];
        r.apply(Command::Load(Arc::new(timeline::Timeline { clicks, end: 2 * TPQ, ..Default::default() })));
        r.apply(Command::Program(program));
        r.apply(Command::Metronome(true));
        r.apply(Command::Play { count_in: 0, until: None });
        render(&mut r, 0.5)
    };
    let electric = INSTRUMENTS.iter().find(|i| i.0 == "guitarra-electrica").unwrap().1;
    let (a, b) = (clicks(0), clicks(electric));
    assert!(rms(&a) > 0.005);
    assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-3));
}
