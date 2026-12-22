//! Sonido de Atril: sintetizador con SoundFont, metrónomo y reloj de reproducción.

mod amp;
mod output;
mod renderer;

pub use output::Player;
pub use renderer::{Command, Position, Renderer};

/// Instrumentos que ofrece la app: (id, programa General MIDI, transposición).
/// Guitarra y bajo suenan una octava abajo de lo escrito.
/// La eléctrica usa la cuerda limpia y pasa por el amplificador de `amp.rs`.
pub const INSTRUMENTS: [(&str, i32, i32); 5] = [
    ("violin", 40, 0),
    ("piano", 0, 0),
    ("guitarra-acustica", 25, -12),
    ("guitarra-electrica", ELECTRIC, -12),
    ("bajo", 33, -12),
];

pub(crate) const ELECTRIC: i32 = 27;
