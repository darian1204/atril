"""Lo que homr usa de `onnxruntime`, hecho sobre su API en C con ctypes.

No hay paquete de onnxruntime para Python en Android, pero la biblioteca sí
existe. Funciona igual en la PC con ATRIL_ORT apuntando a onnxruntime.dll.
"""

import ctypes as C
import os

import numpy as np

API_VERSION = 17
# Posición de cada función en `struct OrtApi`; el orden nunca cambia entre versiones.
_AT = {
    "GetErrorMessage": 2, "CreateEnv": 3, "CreateSession": 7, "Run": 9, "CreateSessionOptions": 10,
    "SetSessionGraphOptimizationLevel": 23, "SetIntraOpNumThreads": 24, "SessionGetInputCount": 30,
    "SessionGetOutputCount": 31, "SessionGetInputName": 36, "SessionGetOutputName": 37,
    "CreateTensorWithDataAsOrtValue": 49, "GetTensorMutableData": 51, "GetTensorElementType": 60,
    "GetDimensionsCount": 61, "GetDimensions": 62, "GetTensorTypeAndShape": 65, "CreateCpuMemoryInfo": 69,
    "AllocatorFree": 76, "GetAllocatorWithDefaultOptions": 78, "ReleaseStatus": 93, "ReleaseSession": 95,
    "ReleaseValue": 96, "ReleaseTensorTypeAndShapeInfo": 99, "ReleaseSessionOptions": 100,
}
_TYPES = {1: np.float32, 2: np.uint8, 3: np.int8, 6: np.int32, 7: np.int64, 9: np.bool_, 10: np.float16, 11: np.float64}
_CODES = {np.dtype(t): code for code, t in _TYPES.items()}

_ptr = C.c_void_p
_lib = C.CDLL(os.environ.get("ATRIL_ORT", "libonnxruntime.so"))


class _Base(C.Structure):
    _fields_ = [("GetApi", C.CFUNCTYPE(_ptr, C.c_uint32)), ("GetVersionString", C.CFUNCTYPE(C.c_char_p))]


_lib.OrtGetApiBase.restype = C.POINTER(_Base)
_base = _lib.OrtGetApiBase().contents
__version__ = _base.GetVersionString().decode()
_table = C.cast(_base.GetApi(API_VERSION), C.POINTER(_ptr))


def _raw(name, result, *args):
    return C.CFUNCTYPE(result, *args)(_table[_AT[name]])


_message = _raw("GetErrorMessage", C.c_char_p, _ptr)
_release_status = _raw("ReleaseStatus", None, _ptr)


def _call(name, *types):
    function = _raw(name, _ptr, *types)

    def checked(*args):
        status = function(*args)
        if status:
            text = _message(status).decode("utf-8", "replace")
            _release_status(status)
            raise RuntimeError(f"{name}: {text}")

    return checked


_out = C.POINTER(_ptr)
_size = C.c_size_t
_create_env = _call("CreateEnv", C.c_int, C.c_char_p, _out)
_create_options = _call("CreateSessionOptions", _out)
_set_optimization = _call("SetSessionGraphOptimizationLevel", _ptr, C.c_int)
_set_threads = _call("SetIntraOpNumThreads", _ptr, C.c_int)
_create_session = _call("CreateSession", _ptr, C.c_wchar_p if os.name == "nt" else C.c_char_p, _ptr, _out)
_run = _call("Run", _ptr, _ptr, C.POINTER(C.c_char_p), _out, _size, C.POINTER(C.c_char_p), _size, _out)
_input_count = _call("SessionGetInputCount", _ptr, C.POINTER(_size))
_output_count = _call("SessionGetOutputCount", _ptr, C.POINTER(_size))
_input_name = _call("SessionGetInputName", _ptr, _size, _ptr, _out)
_output_name = _call("SessionGetOutputName", _ptr, _size, _ptr, _out)
_create_tensor = _call(
    "CreateTensorWithDataAsOrtValue", _ptr, _ptr, _size, C.POINTER(C.c_int64), _size, C.c_int, _out
)
_data = _call("GetTensorMutableData", _ptr, _out)
_shape_info = _call("GetTensorTypeAndShape", _ptr, _out)
_element_type = _call("GetTensorElementType", _ptr, C.POINTER(C.c_int))
_dimension_count = _call("GetDimensionsCount", _ptr, C.POINTER(_size))
_dimensions = _call("GetDimensions", _ptr, C.POINTER(C.c_int64), _size)
_memory_info = _call("CreateCpuMemoryInfo", C.c_int, C.c_int, _out)
_allocator = _call("GetAllocatorWithDefaultOptions", _out)
_free = _call("AllocatorFree", _ptr, _ptr)
_release_session = _raw("ReleaseSession", None, _ptr)
_release_value = _raw("ReleaseValue", None, _ptr)
_release_info = _raw("ReleaseTensorTypeAndShapeInfo", None, _ptr)
_release_options = _raw("ReleaseSessionOptions", None, _ptr)


