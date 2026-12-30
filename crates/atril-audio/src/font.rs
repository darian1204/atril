//! Carga del banco SoundFont con afinación corregida para muestras agudas del violín.

use rustysynth::SoundFont;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

/// Corrección en cents que se resta a la afinación de fábrica de cada muestra.
const VIOLIN_TUNING: [(&[u8], i8); 5] = [
    (b"Violin-F5", -12),
    (b"Violin-F#5", -27),
    (b"Violin-B5", -24),
    (b"Violin-D#6", -25),
    (b"Violin-F#6", -21),
];

fn u32_le(bytes: &[u8], at: usize) -> Option<usize> {
    let chunk: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(chunk) as usize)
}

fn patch_violin(bytes: &mut [u8]) -> Result<(), String> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"sfbk" {
        return Err("El banco de sonidos no es un archivo SF2 válido".into());
    }
    let riff_size = u32_le(bytes, 4).ok_or("El banco de sonidos está incompleto")?;
    let riff_end = 8usize.checked_add(riff_size).ok_or("Tamaño RIFF inválido")?;
    if riff_end > bytes.len() {
        return Err("El banco de sonidos está incompleto".into());
    }

    let mut pos = 12;
    while pos + 8 <= riff_end {
        let size = u32_le(bytes, pos + 4).ok_or("El banco de sonidos está incompleto")?;
        let data = pos + 8;
        let end = data.checked_add(size).ok_or("Tamaño de bloque inválido")?;
        if end > riff_end {
            return Err("El banco de sonidos está incompleto".into());
        }
        if &bytes[pos..pos + 4] == b"LIST" {
            if size < 4 {
                return Err("El banco de sonidos está dañado".into());
            }
            if &bytes[data..data + 4] == b"pdta" {
                let mut p = data + 4;
                while p + 8 <= end {
                    let csize = u32_le(bytes, p + 4).ok_or("El banco de sonidos está incompleto")?;
                    let cdata = p + 8;
                    let cend = cdata.checked_add(csize).ok_or("Tamaño de bloque inválido")?;
                    if cend > end {
                        return Err("El banco de sonidos está incompleto".into());
                    }
                    if &bytes[p..p + 4] == b"shdr" {
                        // Cada registro de shdr mide 46 bytes: nombre en 0..20, pitchCorrection en 41.
                        for rec in bytes[cdata..cend].chunks_exact_mut(46) {
                            let len = rec[..20].iter().position(|&b| b == 0).unwrap_or(20);
                            if let Some(&(_, delta)) = VIOLIN_TUNING.iter().find(|&&(name, _)| name == &rec[..len]) {
                                rec[41] = (rec[41] as i8).saturating_add(delta) as u8;
                            }
                        }
                    }
                    let step = csize.checked_add(csize & 1).ok_or("Tamaño de bloque inválido")?;
                    p = cdata.checked_add(step).ok_or("Tamaño de bloque inválido")?;
                }
            }
        }
        let step = size.checked_add(size & 1).ok_or("Tamaño de bloque inválido")?;
        pos = data.checked_add(step).ok_or("Tamaño de bloque inválido")?;
    }
    Ok(())
}

/// Lee el banco SoundFont a memoria y corrige la afinación del violín agudo sin tocar el disco.
pub fn load_font(path: impl AsRef<Path>) -> Result<Arc<SoundFont>, String> {
    let mut bytes =
        std::fs::read(path.as_ref()).map_err(|e| format!("No se pudo abrir el banco de sonidos: {e}"))?;
    patch_violin(&mut bytes)?;
    let mut cursor = Cursor::new(bytes);
    SoundFont::new(&mut cursor).map(Arc::new).map_err(|e| e.to_string())
}
