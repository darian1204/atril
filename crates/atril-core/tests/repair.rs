//! Pruebas sintéticas para las reglas automáticas de duración (`repair`).

use atril_core::{check, repair, snap, timeline, *};

fn pitch(step: u8, octave: i8) -> Pitch {
    Pitch { step, alter: 0, octave }
}

fn note(id: u32, measure: usize, onset: i64, figure: u8, dots: u8, p: Option<Pitch>) -> Note {
    Note {
        id,
        measure,
        part: 0,
        staff: 0,
        voice: 1,
        onset,
        dur: figure_ticks(figure, dots, None),
        figure,
        dots,
        tuplet: None,
        pitch: p,
        silenced: None,
        clef_octave: 0,
        grace: false,
        trill: false,
        mordent: false,
        tie_start: false,
        tie_stop: false,
        untied: false,
        staccato: false,
        tenuto: false,
        accent: false,
        slurred: false,
        fermata: false,
        velocity: 80,
        whole_measure: false,
        doubtful: false,
        x: 0.0,
        y: 120.0,
    }
}

/// Construye una página sintética de un renglón con un compás inicial normal y el compás de prueba.
struct Builder {
    page: Page,
    heads: Vec<[f32; 4]>,
    x: f32,
}

impl Builder {
    fn new() -> Self {
        Self {
            page: Page {
                parts: vec![PartInfo { staves: 1 }],
                systems: vec![],
                measures: vec![],
                notes: vec![],
                next_id: 0,
            },
            heads: vec![],
            x: 100.0,
        }
    }

    fn add_measure(&mut self, system: usize, beats: u8, beat_type: u8) -> usize {
        let idx = self.page.measures.len();
        self.page.measures.push(Measure { system, beats, beat_type, ..Default::default() });
        idx
    }

    /// Agrega un compás normal de negras (o corcheas en 6/8) con cabezas de tamaño estándar.
    fn add_normal_measure(&mut self, system: usize, beats: u8, beat_type: u8) -> usize {
        let m = self.add_measure(system, beats, beat_type);
        let fig = if beat_type == 8 { 3 } else { 2 };
        let mut onset = 0;
        let sizes = [(20.0, 15.0), (19.0, 14.0), (20.0, 14.0), (18.0, 15.0), (21.0, 15.0), (19.0, 15.0)];
        for i in 0..beats as usize {
            let (w, h) = sizes[i % sizes.len()];
            let step = (i % 7) as u8;
            onset = self.push(m, onset, fig, 0, Some(pitch(step, 4)), false, Some((w, h)));
        }
        m
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        measure: usize,
        onset: i64,
        figure: u8,
        dots: u8,
        p: Option<Pitch>,
        trill: bool,
        head: Option<(f32, f32)>,
    ) -> i64 {
        let id = self.page.next_id;
        self.page.next_id += 1;
        let mut n = note(id, measure, onset, figure, dots, p);
        n.trill = trill;
        let y = 100.0 + self.page.measures[measure].system as f32 * 200.0;
        n.x = self.x;
        n.y = y;
        if let Some((w, h)) = head {
            self.heads.push([self.x, y, w, h]);
        }
        self.x += 40.0;
        let next = onset + n.dur;
        self.page.notes.push(n);
        next
    }

    fn push_extra_head(&mut self, system: usize, x: f32, y_offset: f32, w: f32, h: f32) {
        let y = 100.0 + system as f32 * 200.0 + y_offset;
        self.heads.push([x, y, w, h]);
    }

    fn geometry(&self) -> snap::Geometry {
        let max_sys = self.page.measures.iter().map(|m| m.system).max().unwrap_or(0);
        let right = self.x + 80.0;
        let systems = (0..=max_sys)
            .map(|s| {
                let y = 100.0 + s as f32 * 200.0;
                vec![vec![[50.0, y - 30.0, y + 30.0], [right, y - 30.0, y + 30.0]]]
            })
            .collect();
        snap::Geometry { systems, heads: self.heads.clone(), bars: vec![], doubtful: vec![] }
    }

    fn finish_and_snap(mut self) -> (Page, snap::Geometry) {
        let geom = self.geometry();
        snap::snap(&mut self.page, &geom);
        (self.page, geom)
    }
}

fn opts() -> timeline::Options {
    timeline::Options { part: 0, repeats: true, transpose: 0, bpm: 80.0 }
}

fn assert_timeline_ok(page: &Page, expected_end: i64) -> timeline::Timeline {
    let t = timeline::build(&[page], opts());
    assert_eq!(t.end, expected_end, "largo final de timeline incorrecto");
    let ons = t.events.iter().filter(|e| e.velocity > 0).count();
    assert_eq!(ons * 2, t.events.len(), "note-on y note-off desparejados");
    assert!(t.events.windows(2).all(|w| w[0].tick <= w[1].tick), "eventos fuera de orden");
    assert!(t.events.iter().all(|e| e.tick >= 0 && e.tick <= t.end), "evento fuera de [0, end]");
    t
}

fn measure_notes(page: &Page, m: usize) -> Vec<&Note> {
    page.notes.iter().filter(|n| n.measure == m).collect()
}

// ============================================================================
// REGLA 1: casos positivos con las figuras y cabezas reales
// ============================================================================

