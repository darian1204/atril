use serde::{Deserialize, Serialize};

/// Pulsos internos por negra. Divisible entre tresillos, quintillos, septillos y semifusas.
pub const TPQ: i64 = 10080;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pitch {
    /// 0 = do … 6 = si
    pub step: u8,
    pub alter: i8,
    pub octave: i8,
}

impl Pitch {
    pub fn midi(self) -> i32 {
        const SEMITONES: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
        (self.octave as i32 + 1) * 12 + SEMITONES[self.step as usize % 7] + self.alter as i32
    }

    /// Altura escrita, contada en líneas y espacios.
    pub fn diatonic(self) -> i32 {
        self.octave as i32 * 7 + self.step as i32
    }

    pub fn from_diatonic(d: i32, alter: i8) -> Self {
        Pitch { step: d.rem_euclid(7) as u8, alter, octave: d.div_euclid(7) as i8 }
    }
}

/// Alteración que pone la armadura a un grado (0 = do … 6 = si).
pub fn key_alter(fifths: i8, step: u8) -> i8 {
    const SHARPS: [u8; 7] = [3, 0, 4, 1, 5, 2, 6];
    if fifths > 0 && SHARPS[..(fifths as usize).min(7)].contains(&step) {
        1
    } else if fifths < 0 && SHARPS[7 - ((-fifths) as usize).min(7)..].contains(&step) {
        -1
    } else {
        0
    }
}

/// Duración de una figura: 0 = redonda, 1 = blanca, 2 = negra … 6 = semifusa.
pub fn figure_ticks(figure: u8, dots: u8, tuplet: Option<(u8, u8)>) -> i64 {
    let base = (TPQ * 4) >> figure.min(7);
    let mut total = base;
    for d in 1..=dots.min(3) {
        total += base >> d;
    }
    match tuplet {
        Some((actual, normal)) if actual > 0 => total * normal as i64 / actual as i64,
        _ => total,
    }
}

/// Semitonos por transponer cuando la clave ya desplaza la octava.
pub fn effective_transpose(transpose: i32, clef_octave: i8) -> i32 {
    if transpose < 0 && clef_octave < 0 {
        (transpose + 12 * (clef_octave as i32).abs()).min(0)
    } else {
        transpose
    }
}

fn is_zero(v: &i8) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: u32,
    pub measure: usize,
    pub part: usize,
    pub staff: u8,
    pub voice: u8,
    /// Inicio dentro del compás.
    pub onset: i64,
    pub dur: i64,
    pub figure: u8,
    pub dots: u8,
    pub tuplet: Option<(u8, u8)>,
    /// `None` es silencio.
    pub pitch: Option<Pitch>,
    /// Altura que tenía antes de cambiarla a silencio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silenced: Option<Pitch>,
    /// Octavas que desplaza la clave (por ejemplo -1 en clave de sol con 8 debajo).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub clef_octave: i8,
    pub grace: bool,
    pub trill: bool,
    pub mordent: bool,
    pub tie_start: bool,
    pub tie_stop: bool,
    /// El usuario quitó la ligadura hacia la nota siguiente.
    #[serde(default, skip_serializing_if = "is_false")]
    pub untied: bool,
    pub staccato: bool,
    pub tenuto: bool,
    pub accent: bool,
    pub slurred: bool,
    pub fermata: bool,
    pub velocity: u8,
    /// Silencio que ocupa el compás completo.
    pub whole_measure: bool,
    /// Silencio que para el lector era una nota, pero sin saber de qué tono.
    #[serde(default, skip_serializing_if = "is_false")]
    pub doubtful: bool,
    /// Posición en la imagen de la página.
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Measure {
    pub system: usize,
    pub beats: u8,
    pub beat_type: u8,
    pub fifths: i8,
    pub x0: f32,
    pub x1: f32,
    pub repeat_start: bool,
    pub repeat_end: bool,
    pub endings: Vec<u8>,
    /// Alguien revisó el compás y lo dio por bueno.
    pub reviewed: bool,
}

impl Measure {
    pub fn nominal(&self) -> i64 {
        TPQ * 4 * self.beats.max(1) as i64 / self.beat_type.max(1) as i64
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StaffBox {
    pub part: usize,
    pub staff: u8,
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct System {
    pub staffs: Vec<StaffBox>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PartInfo {
    pub staves: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub parts: Vec<PartInfo>,
    pub systems: Vec<System>,
    pub measures: Vec<Measure>,
    pub notes: Vec<Note>,
    pub next_id: u32,
}

impl Page {
    pub fn note(&self, id: u32) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitches_and_keys() {
        assert_eq!(Pitch { step: 5, alter: 0, octave: 4 }.midi(), 69);
        assert_eq!(key_alter(2, 3), 1); // re mayor: fa#
        assert_eq!(key_alter(2, 0), 1); // do#
        assert_eq!(key_alter(2, 4), 0);
        assert_eq!(key_alter(-1, 6), -1); // fa mayor: sib
        assert_eq!(key_alter(-2, 2), -1); // mib
        assert_eq!(key_alter(-2, 5), 0);
        for d in 0..70 {
            assert_eq!(Pitch::from_diatonic(d, 0).diatonic(), d);
        }
    }

    /// La tabla de figuras: cuántas caben en un compás de 4/4.
    #[test]
    fn figures_fill_a_measure() {
        for (figure, count) in [(0, 1), (1, 2), (2, 4), (3, 8), (4, 16), (5, 32), (6, 64)] {
            assert_eq!(figure_ticks(figure, 0, None) * count, TPQ * 4);
        }
        assert_eq!(figure_ticks(2, 1, None), TPQ * 3 / 2);
        assert_eq!(figure_ticks(2, 2, None), TPQ * 7 / 4);
        assert_eq!(figure_ticks(3, 0, Some((3, 2))) * 3, TPQ);
    }
}
