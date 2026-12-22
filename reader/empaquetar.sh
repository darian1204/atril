#!/usr/bin/env bash
# Arma reader/python: Python completo + homr y sus modelos, para el instalador.
# Requiere reader/.venv ya creado y con los modelos descargados.
set -euo pipefail
cd "$(dirname "$0")"
home=$(sed -n 's/^home = //p' .venv/pyvenv.cfg | tr -d '\r' | tr '\\' '/')
rm -rf python
mkdir python
cp -rL "$home/." python/
rm -rf python/Lib/{test,idlelib,tkinter,ensurepip,turtledemo} python/{tcl,include,libs,Scripts} python/Lib/site-packages
cp -r .venv/Lib/site-packages python/Lib/site-packages
# onnxruntime necesita el runtime de C++ y una Windows limpia no lo trae.
redist=$(ls -d "/c/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools/VC/Redist/MSVC/"*/x64/Microsoft.VC*.CRT | tail -1)
cp "$redist"/{msvcp140,msvcp140_1,vcruntime140,vcruntime140_1}.dll python/
./python/python.exe -c "import onnxruntime, homr, cv2; print('Lector listo')"
du -sh python