/// p4 c35, 3/4, sobra 0.75: si4:4 la4:8 sol4:8 [mi4:16 fa4:16 sol4:16] fa4:4(tr).
#[test]
fn rule1_p4_c35_three_graces_before_trill() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 2, 0, Some(pitch(6, 4)), false, Some((21.0, 16.0))); // si4:4
    t = b.push(m, t, 3, 0, Some(pitch(5, 4)), false, Some((18.0, 13.0))); // la4:8
    t = b.push(m, t, 3, 0, Some(pitch(4, 4)), false, Some((20.0, 15.0))); // sol4:8
    t = b.push(m, t, 4, 0, Some(pitch(2, 4)), false, Some((15.0, 13.0))); // mi4:16 (adorno)
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, Some((13.0, 16.0))); // fa4:16 (adorno)
    t = b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((15.0, 10.0))); // sol4:16 (adorno)
    b.push(m, t, 2, 0, Some(pitch(3, 4)), true, Some((20.0, 15.0))); // fa4:4(tr)

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    let summary: Vec<(i64, i64, bool)> = ns.iter().map(|n| (n.onset, n.dur, n.grace)).collect();
    assert_eq!(
        summary,
        vec![
            (0, TPQ, false),
            (TPQ, TPQ / 2, false),
            (TPQ * 3 / 2, TPQ / 2, false),
            (TPQ * 2, 0, true),
            (TPQ * 2, 0, true),
            (TPQ * 2, 0, true),
            (TPQ * 2, TPQ, false),
        ]
    );
    let tl = assert_timeline_ok(&page, TPQ * 6);
    // Los 3 adornos (mi4=64, fa4=65, sol4=67) suenan al inicio del tercer tiempo (5*TPQ).
    let keys: Vec<u8> = tl
        .events
        .iter()
        .filter(|e| e.velocity > 0 && e.tick >= TPQ * 5)
        .take(4)
        .map(|e| e.key)
        .collect();
    assert_eq!(keys, [64, 65, 67, 65]);
}

/// p6 c1, 3/4, sobra 0.5: sol4:8 sil:8 sol4:8 sil:8 sol4:4tr [fa4:16 sol4:16].
#[test]
fn rule1_p6_c1_trailing_graces_after_trill() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 3, 0, Some(pitch(4, 4)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 3, 0, None, false, None);
    t = b.push(m, t, 3, 0, Some(pitch(4, 4)), false, Some((19.0, 14.0)));
    t = b.push(m, t, 3, 0, None, false, None);
    t = b.push(m, t, 2, 0, Some(pitch(4, 4)), true, Some((21.0, 15.0)));
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, Some((14.0, 10.0)));
    b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((15.0, 10.0)));

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    assert_eq!(
        ns.iter().map(|n| (n.onset, n.dur, n.grace)).collect::<Vec<_>>(),
        vec![
            (0, TPQ / 2, false),
            (TPQ / 2, TPQ / 2, false),
            (TPQ, TPQ / 2, false),
            (TPQ * 3 / 2, TPQ / 2, false),
            (TPQ * 2, TPQ, false),
            (TPQ * 3, 0, true),
            (TPQ * 3, 0, true),
        ]
    );
    let tl = assert_timeline_ok(&page, TPQ * 6);
    // La resolución del trino (fa4=65, sol4=67) debe sonar al final del compás en ese orden.
    let last_keys: Vec<u8> = tl.events.iter().filter(|e| e.velocity > 0).map(|e| e.key).collect();
    assert_eq!(&last_keys[last_keys.len() - 3..], [67, 65, 67]);
}

/// p6 c2, 3/4, sobra 1.0: la4:4 sil:4 [la4:16 si4:16 la4:16 sol4:16] la4:16 sil:16 si4:16 do5:16.
#[test]
fn rule1_p6_c2_four_graces_before_sixteenth() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 2, 0, Some(pitch(5, 4)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 2, 0, None, false, None);
    t = b.push(m, t, 4, 0, Some(pitch(5, 4)), false, Some((12.0, 13.0)));
    t = b.push(m, t, 4, 0, Some(pitch(6, 4)), false, Some((14.0, 12.0)));
    t = b.push(m, t, 4, 0, Some(pitch(5, 4)), false, Some((13.0, 13.0)));
    t = b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((14.0, 10.0)));
    t = b.push(m, t, 4, 0, Some(pitch(5, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 4, 0, None, false, None);
    t = b.push(m, t, 4, 0, Some(pitch(6, 4)), false, Some((18.0, 15.0)));
    b.push(m, t, 4, 0, Some(pitch(0, 5)), false, Some((19.0, 15.0)));

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    let s = TPQ / 4;
    assert_eq!(
        ns.iter().map(|n| (n.onset, n.dur, n.grace)).collect::<Vec<_>>(),
        vec![
            (0, TPQ, false),
            (TPQ, TPQ, false),
            (TPQ * 2, 0, true),
            (TPQ * 2, 0, true),
            (TPQ * 2, 0, true),
            (TPQ * 2, 0, true),
            (TPQ * 2, s, false),
            (TPQ * 2 + s, s, false),
            (TPQ * 2 + s * 2, s, false),
            (TPQ * 2 + s * 3, s, false),
        ]
    );
    assert_timeline_ok(&page, TPQ * 6);
}

/// p6 c7, 3/4, sobra 0.5: re5:8 sil:8 mi4:2tr [re4:16 mi4:16].
#[test]
fn rule1_p6_c7_trailing_graces_after_half_trill() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 3, 0, Some(pitch(1, 5)), false, Some((16.0, 21.0)));
    t = b.push(m, t, 3, 0, None, false, None);
    t = b.push(m, t, 1, 0, Some(pitch(2, 4)), true, Some((23.0, 16.0)));
    t = b.push(m, t, 4, 0, Some(pitch(1, 4)), false, Some((16.0, 12.0)));
    b.push(m, t, 4, 0, Some(pitch(2, 4)), false, Some((14.0, 10.0)));

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    assert_eq!(
        ns.iter().map(|n| (n.onset, n.dur, n.grace)).collect::<Vec<_>>(),
        vec![
            (0, TPQ / 2, false),
            (TPQ / 2, TPQ / 2, false),
            (TPQ, TPQ * 2, false),
            (TPQ * 3, 0, true),
            (TPQ * 3, 0, true),
        ]
    );
    let tl = assert_timeline_ok(&page, TPQ * 6);
    let last_keys: Vec<u8> = tl.events.iter().filter(|e| e.velocity > 0).map(|e| e.key).collect();
    assert_eq!(&last_keys[last_keys.len() - 2..], [62, 64]); // re4, mi4
}

