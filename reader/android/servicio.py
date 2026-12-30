"""Lector para la tablet: el mismo `lector.py`, atendiendo por un socket dentro de la app."""

import gc
import os
import socket
import sys
import types


def _stand_in(name, **contents):
    module = types.ModuleType(name)
    module.__dict__.update(contents)
    sys.modules[name] = module
    return module


def _prepare():
    # homr los importa al cargar, pero Atril no los usa: descargas, PDF y lectura del título.
    _stand_in("requests")
    _stand_in("pypdfium2")
    _stand_in("rapidocr", RapidOCR=object).__path__ = []
    _stand_in("rapidocr.utils").__path__ = []
    _stand_in("rapidocr.utils.output", RapidOCROutput=object)
    import cv2

    if "cv2.typing" not in sys.modules:  # solo son anotaciones y este OpenCV no las trae
        cv2.typing = _stand_in("cv2.typing", __getattr__=lambda name: object)
    # homr pasa el tamaño como arreglo de numpy y el OpenCV de Android (4.5) solo acepta una tupla.
    resize = cv2.resize
    cv2.resize = lambda src, dsize, *args, **kwargs: resize(
        src, None if dsize is None else tuple(int(v) for v in dsize), *args, **kwargs
    )
    return cv2


def _forget_models():
    from homr import staff_parsing_tromr
    from homr.segmentation import inference_segnet

    staff_parsing_tromr.inference = None
    inference_segnet._segnet_inference = None
    gc.collect()


def serve(path):
    """Atiende una conexión a la vez. Al cerrarse, suelta los modelos para liberar memoria."""
    os.environ.setdefault("OMP_WAIT_POLICY", "PASSIVE")
    if os.path.exists(path):
        os.remove(path)
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    server.bind(path)
    server.listen(1)
    _prepare()
    import lector

    while True:
        connection, _ = server.accept()
        try:
            with connection, connection.makefile("r", encoding="utf-8") as requests, connection.makefile(
                "w", encoding="utf-8"
            ) as answers:
                lector.serve(requests, answers)
        except OSError as e:
            print(f"Se cortó la conexión con el lector: {e}", file=sys.stderr)
        _forget_models()
