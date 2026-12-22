# Atril

App de Windows que lee partituras (PDF o imagen) y las toca mientras una línea avanza sobre la hoja. Todo corre en la computadora, sin internet.

## Partes

| Carpeta | Qué hace |
|---|---|
| `crates/atril-core` | Notas, lectura de MusicXML, revisión de compases, correcciones y línea de tiempo |
| `crates/atril-audio` | Sonido (SoundFont), metrónomo, cuenta y repetición de tramo |
| `src-tauri` | Biblioteca, PDF, cola de lectura y comandos de la app |
| `src` | Interfaz en TypeScript |
| `reader` | Lector de partituras (homr, en Python) |

## Preparar

Requiere Rust, Visual Studio Build Tools (C++), Node y `uv`. Hacen falta dos archivos que no están en git: `assets/GeneralUser-GS.sf2` y `vendor/pdfium/bin/pdfium.dll`.

```bash
npm install
uv venv --python 3.12 reader/.venv
uv pip install --python reader/.venv -r reader/requirements.txt
```

## Comandos

```bash
npm run tauri dev      # abrir en desarrollo
cargo test             # pruebas
npm run instalador     # instalador con el lector incluido (en Git Bash)
```

`ATRIL_LIBRARY` cambia la carpeta de la biblioteca (útil para probar). La normal está en `%APPDATA%\mx.atril.partituras\library`.

## Límites conocidos

- No sigue D.C., D.S. ni Coda. Los calderones no alargan la nota.
- La revisión automática solo detecta compases cuya duración no cuadra. Una alteración mal leída no se marca.
- No lee partituras escritas a mano ni tablatura.

## Licencias

Uses homr (https://github.com/liebharc/homr), licensed under AGPL-3.0. Sus modelos son CC BY-SA 4.0. Sonidos: GeneralUser GS. PDF: PDFium.