/// p6 c9, 3/4, sobra 0.5: re4:8 sil:8 sil:4 [fa4:16 sol4:16] fa4:8. sol4:16.
#[test]
fn rule1_p6_c9_graces_after_rests_before_dotted_eighth() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 3, 0, Some(pitch(1, 4)), false, Some((17.0, 14.0)));
    t = b.push(m, t, 3, 0, None, false, None);
    t = b.push(m, t, 2, 0, None, false, None);
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, Some((9.0, 17.0)));
    t = b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((15.0, 12.0)));
    t = b.push(m, t, 3, 1, Some(pitch(3, 4)), false, Some((20.0, 13.0)));
    b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((18.0, 15.0)));

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    assert_eq!(
        ns.iter().map(|n| (n.onset, n.dur, n.grace)).collect::<Vec<_>>(),
        vec![
            (0, TPQ / 2, false),
            (TPQ / 2, TPQ / 2, false),
            (TPQ, TPQ, false),
            (TPQ * 2, 0, true),
            (TPQ * 2, 0, true),
            (TPQ * 2, TPQ * 3 / 4, false),
            (TPQ * 11 / 4, TPQ / 4, false),
        ]
    );
    assert_timeline_ok(&page, TPQ * 6);
}

/// p6 c18, 3/4, sobra 0.5: como c1, con una caja extra 21x25 en la geometría.
#[test]
fn rule1_p6_c18_with_extra_box() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 3, 0, Some(pitch(4, 4)), false, Some((21.0, 15.0)));
    t = b.push(m, t, 3, 0, None, false, None);
    t = b.push(m, t, 3, 0, Some(pitch(4, 4)), false, Some((18.0, 15.0)));
    t = b.push(m, t, 3, 0, None, false, None);
    t = b.push(m, t, 2, 0, Some(pitch(4, 4)), true, Some((17.0, 16.0)));
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, Some((11.0, 11.0)));
    let extra_x = b.x - 10.0;
    b.push_extra_head(0, extra_x, -25.0, 21.0, 25.0);
    b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((14.0, 12.0)));

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    assert!(ns[5].grace && ns[6].grace && ns[5].dur == 0 && ns[6].dur == 0);
    assert_eq!((ns[5].onset, ns[6].onset), (TPQ * 3, TPQ * 3));
    assert_timeline_ok(&page, TPQ * 6);
}

