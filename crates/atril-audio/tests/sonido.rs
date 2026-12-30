//! Pruebas sin bocinas: se genera el audio y se mide.

use atril_audio::{Command, INSTRUMENTS, Renderer};
use atril_core::{TPQ, timeline};
use std::sync::{Arc, OnceLock};

const RATE: u32 = 44100;

fn font() -> &'static Arc<rustysynth::SoundFont> {
    static FONT: OnceLock<Arc<rustysynth::SoundFont>> = OnceLock::new();
    FONT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/GeneralUser-GS.sf2");
        atril_audio::load_font(path).unwrap()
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

/// Cambiar de la eléctrica con amplificador (27) a la del banco (30) quita el amplificador; ambas suenan distinto.
#[test]
fn switching_electric_guitars_drops_the_amplifier() {
    let program = |name| INSTRUMENTS.iter().find(|i| i.0 == name).unwrap().1;
    let (atril, bank) = (program("guitarra-electrica"), program("guitarra-electrica-banco"));
    assert_eq!((atril, bank), (27, 30));
    let play = |mut r: Renderer| {
        r.apply(Command::Play { count_in: 0, until: None });
        render(&mut r, 1.0)
    };
    let mut switched = renderer(atril);
    switched.apply(Command::Program(bank));
    let (a, b, c) = (play(renderer(atril)), play(renderer(bank)), play(switched));
    assert!(rms(&a) > 0.005 && rms(&b) > 0.005);
    assert_eq!(c, b, "el amplificador siguió activo al cambiar de 27 a 30");
    let diff = rms(&a.iter().zip(&b).map(|(x, y)| x - y).collect::<Vec<_>>());
    assert!(diff > 0.01, "las dos eléctricas suenan igual: {diff}");
}

fn sustained_timeline(key: u8, beats: i64, velocity: u8) -> Arc<timeline::Timeline> {
    let end = beats * TPQ;
    let events = vec![
        timeline::Event { tick: 0, velocity, key, staff: 0 },
        timeline::Event { tick: end, velocity: 0, key, staff: 0 },
    ];
    Arc::new(timeline::Timeline { events, end, ..Default::default() })
}

/// El violín agudo queda afinado a menos de 12 cents tras corregir el SoundFont en memoria.
#[test]
fn high_violin_is_in_tune() {
    let measure_cents = |key: u8| {
        let mut r = Renderer::new(font(), RATE).unwrap();
        r.apply(Command::Load(sustained_timeline(key, 3, 95)));
        r.apply(Command::Tempo(60.0));
        r.apply(Command::Program(40));
        r.apply(Command::Play { count_in: 0, until: None });
        let s = render(&mut r, 2.5);
        let target = 440.0 * 2f64.powf((key as f64 - 69.0) / 12.0);
        let period = RATE as f64 / target;
        let lo = (period * 0.85).floor().max(2.0) as usize;
        let hi = (period * 1.15).ceil() as usize;
        // Autocorrelación en ventanas cortas (~40 ms) con interpolación parabólica: promedia el vibrato.
        let win = RATE as usize / 25;
        let step = win / 2;
        let body = &s[(RATE as usize / 2)..(RATE as usize * 2)];
        let (mut sum, mut count) = (0.0, 0usize);
        for start in (0..body.len() - win).step_by(step) {
            let seg = &body[start..start + win];
            let ac = |lag: usize| -> f64 {
                seg[..win - hi].iter().zip(&seg[lag..lag + win - hi]).map(|(a, b)| *a as f64 * *b as f64).sum()
            };
            let values: Vec<f64> = (lo..=hi).map(ac).collect();
            let Some((bi, _)) = values
                .iter()
                .enumerate()
                .skip(1)
                .take(values.len().saturating_sub(2))
                .max_by(|a, b| a.1.total_cmp(b.1))
            else {
                continue;
            };
            let (y0, y1, y2) = (values[bi - 1], values[bi], values[bi + 1]);
            let denom = y0 - 2.0 * y1 + y2;
            let frac = if denom.abs() > 1e-12 { 0.5 * (y0 - y2) / denom } else { 0.0 };
            let hz = RATE as f64 / ((lo + bi) as f64 + frac);
            sum += 1200.0 * (hz / target).log2();
            count += 1;
        }
        sum / count as f64
    };
    for key in [78u8, 83, 87, 92] {
        let cents = measure_cents(key);
        assert!(cents.abs() < 12.0, "violín tecla {key} desafinada: {cents:+.1} cents");
    }
}

