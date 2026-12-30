//! Núcleo de Atril: partitura, correcciones, revisión de compases y línea de tiempo.
//! No depende de la interfaz ni del audio.

pub mod check;
pub mod edit;
pub mod model;
pub mod musicxml;
pub mod repair;
pub mod snap;
pub mod timeline;

pub use model::*;