/// p8 c12, 6/8, sobra 0.5: si4:8. do5:16 re5:8 fa4:4 mi4:8tr [re4:16 mi4:16].
#[test]
fn rule1_p8_c12_six_eight_trailing_graces() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 6, 8);
    let m = b.add_measure(0, 6, 8);
    let mut t = 0;
    t = b.push(m, t, 3, 1, Some(pitch(6, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 4, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    t = b.push(m, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 2, 0, Some(pitch(3, 4)), false, Some((19.0, 15.0)));
    t = b.push(m, t, 3, 0, Some(pitch(2, 4)), true, Some((17.0, 15.0)));
    t = b.push(m, t, 4, 0, Some(pitch(1, 4)), false, Some((12.0, 14.0)));
    b.push(m, t, 4, 0, Some(pitch(2, 4)), false, Some((14.0, 9.0)));

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    assert!(ns[5].grace && ns[6].grace && ns[5].dur == 0 && ns[6].dur == 0);
    assert_eq!((ns[5].onset, ns[6].onset), (TPQ * 3, TPQ * 3));
    let tl = assert_timeline_ok(&page, TPQ * 6);
    let last_keys: Vec<u8> = tl.events.iter().filter(|e| e.velocity > 0).map(|e| e.key).collect();
    assert_eq!(&last_keys[last_keys.len() - 2..], [62, 64]); // re4, mi4
}

/// Un solo adorno funciona con evidencia fuerte, pero se rechaza si es apenas más chico.
#[test]
fn rule1_single_grace_requires_stronger_evidence() {
    // Evidencia fuerte: 13x11 = 143 (~0.50 de 285).
    let mut strong = Builder::new();
    strong.add_normal_measure(0, 3, 4);
    let m = strong.add_measure(0, 3, 4);
    let mut t = 0;
    t = strong.push(m, t, 2, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = strong.push(m, t, 2, 0, Some(pitch(1, 5)), false, Some((20.0, 15.0)));
    t = strong.push(m, t, 4, 0, Some(pitch(2, 5)), false, Some((13.0, 11.0)));
    strong.push(m, t, 2, 0, Some(pitch(1, 5)), false, Some((19.0, 15.0)));
    let (page, _) = strong.finish_and_snap();
    let ns = measure_notes(&page, m);
    assert!(ns[2].grace && ns[2].dur == 0 && ns[2].onset == TPQ * 2);
    assert_eq!(ns[3].onset, TPQ * 2);
    assert_timeline_ok(&page, TPQ * 6);

    // Evidencia débil para una sola nota: 15x13 = 195 (~0.68 de 285, pasaría en tramo pero no sola).
    let mut weak = Builder::new();
    weak.add_normal_measure(0, 3, 4);
    let m = weak.add_measure(0, 3, 4);
    let mut t = 0;
    t = weak.push(m, t, 2, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = weak.push(m, t, 2, 0, Some(pitch(1, 5)), false, Some((20.0, 15.0)));
    t = weak.push(m, t, 4, 0, Some(pitch(2, 5)), false, Some((15.0, 13.0)));
    weak.push(m, t, 2, 0, Some(pitch(1, 5)), false, Some((19.0, 15.0)));
    let (page, _) = weak.finish_and_snap();
    assert!(measure_notes(&page, m).iter().all(|n| !n.grace));
}

// ============================================================================
// REGLA 2: casos positivos con las figuras reales
// ============================================================================

/// p5 c3, 3/4, falta 0.75: do5:8 re5:8 re5:4tr do5:32 re5:32 (0 -> 2 puntillos).
#[test]
fn rule2_p5_c3_undotted_quarter_to_double_dot() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 2, 0, Some(pitch(1, 5)), true, Some((20.0, 14.0)));
    t = b.push(m, t, 5, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    b.push(m, t, 5, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    assert_eq!(
        ns.iter().map(|n| (n.onset, n.dur, n.dots)).collect::<Vec<_>>(),
        vec![
            (0, TPQ / 2, 0),
            (TPQ / 2, TPQ / 2, 0),
            (TPQ, TPQ * 7 / 4, 2),
            (TPQ * 11 / 4, TPQ / 8, 0),
            (TPQ * 23 / 8, TPQ / 8, 0),
        ]
    );
    assert_timeline_ok(&page, TPQ * 6);
}

/// p6 c29 y p6 c42, 3/4, falta 0.25: do5:8 re5:8 re5:4.tr do5:32 re5:32 (1 -> 2 puntillos).
#[test]
fn rule2_p6_c29_single_dot_quarter_to_double_dot() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 2, 1, Some(pitch(1, 5)), true, Some((20.0, 14.0)));
    t = b.push(m, t, 5, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    b.push(m, t, 5, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    assert_eq!(
        ns.iter().map(|n| (n.onset, n.dur, n.dots)).collect::<Vec<_>>(),
        vec![
            (0, TPQ / 2, 0),
            (TPQ / 2, TPQ / 2, 0),
            (TPQ, TPQ * 7 / 4, 2),
            (TPQ * 11 / 4, TPQ / 8, 0),
            (TPQ * 23 / 8, TPQ / 8, 0),
        ]
    );
    assert_timeline_ok(&page, TPQ * 6);
}

/// Acorde completo con doble puntillo y adornos previos que conservan su onset.
#[test]
fn rule2_double_dot_updates_full_chord_and_keeps_leading_graces() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    // Adorno ya existente antes de la negra.
    let mut gr = note(b.page.next_id, m, t, 4, 0, Some(pitch(2, 5)));
    b.page.next_id += 1;
    gr.grace = true;
    gr.dur = 0;
    gr.x = b.x;
    gr.y = 100.0;
    b.heads.push([b.x, 100.0, 13.0, 10.0]);
    b.x += 40.0;
    b.page.notes.push(gr);
    // Acorde de dos negras al mismo onset.
    let chord_onset = t;
    let chord_x = b.x;
    let mut low = note(b.page.next_id, m, chord_onset, 2, 0, Some(pitch(2, 4)));
    b.page.next_id += 1;
    low.x = chord_x;
    low.y = 110.0;
    let mut high = note(b.page.next_id, m, chord_onset, 2, 0, Some(pitch(2, 5)));
    b.page.next_id += 1;
    high.x = chord_x;
    high.y = 90.0;
    b.heads.push([chord_x, 110.0, 20.0, 14.0]);
    b.heads.push([chord_x, 90.0, 20.0, 14.0]);
    b.x += 40.0;
    t = chord_onset + low.dur;
    b.page.notes.push(low);
    b.page.notes.push(high);
    // Semicorchea que completa el doble de la negra.
    b.push(m, t, 4, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    assert_eq!(ns[2].onset, TPQ);
    assert!(ns[2].grace && ns[2].dur == 0);
    assert_eq!((ns[3].dots, ns[3].dur, ns[4].dots, ns[4].dur), (2, TPQ * 7 / 4, 2, TPQ * 7 / 4));
    assert_eq!(ns[5].onset, TPQ * 11 / 4);
    assert_timeline_ok(&page, TPQ * 6);
}

// ============================================================================
// CASOS NEGATIVOS Y GARANTÍAS
// ============================================================================

/// Sobra lo mismo que en p6 c1, pero todas las cabezas son de tamaño normal -> no tocar.
#[test]
fn negative_excess_with_normal_heads_untouched() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 3, 0, Some(pitch(4, 4)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 3, 0, None, false, None);
    t = b.push(m, t, 3, 0, Some(pitch(4, 4)), false, Some((19.0, 14.0)));
    t = b.push(m, t, 3, 0, None, false, None);
    t = b.push(m, t, 2, 0, Some(pitch(4, 4)), false, Some((21.0, 15.0)));
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, Some((19.0, 14.0)));
    b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((20.0, 14.0)));

    let (page, _) = b.finish_and_snap();
    assert!(check::suspicious(&page, 0, false)[m]);
    let ns = measure_notes(&page, m);
    assert!(ns.iter().all(|n| !n.grace));
    assert_eq!(ns[6].onset + ns[6].dur, TPQ * 7 / 2);
}

/// Cabezas chicas, pero el compás ya cuadra exacto -> nunca tocar.
#[test]
fn negative_small_heads_in_exact_measure_untouched() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 2, 0, Some(pitch(4, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 2, 0, Some(pitch(5, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 3, 0, Some(pitch(4, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, Some((12.0, 10.0)));
    b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((12.0, 10.0)));

    let (page, _) = b.finish_and_snap();
    assert!(!check::suspicious(&page, 0, false)[m]);
    assert!(measure_notes(&page, m).iter().all(|n| !n.grace));
    assert_timeline_ok(&page, TPQ * 6);
}

/// Dos tramos posibles igualmente chicos -> ambiguo, no tocar.
#[test]
fn negative_two_ambiguous_grace_spans_untouched() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    // Tramo 1: dos semicorcheas chicas.
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, Some((14.0, 10.0)));
    t = b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((14.0, 10.0)));
    t = b.push(m, t, 2, 0, Some(pitch(5, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 2, 0, Some(pitch(6, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 15.0)));
    // Tramo 2: otras dos semicorcheas casi igual de chicas.
    t = b.push(m, t, 4, 0, Some(pitch(1, 5)), false, Some((14.0, 10.0)));
    b.push(m, t, 4, 0, Some(pitch(2, 5)), false, Some((15.0, 10.0)));

    let (page, _) = b.finish_and_snap();
    assert!(measure_notes(&page, m).iter().all(|n| !n.grace));
}

/// Dos voces en el mismo pentagrama -> ni Regla 1 ni Regla 2 deben tocarlo.
#[test]
fn negative_two_voices_untouched() {
    // Regla 1 con dos voces.
    let mut b1 = Builder::new();
    b1.add_normal_measure(0, 3, 4);
    let m1 = b1.add_measure(0, 3, 4);
    let mut t = 0;
    t = b1.push(m1, t, 2, 0, Some(pitch(4, 4)), false, Some((20.0, 15.0)));
    t = b1.push(m1, t, 2, 0, Some(pitch(4, 4)), false, Some((20.0, 15.0)));
    t = b1.push(m1, t, 2, 0, Some(pitch(4, 4)), false, Some((20.0, 15.0)));
    t = b1.push(m1, t, 4, 0, Some(pitch(3, 4)), false, Some((12.0, 10.0)));
    b1.push(m1, t, 4, 0, Some(pitch(4, 4)), false, Some((12.0, 10.0)));
    let mut v2 = note(b1.page.next_id, m1, 0, 1, 1, Some(pitch(0, 4)));
    b1.page.next_id += 1;
    v2.voice = 2;
    v2.x = 220.0;
    b1.page.notes.push(v2);
    let (p1, _) = b1.finish_and_snap();
    assert!(measure_notes(&p1, m1).iter().all(|n| !n.grace));

    // Regla 2 con dos voces.
    let mut b2 = Builder::new();
    b2.add_normal_measure(0, 3, 4);
    let m2 = b2.add_measure(0, 3, 4);
    let mut t = 0;
    t = b2.push(m2, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b2.push(m2, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b2.push(m2, t, 2, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b2.push(m2, t, 5, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    b2.push(m2, t, 5, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));
    let mut v2 = note(b2.page.next_id, m2, 0, 2, 0, Some(pitch(0, 4)));
    b2.page.next_id += 1;
    v2.voice = 2;
    v2.x = 220.0;
    b2.page.notes.push(v2);
    let (p2, _) = b2.finish_and_snap();
    assert!(measure_notes(&p2, m2).iter().all(|n| n.dots == 0));
}

/// Anacrusa en el primer compás de la página -> Regla 2 no debe tocarla.
#[test]
fn negative_anacrusa_first_measure_untouched() {
    let mut b = Builder::new();
    let m0 = b.add_measure(0, 3, 4);
    // Aunque cumpla la aritmética de p5 c3, es el compás 0 de la página.
    let mut t = 0;
    t = b.push(m0, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b.push(m0, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m0, t, 2, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m0, t, 5, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    b.push(m0, t, 5, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));
    b.add_normal_measure(0, 3, 4);

    let (page, _) = b.finish_and_snap();
    assert!(measure_notes(&page, m0).iter().all(|n| n.dots == 0));
    assert!(!check::suspicious(&page, 0, true)[m0]);
}

/// Compás partido entre renglones -> Regla 2 no debe tocar ninguna mitad.
#[test]
fn negative_split_measure_across_systems_untouched() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    // Primera mitad al final del sistema 0: 2.25 negras (con negra + dos fusas).
    let m1 = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m1, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b.push(m1, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m1, t, 2, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m1, t, 5, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    b.push(m1, t, 5, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));
    // Segunda mitad al inicio del sistema 1: 0.75 negras (completa 3.0).
    let m2 = b.add_measure(1, 3, 4);
    b.x = 100.0;
    b.push(m2, 0, 3, 1, Some(pitch(2, 5)), false, Some((20.0, 14.0)));

    let (page, _) = b.finish_and_snap();
    assert!(measure_notes(&page, m1).iter().all(|n| n.dots == 0));
    assert!(!check::suspicious(&page, 0, false)[m1]);
    assert!(!check::suspicious(&page, 0, false)[m2]);
}

/// Compases con barra de repetición y compases cortos válidos (como p14 c7/c10/c58/c59) -> no tocar.
#[test]
fn negative_repeat_and_valid_short_measures_untouched() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    // Compás con repeat_end aunque cumpla la aritmética de doble puntillo.
    let m_rep = b.add_measure(0, 3, 4);
    b.page.measures[m_rep].repeat_end = true;
    let mut t = 0;
    t = b.push(m_rep, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b.push(m_rep, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m_rep, t, 2, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m_rep, t, 5, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    b.push(m_rep, t, 5, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));

    // Compás tipo p14 c59: 2/4 con negra + corchea (1.5 negras).
    let m_short = b.add_measure(0, 2, 4);
    let t = b.push(m_short, 0, 2, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    b.push(m_short, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));

    let (page, _) = b.finish_and_snap();
    assert!(measure_notes(&page, m_rep).iter().all(|n| n.dots == 0));
    assert!(measure_notes(&page, m_short).iter().all(|n| n.dots == 0));
}

/// Dos candidatos igualmente válidos para doble puntillo -> ambiguo, no tocar.
#[test]
fn negative_ambiguous_double_dot_untouched() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 4, 4);
    let m = b.add_measure(0, 4, 4);
    // 4/4, falta 0.25: do5:4. re5:16 mi5:4. fa5:16 sol5:16 (total 3.75).
    // Tanto do5:4. (+0.25, seguido de re5:16) como mi5:4. (+0.25, seguido de fa5:16) cuadran.
    let mut t = 0;
    t = b.push(m, t, 2, 1, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 4, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 2, 1, Some(pitch(2, 5)), false, Some((20.0, 14.0)));
    t = b.push(m, t, 4, 0, Some(pitch(3, 5)), false, Some((20.0, 14.0)));
    b.push(m, t, 4, 0, Some(pitch(4, 5)), false, Some((20.0, 14.0)));

    let (page, _) = b.finish_and_snap();
    let ns = measure_notes(&page, m);
    assert_eq!((ns[0].dots, ns[2].dots), (1, 1));
    assert!(check::suspicious(&page, 0, false)[m]);
}

/// Compases con `reviewed = true` o `whole_measure = true` no se tocan.
#[test]
fn negative_reviewed_and_whole_measure_untouched() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m_rev = b.add_measure(0, 3, 4);
    b.page.measures[m_rev].reviewed = true;
    let mut t = 0;
    t = b.push(m_rev, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b.push(m_rev, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m_rev, t, 2, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m_rev, t, 5, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    b.push(m_rev, t, 5, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));

    let m_wm = b.add_measure(0, 3, 4);
    let t = b.push(m_wm, 0, 2, 0, None, false, None);
    b.page.notes.last_mut().unwrap().whole_measure = true;
    b.push(m_wm, t, 4, 0, Some(pitch(3, 4)), false, Some((11.0, 10.0)));

    let (page, _) = b.finish_and_snap();
    assert!(measure_notes(&page, m_rev).iter().all(|n| n.dots == 0));
    assert!(measure_notes(&page, m_wm).iter().all(|n| !n.grace));
}

/// Sin cabezas, sin sistemas o sin notas: cero pánicos y sin cambios por falta de evidencia.
#[test]
fn safe_on_empty_or_headless_pages() {
    // 1. Página vacía.
    let mut empty = Page::default();
    repair::repair(&mut empty, &snap::Geometry::default());
    assert!(empty.notes.is_empty());

    // 2. Página con exceso pero sin cabezas -> Regla 1 no toca, sin pánicos.
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 2, 0, Some(pitch(4, 4)), false, None);
    t = b.push(m, t, 2, 0, Some(pitch(4, 4)), false, None);
    t = b.push(m, t, 2, 0, Some(pitch(4, 4)), false, None);
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, None);
    b.push(m, t, 4, 0, Some(pitch(4, 4)), false, None);
    b.heads.clear();
    let (page, _) = b.finish_and_snap();
    assert!(measure_notes(&page, m).iter().all(|n| !n.grace));

    // 3. Llamada directa a `repair` sin sistemas y con notas/cabezas raras (NaN, tamaño 0).
    let mut weird = Page {
        parts: vec![PartInfo { staves: 1 }],
        systems: vec![],
        measures: vec![Measure { beats: 3, beat_type: 4, ..Default::default() }],
        notes: vec![note(0, 0, 0, 4, 0, Some(pitch(0, 4)))],
        next_id: 1,
    };
    let bad_geom = snap::Geometry {
        systems: vec![],
        heads: vec![[f32::NAN, 0.0, 10.0, 10.0], [0.0, 0.0, 0.0, 0.0]],
        bars: vec![],
        doubtful: vec![],
    };
    repair::repair(&mut weird, &bad_geom);
    assert!(!weird.notes[0].grace);
}

/// Idempotencia: aplicar `repair` o `snap` dos veces produce exactamente la misma página.
#[test]
fn repair_and_snap_are_idempotent() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    // Compás con Regla 1 (p6 c1).
    let m1 = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m1, t, 3, 0, Some(pitch(4, 4)), false, Some((20.0, 14.0)));
    t = b.push(m1, t, 3, 0, None, false, None);
    t = b.push(m1, t, 3, 0, Some(pitch(4, 4)), false, Some((19.0, 14.0)));
    t = b.push(m1, t, 3, 0, None, false, None);
    t = b.push(m1, t, 2, 0, Some(pitch(4, 4)), true, Some((21.0, 15.0)));
    t = b.push(m1, t, 4, 0, Some(pitch(3, 4)), false, Some((14.0, 10.0)));
    b.push(m1, t, 4, 0, Some(pitch(4, 4)), false, Some((15.0, 10.0)));
    // Compás con Regla 2 (p5 c3).
    let m2 = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m2, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b.push(m2, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m2, t, 2, 0, Some(pitch(1, 5)), true, Some((20.0, 14.0)));
    t = b.push(m2, t, 5, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    b.push(m2, t, 5, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));

    let (mut page, geom) = b.finish_and_snap();
    let once = page.clone();
    repair::repair(&mut page, &geom);
    assert_eq!(page, once);
    snap::snap(&mut page, &geom);
    assert_eq!(page, once);
    assert_timeline_ok(&page, TPQ * 9);
}

