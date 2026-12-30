import { listen } from "@tauri-apps/api/event";
import { api, file, TPQ, type Change, type EditResult, type Note, type PageView, type Timeline } from "./api";
import type { Progress } from "./api";
import { CHEER, fractionOf, meter, setMeter } from "./progress";
import { dialog, fail, figure, h, icon, plural, segmented, toast } from "./ui";

const INSTRUMENTS: [string, string][] = [
  ["violin", "Violín"], ["piano", "Piano"], ["guitarra-acustica", "Guitarra acústica"],
  ["guitarra-electrica", "Eléctrica Atril"], ["guitarra-electrica-banco", "Eléctrica clásica"], ["bajo", "Bajo"],
];
const FIGURES = ["Redonda", "Blanca", "Negra", "Corchea", "Semicorchea", "Fusa", "Semifusa"];
const NAMES = ["Do", "Re", "Mi", "Fa", "Sol", "La", "Si"];
const SIGNS: Record<string, string> = { "-2": "𝄫", "-1": "♭", "0": "", "1": "♯", "2": "𝄪" };
const SEMITONES = [0, 2, 4, 5, 7, 9, 11];

const noteName = (n: Note) => (n.pitch ? NAMES[n.pitch.step] + (SIGNS[n.pitch.alter] ?? "") : "Silencio");
const midi = (n: Note) => n.pitch && (n.pitch.octave + 1) * 12 + SEMITONES[n.pitch.step] + n.pitch.alter;

interface Sheet { view: PageView; node: HTMLElement; marks: HTMLElement; status: HTMLElement }
type Hands = "both" | "right" | "left";
interface Place { page: number; measure: number }

