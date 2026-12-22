//! Convierte la partitura en eventos de sonido, clics de metrónomo y posiciones de la línea.

use crate::check::content_len;
use crate::model::*;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub tick: i64,
    /// 0 apaga la nota.
    pub velocity: u8,
    pub key: u8,
    /// Mano: 0 derecha, 1 izquierda.
    pub staff: u8,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Click {
    pub tick: i64,
    pub strong: bool,
}

/// Un compás en el orden en que suena.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Step {
    pub page: usize,
    pub measure: usize,
    pub start: i64,
    pub len: i64,
}

/// Un punto por el que pasa la línea.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct CursorPoint {
    pub tick: i64,
    pub page: usize,
    pub system: usize,
    pub x: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Timeline {
    pub events: Vec<Event>,
    pub clicks: Vec<Click>,
    pub steps: Vec<Step>,
    pub cursor: Vec<CursorPoint>,
    pub end: i64,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub part: usize,
    pub repeats: bool,
    /// Semitonos entre lo escrito y lo que suena.
    pub transpose: i32,
    /// Negras por minuto; define la rapidez de los trinos.
    pub bpm: f64,
}

/// Orden de los compases con repeticiones y casillas de primera y segunda vez.
fn play_order(pages: &[&Page], repeats: bool) -> Vec<(usize, usize)> {
    let flat: Vec<(usize, usize)> =
        pages.iter().enumerate().flat_map(|(p, page)| (0..page.measures.len()).map(move |m| (p, m))).collect();
    if !repeats {
        // Sin repetir se toca la última vez: se salta la primera casilla si hay segunda.
        let has_second = |from: usize| {
            flat[from..].iter().map(|&(p, m)| &pages[p].measures[m].endings).take(12).any(|e| e.contains(&2))
        };
        return (0..flat.len())
            .filter(|&i| {
                let e = &pages[flat[i].0].measures[flat[i].1].endings;
                !(e.contains(&1) && !e.contains(&2) && has_second(i))
            })
            .map(|i| flat[i])
            .collect();
    }
    let mut out = Vec::new();
    let (mut start, mut pass, mut i) = (0, 1u8, 0);
    let mut in_later_ending = false;
    while i < flat.len() && out.len() < flat.len() * 4 {
        let measure = &pages[flat[i].0].measures[flat[i].1];
        if in_later_ending && measure.endings.is_empty() {
            (start, pass, in_later_ending) = (i, 1, false);
        }
        if measure.repeat_start && i != start {
            (start, pass) = (i, 1);
        }
        if !measure.endings.is_empty() && !measure.endings.contains(&pass) {
            i += 1;
            continue;
        }
        in_later_ending |= measure.endings.iter().any(|&e| e > 1) && pass > 1;
        out.push(flat[i]);
        if measure.repeat_end {
            if pass == 1 {
                pass = 2;
                i = start;
                continue;
            }
            if !in_later_ending {
                (start, pass) = (i + 1, 1);
            }
        }
        i += 1;
    }
    out
}

pub fn build(pages: &[&Page], options: Options) -> Timeline {
    let mut out = Timeline::default();
    let mut sounding: Vec<Sounding> = Vec::new();
    let mut now = 0i64;
    let mut beat_offset = 0i64;

    for (p, m) in play_order(pages, options.repeats) {
        let page = pages[p];
        let measure = &page.measures[m];
        let part = options.part.min(page.parts.len().saturating_sub(1));
        let len = content_len(page, m, part).max(1);

        // Metrónomo: en compases compuestos marca la negra con puntillo.
        let nominal = measure.nominal();
        let compound = measure.beat_type == 8 && measure.beats > 3 && measure.beats % 3 == 0;
        let beat = TPQ * 4 / measure.beat_type.max(1) as i64 * if compound { 3 } else { 1 };
        if out.steps.is_empty() && len < nominal {
            beat_offset = nominal - len; // anacrusa
        }
        let mut t = (beat - beat_offset % beat) % beat;
        while t < len {
            out.clicks.push(Click { tick: now + t, strong: (beat_offset + t) % nominal == 0 });
            t += beat;
        }
        beat_offset = if beat_offset + len < nominal { beat_offset + len } else { 0 };

        let mut notes: Vec<&Note> = page.notes.iter().filter(|n| n.measure == m && n.part == part).collect();
        notes.sort_by_key(|n| (n.onset, !n.grace, n.id));

        // Línea: un punto por cada inicio de nota.
        for n in notes.iter().filter(|n| !n.grace && !n.whole_measure) {
            let tick = now + n.onset;
            match out.cursor.last_mut() {
                Some(c) if c.tick == tick && c.page == p && c.system == measure.system => {
                    if n.pitch.is_some() {
                        c.x = c.x.min(n.x);
                    }
                }
                _ => out.cursor.push(CursorPoint { tick, page: p, system: measure.system, x: n.x }),
            }
        }
        if !out.cursor.last().is_some_and(|c| c.tick >= now) {
            out.cursor.push(CursorPoint { tick: now, page: p, system: measure.system, x: measure.x0 });
        }

        add_notes(&mut sounding, &notes, measure, now, options);
        out.steps.push(Step { page: p, measure: m, start: now, len });
        now += len;
    }
    out.end = now;
    finish_cursor(&mut out, pages);

    for s in &sounding {
        let len = ((s.end - s.start) as f64 * s.gate) as i64;
        out.events.push(Event { tick: s.start, velocity: s.velocity, key: s.key, staff: s.staff });
        out.events.push(Event { tick: s.start + len.max(1), velocity: 0, key: s.key, staff: s.staff });
    }
    // Primero se apagan las notas y luego suenan las nuevas.
    out.events.sort_by_key(|e| (e.tick, e.velocity > 0));
    out
}

