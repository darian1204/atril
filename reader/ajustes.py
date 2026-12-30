"""Correcciones de Atril alrededor de homr: pentagramas cortados o perdidos y partes desfasadas."""

import copy
import sys
from collections import Counter
from fractions import Fraction

import cv2
import numpy as np
from homr import staff_parsing
from homr.model import Staff, StaffPoint
from homr.transformer.decoder_inference import ScoreDecoder
from homr.transformer.vocabulary import EncodedSymbol, empty, nonote

STEP = 10


def _contrast(gray, x, lines, half):
    """Qué tanto se ven las 5 líneas en `x`: espacio menos línea, una por línea."""
    x0, x1 = max(0, int(x - half)), min(gray.shape[1], int(x + half))
    unit = (lines[-1] - lines[0]) / 4
    rows = np.round(lines).astype(int)
    spaces = np.round(np.append(lines, lines[-1] + unit) - unit / 2).astype(int)
    if x1 - x0 < half or rows[0] - unit < 1 or rows[-1] + unit > gray.shape[0] - 2:
        return None
    line = np.min([gray[rows + d, x0:x1].mean(axis=1) for d in (-1, 0, 1)], axis=0)
    space = gray[spaces, x0:x1].mean(axis=1)
    return np.minimum(space[:-1], space[1:]) - line


def _follow(staff, gray, direction, usual):
    """Puntos nuevos del pentagrama hacia un lado, mientras las líneas sigan en la imagen."""
    unit = float(staff.average_unit_size)
    grid = staff.grid if direction > 0 else staff.grid[::-1]
    edge = grid[-1]
    near = grid[-12:]
    slope = 0.0
    if len(near) > 3:
        slope = float(np.polyfit([p.x for p in near], [np.mean(p.y) for p in near], 1)[0])
        slope = float(np.clip(slope, -0.05, 0.05))
    x, lines, last_seen = edge.x, np.array(edge.y, dtype=float), edge.x
    pending, found = [], []
    while abs(x - last_seen) <= 8 * unit:
        x += direction * STEP
        if x < 0 or x >= gray.shape[1]:
            break
        guess = lines + slope * direction * STEP
        best = None
        for shift in (0.0, -0.5, 0.5, -1.0, 1.0, -1.5, 1.5):
            c = _contrast(gray, x, guess + shift, unit)
            if c is not None and (best is None or np.median(c) > best[0]):
                best = (float(np.median(c)), c, shift)
        if best is None:
            break
        seen = (best[1] > 0.35 * usual).sum() >= 4
        lines = guess + (best[2] if seen else 0.0)
        pending.append(StaffPoint(float(x), [float(v) for v in lines], edge.angle))
        if seen:
            found += pending
            pending = []
            last_seen = x
    return found


