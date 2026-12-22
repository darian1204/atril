# Atril

App de Windows y tablet Android que lee partituras (PDF o imagen) y las toca mientras una línea avanza sobre la hoja. Todo corre en el equipo; internet solo hace falta para buscar actualizaciones.

## Partes

| Carpeta | Qué hace |
|---|---|
| `crates/atril-core` | Notas, lectura de MusicXML, revisión de compases, correcciones y línea de tiempo |
| `crates/atril-audio` | Sonido (SoundFont), metrónomo, cuenta y repetición de tramo |
| `src-tauri` | Biblioteca, PDF, cola de lectura y comandos de la app |
| `src` | Interfaz en TypeScript |
| `reader` | Lector de partituras (homr, en Python) |
| `reader/android` | Lo que cambia del lector en la tablet: servicio y puente a ONNX Runtime |
| `src-tauri/gen/android` | Proyecto de Android |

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
python scripts/publicar.py compilar    # instaladores firmados de Windows y tablet
```

`ATRIL_LIBRARY` cambia la carpeta de la biblioteca (útil para probar). La normal está en `%APPDATA%\mx.atril.partituras\library`.

Para oír un instrumento sin abrir la app: `cargo run --release -p atril-audio --example escuchar -- 27 guitarra.wav` (el número es el programa MIDI).

## Tablet

Android 10 o más nuevo, arm64. El lector es el mismo código de Python, dentro del APK (Chaquopy) y en su propio proceso.

Requiere SDK de Android con NDK, Java 17, `rustup target add aarch64-linux-android`, un Python 3.10 y `vendor/pdfium-android/libpdfium.so` (de [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries), `android-arm64`).

```bash
export ANDROID_HOME="$LOCALAPPDATA/Android/Sdk" NDK_HOME="$LOCALAPPDATA/Android/Sdk/ndk/28.2.13676358"
bash reader/android/preparar.sh <python 3.10>    # solo si cambia el lector
npx tauri android build --apk --target aarch64
adb install -r src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk
adb logcat -s python.stderr python.stdout RustStdoutStderr Atril AndroidRuntime
```

Python 3.10, numpy 1.23 y OpenCV 4.5 son las versiones con paquete para Android. La lectura casi no cambia frente a la PC.

## Actualizaciones

La app busca al abrir, y desde "Acerca de", el `latest.json` de la última versión en GitHub Releases. En Windows instala con el actualizador de Tauri (`update.rs`); en la tablet, con el instalador de Android (`Actualizador.kt`). En Windows hay una descarga ligera, sin el lector, que se usa si el lector no cambió.

Para publicar: sube la versión en `src-tauri/tauri.conf.json`, haz commit y push, y luego:

```bash
python scripts/publicar.py compilar
python scripts/publicar.py subir "Qué cambió" "Otra cosa"
```

Las llaves para firmar no están en el repo. Sin ellas no se puede actualizar lo ya instalado.

## Límites conocidos

- No sigue D.C., D.S. ni Coda. Los calderones no alargan la nota.
- La revisión automática solo detecta compases cuya duración no cuadra. Una alteración mal leída no se marca.
- No lee partituras escritas a mano ni tablatura.

## Licencias

Atril es software libre con licencia [AGPL-3.0](LICENSE), la misma de homr.

Uses homr (https://github.com/liebharc/homr), licensed under AGPL-3.0. Sus modelos son CC BY-SA 4.0. Sonidos: GeneralUser GS. PDF: PDFium.