struct Sounding {
    start: i64,
    end: i64,
    key: u8,
    velocity: u8,
    staff: u8,
    gate: f64,
    tied: bool,
}

fn add_notes(out: &mut Vec<Sounding>, notes: &[&Note], measure: &Measure, now: i64, options: Options) {
    let key_of = |p: Pitch| (p.midi() + options.transpose).clamp(0, 127) as u8;
    // ~13 notas por segundo, sin importar el tempo.
    let quick = ((TPQ as f64 * options.bpm / 60.0 * 0.075) as i64).max(1);

    for (i, n) in notes.iter().enumerate() {
        let Some(pitch) = n.pitch else { continue };
        if n.grace {
            continue;
        }
        let key = key_of(pitch);
        let (mut start, mut end) = (now + n.onset, now + n.onset + n.dur);
        if n.dur <= 0 {
            continue;
        }
        if n.fermata {
            end = start + n.dur; // la espera del calderón queda a gusto del intérprete
        }
        let gate = if n.staccato {
            0.5
        } else if n.slurred || n.tenuto {
            1.0
        } else {
            0.93
        };
        let velocity = if n.accent { n.velocity.saturating_add(16).min(127) } else { n.velocity };
        let sound = |start, end, key, gate, tied| Sounding { start, end, key, velocity, staff: n.staff, gate, tied };

        // Continúa una nota ligada.
        if let Some(previous) = out
            .iter_mut()
            .rev()
            .take(64)
            .find(|s| s.key == key && s.staff == n.staff && s.end == start && (s.tied || n.tie_stop))
        {
            previous.end = end;
            previous.tied = n.tie_start;
            continue;
        }

        // Los adornos le quitan tiempo a la nota que adornan.
        let graces: Vec<&&Note> = notes[..i]
            .iter()
            .rev()
            .take_while(|g| g.onset == n.onset)
            .filter(|g| g.grace && g.staff == n.staff && g.voice == n.voice && g.pitch.is_some())
            .collect();
        let first_of_chord =
            !notes[..i].iter().any(|o| !o.grace && o.onset == n.onset && o.staff == n.staff && o.voice == n.voice);
        if !graces.is_empty() {
            let each = quick.min(n.dur / (2 * graces.len() as i64));
            for g in graces.iter().rev() {
                if let (true, Some(p)) = (first_of_chord, g.pitch) {
                    out.push(sound(start, start + each, key_of(p), 1.0, false));
                }
                start += each;
            }
        }

        if n.trill || n.mordent {
            let d = pitch.diatonic() + if n.mordent { -1 } else { 1 };
            let other = key_of(Pitch::from_diatonic(d, key_alter(measure.fifths, d.rem_euclid(7) as u8)));
            let turns = if n.mordent { 2 } else { ((end - start) / quick).max(3) & !1 };
            let each = quick.min((end - start) / (turns + 1));
            // Termina en la nota principal.
            for k in 0..turns {
                let k_key = if k % 2 == 0 { key } else { other };
                out.push(sound(start, start + each, k_key, 1.0, false));
                start += each;
            }
        }
        out.push(sound(start, end, key, gate, n.tie_start));
    }
}

/// Cierra cada renglón en su orilla y evita que la línea retroceda.
fn finish_cursor(out: &mut Timeline, pages: &[&Page]) {
    let mut points: Vec<CursorPoint> = Vec::with_capacity(out.cursor.len() + 32);
    for step in &out.steps {
        let measure = &pages[step.page].measures[step.measure];
        let same_line = |p: &CursorPoint| p.page == step.page && p.system == measure.system;
        for c in out.cursor.iter().skip(out.cursor.partition_point(|c| c.tick < step.start)) {
            if c.tick >= step.start + step.len {
                break;
            }
            let mut c = *c;
            // Un salto atrás dentro del mismo renglón es una repetición, no un error.
            if let Some(last) = points.last()
                && last.tick >= step.start
                && same_line(last)
            {
                c.x = c.x.max(last.x);
            }
            points.push(c);
        }
        points.push(CursorPoint {
            tick: step.start + step.len,
            page: step.page,
            system: measure.system,
            x: measure.x1,
        });
    }
    // El cierre de compás solo hace falta si la línea salta después.
    let keep: Vec<bool> = (0..points.len())
        .map(|i| match points.get(i + 1) {
            Some(next) if next.tick == points[i].tick => {
                next.page != points[i].page || next.system != points[i].system || next.x < points[i].x - 40.0
            }
            _ => true,
        })
        .collect();
    let mut index = 0;
    points.retain(|_| {
        index += 1;
        keep[index - 1]
    });
    out.cursor = points;
}
