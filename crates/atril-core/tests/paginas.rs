//! Pruebas con las páginas reales leídas por homr.
//!
//! Solo las de Brahms están en el repo. Las demás tienen derechos de autor y viven
//! en `data/privado/`; sin ellas, sus pruebas se saltan.

use atril_core::{check, edit, musicxml, snap, timeline, *};

fn base(name: &str) -> Option<String> {
    ["", "privado/"]
        .map(|folder| format!("{}/tests/data/{folder}{name}", env!("CARGO_MANIFEST_DIR")))
        .into_iter()
        .find(|base| std::path::Path::new(&format!("{base}.json")).exists())
}

fn available() -> impl Iterator<Item = &'static str> {
    ALL.into_iter().filter(|name| base(name).is_some())
}

macro_rules! needs {
    ($name:expr) => {
        if base($name).is_none() {
            eprintln!("sin {}: prueba saltada", $name);
            return;
        }
    };
}

fn load(name: &str) -> (Page, snap::Geometry) {
    let base = base(name).unwrap();
    let mut page = musicxml::parse(&std::fs::read_to_string(format!("{base}.musicxml")).unwrap()).unwrap();
    let geometry: snap::Geometry =
        serde_json::from_str(&std::fs::read_to_string(format!("{base}.json")).unwrap()).unwrap();
    check::normalize(&mut page, true);
    snap::snap(&mut page, &geometry);
    (page, geometry)
}

const ALL: [&str; 9] =
    ["foto21", "allemande", "kreisler01", "kreisler05", "kreisler14", "brahms05", "brahms07", "brahms17", "brahms51"];

fn options(part: usize) -> timeline::Options {
    timeline::Options { part, repeats: true, transpose: 0, bpm: 80.0 }
}

#[test]
fn notes_land_on_noteheads() {
    for name in available() {
        let (page, geometry) = load(name);
        let notes: Vec<_> = page.notes.iter().filter(|n| n.pitch.is_some()).collect();
        let on_head = notes
            .iter()
            .filter(|n| geometry.heads.iter().any(|h| (h[0] - n.x).abs() < h[2] && (h[1] - n.y).abs() < h[3]))
            .count();
        let share = on_head as f32 / notes.len() as f32;
        println!("{name}: {on_head}/{} sobre una cabeza", notes.len());
        assert!(share > 0.85, "{name}: {share}");
    }
}

#[test]
fn cursor_always_advances() {
    for name in available() {
        let (page, _) = load(name);
        for part in 0..page.parts.len() {
            let t = timeline::build(&[&page], options(part));
            assert!(t.end > 0);
            let mut back = 0;
            for w in t.cursor.windows(2) {
                assert!(w[0].tick <= w[1].tick, "{name}: tiempo");
                if w[0].system == w[1].system && w[1].x < w[0].x - 1.0 {
                    back += 1;
                }
            }
            assert!(back <= 6, "{name} parte {part}: {back} retrocesos");
            let bounds = page.measures.windows(2).filter(|m| m[0].system == m[1].system);
            for m in bounds {
                assert!(m[0].x0 <= m[0].x1 && m[0].x1 <= m[1].x1, "{name}: compases {m:?}");
            }
        }
    }
}

#[test]
fn every_note_on_has_its_off() {
    for name in available() {
        let (page, _) = load(name);
        for part in 0..page.parts.len() {
            let t = timeline::build(&[&page], options(part));
            let on = t.events.iter().filter(|e| e.velocity > 0).count();
            assert_eq!(on * 2, t.events.len());
            assert!(t.events.windows(2).all(|w| w[0].tick <= w[1].tick));
        }
    }
}

#[test]
fn suspicious_measures() {
    needs!("kreisler05");
    for name in available() {
        let (page, _) = load(name);
        for part in 0..page.parts.len() {
            let bad = check::suspicious(&page, part, true);
            let list: Vec<usize> = (0..bad.len()).filter(|&i| bad[i]).map(|i| i + 1).collect();
            println!("{name} parte {part}: {}/{} {list:?}", list.len(), bad.len());
        }
    }
    // Doble puntillo no leído en Kreisler p. 5: compases 3, 16, 20 y 24.
    let bad = check::suspicious(&load("kreisler05").0, 0, true);
    for m in [3, 16, 20, 24] {
        assert!(bad[m - 1], "compás {m}");
    }
    assert!(!bad[0]);
}