/// `load_font` devuelve error y nunca entra en pánico con archivos inválidos o truncados.
#[test]
fn load_font_rejects_invalid_files() {
    let dir = std::env::temp_dir().join(format!("atril-font-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert!(atril_audio::load_font(dir.join("no-existe.sf2")).is_err());

    let cases: [&[u8]; 4] = [
        b"",
        b"basura cualquiera",
        b"RIFF\xff\xff\xff\xffsfbkLIST\xff\xff\xff\xffpdta",
        b"RIFF\x18\x00\x00\x00sfbkLIST\x0c\x00\x00\x00pdtashdr\x2e\x00\x00\x00",
    ];
    for (i, bytes) in cases.iter().enumerate() {
        let p = dir.join(format!("bad-{i}.sf2"));
        std::fs::write(&p, bytes).unwrap();
        assert!(atril_audio::load_font(&p).is_err(), "caso {i}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Cambiar instrumento, recargar línea o cambiar frecuencia mientras suena mantiene las notas activas sin pegarlas.
#[test]
fn live_reload_program_and_rate_keep_active_notes() {
    let d5 = sustained_timeline(74, 4, 95);
    let d4 = sustained_timeline(62, 4, 95);

    // 1. Load en medio de una nota la mantiene sonando; si empezó antes de `from` o está muteada, no suena.
    let mut r = Renderer::new(font(), RATE).unwrap();
    r.apply(Command::Load(d5.clone()));
    r.apply(Command::Tempo(60.0));
    r.apply(Command::Program(40));
    r.apply(Command::Play { count_in: 0, until: None });
    render(&mut r, 1.0);
    r.apply(Command::Load(d5.clone()));
    let after_load = render(&mut r, 0.5);
    assert!(rms(&after_load) > 0.01, "Load cortó la nota activa: {}", rms(&after_load));

    // Nota iniciada antes de `from`: Load no debe encenderla.
    let mut late = Renderer::new(font(), RATE).unwrap();
    late.apply(Command::Load(d5.clone()));
    late.apply(Command::Tempo(60.0));
    late.apply(Command::Program(40));
    late.apply(Command::Seek(TPQ));
    late.apply(Command::Play { count_in: 0, until: None });
    render(&mut late, 0.2);
    late.apply(Command::Load(d5.clone()));
    assert!(rms(&render(&mut late, 0.4)) < 1e-4, "Load encendió una nota anterior a from");

    // Mano silenciada: Load respeta mute.
    let mut muted = Renderer::new(font(), RATE).unwrap();
    muted.apply(Command::Load(d5.clone()));
    muted.apply(Command::Tempo(60.0));
    muted.apply(Command::Program(40));
    muted.apply(Command::Mute { staff: 0, muted: true });
    muted.apply(Command::Play { count_in: 0, until: None });
    render(&mut muted, 0.5);
    muted.apply(Command::Load(d5.clone()));
    assert!(rms(&render(&mut muted, 0.4)) < 1e-4, "Load ignoró mute");

    // 2. Program igual no interrumpe; Program distinto vuelve a tocar con el nuevo sonido.
    let mut untouched = Renderer::new(font(), RATE).unwrap();
    let mut same_prog = Renderer::new(font(), RATE).unwrap();
    for x in [&mut untouched, &mut same_prog] {
        x.apply(Command::Load(d5.clone()));
        x.apply(Command::Tempo(60.0));
        x.apply(Command::Program(0));
        x.apply(Command::Play { count_in: 0, until: None });
        render(x, 0.8);
    }
    same_prog.apply(Command::Program(0));
    assert_eq!(render(&mut untouched, 0.5), render(&mut same_prog, 0.5), "mismo programa re-disparó la nota");

    let mut changed = Renderer::new(font(), RATE).unwrap();
    changed.apply(Command::Load(d5.clone()));
    changed.apply(Command::Tempo(60.0));
    changed.apply(Command::Program(0));
    changed.apply(Command::Play { count_in: 0, until: None });
    render(&mut changed, 0.8);
    changed.apply(Command::Program(40));
    let swapped = render(&mut changed, 0.6);
    assert!(rms(&swapped) > 0.01, "cambiar programa dejó silencio");
    let diff = rms(&swapped.iter().zip(render(&mut untouched, 0.6)).map(|(a, b)| a - b).collect::<Vec<_>>());
    assert!(diff > 0.01, "cambiar programa no cambió el sonido");

    // 3. Secuencia de src-tauri (Program -> Tempo -> Load) con cambio de transposición: suena la octava nueva y nada queda pegado.
    let mut switched = Renderer::new(font(), RATE).unwrap();
    switched.apply(Command::Load(d5.clone()));
    switched.apply(Command::Tempo(60.0));
    switched.apply(Command::Program(40));
    switched.apply(Command::Play { count_in: 0, until: None });
    render(&mut switched, 1.0);
    switched.apply(Command::Program(25));
    switched.apply(Command::Tempo(60.0));
    switched.apply(Command::Load(d4.clone()));
    let mid = render(&mut switched, 0.8);
    let win = &mid[4000..28000];
    assert!(energy(win, 293.66) > 3.0 * energy(win, 587.33), "no sonó la octava transpuesta");
    // Al pasar el final de la nota (4 s) debe callar por completo (sin tecla 74 pegada).
    render(&mut switched, 2.5);
    let tail = render(&mut switched, 1.5);
    assert!(rms(&tail[RATE as usize / 2..]) < 0.002, "quedó una nota pegada: {}", rms(&tail[RATE as usize / 2..]));

    // 4. set_sample_rate en medio de una nota sostenida la mantiene sonando.
    let mut moved = Renderer::new(font(), RATE).unwrap();
    moved.apply(Command::Load(d5.clone()));
    moved.apply(Command::Tempo(60.0));
    moved.apply(Command::Program(40));
    moved.apply(Command::Play { count_in: 0, until: None });
    render(&mut moved, 1.0);
    moved.set_sample_rate(font(), 48000).unwrap();
    let (mut l, mut rr) = (vec![0.0; 24000], vec![0.0; 24000]);
    moved.render(&mut l, &mut rr);
    assert!(rms(&l) > 0.01, "set_sample_rate dejó silencio: {}", rms(&l));

    // 5. En pausa, Program y Load no deben producir sonido.
    let mut paused = Renderer::new(font(), RATE).unwrap();
    paused.apply(Command::Load(d5.clone()));
    paused.apply(Command::Tempo(60.0));
    paused.apply(Command::Program(40));
    paused.apply(Command::Play { count_in: 0, until: None });
    render(&mut paused, 0.5);
    paused.apply(Command::Pause);
    render(&mut paused, 1.0);
    paused.apply(Command::Program(0));
    paused.apply(Command::Load(d5.clone()));
    assert!(rms(&render(&mut paused, 0.5)) < 1e-3, "sonó estando en pausa");

    // 6. Durante la cuenta de entrada, Load no enciende notas antes de tiempo.
    let mut counting = Renderer::new(font(), RATE).unwrap();
    counting.apply(Command::Load(d5.clone()));
    counting.apply(Command::Tempo(60.0));
    counting.apply(Command::Program(40));
    counting.apply(Command::Play { count_in: 2, until: None });
    render(&mut counting, 0.4);
    counting.apply(Command::Load(d5));
    let during_count = render(&mut counting, 0.4);
    assert!(rms(&during_count) < 1e-3, "Load sonó durante la cuenta de entrada: {}", rms(&during_count));
}

/// La guitarra acústica (25) sube su volumen MIDI (CC7 = 127) y los demás quedan en 100.
#[test]
fn acoustic_guitar_uses_full_channel_volume() {
    // Compara contra el sintetizador sin el empuje de CC7 (por defecto 100): debe sonar más fuerte.
    let mut raw = rustysynth::Synthesizer::new(font(), &rustysynth::SynthesizerSettings::new(RATE as i32)).unwrap();
    raw.process_midi_message(0, 0xC0, 25, 0);
    raw.process_midi_message(0, 0xB0, 91, 40);
    raw.note_on(0, 64, 90);
    let (mut rl, mut rr) = (vec![0.0f32; 22050], vec![0.0f32; 22050]);
    raw.render(&mut rl, &mut rr);
    for s in &mut rl {
        *s = (*s * 5.0).tanh();
    }

    // Misma nota en canal 0 y en vista previa desde Renderer.
    let mut played = Renderer::new(font(), RATE).unwrap();
    played.apply(Command::Load(sustained_timeline(64, 2, 90)));
    played.apply(Command::Tempo(60.0));
    played.apply(Command::Program(25));
    played.apply(Command::Play { count_in: 0, until: None });
    let ch0 = render(&mut played, 0.5);

    let mut preview = Renderer::new(font(), RATE).unwrap();
    preview.apply(Command::Program(25));
    preview.apply(Command::Preview(64));
    let prev = render(&mut preview, 0.5);

    let base_rms = rms(&rl);
    assert!(rms(&ch0) > base_rms * 1.3, "canal 0 sin CC7=127: {} vs {base_rms}", rms(&ch0));
    assert!(rms(&prev) > base_rms * 1.3, "preview sin CC7=127: {} vs {base_rms}", rms(&prev));

    // Al cambiar de 25 a otro instrumento, CC7 regresa a 100 (idéntico a nunca haber pasado por 25).
    let mut back = renderer(25);
    back.apply(Command::Program(0));
    back.apply(Command::Play { count_in: 0, until: None });
    let mut direct = renderer(0);
    direct.apply(Command::Play { count_in: 0, until: None });
    assert_eq!(render(&mut back, 0.5), render(&mut direct, 0.5), "CC7 no volvió a 100");
}
