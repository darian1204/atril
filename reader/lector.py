"""Lector de partituras de Atril.

Uses homr (https://github.com/liebharc/homr), licensed under AGPL-3.0.

Recibe por stdin una petición JSON por línea: {"image", "out", "times"}.
Escribe <out>.musicxml y <out>.json (cabezas de nota, barras y pentagramas en
coordenadas de la imagen) y contesta por stdout con una línea JSON.

En la tablet `android/servicio.py` llama a `serve` con un socket en vez de stdin y stdout.
"""

import json
import sys
import xml.etree.ElementTree as ET

# homr imprime en stdout y stderr; el protocolo necesita stdout limpio.
protocol = sys.stdout
sys.stdout = sys.stderr


def say(**data):
    protocol.write(json.dumps(data) + "\n")
    protocol.flush()


import onnxruntime as ort  # noqa: E402

import ajustes  # noqa: E402
from homr import main as homr_main  # noqa: E402
from homr.music_xml_generator import (  # noqa: E402
    XmlGeneratorArguments,
    generate_xml,
    last_time_signatures,
)
from homr.system_repair import repair_systems  # noqa: E402
from homr.transformer.configs import Config  # noqa: E402

CONFIG = homr_main.ProcessingConfig(
    enable_debug=False,
    enable_cache=False,
    write_staff_positions=False,
    read_staff_positions=False,
    selected_staff=-1,
    transformer_use_gpu=False,
    segnet_use_gpu=False,
    coreml_encoder=False,
    title_detection=False,
)


ajustes.install(homr_main)


def read_page(image, out, times):
    single = homr_main.detect_single_staffs(image, CONFIG)
    back = single.to_input_image
    systems = homr_main.group_staffs(single.predictions, single.staffs)
    systems = repair_systems(single.debug, systems)

    def box(center, size):
        x0, y0 = back((center[0] - size[0] / 2, center[1] - size[1] / 2))
        x1, y1 = back((center[0] + size[0] / 2, center[1] + size[1] / 2))
        return [round(v, 1) for v in ((x0 + x1) / 2, (y0 + y1) / 2, x1 - x0, y1 - y0)]

    say(progress=0.25)
    geometry = {"systems": [], "heads": [], "bars": []}
    for system in systems:
        staffs = []
        for staff in system.staffs:
            lines = []
            step = max(1, len(staff.grid) // 24)
            for p in [*staff.grid[::step], staff.grid[-1]]:
                x, top = back((p.x, min(p.y)))
                _, bottom = back((p.x, max(p.y)))
                lines.append([round(float(v), 1) for v in (x, top, bottom)])
            staffs.append(lines)
        geometry["systems"].append(staffs)
    for note in single.notes:
        heads = getattr(note, "notes", [note])
        for head in heads:
            geometry["heads"].append(box(head.center, head.box.size))
    for staff in single.staffs:
        for symbol in staff.symbols:
            if type(symbol).__name__ == "BarLine":
                size = symbol.box.size
                size = (min(size), max(size))
                geometry["bars"].append(box(symbol.center, size))

    config = Config()
    config.use_gpu_inference = False
    config.use_coreml_encoder = False
    parsed = ajustes.parse_carefully(
        single.debug,
        systems,
        single.predictions.preprocessed,
        selected_staff=-1,
        config=config,
        page_to_input_image=back,
        tell=lambda fraction: say(progress=round(0.25 + 0.7 * fraction, 3)),
    )
    bars = [b[0] for b in geometry["bars"]]
    parsed = ajustes.align_measures(parsed, bars)
    geometry["doubtful"] = ajustes.doubtful_rests(parsed)
    xml = generate_xml(
        XmlGeneratorArguments(), parsed, "", [tuple(t) if t else None for t in times] if times else None
    )
    ET.ElementTree(xml).write(out + ".musicxml", encoding="utf-8", xml_declaration=True)
    with open(out + ".json", "w", encoding="utf-8") as f:
        json.dump(geometry, f)
    printed = any(s.rhythm.startswith("timeSignature") for voice in parsed for s in voice)
    return last_time_signatures(xml), printed


def serve(requests, answers):
    global protocol
    protocol = answers
    ort.set_default_logger_severity(3)
    homr_main.download_weights(False, False, False)
    say(ready=True)
    for line in requests:
        if not line.strip():
            continue
        request = json.loads(line)
        try:
            times, printed = read_page(request["image"], request["out"], request.get("times"))
            say(ok=True, times=times, printedTime=printed)
        except homr_main.NoStaffDetectedError:
            say(ok=True, empty=True, times=request.get("times"))
        except Exception as e:  # noqa: BLE001
            import traceback

            traceback.print_exc()
            say(ok=False, error=f"{type(e).__name__}: {e}")


if __name__ == "__main__":
    serve(sys.stdin, protocol)