/// Si las notas del tramo no tienen caja detectada cerca, falta evidencia y no se toca.
#[test]
fn negative_missing_head_evidence_untouched() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 2, 0, Some(pitch(4, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 2, 0, Some(pitch(5, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 2, 0, Some(pitch(6, 4)), false, Some((20.0, 15.0)));
    // Dos semicorcheas sin cabeza detectada cerca.
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, None);
    b.push(m, t, 4, 0, Some(pitch(4, 4)), false, None);

    let (page, _) = b.finish_and_snap();
    assert!(measure_notes(&page, m).iter().all(|n| !n.grace));
}

/// Con dos tramos que pasan el umbral, si uno es claramente más chico (>= 0.15) gana.
#[test]
fn rule1_clearly_better_span_wins() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    // Tramo 1: apenas debajo de 0.72 (~0.70 de 290).
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, Some((15.0, 13.5)));
    t = b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((15.0, 13.5)));
    t = b.push(m, t, 2, 0, Some(pitch(5, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 2, 0, Some(pitch(6, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 15.0)));
    // Tramo 2: claramente mucho más chico (~0.45 de 290).
    t = b.push(m, t, 4, 0, Some(pitch(1, 5)), false, Some((13.0, 10.0)));
    b.push(m, t, 4, 0, Some(pitch(2, 5)), false, Some((13.0, 10.0)));

    let (page, _) = b.finish_and_snap();
    let ns = measure_notes(&page, m);
    assert!(!ns[0].grace && !ns[1].grace);
    assert!(ns[5].grace && ns[6].grace && ns[5].onset == TPQ * 3 && ns[6].onset == TPQ * 3);
    assert_timeline_ok(&page, TPQ * 6);
}

/// Compás partido por barra de repetición y cierre que completa una anacrusa inicial -> no tocar.
#[test]
fn negative_split_by_repeat_and_pickup_complement_untouched() {
    // 1. Compás partido por repeat_start en el siguiente compás.
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m1 = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m1, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b.push(m1, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m1, t, 2, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b.push(m1, t, 5, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    b.push(m1, t, 5, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));
    let m2 = b.add_measure(0, 3, 4);
    b.page.measures[m2].repeat_start = true;
    b.push(m2, 0, 3, 1, Some(pitch(2, 5)), false, Some((20.0, 14.0)));

    let (page, _) = b.finish_and_snap();
    assert!(measure_notes(&page, m1).iter().all(|n| n.dots == 0));

    // 2. Anacrusa inicial de 0.75 + último compás de 2.25 que la completa.
    let mut b2 = Builder::new();
    let p0 = b2.add_measure(0, 3, 4);
    b2.push(p0, 0, 3, 1, Some(pitch(2, 5)), false, Some((20.0, 14.0)));
    b2.add_normal_measure(0, 3, 4);
    let last = b2.add_measure(0, 3, 4);
    let mut t = 0;
    t = b2.push(last, t, 3, 0, Some(pitch(0, 5)), false, Some((20.0, 14.0)));
    t = b2.push(last, t, 3, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b2.push(last, t, 2, 0, Some(pitch(1, 5)), false, Some((20.0, 14.0)));
    t = b2.push(last, t, 5, 0, Some(pitch(0, 5)), false, Some((19.0, 14.0)));
    b2.push(last, t, 5, 0, Some(pitch(1, 5)), false, Some((19.0, 14.0)));

    let (page2, _) = b2.finish_and_snap();
    assert!(measure_notes(&page2, last).iter().all(|n| n.dots == 0));
}

/// Incluso en una página de un solo compás, p4 c35 se corrige porque el tramo no contamina su referencia.
#[test]
fn rule1_p4_c35_works_even_in_single_measure_page() {
    let mut b = Builder::new();
    let m = b.add_measure(0, 3, 4);
    let mut t = 0;
    t = b.push(m, t, 2, 0, Some(pitch(6, 4)), false, Some((21.0, 16.0)));
    t = b.push(m, t, 3, 0, Some(pitch(5, 4)), false, Some((18.0, 13.0)));
    t = b.push(m, t, 3, 0, Some(pitch(4, 4)), false, Some((20.0, 15.0)));
    t = b.push(m, t, 4, 0, Some(pitch(2, 4)), false, Some((15.0, 13.0)));
    t = b.push(m, t, 4, 0, Some(pitch(3, 4)), false, Some((13.0, 16.0)));
    t = b.push(m, t, 4, 0, Some(pitch(4, 4)), false, Some((15.0, 10.0)));
    b.push(m, t, 2, 0, Some(pitch(3, 4)), true, Some((20.0, 15.0)));

    let (page, _) = b.finish_and_snap();
    let ns = measure_notes(&page, m);
    assert!(ns[3].grace && ns[4].grace && ns[5].grace);
    assert_eq!(ns[6].onset, TPQ * 2);
    assert_timeline_ok(&page, TPQ * 3);
}

/// Brahms trae tresillos sin el 3 impreso: el compás sobra igual que con adornos.
#[test]
fn negative_unmarked_triplets_untouched() {
    let small = Some((14.0, 11.0));
    let normal = Some((20.0, 15.0));
    // Seis semicorcheas en lugar de cuatro, con dos cabezas que salieron chicas.
    for chicas in [[2, 3], [4, 5]] {
        let mut b = Builder::new();
        b.add_normal_measure(0, 2, 4);
        let m = b.add_measure(0, 2, 4);
        let mut onset = 0;
        for i in 0..6 {
            let head = if chicas.contains(&i) { small } else { normal };
            onset = b.push(m, onset, 4, 0, Some(pitch(i as u8, 4)), false, head);
        }
        onset = b.push(m, onset, 3, 0, Some(pitch(0, 4)), false, normal);
        b.push(m, onset, 3, 0, None, false, None);
        let before = b.page.notes.iter().filter(|n| n.measure == m).map(|n| (n.onset, n.dur, n.grace)).collect::<Vec<_>>();
        let (page, _) = b.finish_and_snap();
        let after = measure_notes(&page, m).iter().map(|n| (n.onset, n.dur, n.grace)).collect::<Vec<_>>();
        assert_eq!(before, after);
        assert!(check::suspicious(&page, 0, false)[m], "debe seguir avisando");
    }
}

/// Una nota apenas más chica que su vecina de la misma figura no es adorno.
#[test]
fn negative_same_size_neighbor_untouched() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 2, 4);
    let m = b.add_measure(0, 2, 4);
    let mut onset = b.push(m, 0, 2, 0, Some(pitch(0, 4)), false, Some((20.0, 15.0)));
    for (i, head) in [(14.0, 12.0), (14.0, 12.0), (15.0, 12.0), (15.0, 13.0)].into_iter().enumerate() {
        onset = b.push(m, onset, 4, 0, Some(pitch(i as u8, 4)), false, Some(head));
    }
    b.push(m, onset, 3, 0, None, false, None);
    let (page, _) = b.finish_and_snap();
    assert!(measure_notes(&page, m).iter().all(|n| !n.grace));
}

/// Brahms p. 41: corchea y nueve fusas (tresillos). La primera fusa no es el remate de un doble puntillo.
#[test]
fn negative_double_dot_before_a_long_run_untouched() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 2, 4);
    let m = b.add_measure(0, 2, 4);
    let head = Some((20.0, 15.0));
    let mut onset = b.push(m, 0, 3, 0, Some(pitch(3, 3)), false, head);
    for i in 0..9 {
        onset = b.push(m, onset, 5, 0, Some(pitch(i % 7, 3)), false, head);
    }
    let (page, _) = b.finish_and_snap();
    assert!(measure_notes(&page, m).iter().all(|n| n.dots == 0));
    assert_eq!(measure_notes(&page, m).last().map(|n| n.onset + n.dur), Some(onset));
}