def _usual_contrast(staff, gray):
    unit = float(staff.average_unit_size)
    points = staff.grid[:: max(1, len(staff.grid) // 40)]
    samples = [_contrast(gray, p.x, np.array(p.y, dtype=float), unit) for p in points]
    samples = [float(np.median(c)) for c in samples if c is not None]
    return float(np.median(samples)) if samples else 0.0


def extend_staff(staff, gray, ease=1.0):
    if len(staff.grid) < 4 or len(staff.grid[0].y) != 5:
        return staff
    unit = float(staff.average_unit_size)
    usual = _usual_contrast(staff, gray)
    if usual < 8:
        return staff
    usual *= ease
    left, right = _follow(staff, gray, -1, usual), _follow(staff, gray, 1, usual)
    # Unos cuantos puntos no cambian nada: homr ya deja un margen.
    left = left if len(left) * STEP > 2 * unit else []
    right = right if len(right) * STEP > 2 * unit else []
    if not left and not right:
        return staff
    longer = Staff([*left[::-1], *staff.grid, *right])
    longer.symbols = staff.symbols
    longer.is_grandstaff = staff.is_grandstaff
    print(f"Pentagrama alargado: {staff.min_x:.0f}-{staff.max_x:.0f} -> {longer.min_x:.0f}-{longer.max_x:.0f}", file=sys.stderr)
    return longer


def _seeds(gray, x, half, units):
    """Lugares de una franja vertical donde se ven 5 líneas parejas: `(fuerza, y, unidad)`."""
    profile = gray[:, max(0, x - half) : x + half].mean(axis=1)
    height = len(profile)
    line = np.minimum(np.minimum(np.roll(profile, 1), np.roll(profile, -1)), profile)
    found = []
    for unit in units:
        top = np.arange(int(2 * unit), int(height - 6 * unit))
        worst = np.full(len(top), np.inf)
        for k in range(5):
            at = top + k * unit
            above = profile[np.round(at - unit / 2).astype(int)]
            below = profile[np.round(at + unit / 2).astype(int)]
            worst = np.minimum(worst, np.minimum(above, below) - line[np.round(at).astype(int)])
        # Una sexta línea significa que el grupo está corrido o que no es un pentagrama.
        for k in (-1, 5):
            at = top + k * unit
            extra = profile[np.round(at + (unit / 2 if k < 0 else -unit / 2)).astype(int)] - line[np.round(at).astype(int)]
            worst = np.where(extra > 0.8 * worst, 0, worst)
        found += [(float(w), int(y), float(unit)) for w, y in zip(worst, top, strict=True) if w > 0]
    return found


def find_missing(staffs, gray):
    """Busca en la imagen los pentagramas que homr no vio (suele perder los pequeños)."""
    singles = [s for s in staffs if len(s.grid) > 3 and len(s.grid[0].y) == 5]
    if not singles:
        return []
    typical = float(np.median([s.average_unit_size for s in singles]))
    usual = float(np.median([_usual_contrast(s, gray) for s in singles]))
    width = float(np.median([s.max_x - s.min_x for s in singles]))
    if usual < 8:
        return []
    smallest = min(float(s.average_unit_size) for s in singles)
    units = np.arange(min(0.6 * typical, 0.85 * smallest), 1.25 * typical, 0.25)
    left, right = min(s.min_x for s in singles), max(s.max_x for s in singles)
    known, missing = list(staffs), []

    def taken(x, y0, y1):
        for s in known:
            point = min(s.grid, key=lambda p: abs(p.x - x))
            if y0 < point.y[-1] + s.average_unit_size and y1 > point.y[0] - s.average_unit_size:
                return True
        return False

    for x in np.linspace(left, right, 12)[1:-1]:
        x = int(round(x / STEP) * STEP)
        for strength, y, unit in sorted(_seeds(gray, x, 50, units), reverse=True):
            if strength < 0.4 * usual:
                break
            if taken(x, y, y + 4 * unit):
                continue
            lines = [y + k * unit for k in range(5)]
            seed = Staff([StaffPoint(float(x + d), lines, 0.0) for d in range(-2 * STEP, 3 * STEP, STEP)])
            whole = Staff([*_follow(seed, gray, -1, strength)[::-1], *seed.grid, *_follow(seed, gray, 1, strength)])
            if whole.max_x - whole.min_x < 0.6 * width:
                continue
            known.append(whole)
            missing.append(whole)
            print(f"Pentagrama encontrado: y={y} x={whole.min_x:.0f}-{whole.max_x:.0f} unidad={unit:.1f}", file=sys.stderr)
    return missing


# ---------- Notas sin tono ----------


class _Edited:
    """Salida del modelo ya corregida, con la misma cara que la de onnxruntime."""

    def __init__(self, values):
        self.values = values

    def numpy(self):
        return self.values


class _KnownPitch:
    """Da tono a las notas que el modelo deja sin tono; homr las convertiría en silencios.

    Figura y tono se eligen por separado. Con un matiz impreso junto a la nota (`ff`, `p`), el
    modelo duda entre nota y matiz, y como el matiz no tiene tono gana "sin tono". Si la figura
    dice que es nota, se descarta esa parte de la duda y se elige con lo que queda, siempre que
    un solo tono destaque. Si no, suele ser otra cosa (una clave, un silencio): queda sin tono y
    `doubtful_rests` la señala para revisarla.
    """

    def __init__(self, decoder):
        self._rhythms = decoder.inv_rhythm_vocab
        self._blank_pitches = [i for i, name in decoder.inv_pitch_vocab.items() if name in (nonote, empty)]
        self._blanks = {
            2: next(i for i, name in decoder.inv_lift_vocab.items() if name == empty),
            4: next(i for i, name in decoder.inv_articulation_vocab.items() if name == empty),
        }

    def edit(self, outputs):
        outputs = list(outputs)
        rhythm = self._rhythms.get(int(outputs[0].numpy()[0, -1].argmax()), "")
        pitch = outputs[1].numpy()
        if not rhythm.startswith("note") or int(pitch[0, -1].argmax()) not in self._blank_pitches:
            return outputs
        chance = _softmax(pitch[0, -1])
        blank = float(chance[self._blank_pitches].sum())
        chance[self._blank_pitches] = 0
        if 1 - blank < LEAST_PITCH or chance.max() < SURE_PITCH * (1 - blank):
            return outputs
        pitch = pitch.copy()
        pitch[0, -1, self._blank_pitches] = -np.inf
        outputs[1] = _Edited(pitch)
        for output, none in self._blanks.items():
            # Lo que "sin alteración" o "sin adorno" le debe a que quizá era un matiz.
            values = outputs[output].numpy()
            chance = _softmax(values[0, -1])
            chance[none] = max(0.0, chance[none] - blank)
            values = values.copy()
            values[0, -1] = chance
            outputs[output] = _Edited(values)
        return outputs


# Con menos que esto a favor de algún tono, la figura no basta para decir que hay una nota.
LEAST_PITCH = 0.05
# Parte que debe llevarse el mejor tono. En hojas reales los buenos pasan de 0.98 y los falsos no llegan a 0.8.
SURE_PITCH = 0.9


def _softmax(values):
    values = np.exp(values.astype(np.float64) - values.max())
    return values / values.sum()


def _install_known_pitch():
    generate = ScoreDecoder.generate

    def generate_with_pitch(self, *args, **kwargs):
        # Se cambia la función y no el objeto: el onnxruntime de Android guarda ahí sus resultados.
        if not hasattr(self, "known_pitch"):
            self.known_pitch, outputs = _KnownPitch(self), self.io_binding.get_outputs
            self.io_binding.get_outputs = lambda: self.known_pitch.edit(outputs())
        return generate(self, *args, **kwargs)

    ScoreDecoder.generate = generate_with_pitch


def doubtful_rests(voices):
    """Posición de los silencios que para el modelo eran notas, pero sin saber cuál."""
    return [
        [round(float(v), 1) for v in symbol.image_coordinates]
        for voice in voices
        for symbol in voice
        if symbol.rhythm.startswith("note") and symbol.pitch in (nonote, empty) and _x(symbol) is not None
    ]


def install(homr_main):
    _install_known_pitch()
    load, detect = homr_main.load_and_preprocess_predictions, homr_main.detect_staff
    page = {}

    def load_and_keep(*args, **kwargs):
        result = load(*args, **kwargs)
        gray = result[0].preprocessed
        page["gray"] = gray if gray.ndim == 2 else gray.mean(axis=2)
        return result

    def detect_and_extend(*args, **kwargs):
        staffs = [extend_staff(s, page["gray"]) for s in detect(*args, **kwargs)]
        staffs = [*staffs, *find_missing(staffs, page["gray"])]
        # Los que siguen cortos frente a los demás se intentan otra vez con menos exigencia.
        widths = [s.max_x - s.min_x for s in staffs]
        full = float(np.median(widths)) if widths else 0.0
        staffs = [
            extend_staff(s, page["gray"], 0.6) if w < full - 4 * s.average_unit_size else s
            for s, w in zip(staffs, widths, strict=True)
        ]
        return sorted(staffs, key=lambda s: s.min_y)

    homr_main.load_and_preprocess_predictions = load_and_keep
    homr_main.detect_staff = detect_and_extend


# ---------- Compases ----------


def _is_bar(symbol):
    return "barline" in symbol.rhythm or "repeat" in symbol.rhythm


def _split(voice):
    """Renglones de una parte, sin el símbolo `newline`."""
    systems, current = [], []
    for symbol in voice:
        if symbol.rhythm == "newline":
            systems.append(current)
            current = []
        else:
            current.append(symbol)
    return [*systems, current] if current else systems


def _x(symbol):
    return symbol.image_coordinates[0] if getattr(symbol, "image_coordinates", None) else None


SOUNDING = ("note", "rest", "measureRest")


def _sounds(symbol):
    return symbol.rhythm.startswith(SOUNDING)


def _bars(symbols):
    """Barras internas `(índice, x)`; la que cierra el renglón no cuenta."""
    sounding = [i for i, s in enumerate(symbols) if _sounds(s)]
    bars, after_note = [], False
    for i, symbol in enumerate(symbols[: sounding[-1]] if sounding else []):
        if _sounds(symbol):
            after_note = True
        elif _is_bar(symbol) and after_note:
            bars.append((i, _x(symbol)))
            after_note = False
    return bars


def _match(own, reference, tolerance):
    """Empareja en orden las barras de dos partes; `None` donde no hay pareja."""
    n, m = len(own), len(reference)
    cost = np.full((n + 1, m + 1), np.inf)
    cost[0, :] = np.arange(m + 1)
    cost[:, 0] = np.arange(n + 1)
    for i in range(1, n + 1):
        for j in range(1, m + 1):
            same = cost[i - 1, j - 1] + min(3.0, abs(own[i - 1] - reference[j - 1]) / tolerance)
            cost[i, j] = min(same, cost[i - 1, j] + 1, cost[i, j - 1] + 1)
    pairs, i, j = {}, n, m
    while i and j:
        same = cost[i - 1, j - 1] + min(3.0, abs(own[i - 1] - reference[j - 1]) / tolerance)
        if cost[i, j] == same:
            i, j = i - 1, j - 1
            pairs[j] = i
        elif cost[i, j] == cost[i - 1, j] + 1:
            i -= 1
        else:
            j -= 1
    return pairs


def _insert_bar(symbols, x):
    """Pone una barra en `x`. Si un lado queda vacío, lo llena con un silencio de compás."""
    index = len(symbols)
    for i, symbol in enumerate(symbols):
        here = _x(symbol)
        joined = i > 0 and symbols[i - 1].rhythm == "chord"
        if here is not None and here > x and not joined and (_sounds(symbol) or _is_bar(symbol)):
            index = i
            break
    lower = any(s.position == "lower" for s in symbols)

    def silence():
        rest = [EncodedSymbol("measureRest", position="upper")]
        return [*rest, EncodedSymbol("chord"), EncodedSymbol("measureRest", position="lower")] if lower else rest

    before = next((s for s in reversed(symbols[:index]) if _is_bar(s) or _sounds(s)), None)
    after = next((s for s in symbols[index:] if _is_bar(s) or _sounds(s)), None)
    bar = EncodedSymbol("barline")
    bar.image_coordinates = (x, 0.0)
    symbols[index:index] = [
        *(silence() if before is None or _is_bar(before) else []),
        bar,
        *(silence() if after is None or _is_bar(after) else []),
    ]


def align_measures(voices, detected):
    """Deja el mismo número de compases por renglón en todas las partes."""
    if len(voices) < 2:
        return voices
    parts = [_split(v) for v in voices]
    if len({len(p) for p in parts}) != 1:
        return voices
    for system in range(len(parts[0])):
        rows = [p[system] for p in parts]
        bars = [_bars(r) for r in rows]
        counts = Counter(len(b) for b in bars)
        if len(counts) == 1 or any(x is None for b in bars for _, x in b):
            continue
        width = max((x for b in bars for _, x in b), default=1000) / 25

        def support(k, bars=bars, width=width):
            xs = [x for _, x in bars[k]]
            near = sum(any(abs(x - d) < width for d in detected) for x in xs)
            return counts[len(xs)], near - (len(xs) - near)

        reference = max(range(len(rows)), key=support)
        target = [x for _, x in bars[reference]]
        for k, row in enumerate(rows):
            if len(bars[k]) == len(target):
                continue
            pairs = _match([x for _, x in bars[k]], target, width)
            kept = {bars[k][i][0] for i in pairs.values()}
            extra = {i for i, _ in bars[k]} - kept
            clean = [s for i, s in enumerate(row) if i not in extra]
            for x in [x for j, x in enumerate(target) if j not in pairs]:
                _insert_bar(clean, x)
            print(f"Renglón {system}, parte {k}: {len(bars[k])} -> {len(target)} barras", file=sys.stderr)
            parts[k][system] = clean
    return [[s for row in p for s in [*row, EncodedSymbol("newline")]] for p in parts]


# ---------- Segunda lectura ----------


def _measures(symbols):
    """Trozos de la secuencia, cada uno con la barra que lo cierra."""
    pieces, current = [], []
    for symbol in symbols:
        current.append(symbol)
        if _is_bar(symbol):
            pieces.append(current)
            current = []
    return [*pieces, current]


def _length(measure):
    """Dónde termina lo escrito en cada pentagrama del compás.

    Un acorde empieza donde termina la primera nota que sigue sonando, igual que en homr.
    """
    chords, joined = [], False
    for symbol in measure:
        if symbol.rhythm == "chord":
            joined = True
            continue
        if symbol.rhythm.startswith(("note", "rest")) and not symbol.rhythm.endswith("m"):
            if joined and chords:
                chords[-1].append(symbol)
            else:
                chords.append([symbol])
        joined = False
    start, sounding, ends = Fraction(0), [], {}
    for chord in chords:
        if sounding:
            start = min(sounding)
            sounding = [e for e in sounding if e > start]
        for symbol in chord:
            end = start + symbol.get_duration().fraction
            if end > start:
                sounding.append(end)
            staff = "lower" if symbol.position == "lower" else "upper"
            ends[staff] = max(end, ends.get(staff, end))
    return ends


def _is_off(measure, usual):
    ends = _length(measure)
    notes = sum(s.rhythm.startswith(("note", "rest")) for s in measure)
    return notes > 1 and any(end != usual for end in ends.values())


def _usual_length(readings):
    ends = Counter(e for r in readings for m in _measures(r) if len(m) > 2 for e in _length(m).values())
    if not ends:
        return None
    length, count = ends.most_common(1)[0]
    return length if count >= 3 and count * 2 > sum(ends.values()) else None


def _variants(image):
    """La misma imagen con cambios que no alteran la música, y cómo regresar las posiciones."""
    height, width = image.shape[:2]
    white = 255 if image.ndim == 2 else (255, 255, 255)
    for scale_x, scale_y, dy, tone in (
        (0.94, 1.0, 0, 1.0),
        (1.0, 1.0, 5, 0.7),
        (0.97, 0.94, 0, 1.4),
    ):
        shift = height * (1 - scale_y) / 2 + dy
        matrix = np.array([[scale_x, 0, 0], [0, scale_y, shift]], dtype=np.float32)
        changed = cv2.warpAffine(image, matrix, (width, height), flags=cv2.INTER_AREA, borderValue=white)
        if tone != 1.0:
            changed = np.round(255 * (changed / 255.0) ** (1 / tone)).astype(np.uint8)

        def back(point, sx=scale_x, sy=scale_y, shift=shift):
            flat = np.asarray(point, dtype=np.float64).reshape(-1)
            return np.array([flat[0] / sx, (flat[1] - shift) / sy])

        yield changed, back


def _split_measure(end, start, usual):
    """Un compás que empieza en un renglón y termina en el siguiente está bien leído."""
    return all(_length(m) for m in (end, start)) and max(_length(end).values()) + max(_length(start).values()) == usual


def _off(measures, usual, before, after):
    off = [i for i, m in enumerate(measures) if _is_off(m, usual)]
    sounding = [i for i, m in enumerate(measures) if _length(m)]
    if off and before and off[0] == sounding[0] and _split_measure(before, measures[off[0]], usual):
        off = off[1:]
    if off and after and off[-1] == sounding[-1] and _split_measure(measures[off[-1]], after, usual):
        off = off[:-1]
    return off


def _reread(read, staff, image, config, first, usual, off):
    best = _measures(first)
    for changed, back in _variants(image):
        if not off:
            break
        again = [copy.copy(s) for s in read(staff_image=changed, staff=staff, config=config)]
        for symbol in again:
            if symbol.coordinates is not None:
                symbol.coordinates = back(symbol.coordinates)
        other = _measures(again)
        if len(other) == len(best):
            for i in off:
                if _length(other[i]) and not _is_off(other[i], usual):
                    best[i] = other[i]
        elif sum(_is_off(m, usual) for m in other) < len(off) - abs(len(other) - len(best)):
            best = other
            off = range(len(best))
        off = [i for i in off if _is_off(best[i], usual)]
    return [s for m in best for s in m]


def parse_carefully(*args, tell=lambda fraction: None, **kwargs):
    """`parse_staffs`, pero relee los renglones que traen compases que no cuadran.

    `tell` recibe el avance de 0 a 1; la primera lectura cuenta como dos tercios.
    """
    total = max(1, sum(len(row.staffs) for row in args[1]))
    read = staff_parsing.parse_staff_tromr
    seen = []

    def remember(staff_image, staff, config):
        result = read(staff_image=staff_image, staff=staff, config=config)
        seen.append((staff, staff_image, config, [copy.copy(s) for s in result]))
        tell(min(1, len(seen) / total) * 2 / 3)
        return result

    try:
        staff_parsing.parse_staff_tromr = remember
        parsed = staff_parsing.parse_staffs(*args, **kwargs)
        page = _usual_length([s[3] for s in seen])
        answers, changed = [], False
        for index, (staff, image, config, first) in enumerate(seen):
            usual = _usual_length([first]) or page
            edges = [None, None]
            for side, other in ((0, index - 1), (1, index + 1)):
                if 0 <= other < len(seen):
                    sounding = [m for m in _measures(seen[other][3]) if _length(m)]
                    edges[side] = sounding[side - 1] if sounding else None
            off = _off(_measures(first), usual, *edges) if usual else []
            if off:
                before = sum(_is_off(m, usual) for m in _measures(first))
                first = _reread(read, staff, image, config, first, usual, off)
                after = sum(_is_off(m, usual) for m in _measures(first))
                changed |= after < before
                print(f"Segunda lectura, renglón {index}: {before} -> {after} compases sin cuadrar", file=sys.stderr)
            answers.append(first)
            tell(2 / 3 + len(answers) / len(seen) / 3)
        if changed:
            pending = iter(answers)
            staff_parsing.parse_staff_tromr = lambda **_: next(pending)
            parsed = staff_parsing.parse_staffs(*args, **kwargs)
    finally:
        staff_parsing.parse_staff_tromr = read
    return parsed
