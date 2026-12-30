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
    // Kreisler p. 5: el doble puntillo de los compases 3, 16 y 20 se corrige solo; el 24 sigue avisando.
    let bad = check::suspicious(&load("kreisler05").0, 0, true);
    for m in [1, 3, 16, 20] {
        assert!(!bad[m - 1], "compás {m}");
    }
    assert!(bad[23]);
}

#[test]
fn fixing_a_dotted_note_fixes_the_measure() {
    needs!("kreisler05");
    let (mut page, _) = load("kreisler05");
    let trill = page.notes.iter().find(|n| n.measure == 2 && n.trill).unwrap().id;
    // `repair` ya le puso los dos puntillos: se quitan para probar la corrección a mano.
    edit::apply(&mut page, &edit::Edit::Dots { id: trill, dots: 0 }).unwrap();
    assert!(check::suspicious(&page, 0, true)[2]);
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
            tuplet: None, pitch: Some(Pitch { step: 0, alter: 0, octave: 4 }), silenced: None, clef_octave: 0,
            grace: false, trill: false, mordent: false, tie_start: false, tie_stop: false, untied: false,
            staccato: false, tenuto: false, accent: false, slurred: false, fermata: false, velocity: 80,
            whole_measure: false, doubtful: false, x: 0.0, y: 0.0,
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

/// Clave de sol con 8 debajo: la guitarra no baja una segunda octava, pero violín y piano no cambian.
#[test]
fn guitar_clef_octave_avoids_double_transpose() {
    assert_eq!(effective_transpose(-12, -1), 0);
    assert_eq!(effective_transpose(-12, -2), 0);
    assert_eq!(effective_transpose(-24, -1), -12);
    assert_eq!(effective_transpose(-12, 0), -12);
    assert_eq!(effective_transpose(0, -1), 0);
    assert_eq!(effective_transpose(12, -1), 12);

    let xml = r#"
    <score-partwise><part id="P1"><measure number="1">
      <attributes>
        <divisions>1</divisions><staves>2</staves>
        <time><beats>4</beats><beat-type>4</beat-type></time>
        <clef number="1"><sign>G</sign><line>2</line><clef-octave-change>-1</clef-octave-change></clef>
        <clef number="2"><sign>F</sign><line>4</line></clef>
      </attributes>
      <note><grace/><pitch><step>E</step><octave>4</octave></pitch><voice>1</voice><type>eighth</type><staff>1</staff></note>
      <note><pitch><step>D</step><octave>4</octave></pitch><duration>2</duration><tie type="start"/><voice>1</voice><type>half</type><staff>1</staff><notations><ornaments><trill-mark/></ornaments></notations></note>
      <note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><tie type="stop"/><voice>1</voice><type>quarter</type><staff>1</staff></note>
      <attributes><clef><sign>G</sign><line>2</line></clef></attributes>
      <note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><staff>1</staff></note>
      <backup><duration>4</duration></backup>
      <note><pitch><step>D</step><octave>3</octave></pitch><duration>4</duration><voice>2</voice><type>whole</type><staff>2</staff></note>
    </measure></part></score-partwise>"#;

    let page = musicxml::parse(xml).unwrap();
    let octaves: Vec<(u8, i8)> = page.notes.iter().map(|n| (n.staff, n.clef_octave)).collect();
    assert_eq!(octaves, [(0, -1), (0, -1), (0, -1), (0, 0), (1, 0)]);

    // Con guitarra (-12): adorno, trino y ligada en clave 8vb quedan en altura sonante (64 y 62);
    // tras volver a clave normal y en el segundo pentagrama sí baja una octava (50 y 38).
    let guitar = timeline::build(&[&page], timeline::Options { transpose: -12, ..options(0) });
    let s0: Vec<u8> = guitar.events.iter().filter(|e| e.velocity > 0 && e.staff == 0).map(|e| e.key).collect();
    assert_eq!(s0[0], 64, "adorno bajó de más: {s0:?}");
    assert!(s0[1..s0.len() - 1].iter().all(|&k| k == 62 || k == 64), "trino bajó de más: {s0:?}");
    assert_eq!(*s0.last().unwrap(), 50, "tras reset de clave debe transponer: {s0:?}");
    let s1: Vec<u8> = guitar.events.iter().filter(|e| e.velocity > 0 && e.staff == 1).map(|e| e.key).collect();
    assert_eq!(s1, [38]);

    // Violín / piano (transpose 0) no cambian.
    let violin = timeline::build(&[&page], options(0));
    let v0: Vec<u8> = violin.events.iter().filter(|e| e.velocity > 0 && e.staff == 0).map(|e| e.key).collect();
    assert_eq!(v0[0], 64);
    assert_eq!(*v0.last().unwrap(), 62);

    // Compatibilidad con páginas guardadas sin los campos nuevos.
    let json = serde_json::to_string(&page.notes[3]).unwrap();
    assert!(!json.contains("clefOctave") && !json.contains("untied"), "{json}");
    let back: Note = serde_json::from_str(&json).unwrap();
    assert_eq!((back.clef_octave, back.untied), (0, false));
}

/// Unísonos en dos o más voces nunca dejan notas activas encimadas ni cortan la más larga.
#[test]
fn overlapping_unisons_never_cut_long_notes() {
    let mut page = simple(vec![Measure { beats: 4, beat_type: 4, ..Default::default() }]);
    let base = page.notes[0].clone();
    let note = |id, staff, voice, onset, dur, step, velocity, slurred| Note {
        id, staff, voice, onset, dur, velocity, slurred,
        pitch: Some(Pitch { step, alter: 0, octave: 4 }),
        ..base.clone()
    };
    page.parts = vec![PartInfo { staves: 2 }];
    page.notes = vec![
        // Mismo inicio (do4 = 60): larga vel 80 y corta vel 105 -> una sola nota larga vel 105.
        note(0, 0, 1, 0, TPQ * 4, 0, 80, true),
        note(1, 0, 2, 0, TPQ, 0, 105, true),
        // Cadena de 3 traslapadas (mi4 = 64): [0, 4), [1, 2), [2, 3) -> [0, 1), [1, 2), [2, 4).
        note(2, 0, 1, 0, TPQ * 4, 2, 80, true),
        note(3, 0, 2, TPQ, TPQ, 2, 90, true),
        note(4, 0, 3, TPQ * 2, TPQ, 2, 70, true),
        // Notas que solo se tocan (sol4 = 67): no cambian.
        note(5, 0, 1, 0, TPQ, 4, 80, true),
        note(6, 0, 1, TPQ, TPQ, 4, 85, true),
        // Distinto pentagrama con misma tecla (do4 = 60 en staff 1): independiente.
        note(7, 1, 1, 0, TPQ, 0, 75, true),
    ];

    let t = timeline::build(&[&page], options(0));
    let spans = |staff, key| -> Vec<(i64, i64, u8)> {
        let mut active: Option<(i64, u8)> = None;
        let mut out = Vec::new();
        for e in t.events.iter().filter(|e| e.staff == staff && e.key == key) {
            if e.velocity > 0 {
                assert!(active.is_none(), "dos notas activas a la vez en ({staff}, {key}) en {}", e.tick);
                active = Some((e.tick, e.velocity));
            } else {
                let (start, vel) = active.take().expect("off sin on");
                out.push((start, e.tick, vel));
            }
        }
        assert!(active.is_none());
        out
    };

    assert_eq!(spans(0, 60), [(0, TPQ * 4, 105)]);
    assert_eq!(spans(0, 64), [(0, TPQ, 80), (TPQ, TPQ * 2, 90), (TPQ * 2, TPQ * 4, 70)]);
    assert_eq!(spans(0, 67), [(0, TPQ, 80), (TPQ, TPQ * 2, 85)]);
    assert_eq!(spans(1, 60), [(0, TPQ, 75)]);
}

/// Quitar una ligadura evita que `tie_stop` la vuelva a unir, incluso en cadenas y entre páginas.
#[test]
fn untie_breaks_tie_stop_chains_and_across_pages() {
    let plain = Measure { beats: 4, beat_type: 4, ..Default::default() };

    // 1. Par con tie_start + tie_stop.
    let mut page = simple(vec![plain.clone(), plain.clone()]);
    page.notes[0].tie_start = true;
    page.notes[1].tie_stop = true;
    assert_eq!(timeline::build(&[&page], options(0)).events.len(), 2);
    edit::apply(&mut page, &edit::Edit::Tie { id: 0 }).unwrap();
    assert!(!page.notes[0].tie_start && page.notes[0].untied);
    // Sobrevive guardado JSON y rompe el tie_stop siguiente.
    let saved: Page = serde_json::from_str(&serde_json::to_string(&page).unwrap()).unwrap();
    assert_eq!(timeline::build(&[&saved], options(0)).events.len(), 4);
    // Al volver a ligar, untied regresa a false y se vuelven a unir.
    edit::apply(&mut page, &edit::Edit::Tie { id: 0 }).unwrap();
    assert!(page.notes[0].tie_start && !page.notes[0].untied);
    assert_eq!(timeline::build(&[&page], options(0)).events.len(), 2);

    // 2. Cadena de 3: A -> B -> C; al soltar B, A+B siguen unidas y C se separa.
    let mut chain = simple(vec![plain.clone(), plain.clone(), plain.clone()]);
    chain.notes[0].tie_start = true;
    chain.notes[1].tie_stop = true;
    chain.notes[1].tie_start = true;
    chain.notes[2].tie_stop = true;
    assert_eq!(timeline::build(&[&chain], options(0)).events.len(), 2);
    edit::apply(&mut chain, &edit::Edit::Tie { id: 1 }).unwrap();
    let t = timeline::build(&[&chain], options(0));
    assert_eq!(t.events.len(), 4);
    assert!(t.events[1].tick > TPQ * 7 && t.events[2].tick == TPQ * 8);

    // 3. Entre páginas: la última nota suelta no se pega con el tie_stop de la página siguiente.
    let mut p0 = simple(vec![plain.clone()]);
    let mut p1 = simple(vec![plain.clone()]);
    p0.notes[0].tie_start = true;
    p1.notes[0].tie_stop = true;
    edit::apply(&mut p0, &edit::Edit::Tie { id: 0 }).unwrap();
    assert_eq!(timeline::build(&[&p0, &p1], options(0)).events.len(), 4);

    // 4. Rest, InsertAfter y AddToChord limpian untied.
    let mut clean = simple(vec![plain]);
    clean.notes[0].tie_start = true;
    edit::apply(&mut clean, &edit::Edit::Tie { id: 0 }).unwrap();
    assert!(clean.notes[0].untied);
    let ins = edit::apply(&mut clean, &edit::Edit::InsertAfter { id: 0 }).unwrap().unwrap();
    assert!(!clean.note(ins).unwrap().untied);
    let chord = edit::apply(&mut clean, &edit::Edit::AddToChord { id: 0 }).unwrap().unwrap();
    assert!(!clean.note(chord).unwrap().untied);
    edit::apply(&mut clean, &edit::Edit::Rest { id: 0 }).unwrap();
    assert!(!clean.note(0).unwrap().untied);
}

/// Tercera casilla y casilla combinada "1,2" + "3", con y sin repeticiones.
#[test]
fn third_ending_and_combined_endings() {
    let m = |rs: bool, re: bool, e: &[u8]| Measure {
        beats: 4, beat_type: 4, repeat_start: rs, repeat_end: re, endings: e.to_vec(), ..Default::default()
    };
    let order = |page: &Page, repeats| -> Vec<usize> {
        timeline::build(&[page], timeline::Options { repeats, ..options(0) }).steps.iter().map(|s| s.measure).collect()
    };

    let three = simple(vec![
        m(true, false, &[]),
        m(false, true, &[1]),
        m(false, true, &[2]),
        m(false, false, &[3]),
        m(false, false, &[]),
    ]);
    assert_eq!(order(&three, true), [0, 1, 0, 2, 0, 3, 4]);
    assert_eq!(order(&three, false), [0, 3, 4]);

    let combined = simple(vec![m(true, false, &[]), m(false, true, &[1, 2]), m(false, false, &[3])]);
    assert_eq!(order(&combined, true), [0, 1, 0, 1, 0, 2]);
    assert_eq!(order(&combined, false), [0, 2]);
}

/// El metrónomo solo arrastra el compás cuando el siguiente lo completa; si no, vuelve a tiempo fuerte.
#[test]
fn metronome_resets_after_unpaired_short_measure() {
    let page_with = |lens: &[i64], repeat_end_at: Option<usize>| -> Page {
        let measures: Vec<Measure> = (0..lens.len())
            .map(|i| Measure { beats: 4, beat_type: 4, repeat_end: repeat_end_at == Some(i), ..Default::default() })
            .collect();
        let mut page = simple(measures);
        for (i, &beats) in lens.iter().enumerate() {
            page.notes[i].dur = beats * TPQ;
        }
        page
    };
    let strong_beats = |page: &Page| -> Vec<i64> {
        timeline::build(&[page], options(0))
            .clicks
            .into_iter()
            .filter(|c| c.strong)
            .map(|c| c.tick / TPQ)
            .collect()
    };

    // Compás corto suelto (4, 3, 4, 4): tiempos fuertes en cada inicio de compás.
    assert_eq!(strong_beats(&page_with(&[4, 3, 4, 4], None)), [0, 4, 7, 11]);
    // Anacrusa inicial (1, 4, 4): el primer pulso no es fuerte.
    let pickup = timeline::build(&[&page_with(&[1, 4, 4], None)], options(0));
    assert!(!pickup.clicks[0].strong);
    assert_eq!(
        pickup.clicks.iter().filter(|c| c.strong).map(|c| c.tick / TPQ).collect::<Vec<_>>(),
        [1, 5]
    );
    // Compás partido en 3 + 1 por una repetición: mantiene el pulso fuerte en el cambio.
    let split = page_with(&[1, 4, 3], Some(2));
    // Orden: 0(1), 1(4), 2(3), 0(1), 1(4), 2(3) -> fuertes en 1, 5, 9, 13.
    assert_eq!(strong_beats(&split), [1, 5, 9, 13]);
}

/// `Edit::Time` rechaza compases fuera de 1..=24.
#[test]
fn time_edit_rejects_invalid_beats() {
    let mut page = simple(vec![Measure { beats: 4, beat_type: 4, ..Default::default() }]);
    assert!(edit::apply(&mut page, &edit::Edit::Time { measure: 0, beats: 0, beat_type: 4 }).is_err());
    assert!(edit::apply(&mut page, &edit::Edit::Time { measure: 0, beats: 25, beat_type: 4 }).is_err());
    assert!(edit::apply(&mut page, &edit::Edit::Time { measure: 0, beats: 1, beat_type: 4 }).is_ok());
    assert!(edit::apply(&mut page, &edit::Edit::Time { measure: 0, beats: 24, beat_type: 8 }).is_ok());
    assert_eq!((page.measures[0].beats, page.measures[0].beat_type), (24, 8));
}