// ============================================================================
// Silencios que el lector señala como dudosos
// ============================================================================

#[test]
fn doubtful_rest_is_flagged_until_fixed() {
    let mut b = Builder::new();
    b.add_normal_measure(0, 3, 4);
    let m = b.add_measure(0, 3, 4);
    let (x, y) = (b.x, 100.0);
    let t = b.push(m, 0, 2, 0, None, false, None);
    let t = b.push(m, t, 2, 0, None, false, None);
    b.push(m, t, 2, 0, Some(pitch(6, 4)), false, Some((20.0, 15.0)));
    let mut geometry = b.geometry();
    let read = |geometry: &snap::Geometry| {
        let mut page = b.page.clone();
        snap::snap(&mut page, geometry);
        page
    };
    assert!(!check::suspicious(&read(&geometry), 0, false)[m]);
    // Lejos de cualquier silencio, o sobre una nota: no marca nada.
    geometry.doubtful = vec![[x + 15.0, y], [x + 80.0, y]];
    assert!(!check::suspicious(&read(&geometry), 0, false)[m]);

    geometry.doubtful = vec![[x + 0.4, y]];
    let mut page = read(&geometry);
    assert_eq!(measure_notes(&page, m).iter().map(|n| n.doubtful).collect::<Vec<_>>(), [true, false, false]);
    assert!(check::suspicious(&page, 0, false)[m]);
    // Lo guardado conserva el aviso.
    let copy: Page = serde_json::from_str(&serde_json::to_string(&page).unwrap()).unwrap();
    assert!(check::suspicious(&copy, 0, false)[m]);
    // Se quita al aceptar el compás o al poner la nota.
    let mut ok = page.clone();
    ok.measures[m].reviewed = true;
    assert!(!check::suspicious(&ok, 0, false)[m]);
    page.notes.iter_mut().find(|n| n.doubtful).unwrap().pitch = Some(pitch(1, 5));
    assert!(!check::suspicious(&page, 0, false)[m]);
}
