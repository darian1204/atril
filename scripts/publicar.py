"""Compila, firma y publica una versión de Atril en GitHub Releases.

    python scripts/publicar.py compilar            # deja todo en publicar/<versión>/
    python scripts/publicar.py subir "Nota 1" "Nota 2"

La versión sale de src-tauri/tauri.conf.json. Las llaves viven en ~/.atril-llaves
(ver su LEEME.txt) y la sesión de GitHub es la que git ya tiene guardada.
"""

import datetime
import json
import os
import pathlib
import shutil
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
REPO = "darian1204/atril"
KEYS = pathlib.Path.home() / ".atril-llaves"
VERSION = json.loads((ROOT / "src-tauri/tauri.conf.json").read_text(encoding="utf-8"))["version"]
OUT = ROOT / "publicar" / VERSION
SETUP = ROOT / f"target/release/bundle/nsis/Atril_{VERSION}_x64-setup.exe"
APK = ROOT / "src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk"
FULL, LIGHT = f"Atril_{VERSION}_windows.exe", f"Atril_{VERSION}_windows_ligera.exe"
TABLET = f"Atril_{VERSION}_tablet.apk"


def run(*command, **env):
    print("$", *command, flush=True)
    program = shutil.which(command[0]) or command[0]
    subprocess.run([program, *command[1:]], cwd=ROOT, env={**os.environ, **env}, check=True)


def bash():
    # En Windows `bash` a secas puede ser el de WSL: se usa el que viene con Git.
    if os.name != "nt":
        return "bash"
    core = subprocess.run(["git", "--exec-path"], capture_output=True, text=True, check=True).stdout.strip()
    for folder in pathlib.Path(core).parents:
        for path in ("bin/bash.exe", "usr/bin/bash.exe"):
            if (folder / path).exists():
                return str(folder / path)
    sys.exit("No encontré el bash de Git")


def build():
    OUT.mkdir(parents=True, exist_ok=True)
    secret = {
        "TAURI_SIGNING_PRIVATE_KEY": (KEYS / "windows.key").read_text().strip(),
        "TAURI_SIGNING_PRIVATE_KEY_PASSWORD": (KEYS / "windows.clave.txt").read_text().strip(),
    }
    run(bash(), "reader/empaquetar.sh")
    for config, name in (("tauri.ligero.json", LIGHT), ("tauri.instalador.json", FULL)):
        run("npx", "tauri", "build", "--config", f"src-tauri/{config}", **secret)
        shutil.copy2(SETUP, OUT / name)
        shutil.copy2(f"{SETUP}.sig", OUT / f"{name}.sig")
    sdk = pathlib.Path(os.environ.get("ANDROID_HOME") or pathlib.Path.home() / "AppData/Local/Android/Sdk")
    ndk = max((sdk / "ndk").iterdir())
    if not (ROOT / "src-tauri/gen/android/keystore.properties").exists():
        sys.exit("Falta src-tauri/gen/android/keystore.properties: el APK saldría con la llave de pruebas")
    run("npx", "tauri", "android", "build", "--apk", "--target", "aarch64", "--ci",
        ANDROID_HOME=str(sdk), NDK_HOME=str(ndk))
    shutil.copy2(APK, OUT / TABLET)
    for file in sorted(OUT.iterdir()):
        print(f"{file.stat().st_size / 1e6:8.1f} MB  {file.name}")


def manifest(notes):
    url = f"https://github.com/{REPO}/releases/download/v{VERSION}/"
    signed = lambda name: {"signature": (OUT / f"{name}.sig").read_text().strip(), "url": url + name}
    return {
        "version": VERSION,
        "notes": "\n".join(notes),
        "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "lector": (ROOT / "reader/python/lector.id").read_text().strip(),
        "platforms": {
            "windows-x86_64": signed(FULL),
            "windows-x86_64-ligera": signed(LIGHT),
            # Android comprueba la firma del APK por su cuenta.
            "android-aarch64": {"signature": "apk", "url": url + TABLET},
        },
    }


def token():
    ask = "protocol=https\nhost=github.com\n\n"
    answer = subprocess.run(["git", "credential", "fill"], input=ask, text=True, capture_output=True, check=True,
                            env={**os.environ, "GIT_TERMINAL_PROMPT": "0"})
    return dict(line.split("=", 1) for line in answer.stdout.splitlines() if "=" in line)["password"]


def github(method, url, data=None, file=None):
    headers = {"Authorization": f"Bearer {token()}", "Accept": "application/vnd.github+json", "User-Agent": "publicar"}
    body = json.dumps(data).encode() if data is not None else None
    if file:
        headers |= {"Content-Type": "application/octet-stream", "Content-Length": str(file.stat().st_size)}
        body = file.open("rb")
    if not url.startswith("https://"):
        url = "https://api.github.com" + url
    with urllib.request.urlopen(urllib.request.Request(url, body, headers, method=method)) as answer:
        text = answer.read()
        return json.loads(text) if text else None


def upload(notes):
    if subprocess.run(["git", "status", "--porcelain"], cwd=ROOT, capture_output=True, text=True).stdout:
        sys.exit("Hay cambios sin commit: el código publicado debe ser el de los instaladores")
    commit = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip()
    latest = OUT / "latest.json"
    latest.write_text(json.dumps(manifest(notes), indent=2, ensure_ascii=False), encoding="utf-8")
    # Es borrador hasta que todo está arriba: nadie descarga una versión a medias.
    release = github("POST", f"/repos/{REPO}/releases", {
        "tag_name": f"v{VERSION}", "target_commitish": commit, "name": f"Atril {VERSION}", "draft": True,
        "body": "\n".join(f"- {n}" for n in notes) + "\n\n**Primera instalación:** Windows usa "
        f"`{FULL}`; la tablet, `{TABLET}`. Lo demás lo usa la app para actualizarse.",
    })
    where = release["upload_url"].split("{")[0]
    for name in (FULL, LIGHT, TABLET, "latest.json"):
        print("subiendo", name, flush=True)
        github("POST", f"{where}?name={urllib.parse.quote(name)}", file=OUT / name)
    done = github("PATCH", f"/repos/{REPO}/releases/{release['id']}", {"draft": False, "make_latest": "true"})
    print("Publicada:", done["html_url"])


if __name__ == "__main__":
    if sys.argv[1:] == ["compilar"]:
        build()
    elif len(sys.argv) > 2 and sys.argv[1] == "subir":
        try:
            upload(sys.argv[2:])
        except urllib.error.HTTPError as e:
            sys.exit(f"GitHub respondió {e.code}: {e.read().decode()[:500]}")
    else:
        sys.exit(__doc__)
