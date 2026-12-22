//! Genera un WAV para oír un instrumento sin abrir la app.
//! Uso: cargo run --release -p atril-audio --example escuchar -- <programa MIDI> <salida.wav>

use atril_audio::{Command, Renderer};
use atril_core::{TPQ, timeline::{Event, Timeline}};
use std::sync::Arc;

const RATE: u32 = 44100;

fn main() {
    let mut args = std::env::args().skip(1);
    let program: i32 = args.next().and_then(|a| a.parse().ok()).expect("falta el programa");
    let out = args.next().expect("falta la salida");
    // Riff de quintas, melodía con notas largas y acorde final. (inicio, duración, notas) en negras.
    let score: &[(f64, f64, &[u8])] = &[
        (0.0, 0.9, &[40, 47, 52]), (1.0, 0.4, &[40, 47, 52]), (1.5, 0.4, &[43, 50, 55]), (2.0, 0.9, &[45, 52, 57]),
        (3.0, 0.4, &[43, 50, 55]), (3.5, 0.4, &[40, 47, 52]), (4.0, 1.9, &[38, 45, 50]), (6.0, 1.9, &[40, 47, 52]),
        (8.0, 1.0, &[64]), (9.0, 0.5, &[67]), (9.5, 0.5, &[69]), (10.0, 2.0, &[71]), (12.0, 0.5, &[69]),
        (12.5, 0.5, &[67]), (13.0, 1.0, &[69]), (14.0, 4.0, &[64]), (18.0, 3.0, &[52, 56, 59, 64]),
    ];
    let mut events: Vec<Event> = Vec::new();
    for (start, length, keys) in score {
        for &key in *keys {
            let at = |t: f64| (t * TPQ as f64) as i64;
            events.push(Event { tick: at(*start), key, velocity: 95, staff: 0 });
            events.push(Event { tick: at(start + length), key, velocity: 0, staff: 0 });
        }
    }
    events.sort_by_key(|e| (e.tick, e.velocity));
    let timeline = Timeline { events, end: 22 * TPQ, ..Default::default() };
    let font = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/GeneralUser-GS.sf2");
    let font = Arc::new(rustysynth::SoundFont::new(&mut std::fs::File::open(font).unwrap()).unwrap());
    let mut r = Renderer::new(&font, RATE).unwrap();
    for command in [Command::Load(Arc::new(timeline)), Command::Tempo(110.0), Command::Program(program),
        Command::Play { count_in: 0, until: None }]
    {
        r.apply(command);
    }
    let n = RATE as usize * 13;
    let (mut left, mut right) = (vec![0f32; n], vec![0f32; n]);
    for (a, b) in left.chunks_mut(480).zip(right.chunks_mut(480)) {
        r.render(a, b);
    }
    let data: Vec<u8> =
        left.iter().zip(&right).flat_map(|(l, r)| [*l, *r]).flat_map(|s| ((s * 32000.0) as i16).to_le_bytes()).collect();
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 4).to_le_bytes());
    wav.extend(b"\x04\0\x10\0data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    std::fs::write(out, wav).unwrap();
}