def _new(create, *args):
    handle = _ptr()
    create(*args, C.byref(handle))
    return handle


_env = _new(_create_env, 3, b"atril")
_cpu = _new(_memory_info, 1, 0)
_default = _new(_allocator)

# 0 deja que ONNX Runtime decida. `lector.py` puede cambiarlo antes de cargar modelos.
threads = int(os.environ.get("ATRIL_THREADS", "0"))


class OrtValue:
    def __init__(self, handle, keep=None):
        self._handle, self._keep = handle, keep

    def __del__(self):
        if self._handle:
            _release_value(self._handle)
            self._handle = None

    @staticmethod
    def ortvalue_from_numpy(array, device_type="cpu", device_id=0):
        array = np.ascontiguousarray(array)
        shape = (C.c_int64 * array.ndim)(*array.shape)
        handle = _new(
            _create_tensor, _cpu, array.ctypes.data, array.nbytes, shape, array.ndim, _CODES[array.dtype]
        )
        return OrtValue(handle, array)  # el tensor usa la memoria del arreglo

    def numpy(self):
        info = _new(_shape_info, self._handle)
        try:
            code, count = C.c_int(), _size()
            _element_type(info, C.byref(code))
            _dimension_count(info, C.byref(count))
            shape = (C.c_int64 * count.value)()
            _dimensions(info, shape, count)
        finally:
            _release_info(info)
        dtype, shape = np.dtype(_TYPES[code.value]), tuple(shape)
        size = int(np.prod(shape, dtype=np.int64))
        if size == 0:
            return np.empty(shape, dtype)
        at = _new(_data, self._handle)
        return np.frombuffer(C.string_at(at, size * dtype.itemsize), dtype).reshape(shape)


class IOBinding:
    def __init__(self):
        self._inputs, self._outputs, self._results = {}, [], []

    def bind_cpu_input(self, name, array):
        self._inputs[name] = OrtValue.ortvalue_from_numpy(array)

    def bind_ortvalue_input(self, name, value):
        self._inputs[name] = value

    def bind_output(self, name, device_type="cpu", device_id=0, *_):
        if name not in self._outputs:
            self._outputs.append(name)

    def get_outputs(self):
        return self._results


class InferenceSession:
    def __init__(self, path, sess_options=None, providers=None, **_):
        options = _new(_create_options)
        try:
            _set_optimization(options, 99)
            if threads:
                _set_threads(options, threads)
            self._handle = None
            self._handle = _new(_create_session, _env, path if os.name == "nt" else os.fsencode(path), options)
        finally:
            _release_options(options)
        self._names = [self._list(_input_count, _input_name), self._list(_output_count, _output_name)]

    def __del__(self):
        if self._handle:
            _release_session(self._handle)
            self._handle = None

    def _list(self, count, name):
        total = _size()
        count(self._handle, C.byref(total))
        names = []
        for i in range(total.value):
            text = _new(name, self._handle, i, _default)
            names.append(C.string_at(text).decode())
            _free(_default, text)
        return names

    def get_providers(self):
        return ["CPUExecutionProvider"]

    def io_binding(self):
        return IOBinding()

    def _execute(self, inputs, outputs):
        keys = (C.c_char_p * len(inputs))(*[k.encode() for k in inputs])
        values = (_ptr * len(inputs))(*[v._handle for v in inputs.values()])
        names = (C.c_char_p * len(outputs))(*[n.encode() for n in outputs])
        results = (_ptr * len(outputs))()
        _run(self._handle, None, keys, values, len(inputs), names, len(outputs), results)
        return [OrtValue(_ptr(r)) for r in results]

    def run_with_iobinding(self, iobinding, run_options=None):
        # Las entradas que el modelo no tiene se ignoran, igual que en el paquete original.
        inputs = {k: v for k, v in iobinding._inputs.items() if k in self._names[0]}
        iobinding._results = self._execute(inputs, iobinding._outputs)

    def run(self, output_names, inputs, run_options=None):
        values = {k: OrtValue.ortvalue_from_numpy(np.asarray(v)) for k, v in inputs.items()}
        return [r.numpy() for r in self._execute(values, output_names or self._names[1])]


def get_available_providers():
    return ["CPUExecutionProvider"]


def set_default_logger_severity(level):
    pass
