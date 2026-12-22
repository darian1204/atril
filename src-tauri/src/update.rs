//! Actualizaciones en Windows. En la tablet las hace `Actualizador.kt`.
//!
//! `latest.json` trae dos descargas: la completa y una ligera sin el lector de
//! partituras, que pesa casi todo y rara vez cambia.

use crate::{App, library::Result};
use atril_audio::Command;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

const LIGHT: &str = "windows-x86_64-ligera";

#[derive(Serialize)]
pub struct Found {
    version: String,
    notes: String,
}

/// El lector instalado, o vacío si no se sabe cuál es.
fn installed_reader(handle: &AppHandle) -> String {
    let path = handle.path().resource_dir().map(|d| d.join("reader/python/lector.id"));
    path.ok().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default().trim().to_string()
}

/// Sirve la descarga ligera si el lector que pide la versión nueva es el que ya está.
fn light_is_enough(manifest: &serde_json::Value, installed: &str) -> bool {
    !installed.is_empty() && manifest["lector"] == installed && manifest["platforms"][LIGHT].is_object()
}

async fn latest(handle: &AppHandle) -> Result<Option<Update>> {
    let offline = |e: tauri_plugin_updater::Error| {
        eprintln!("actualización: {e}");
        "No pude buscar actualizaciones. Revisa la conexión a internet.".to_string()
    };
    let Some(update) = handle.updater().map_err(offline)?.check().await.map_err(offline)? else { return Ok(None) };
    if !light_is_enough(&update.raw_json, &installed_reader(handle)) {
        return Ok(Some(update));
    }
    let light = handle.updater_builder().target(LIGHT).build().map_err(offline)?;
    light.check().await.map_err(offline)
}

#[tauri::command]
pub async fn update_check(handle: AppHandle) -> Result<Option<Found>> {
    Ok(latest(&handle).await?.map(|u| Found { version: u.version, notes: u.body.unwrap_or_default() }))
}

/// Descarga, comprueba la firma, instala y vuelve a abrir Atril. Avisa el avance con `updating`.
#[tauri::command]
pub async fn update_install(handle: AppHandle) -> Result<()> {
    let update = latest(&handle).await?.ok_or("Ya tienes la versión más reciente")?;
    let (mut received, mut told) = (0u64, -1i64);
    let bytes = update
        .download(
            |chunk, total| {
                received += chunk as u64;
                let percent = total.map_or(0, |t| (received * 100 / t.max(1)) as i64);
                if percent != told {
                    told = percent;
                    let _ = handle.emit("updating", percent);
                }
            },
            || {},
        )
        .await
        .map_err(|e| {
            eprintln!("actualización: {e}");
            "La descarga se interrumpió. Vuelve a intentarlo."
        })?;
    let app = handle.state::<App>();
    app.send(Command::Pause);
    app.reader.stop(true);
    // Si todo sale bien, esto cierra la app y no regresa.
    update.install(bytes).map_err(|e| {
        app.reader.stop(false);
        format!("No se pudo instalar: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_download_only_with_the_same_reader() {
        let manifest = serde_json::json!({ "lector": "abc", "platforms": { LIGHT: {} } });
        assert!(light_is_enough(&manifest, "abc"));
        assert!(!light_is_enough(&manifest, "otro"));
        assert!(!light_is_enough(&manifest, ""));
        assert!(!light_is_enough(&serde_json::json!({ "lector": "abc", "platforms": {} }), "abc"));
        assert!(!light_is_enough(&serde_json::json!({ "platforms": { LIGHT: {} } }), "abc"));
    }
}