export async function player(root: HTMLElement, id: string, exit: () => void) {
  // Las páginas pueden terminar de leerse mientras se abre la pieza.
  const early = new Map<number, [PageView, string | null]>();
  let ready = false;
  const stopPages = await listen<[PageView, string | null]>("page", (e) => {
    if (ready) pageArrived(...e.payload); else early.set(e.payload[0].index, e.payload);
  });
  const stopReading = await listen<Progress>("reading", ({ payload: p }) => {
    if (ready && p.piece === id && p.fraction !== null) readingMoved(p.index, p.fraction);
  });
  const { piece, pages } = await api.open(id).catch((e) => { stopPages(); stopReading(); throw e; });

  let timeline: Timeline = { steps: [], cursor: [], end: 0, parts: [] };
  let speed = 1, zoom = 1, editing = false;
  let countIn = localStorage.getItem("cuenta") !== "no", click = localStorage.getItem("metronomo") === "si";
  let hands: Hands = "both";
  let loop: { from: Place; to: Place | null } | null = null, choosingLoop = false;
  let selected: { page: number; id: number } | null = null, focus: Place | null = null;
  let canUndo = false, alive = true;
  // Reloj: última posición conocida y cuándo se conoció.
  let clock = { tick: 0, from: 0, to: 0, region: null as [number, number] | null, at: performance.now(), rate: 0, playing: false };
  let userScrolled = 0, shownSystem = "", noAudioShown = false;

  // ---------- Pantalla ----------
  const button = (name: string, label: string, onclick: () => void, extra = "") =>
    h("button", { class: `tool ${extra}`, "aria-label": label, title: label, onclick }, icon(name));
  const toggle = (name: string, label: string, onclick: () => void) => {
    const b = h("button", { class: "tool labeled", "aria-pressed": "false", onclick }, icon(name), h("span", {}, label));
    return b;
  };

  const progress = h("p", { class: "status", role: "status" });
  const review = h("button", { class: "review", hidden: true, onclick: () => nextSuspicious() });
  const editButton = toggle("pencil", "Corregir", () => setEditing(!editing));
  const partSelect = h("select", { "aria-label": "Qué parte tocar", hidden: true, onchange: async () => {
    piece.part = Number(partSelect.value);
    selected = focus = null;
    await setLoop(null);
    await prepare();
    await recheck();
  } });
  const scroller = h("div", { class: "scroller", tabindex: -1 });
  const cursor = h("div", { class: "cursor", hidden: true });
  const playing = h("div", { class: "playing", hidden: true });
  const playButton = h("button", { class: "play", "aria-label": "Tocar", onclick: () => togglePlay() }, icon("play"));
  const speedLabel = h("output", {});
  const speedRange = h("input", { type: "range", min: 25, max: 150, step: 5, value: 100, "aria-label": "Velocidad", oninput: () => setSpeed(Number(speedRange.value) / 100) });
  const bpmButton = h("button", { class: "bpm", title: "Cambiar el tempo de la pieza", onclick: () => askTempo() });
  const instrument = h("select", { "aria-label": "Instrumento", onchange: () => { piece.instrument = instrument.value; void prepare(); } },
    ...INSTRUMENTS.map(([value, label]) => h("option", { value, selected: value === piece.instrument }, label)));
  const metronomeButton = toggle("metronome", "Metrónomo", () => { click = !click; localStorage.setItem("metronomo", click ? "si" : "no"); void api.metronome(click); paint(); });
  const countButton = toggle("count", "Cuenta", () => { countIn = !countIn; localStorage.setItem("cuenta", countIn ? "si" : "no"); paint(); });
  const loopButton = toggle("loop", "Repetir tramo", () => void loopPressed());
  const repeatsButton = button("repeat", "Hacer las repeticiones escritas", () => { piece.repeats = !piece.repeats; void setLoop(null).then(prepare).then(paint); });
  const handsGroup = segmented<Hands>("Manos", [["left", "Izquierda"], ["both", "Las dos"], ["right", "Derecha"]],
    (value) => { hands = value; applyHands(); paint(); });
  handsGroup.node.hidden = true;
  // Nunca abre en silencio: un volumen casi en cero de otro día parece una falla.
  const savedVolume = Number(localStorage.getItem("volumen") ?? 80);
  const volume = h("input", { type: "range", min: 0, max: 100, value: savedVolume < 10 ? 80 : savedVolume, "aria-label": "Volumen", oninput: () => { localStorage.setItem("volumen", volume.value); void api.volume(Number(volume.value) / 100); } });
  const hint = h("p", { class: "hint", hidden: true, role: "status" });

  const transport = h("footer", { class: "transport" },
    h("div", { class: "group" }, button("start", "Volver al inicio", () => void goTo(loopRange()?.[0] ?? 0, true)), playButton),
    h("div", { class: "group tempo" }, bpmButton, speedRange, speedLabel),
    h("div", { class: "group" }, instrument, handsGroup.node),
    h("div", { class: "group" }, metronomeButton, countButton, loopButton, repeatsButton),
    h("label", { class: "group volume" }, icon("ear"), volume));
  const editor = h("footer", { class: "editor", hidden: true });

  root.replaceChildren(h("main", { class: "player" },
    h("header", {},
      button("back", "Volver a la galería", exit),
      h("h1", { title: piece.title }, piece.title), progress, review, partSelect,
      button("minus", "Alejar", () => setZoom(zoom / 1.2)), button("plus", "Acercar", () => setZoom(zoom * 1.2)), editButton),
    scroller, hint, transport, editor));

  const sheets: Sheet[] = pages.map((view) => {
    const marks = h("div", { class: "marks" });
    const status = h("div", { class: "page-status" });
    const node = h("section", { class: "sheet", "aria-label": `Página ${view.index + 1}`, onclick: (e: MouseEvent) => tapped(view.index, e) },
      view.image ? h("img", { src: file(view.image), alt: "", draggable: "false", loading: "lazy" }) : null, marks, status);
    node.style.aspectRatio = `${view.width} / ${view.height}`;
    scroller.append(node);
    return { view, node, marks, status };
  });

  // ---------- Datos ----------
  function pageArrived(view: PageView, message: string | null) {
    const sheet = sheets[view.index];
    if (!sheet || !alive) return;
    const wasReading = sheet.view.state === "reading";
    sheet.view = view;
    if (message) fail(message);
    drawPage(view.index);
    if (wasReading && view.state === "ready") {
      const cheer = [meter(1, true), h("span", {}, "Página lista")];
      sheet.status.replaceChildren(...cheer);
      setTimeout(() => cheer.forEach((node) => node.remove()), CHEER);
    }
    if (view.state === "ready") void prepare(); else paint();
  }

  const readingText = (fraction: number) => `Leyendo esta página: ${Math.round(fraction * 100)} %`;
  function readingMoved(index: number, fraction: number) {
    const ring = sheets[index]?.status.querySelector<HTMLElement>(".meter:not(.done)");
    if (!ring) return;
    setMeter(ring, fraction);
    ring.nextElementSibling!.textContent = readingText(fraction);
  }

  let preparing = Promise.resolve();
  function prepare() {
    preparing = preparing.then(async () => {
      if (!alive) return;
      const t = await api.prepare(piece, speed);
      timeline = t;
      const known = partSelect.options.length;
      if (t.parts.length > 1 && known !== t.parts.length) {
        partSelect.replaceChildren(...t.parts.map((staves, i) =>
          h("option", { value: i, selected: i === piece.part }, staves > 1 ? `Parte ${i + 1} (piano)` : `Parte ${i + 1}`)));
      }
      partSelect.hidden = t.parts.length < 2;
      const piano = (t.parts[Math.min(piece.part, t.parts.length - 1)] ?? 1) > 1;
      handsGroup.node.hidden = !piano;
      if (!piano && hands !== "both") hands = "both";
      applyHands();
      const range = loopRange();
      if (range) await api.loop(range);
      paint();
    }).catch(fail);
    return preparing;
  }

  async function recheck() {
    const all = await api.check();
    all.forEach((s, i) => { sheets[i].view.suspicious = s; drawPage(i); });
    paint();
  }

  function applyHands() {
    void api.mute(0, hands === "left");
    void api.mute(1, hands === "right");
  }

  // ---------- Dibujo ----------
  function box(sheet: Sheet, m: number) {
    const data = sheet.view.data!;
    const measure = data.measures[m];
    const all = data.systems[measure.system]?.staffs ?? [];
    const mine = all.filter((s) => s.part === piece.part);
    const staffs = mine.length ? mine : all;
    if (!staffs.length) return null;
    const pad = 26;
    const y0 = Math.min(...staffs.map((s) => s.y0)) - pad, y1 = Math.max(...staffs.map((s) => s.y1)) + pad;
    return { x: measure.x0, y: y0, w: Math.max(6, measure.x1 - measure.x0), h: y1 - y0 };
  }

  const percent = (value: number, total: number) => `${(value / total) * 100}%`;
  function rect(sheet: Sheet, m: number, cls: string, ...children: (Node | string)[]) {
    const b = box(sheet, m);
    if (!b) return null;
    const node = h("div", { class: cls }, ...children);
    const { width, height } = sheet.view;
    node.style.left = percent(b.x, width);
    node.style.top = percent(b.y, height);
    node.style.width = percent(b.w, width);
    node.style.height = percent(b.h, height);
    return node;
  }

  function drawPage(index: number) {
    const sheet = sheets[index];
    const { view, marks, status } = sheet;
    const text = { pending: "En espera de lectura", reading: readingText(fractionOf(piece.id, index)), ready: "", empty: "Esta página no tiene pentagramas", error: "No se pudo leer esta página" }[view.state];
    status.replaceChildren(...(view.state === "reading" ? [meter(fractionOf(piece.id, index))] : []), ...(text ? [h("span", {}, text)] : []),
      ...(view.state === "error" ? [h("button", { onclick: async (e: Event) => { e.stopPropagation(); view.state = "pending"; drawPage(index); await api.retry(piece.id, index).catch(fail); } }, "Intentar otra vez")] : []));
    marks.replaceChildren();
    if (!view.data) return;
    const range = loopSteps();
    view.data.measures.forEach((_, m) => {
      const inLoop = range?.some((s) => s.page === index && s.measure === m);
      if (inLoop) marks.append(rect(sheet, m, "in-loop") ?? "");
      if (view.suspicious[m]) marks.append(rect(sheet, m, "suspicious") ?? "");
      if (editing && focus?.page === index && focus.measure === m) marks.append(rect(sheet, m, "focus") ?? "");
    });
    if (!editing) return;
    for (const n of view.data.notes) {
      if (n.part !== piece.part) continue;
      const active = selected?.page === index && selected.id === n.id;
      const labeled = active || (focus?.page === index && focus.measure === n.measure);
      const dot = h("div", { class: `note${active ? " selected" : ""}${n.pitch ? "" : " rest"}${labeled ? " labeled" : ""}` },
        labeled ? h("span", {}, noteName(n)) : null);
      dot.style.left = percent(n.x, view.width);
      dot.style.top = percent(n.y, view.height);
      marks.append(dot);
    }
  }

  function paint() {
    playButton.replaceChildren(icon(clock.playing ? "pause" : "play"));
    playButton.setAttribute("aria-label", clock.playing ? "Pausar" : "Tocar");
    playButton.disabled = !timeline.end;
    speedLabel.textContent = `${Math.round(speed * 100)} %`;
    bpmButton.replaceChildren(figure(2), ` = ${Math.round(piece.bpm * speed)}`);
    const press = (b: HTMLElement, on: boolean) => b.setAttribute("aria-pressed", String(on));
    press(metronomeButton, click);
    press(countButton, countIn);
    press(loopButton, !!loop || choosingLoop);
    press(repeatsButton, piece.repeats);
    press(editButton, editing);
    handsGroup.set(hands);
    const waiting = sheets.filter((s) => s.view.state === "pending" || s.view.state === "reading").length;
    progress.textContent = waiting && sheets.length > 1 ? `Leyendo: ${sheets.length - waiting} de ${sheets.length}` : "";
    const bad = sheets.reduce((n, s) => n + s.view.suspicious.filter(Boolean).length, 0);
    review.hidden = !bad;
    review.textContent = `${plural(bad, "compás", "compases")} por revisar`;
    hint.hidden = !choosingLoop;
    hint.textContent = loop ? "Toca el último compás del tramo." : "Toca el primer compás del tramo.";
    transport.hidden = editing;
    editor.hidden = !editing;
    if (editing) drawEditor();
  }

  // ---------- Tocar ----------
  const stepAt = (tick: number) => {
    let low = 0, high = timeline.steps.length - 1;
    while (low < high) {
      const mid = (low + high + 1) >> 1;
      if (timeline.steps[mid].start <= tick) low = mid; else high = mid - 1;
    }
    return timeline.steps[low];
  };
  const measureOf = (p: Place) => sheets[p.page].view.data?.measures[p.measure];

  // El reloj cambia al dar la orden, sin esperar al motor; mientras la orden llega, no se le pregunta la posición.
  let orders = 0, unanswered = 0;
  async function order(run: () => Promise<void>) {
    orders++;
    unanswered++;
    try { await run(); } finally { unanswered--; }
  }
  const ticksPerSecond = () => (piece.bpm * speed * TPQ) / 60;

  async function togglePlay() {
    if (!timeline.end) return;
    if (clock.playing) { await pause(); return; }
    const range = loopRange();
    let from = now();
    if (from >= (range?.[1] ?? timeline.end) - 1) from = range?.[0] ?? 0;
    const measure = measureOf(stepAt(from));
    const compound = measure && measure.beatType === 8 && measure.beats > 3 && measure.beats % 3 === 0;
    const beats = measure ? (compound ? measure.beats / 3 : measure.beats) : 4;
    await start(from, countIn ? beats : 0);
  }

  /** Toca desde donde está el motor. Con `until` se detiene ahí. */
  async function start(from: number, count: number, until?: number) {
    clock = {
      // En la cuenta de entrada la línea espera; el motor dirá cuánto falta.
      tick: count ? -Infinity : from,
      from, to: until ?? timeline.end, region: until === undefined ? loopRange() : null,
      at: performance.now(), rate: ticksPerSecond(), playing: true,
    };
    userScrolled = 0;
    shownSystem = "";
    paint();
    try { await order(() => api.play(count, until)); } catch (e) { stopped(); fail(e); }
  }

  /** La línea se queda donde iba. */
  function stopped() {
    clock = { ...clock, tick: now(), playing: false };
    paint();
  }

  async function pause() {
    stopped();
    await order(api.pause);
  }

  /** Mueve la línea. Con `reveal`, la hoja la sigue aunque esté en pausa. */
  async function goTo(tick: number, reveal = false) {
    clock = { ...clock, tick, from: tick, to: timeline.end, region: loopRange(), at: performance.now() };
    userScrolled = 0;
    shownSystem = "";
    const step = stepAt(tick);
    if (reveal && step) show(step.page, measureOf(step)?.system ?? 0, false);
    await order(() => api.seek(tick));
  }

  function setSpeed(value: number) {
    clock.tick = heard();
    clock.at = performance.now();
    speed = value;
    speedRange.value = String(Math.round(value * 100));
    clock.rate = ticksPerSecond();
    void order(() => api.tempo(piece.bpm * speed));
    paint();
  }

  function askTempo() {
    const input = h("input", { type: "number", min: 20, max: 300, value: Math.round(piece.bpm), "aria-label": "Negras por minuto" });
    const save = () => {
      const value = Number(input.value);
      if (!(value >= 20 && value <= 300)) { toast("Escribe un número entre 20 y 300", "error"); return; }
      piece.bpm = value;
      node.close();
      setSpeed(1);
      void prepare();
    };
    input.addEventListener("keydown", (e) => { if (e.key === "Enter") save(); });
    const node = dialog("Tempo de la pieza", [h("label", {}, "Negras por minuto", input),
      h("p", {}, "Es el tempo normal (100 %). Para estudiar más lento usa la barra de velocidad.")],
      [h("button", { onclick: () => node.close() }, "Cancelar"), h("button", { class: "primary", onclick: save }, "Guardar")]);
    input.select();
  }

  // ---------- Repetir tramo ----------
  function loopSteps() {
    if (!loop?.to) return null;
    const at = (p: Place, from = 0) => timeline.steps.findIndex((s, i) => i >= from && s.page === p.page && s.measure === p.measure);
    const a = at(loop.from), b = at(loop.to, Math.max(a, 0));
    return a >= 0 && b >= a ? timeline.steps.slice(a, b + 1) : null;
  }
  function loopRange(): [number, number] | null {
    const s = loopSteps();
    return s ? [s[0].start, s[s.length - 1].start + s[s.length - 1].len] : null;
  }
  async function setLoop(value: typeof loop) {
    loop = value;
    if (!value) { choosingLoop = false; await api.loop(null); }
    sheets.forEach((_, i) => drawPage(i));
    paint();
  }
  async function loopPressed() {
    if (loop || choosingLoop) { await setLoop(null); return; }
    choosingLoop = true;
    paint();
  }
  async function chooseLoop(place: Place) {
    if (!loop) { loop = { from: place, to: null }; paint(); return; }
    let { from } = loop, to = place;
    if (to.page < from.page || (to.page === from.page && to.measure < from.measure)) [from, to] = [to, from];
    choosingLoop = false;
    await setLoop({ from, to });
    const range = loopRange();
    if (range) { await api.loop(range); await goTo(range[0]); }
  }

  // ---------- Tocar la hoja con el dedo ----------
  function measureAt(sheet: Sheet, x: number, y: number) {
    const data = sheet.view.data;
    if (!data) return -1;
    let best = -1, distance = 90;
    data.measures.forEach((_, m) => {
      const b = box(sheet, m);
      if (!b) return;
      const dx = Math.max(b.x - x, x - b.x - b.w, 0), dy = Math.max(b.y - y, y - b.y - b.h, 0);
      const d = Math.hypot(dx, dy);
      if (d < distance) { best = m; distance = d; }
    });
    return best;
  }

  function tapped(index: number, e: MouseEvent) {
    const sheet = sheets[index];
    const area = sheet.node.getBoundingClientRect();
    const x = ((e.clientX - area.left) / area.width) * sheet.view.width;
    const y = ((e.clientY - area.top) / area.height) * sheet.view.height;
    if (editing && sheet.view.data) {
      const reach = Math.max(28, (24 / area.width) * sheet.view.width);
      let best: Note | null = null, distance = reach;
      for (const n of sheet.view.data.notes) {
        if (n.part !== piece.part) continue;
        const d = Math.hypot(n.x - x, (n.y - y) * 0.7);
        if (d < distance) { best = n; distance = d; }
      }
      if (best) { select(index, best.id, true); return; }
    }
    const m = measureAt(sheet, x, y);
    if (m < 0) return;
    if (choosingLoop) { void chooseLoop({ page: index, measure: m }); return; }
    if (editing) { focusOn({ page: index, measure: m }); return; }
    const step = timeline.steps.find((s) => s.page === index && s.measure === m);
    if (step) void goTo(step.start);
  }

  // ---------- Corregir ----------
  const current = () => (selected ? sheets[selected.page].view.data?.notes.find((n) => n.id === selected!.id) ?? null : null);

  function setEditing(on: boolean) {
    editing = on;
    if (clock.playing) void pause();
    if (choosingLoop) void setLoop(null);
    if (on && !focus) {
      const s = stepAt(now());
      if (s) focus = { page: s.page, measure: s.measure };
    }
    if (!on) selected = null;
    sheets.forEach((_, i) => drawPage(i));
    paint();
  }

  function redraw(...places: (Place | { page: number } | null)[]) {
    new Set(places.filter((p) => p !== null).map((p) => p.page)).forEach(drawPage);
    paint();
  }

  function select(page: number, id: number, sound = false) {
    const before = selected, old = focus;
    selected = { page, id };
    const n = current();
    if (n) focus = { page, measure: n.measure };
    redraw(before, old, focus);
    const key = n && midi(n);
    if (sound && n && key !== null) void api.preview(key, n.clefOctave ?? 0);
  }

  function focusOn(place: Place, reveal = false) {
    const before = selected, old = focus;
    selected = null;
    focus = place;
    redraw(before, old, focus);
    if (reveal) show(place.page, measureOf(place)?.system ?? 0, true);
  }

  let changing = false;
  async function change(run: () => Promise<EditResult>, sound = false) {
    if (changing) return;
    changing = true;
    try {
      const result = await run();
      canUndo = result.canUndo;
      const { index } = result.page;
      sheets[index].view = { ...result.page, image: sheets[index].view.image };
      selected = result.selected === null ? (current() ? selected : null) : { page: index, id: result.selected };
      drawPage(index);
      paint();
      const n = current(), key = n && midi(n);
      if (sound && n && key !== null) void api.preview(key, n.clefOctave ?? 0);
      await prepare();
    } catch (e) { fail(e); } finally { changing = false; }
  }
  const edit = (c: Change, sound = false) => {
    const page = selected?.page ?? focus?.page;
    if (page !== undefined) void change(() => api.edit(page, c), sound);
  };

  function nextSuspicious() {
    const all: Place[] = sheets.flatMap((s, page) => s.view.suspicious.flatMap((bad, measure) => (bad ? [{ page, measure }] : [])));
    if (!all.length) return;
    const after = all.find((p) => focus && editing && (p.page > focus.page || (p.page === focus.page && p.measure > focus.measure)));
    if (!editing) { focus = after ?? all[0]; setEditing(true); }
    focusOn(after ?? all[0], true);
  }

  async function hear() {
    if (clock.playing) { await pause(); return; }
    if (!focus) return;
    const step = timeline.steps.find((s) => s.page === focus!.page && s.measure === focus!.measure);
    if (!step) return;
    await goTo(step.start);
    await start(step.start, 0, step.start + step.len);
  }

  function moveSelection(by: number) {
    const n = current(), data = selected && sheets[selected.page].view.data;
    if (!n || !data) return;
    const order = data.notes.filter((o) => o.part === n.part).sort((a, b) => a.measure - b.measure || a.onset - b.onset || Number(b.grace) - Number(a.grace) || a.staff - b.staff || a.y - b.y);
    const next = order[order.findIndex((o) => o.id === n.id) + by];
    if (next) { select(selected!.page, next.id, true); show(selected!.page, data.measures[next.measure].system, false); }
  }

  function measureState(place: Place) {
    const data = sheets[place.page].view.data;
    const m = data?.measures[place.measure];
    if (!data || !m) return null;
    const total = Math.max(0, ...data.notes.filter((n) => n.measure === place.measure && n.part === piece.part && !n.grace).map((n) => n.onset + n.dur));
    const beat = (TPQ * 4) / m.beatType;
    const format = (v: number) => (Number.isInteger(v) ? String(v) : v.toFixed(2).replace(/0$/, "").replace(".", ","));
    const suspicious = sheets[place.page].view.suspicious[place.measure];
    const doubt = suspicious && data.notes.some((n) => n.measure === place.measure && n.part === piece.part && n.doubtful && !n.pitch);
    return { m, suspicious, text: `${format(total / beat)} de ${m.beats} tiempos${doubt ? ". Un silencio parece ser nota" : ""}` };
  }

  function drawEditor() {
    const n = current();
    const state = focus && measureState(focus);
    const tool = (content: Node | string, label: string, run: () => void, on?: boolean, off = !n) => {
      const b = h("button", { class: "tool", "aria-label": label, title: label, disabled: off, onclick: run }, content);
      if (on !== undefined) b.setAttribute("aria-pressed", String(on));
      return b;
    };
    const rest = !n?.pitch, id = n?.id ?? 0;
    const name = n
      ? `${noteName(n)}${n.pitch ? n.pitch.octave : ""} · ${FIGURES[n.figure] ?? "Figura"}${["", " con puntillo", " con doble puntillo"][n.dots] ?? ""}${n.tuplet ? ` (${n.tuplet[0]}:${n.tuplet[1]})` : ""}`
      : "Toca una nota para corregirla";
    editor.replaceChildren(
      h("div", { class: "row about" },
        h("strong", {}, name),
        state ? h("span", { class: state.suspicious ? "warn" : "" }, `Compás ${focus!.measure + 1}: ${state.text}`) : null,
        state?.suspicious ? h("button", { onclick: () => edit({ op: "reviewed", measure: focus!.measure, reviewed: true }) }, icon("check"), "Está bien así") : null,
        h("span", { class: "grow" }),
        h("button", { disabled: !focus, onclick: () => askTime() }, state ? `${state.m.beats}/${state.m.beatType}` : "Métrica"),
        h("button", { disabled: !focus, onclick: () => void hear() }, icon(clock.playing ? "pause" : "ear"), "Oír compás"),
        h("button", { disabled: !canUndo, onclick: () => void change(() => api.undo()) }, icon("undo"), "Deshacer"),
        h("button", { disabled: !focus, onclick: () => askReread() }, icon("loop"), "Leer página otra vez"),
        h("button", { onclick: () => nextSuspicious(), disabled: review.hidden }, icon("next"), "Siguiente por revisar")),
      h("div", { class: "row" },
        h("div", { class: "group" },
          tool(icon("up"), "Subir la nota", () => edit({ op: "step", id, by: 1 }, true), undefined, rest),
          tool(icon("down"), "Bajar la nota", () => edit({ op: "step", id, by: -1 }, true), undefined, rest),
          tool("♭", "Bemol", () => edit({ op: "alter", id, alter: -1 }, true), n?.pitch?.alter === -1, rest),
          tool("♮", "Becuadro", () => edit({ op: "alter", id, alter: 0 }, true), n?.pitch?.alter === 0, rest),
          tool("♯", "Sostenido", () => edit({ op: "alter", id, alter: 1 }, true), n?.pitch?.alter === 1, rest),
          tool("8ª↑", "Subir una octava", () => edit({ op: "octave", id, by: 1 }, true), undefined, rest),
          tool("8ª↓", "Bajar una octava", () => edit({ op: "octave", id, by: -1 }, true), undefined, rest)),
        h("div", { class: "group" }, ...FIGURES.map((label, i) =>
          tool(figure(i), label, () => edit({ op: "figure", id, figure: i }), n?.figure === i, !n || n.grace))),
        h("div", { class: "group" },
          tool("•", "Puntillo", () => edit({ op: "dots", id, dots: n!.dots === 1 ? 0 : 1 }), n?.dots === 1, !n || n.grace),
          tool("••", "Doble puntillo", () => edit({ op: "dots", id, dots: n!.dots === 2 ? 0 : 2 }), n?.dots === 2, !n || n.grace),
          tool("3", "Tresillo", () => edit({ op: "triplet", id }), !!n?.tuplet, !n || n.grace),
          tool("tr", "Trino", () => edit({ op: "trill", id }), !!n?.trill, rest),
          tool("Ligar", "Ligar con la siguiente nota igual", () => edit({ op: "tie", id }), !!n?.tieStart, rest)),
        h("div", { class: "group" },
          tool("Silencio", "Cambiar entre nota y silencio", () => edit({ op: "rest", id }), !!n && rest, !n || n.grace),
          tool("+ Nota", "Agregar una nota después", () => edit({ op: "insertAfter", id })),
          tool("+ Acorde", "Agregar otra nota al mismo tiempo", () => edit({ op: "addToChord", id }, true), undefined, rest),
          tool(icon("trash"), "Borrar la nota", () => edit({ op: "delete", id })))));
  }

  function askReread() {
    if (!focus) return;
    const { page } = focus;
    const node = dialog("¿Leer otra vez esta página?", [
      h("p", {}, "Atril la lee desde cero. Las correcciones que hiciste en esta página se pierden."),
    ], [
      h("button", { onclick: () => node.close() }, "Cancelar"),
      h("button", { class: "primary", onclick: async () => {
        node.close();
        try {
          await api.reread(page);
          // La lectura pudo empezar antes de que llegara esta respuesta.
          if (sheets[page].view.state !== "reading") sheets[page].view = { ...sheets[page].view, state: "pending", data: null, suspicious: [] };
          selected = focus = null;
          canUndo = false;
          setEditing(false);
          await setLoop(null);
          await prepare();
        } catch (e) { fail(e); }
      } }, "Leer otra vez"),
    ]);
  }

  function askTime() {
    if (!focus) return;
    const m = measureOf(focus);
    if (!m) return;
    const place = focus;
    const beats = h("input", { type: "number", min: 1, max: 24, step: 1, value: m.beats, "aria-label": "Tiempos por compás" });
    const type = h("select", { "aria-label": "Figura de cada tiempo" }, ...[2, 4, 8, 16].map((v) => h("option", { value: v, selected: v === m.beatType }, String(v))));
    const error = h("p", { class: "danger", hidden: true, role: "alert" });
    const save = () => {
      const raw = beats.value.trim();
      const value = Number(raw);
      if (!/^\d+$/.test(raw) || value < 1 || value > 24) {
        error.textContent = "Escribe un número entero entre 1 y 24.";
        error.hidden = false;
        beats.focus();
        return;
      }
      node.close();
      void change(() => api.edit(place.page, { op: "time", measure: place.measure, beats: value, beat_type: Number(type.value) }));
    };
    beats.addEventListener("input", () => { error.hidden = true; });
    beats.addEventListener("keydown", (e) => { if (e.key === "Enter") save(); });
    const node = dialog("Métrica", [
      h("div", { class: "time" }, beats, "/", type),
      error,
      h("p", {}, "Cambia desde este compás hasta el siguiente cambio de métrica de la página."),
    ], [
      h("button", { onclick: () => node.close() }, "Cancelar"),
      h("button", { class: "primary", onclick: save }, "Cambiar"),
    ]);
    beats.select();
  }

  // ---------- La línea ----------
  /** Pulso que se está oyendo. En la cuenta de entrada todavía no llega a `clock.from`. */
  function heard() {
    if (!clock.playing) return clock.tick;
    const t = clock.tick + (clock.rate * (performance.now() - clock.at)) / 1000;
    if (!clock.region) return t;
    const [from, to] = clock.region;
    if (t < to || clock.tick >= to) return t;
    // Otra vuelta al tramo.
    const back = Math.floor((t - from) / (to - from)) * (to - from);
    clock.tick -= back;
    clock.from = from;
    return t - back;
  }
  /** Dónde va la línea. */
  function now() {
    const t = heard();
    return Math.min(Math.max(t, clock.from), clock.to);
  }

  /** Pregunta la posición al motor de sonido y corrige la línea poco a poco. */
  async function sync() {
    if (unanswered) return;
    const before = orders, asked = performance.now();
    const p = await api.position();
    const at = (asked + performance.now()) / 2;
    if (p.noAudio && !noAudioShown) { noAudioShown = true; toast("No encontré bocinas ni audífonos conectados", "error"); }
    // Si hubo otra orden, esta posición es la de antes: usarla regresaría la línea.
    if (!p.settled || before !== orders) return;
    const wasPlaying = clock.playing;
    const expected = heard(), error = p.tick - expected;
    const smooth = p.playing && wasPlaying && Math.abs(error) < TPQ * 0.2;
    clock = {
      tick: smooth ? expected + error * 0.25 : p.tick, at: smooth ? performance.now() : at,
      from: p.from, to: p.to, region: p.region, rate: p.rate, playing: p.playing,
    };
    if (wasPlaying !== p.playing) paint();
  }

  function show(page: number, system: number, force: boolean) {
    const sheet = sheets[page], staffs = sheet.view.data?.systems[system]?.staffs;
    if (!staffs?.length) return;
    const scale = sheet.node.clientHeight / sheet.view.height;
    const top = sheet.node.offsetTop + Math.min(...staffs.map((s) => s.y0)) * scale;
    const bottom = sheet.node.offsetTop + Math.max(...staffs.map((s) => s.y1)) * scale;
    const { scrollTop, clientHeight } = scroller;
    if (!force && top > scrollTop + 60 && bottom < scrollTop + clientHeight * 0.75) return;
    scroller.scrollTo({ top: Math.max(0, top - clientHeight * 0.22), behavior: "smooth" });
  }

  /**
   * El resaltado acompaña a la música: se desliza al compás siguiente y, en un renglón
   * nuevo, se abre desde la izquierda. La línea no pasa por aquí: siempre va exacta.
   */
  let lit: { place: string; x: number; w: number } | null = null;
  function light(sheet: Sheet, b: { x: number; y: number; w: number; h: number }, place: string, length: number) {
    playing.style.left = percent(b.x, sheet.view.width);
    playing.style.top = percent(b.y, sheet.view.height);
    playing.style.width = percent(b.w, sheet.view.width);
    playing.style.height = percent(b.h, sheet.view.height);
    const before = lit;
    lit = { place, x: b.x, w: b.w };
    if (before?.place === place && before.x === b.x && before.w === b.w) return;
    // En un compás muy corto el movimiento también se acorta.
    const duration = clock.playing && clock.rate ? Math.min(320, (length / clock.rate) * 450) : 220;
    playing.getAnimations().forEach((a) => a.cancel());
    const from = before?.place === place
      ? { transform: `translateX(${((before.x - b.x) / b.w) * 100}%) scaleX(${before.w / b.w})` }
      : { transform: "scaleX(0)", opacity: 0 };
    playing.animate([from, { transform: "none", opacity: 1 }], { duration, easing: "cubic-bezier(0.22, 1, 0.36, 1)" });
  }

  let shownStep = "", cursorSheet: Sheet | null = null;
  function frame() {
    if (!alive) return;
    requestAnimationFrame(frame);
    const points = timeline.cursor;
    cursor.hidden = playing.hidden = !points.length;
    if (!points.length) return;
    const t = now();
    // El motor se detiene solo; aquí únicamente cambia el botón.
    if (clock.playing && !clock.region && t >= clock.to) stopped();
    let low = 0, high = points.length - 1;
    while (low < high) {
      const mid = (low + high + 1) >> 1;
      if (points[mid].tick <= t) low = mid; else high = mid - 1;
    }
    const a = points[low], b = points[low + 1];
    let x = a.x;
    if (b && b.page === a.page && b.system === a.system && b.x >= a.x - 1 && b.tick > a.tick) x += ((b.x - a.x) * (t - a.tick)) / (b.tick - a.tick);
    const sheet = sheets[a.page], data = sheet.view.data;
    const staffs = data?.systems[a.system]?.staffs;
    if (!data || !staffs?.length) return;
    const place = `${a.page}.${a.system}.${piece.part}`;
    if (cursorSheet !== sheet) { sheet.node.append(playing, cursor); cursorSheet = sheet; }
    if (cursor.dataset.place !== place) {
      cursor.dataset.place = place;
      const mine = staffs.filter((s) => s.part === piece.part), use = mine.length ? mine : staffs;
      const y0 = Math.min(...use.map((s) => s.y0)) - 26, y1 = Math.max(...use.map((s) => s.y1)) + 26;
      cursor.style.top = percent(y0, sheet.view.height);
      cursor.style.height = percent(y1 - y0, sheet.view.height);
    }
    cursor.style.transform = `translateX(${(x / sheet.view.width) * sheet.node.clientWidth}px)`;
    const step = stepAt(Math.min(t, timeline.end - 1));
    const key = step && `${step.page}.${step.measure}.${piece.part}`;
    if (step && key !== shownStep) {
      shownStep = key;
      const b = box(sheets[step.page], step.measure);
      if (b && step.page === a.page) light(sheet, b, `${step.page}.${data.measures[step.measure].system}.${piece.part}`, step.len);
      else shownStep = "";
    }
    if (clock.playing && place !== shownSystem && performance.now() - userScrolled > 4000) {
      shownSystem = place;
      show(a.page, a.system, false);
    }
  }

  // ---------- Zoom y teclado ----------
  function setZoom(value: number, anchor = scroller.clientHeight / 2) {
    const next = Math.min(3, Math.max(0.5, value));
    const y = (scroller.scrollTop + anchor) / zoom;
    zoom = next;
    scroller.style.setProperty("--zoom", String(zoom));
    scroller.scrollTop = y * zoom - anchor;
    shownStep = "";
  }
  scroller.addEventListener("wheel", (e) => {
    if (e.ctrlKey) { e.preventDefault(); setZoom(zoom * Math.exp(-e.deltaY / 400), e.clientY - scroller.getBoundingClientRect().top); }
    else userScrolled = performance.now();
  }, { passive: false });
  const touches = new Map<number, PointerEvent>();
  let pinch = 0;
  const spread = () => { const [a, b] = [...touches.values()]; return Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY); };
  scroller.addEventListener("pointerdown", (e) => { if (e.pointerType === "touch") { touches.set(e.pointerId, e); userScrolled = performance.now(); if (touches.size === 2) pinch = spread() / zoom; } });
  scroller.addEventListener("pointermove", (e) => { if (touches.has(e.pointerId)) { touches.set(e.pointerId, e); if (touches.size === 2 && pinch) setZoom(spread() / pinch); } });
  for (const end of ["pointerup", "pointercancel"] as const) scroller.addEventListener(end, (e) => { touches.delete(e.pointerId); pinch = 0; });

  const keys = (e: KeyboardEvent) => {
    const target = e.target as HTMLElement;
    if (document.querySelector("dialog") || e.altKey || target.matches("input[type=number], input[type=text], select")) return;
    if (e.key === " ") {
      e.preventDefault();
      if (editing) void hear(); else void togglePlay();
    } else if (e.key === "Escape") {
      if (choosingLoop) void setLoop(null); else if (editing) setEditing(false);
    } else if (e.ctrlKey && e.key.toLowerCase() === "z" && editing && canUndo) void change(() => api.undo());
    else if (e.ctrlKey || target.matches("input")) return;
    else if (editing && selected) {
      const id = selected.id;
      if (e.key === "ArrowUp" || e.key === "ArrowDown") { e.preventDefault(); if (current()?.pitch) edit({ op: "step", id, by: e.key === "ArrowUp" ? 1 : -1 }, true); }
      else if (e.key === "ArrowLeft" || e.key === "ArrowRight") { e.preventDefault(); moveSelection(e.key === "ArrowRight" ? 1 : -1); }
      else if (e.key === "Delete") edit({ op: "delete", id });
    } else if (!editing && (e.key === "ArrowLeft" || e.key === "ArrowRight") && timeline.steps.length) {
      e.preventDefault();
      const i = timeline.steps.indexOf(stepAt(now())) + (e.key === "ArrowRight" ? 1 : -1);
      void goTo(timeline.steps[Math.min(Math.max(i, 0), timeline.steps.length - 1)].start, true);
    }
  };
  window.addEventListener("keydown", keys);
  const resized = () => { shownStep = ""; };
  window.addEventListener("resize", resized);

  // ---------- Inicio ----------
  sheets.forEach((_, i) => drawPage(i));
  ready = true;
  early.forEach((args) => pageArrived(...args));
  void api.metronome(click);
  void api.volume(Number(volume.value) / 100);
  await prepare();
  paint();
  const timer = setInterval(() => void sync().catch(() => {}), 200);
  requestAnimationFrame(frame);

  return () => {
    alive = false;
    clearInterval(timer);
    stopPages();
    stopReading();
    window.removeEventListener("keydown", keys);
    window.removeEventListener("resize", resized);
  };
}