#[test]
fn fixing_a_dotted_note_fixes_the_measure() {
    needs!("kreisler05");
    let (mut page, _) = load("kreisler05");
    let trill = page.notes.iter().find(|n| n.measure == 2 && n.trill).unwrap().id;
    let after: Vec<i64> = page.notes.iter().filter(|n| n.measure == 2).map(|n| n.onset).collect();
    edit::apply(&mut page, &edit::Edit::Dots { id: trill, dots: 2 }).unwrap();
    assert!(!check::suspicious(&page, 0, true)[2]);
    let moved: Vec<i64> = page.notes.iter().filter(|n| n.measure == 2).map(|n| n.onset).collect();
    assert_eq!(moved[4] - after[4], TPQ * 3 / 4);
}

#[test]
fn insert_and_delete_are_opposites() {
    needs!("foto21");
    let (mut page, _) = load("foto21");
    let before = page.notes.clone();
    let id = page.notes[5].id;
    let new = edit::apply(&mut page, &edit::Edit::InsertAfter { id }).unwrap().unwrap();
    assert!(check::suspicious(&page, 0, false)[0]);
    let selected = edit::apply(&mut page, &edit::Edit::Delete { id: new }).unwrap();
    assert_eq!(selected, Some(id));
    assert_eq!(page.notes, before);
}

/// Una nota que pasa a silencio y regresa conserva su altura, aunque la de al lado sea otra.
#[test]
fn a_silenced_note_comes_back() {
    needs!("foto21");
    let (mut page, _) = load("foto21");
    let note = page.notes.iter().find(|n| n.pitch.is_some() && !n.trill && !n.tie_start && !n.tie_stop).unwrap().clone();
    let rest = edit::Edit::Rest { id: note.id };
    edit::apply(&mut page, &edit::Edit::Octave { id: note.id, by: 2 }).unwrap();
    let high = page.note(note.id).unwrap().clone();
    edit::apply(&mut page, &rest).unwrap();
    assert_eq!(page.note(note.id).unwrap().pitch, None);
    // También después de guardar y volver a abrir.
    page = serde_json::from_str(&serde_json::to_string(&page).unwrap()).unwrap();
    edit::apply(&mut page, &rest).unwrap();
    assert_eq!(page.note(note.id), Some(&high));
}

#[test]
fn pitch_follows_the_key() {
    needs!("foto21");
    let (mut page, _) = load("foto21"); // re mayor
    let id = page.notes[1].id; // mi4
    edit::apply(&mut page, &edit::Edit::Step { id, by: 1 }).unwrap();
    assert_eq!(page.note(id).unwrap().pitch.unwrap(), Pitch { step: 3, alter: 1, octave: 4 }); // fa#4
    edit::apply(&mut page, &edit::Edit::Alter { id, alter: 0 }).unwrap();
    assert_eq!(page.note(id).unwrap().pitch.unwrap().midi(), 65);
}

/// El inicio de Kreisler p. 5 suena re5, re4, fa#5, re5.
#[test]
fn melody_sounds_as_written() {
    needs!("kreisler05");
    let (page, _) = load("kreisler05");
    let t = timeline::build(&[&page], options(0));
    let keys: Vec<(i64, u8)> =
        t.events.iter().filter(|e| e.velocity > 0).take(4).map(|e| (e.tick / TPQ, e.key)).collect();
    assert_eq!(keys, [(0, 74), (1, 62), (2, 78), (3, 74)]);
    let low = timeline::build(&[&page], timeline::Options { transpose: -12, ..options(0) });
    assert_eq!(low.events[0].key, 62);
}

