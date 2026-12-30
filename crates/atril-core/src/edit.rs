//! Correcciones que se hacen con el dedo sobre la partitura.

use crate::model::*;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Edit {
    /// Sube o baja líneas y espacios; toma la alteración de la armadura.
    Step { id: u32, by: i32 },
    Octave { id: u32, by: i8 },
    Alter { id: u32, alter: i8 },
    Figure { id: u32, figure: u8 },
    Dots { id: u32, dots: u8 },
    Triplet { id: u32 },
    Trill { id: u32 },
    /// Liga o suelta la nota con la siguiente de la misma altura.
    Tie { id: u32 },
    /// Cambia entre nota y silencio.
    Rest { id: u32 },
    /// Agrega una copia después de la nota.
    InsertAfter { id: u32 },
    /// Agrega otra nota al mismo tiempo, una tercera arriba.
    AddToChord { id: u32 },
    Delete { id: u32 },
    Reviewed { measure: usize, reviewed: bool },
    /// Cambia la métrica desde un compás hasta el siguiente cambio de métrica.
    Time { measure: usize, beats: u8, beat_type: u8 },
}

fn same_voice(a: &Note, b: &Note) -> bool {
    a.measure == b.measure && a.part == b.part && a.staff == b.staff && a.voice == b.voice
}

/// Recorre las notas que siguen en la misma voz del compás.
fn shift_after(page: &mut Page, anchor: &Note, from: i64, delta: i64) {
    for n in page.notes.iter_mut().filter(|n| same_voice(n, anchor) && n.onset >= from) {
        n.onset = (n.onset + delta).max(0);
    }
}

fn set_duration(page: &mut Page, id: u32, change: impl Fn(&mut Note)) -> Result<(), String> {
    let anchor = page.note(id).ok_or("La nota ya no existe")?.clone();
    if anchor.grace {
        return Err("Las notas de adorno no cambian de duración".into());
    }
    let mut edited = anchor.clone();
    edited.whole_measure = false;
    change(&mut edited);
    edited.dur = figure_ticks(edited.figure, edited.dots, edited.tuplet);
    let end = anchor.onset + anchor.dur;
    shift_after(page, &anchor, end.max(anchor.onset + 1), edited.dur - anchor.dur);
    // Todo el acorde comparte la duración.
    for n in page.notes.iter_mut().filter(|n| same_voice(n, &anchor) && n.onset == anchor.onset && !n.grace) {
        (n.figure, n.dots, n.tuplet, n.dur) = (edited.figure, edited.dots, edited.tuplet, edited.dur);
        n.whole_measure = false;
    }
    Ok(())
}

