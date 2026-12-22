#!/usr/bin/env bash
# Arma src-tauri/gen/android/app/lector: homr con sus modelos, el lector y PDFium.
# Uso: bash reader/android/preparar.sh <ruta de un python.exe 3.10>
# Requiere reader/.venv con los modelos descargados y vendor/pdfium-android/libpdfium.so.
set -euo pipefail
python=$(cygpath -m "${1:?Falta la ruta de Python 3.10}")
"$python" -c 'import sys; assert sys.version_info[:2] == (3, 10), "Debe ser Python 3.10"'
cd "$(dirname "$0")/../.."
out=src-tauri/gen/android/app/lector
rm -rf "$out"
mkdir -p "$out/python" "$out/jniLibs/arm64-v8a"
cp -r reader/.venv/Lib/site-packages/homr "$out/python/homr"
find "$out/python" -name __pycache__ -prune -exec rm -rf {} +
cp reader/lector.py reader/ajustes.py reader/android/servicio.py reader/android/onnxruntime.py "$out/python/"
cp vendor/pdfium-android/libpdfium.so "$out/jniLibs/arm64-v8a/"
echo "$python" > "$out/python.txt"
du -sh "$out"