#[test]
fn trills_alternate_and_end_on_the_note() {
    needs!("kreisler05");
    let (page, _) = load("kreisler05");
    let n = page.notes.iter().find(|n| n.trill && n.measure == 2).unwrap();
    let start = 6 * TPQ + n.onset;
    let t = timeline::build(&[&page], options(0));
    let keys: Vec<u8> = t
        .events
        .iter()
        .filter(|e| e.velocity > 0 && e.tick >= start && e.tick < start + n.dur)
        .map(|e| e.key)
        .collect();
    assert!(keys.len() > 6, "{keys:?}");
    assert_eq!(&keys[..3], [74, 76, 74]); // re5, mi5, re5
    assert_eq!(keys.last(), Some(&74));
}

fn simple(measures: Vec<Measure>) -> Page {
    let notes = (0..measures.len())
        .map(|m| Note {
            id: m as u32, measure: m, part: 0, staff: 0, voice: 1, onset: 0, dur: TPQ * 4, figure: 0, dots: 0,
            tuplet: None, pitch: Some(Pitch { step: 0, alter: 0, octave: 4 }), silenced: None, grace: false, trill: false,
            mordent: false, tie_start: false, tie_stop: false, staccato: false, tenuto: false, accent: false,
            slurred: false, fermata: false, velocity: 80, whole_measure: false, x: 0.0, y: 0.0,
        })
        .collect();
    Page { parts: vec![PartInfo { staves: 1 }], systems: vec![], measures, notes, next_id: 100 }
}

#[test]
fn repeats_and_endings() {
    let m = |rs: bool, re: bool, e: &[u8]| Measure {
        beats: 4, beat_type: 4, repeat_start: rs, repeat_end: re, endings: e.to_vec(), ..Default::default()
    };
    let order = |page: &Page, repeats| -> Vec<usize> {
        timeline::build(&[page], timeline::Options { repeats, ..options(0) }).steps.iter().map(|s| s.measure).collect()
    };
    let endings = simple(vec![m(false, false, &[]), m(false, true, &[1]), m(false, false, &[2]), m(false, false, &[])]);
    assert_eq!(order(&endings, true), [0, 1, 0, 2, 3]);
    assert_eq!(order(&endings, false), [0, 2, 3]);
    let two = simple(vec![m(false, true, &[]), m(true, false, &[]), m(false, true, &[]), m(false, false, &[])]);
    assert_eq!(order(&two, true), [0, 0, 1, 2, 1, 2, 3]);
}

#[test]
fn metronome_marks_each_beat() {
    needs!("foto21");
    let (page, _) = load("foto21");
    let t = timeline::build(&[&page], options(0));
    assert_eq!(t.clicks.iter().take(5).map(|c| c.strong).collect::<Vec<_>>(), [true, false, false, false, true]);
    assert_eq!(t.clicks[4].tick, TPQ * 4);
}

/// Una liga une dos notas iguales en un solo sonido.
#[test]
fn ties_merge() {
    let plain = Measure { beats: 4, beat_type: 4, ..Default::default() };
    let mut page = simple(vec![plain.clone(), plain]);
    edit::apply(&mut page, &edit::Edit::Tie { id: 0 }).unwrap();
    let t = timeline::build(&[&page], options(0));
    assert_eq!(t.events.len(), 2);
    assert!(t.events[1].tick > TPQ * 7);
}

/// Hoja donde el lector cortaba el pentagrama del violín y desfasaba las tres partes.
#[test]
fn parts_stay_aligned() {
    let (page, _) = load("brahms07");
    assert_eq!((page.parts.len(), page.systems.len(), page.measures.len()), (3, 4, 22));
    assert!(page.measures.iter().all(|m| (m.beats, m.beat_type) == (4, 4) && m.x1 - m.x0 > 60.0));
    let notes = |measure, part| page.notes.iter().filter(|n| n.measure == measure && n.part == part).count();
    assert_eq!((notes(3, 0), notes(3, 1)), (16, 16));
    for part in 0..3 {
        assert!(check::suspicious(&page, part, false).iter().all(|bad| !bad), "parte {part}");
    }
}