/// Aplica la corrección y devuelve la nota que debe quedar seleccionada.
pub fn apply(page: &mut Page, edit: &Edit) -> Result<Option<u32>, String> {
    let missing = "La nota ya no existe";
    match *edit {
        Edit::Step { id, by } => {
            let measure = page.note(id).ok_or(missing)?.measure;
            let fifths = page.measures[measure].fifths;
            let n = page.notes.iter_mut().find(|n| n.id == id).ok_or(missing)?;
            let pitch = n.pitch.ok_or("Es un silencio")?;
            let d = (pitch.diatonic() + by).clamp(0, 69);
            n.pitch = Some(Pitch::from_diatonic(d, key_alter(fifths, d.rem_euclid(7) as u8)));
            Ok(Some(id))
        }
        Edit::Octave { id, by } => {
            let n = page.notes.iter_mut().find(|n| n.id == id).ok_or(missing)?;
            let pitch = n.pitch.as_mut().ok_or("Es un silencio")?;
            pitch.octave = (pitch.octave + by).clamp(0, 9);
            Ok(Some(id))
        }
        Edit::Alter { id, alter } => {
            let n = page.notes.iter_mut().find(|n| n.id == id).ok_or(missing)?;
            n.pitch.as_mut().ok_or("Es un silencio")?.alter = alter.clamp(-2, 2);
            Ok(Some(id))
        }
        Edit::Figure { id, figure } => {
            set_duration(page, id, |n| {
                n.figure = figure.min(6);
                n.dots = 0;
            })?;
            Ok(Some(id))
        }
        Edit::Dots { id, dots } => {
            set_duration(page, id, |n| n.dots = dots.min(2))?;
            Ok(Some(id))
        }
        Edit::Triplet { id } => {
            set_duration(page, id, |n| n.tuplet = if n.tuplet.is_some() { None } else { Some((3, 2)) })?;
            Ok(Some(id))
        }
        Edit::Trill { id } => {
            let n = page.notes.iter_mut().find(|n| n.id == id).ok_or(missing)?;
            n.trill = !n.trill && n.pitch.is_some();
            Ok(Some(id))
        }
        Edit::Tie { id } => {
            let n = page.notes.iter_mut().find(|n| n.id == id).ok_or(missing)?;
            if n.pitch.is_some() {
                n.tie_start = !n.tie_start;
                n.untied = !n.tie_start;
            } else {
                n.tie_start = false;
                n.untied = false;
            }
            Ok(Some(id))
        }
        Edit::Rest { id } => {
            let anchor = page.note(id).ok_or(missing)?.clone();
            if anchor.pitch.is_some() {
                page.notes.retain(|n| {
                    n.id == id || n.grace || !(same_voice(n, &anchor) && n.onset == anchor.onset)
                });
            }
            // Al volver a nota recupera su altura; si nació como silencio, toma la más cercana de la voz.
            let near = page
                .notes
                .iter()
                .filter(|n| n.part == anchor.part && n.staff == anchor.staff && n.pitch.is_some())
                .min_by_key(|n| n.measure.abs_diff(anchor.measure) as i64 * TPQ * 16 + (n.onset - anchor.onset).abs())
                .and_then(|n| n.pitch);
            let n = page.notes.iter_mut().find(|n| n.id == id).ok_or(missing)?;
            (n.pitch, n.silenced) = match n.pitch {
                Some(pitch) => (None, Some(pitch)),
                None => (n.silenced.or(near).or(Some(Pitch { step: 6, alter: 0, octave: 4 })), None),
            };
            (n.trill, n.tie_start, n.tie_stop, n.untied, n.whole_measure) = (false, false, false, false, false);
            Ok(Some(id))
        }
        Edit::InsertAfter { id } => {
            let anchor = page.note(id).ok_or(missing)?.clone();
            let mut new = anchor.clone();
            if new.grace || new.dur == 0 {
                new.grace = false;
                new.dur = figure_ticks(new.figure, new.dots, new.tuplet);
            }
            new.id = page.next_id;
            page.next_id += 1;
            new.onset = anchor.onset + anchor.dur;
            new.silenced = None;
            (new.trill, new.tie_start, new.tie_stop, new.untied, new.fermata, new.whole_measure) =
                (false, false, false, false, false, false);
            let next_x = page
                .notes
                .iter()
                .filter(|n| n.measure == anchor.measure && n.part == anchor.part && n.x > anchor.x + 2.0)
                .map(|n| n.x)
                .fold(page.measures[anchor.measure].x1, f32::min);
            new.x = (anchor.x + next_x.max(anchor.x + 4.0)) / 2.0;
            shift_after(page, &anchor, new.onset.max(anchor.onset + anchor.dur.max(1)), new.dur);
            let id = new.id;
            page.notes.push(new);
            Ok(Some(id))
        }
        Edit::AddToChord { id } => {
            let mut new = page.note(id).ok_or(missing)?.clone();
            let pitch = new.pitch.ok_or("Es un silencio")?;
            let d = pitch.diatonic() + 2;
            let fifths = page.measures[new.measure].fifths;
            new.pitch = Some(Pitch::from_diatonic(d, key_alter(fifths, d.rem_euclid(7) as u8)));
            new.id = page.next_id;
            page.next_id += 1;
            (new.trill, new.tie_start, new.tie_stop, new.untied) = (false, false, false, false);
            let id = new.id;
            page.notes.push(new);
            Ok(Some(id))
        }
        Edit::Delete { id } => {
            let anchor = page.note(id).ok_or(missing)?.clone();
            page.notes.retain(|n| n.id != id);
            let chord_left =
                page.notes.iter().any(|n| same_voice(n, &anchor) && n.onset == anchor.onset && !n.grace);
            if !chord_left && !anchor.grace {
                shift_after(page, &anchor, anchor.onset + 1, -anchor.dur);
            }
            // La selección pasa a la nota anterior.
            Ok(page
                .notes
                .iter()
                .filter(|n| same_voice(n, &anchor) && (n.onset < anchor.onset || chord_left && n.onset == anchor.onset))
                .max_by_key(|n| n.onset)
                .map(|n| n.id))
        }
        Edit::Reviewed { measure, reviewed } => {
            page.measures.get_mut(measure).ok_or("El compás no existe")?.reviewed = reviewed;
            Ok(None)
        }
        Edit::Time { measure, beats, beat_type } => {
            if !(1..=24).contains(&beats) || !matches!(beat_type, 1 | 2 | 4 | 8 | 16) {
                return Err("Métrica no válida".into());
            }
            let first = page.measures.get(measure).ok_or("El compás no existe")?;
            let old = (first.beats, first.beat_type);
            for m in &mut page.measures[measure..] {
                if (m.beats, m.beat_type) != old {
                    break;
                }
                (m.beats, m.beat_type) = (beats, beat_type);
            }
            Ok(None)
        }
    }
}
