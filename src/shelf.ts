import { file, type PieceCard } from "./api";
import { h, icon } from "./ui";

export type View = "arc" | "focus" | "ring";
interface Slot { transform: string; veil: number; z: number; seen: boolean }
interface Size { width: number; height: number; card: number }

const RATIO = 0.75;
/** Lugares del anillo completo. Con menos piezas queda abierto; con más, el cambio ocurre atrás. */
const RING = 14;
const GAP = 26;
const mix = (a: number, b: number, t: number) => a + (b - a) * Math.min(1, Math.max(0, t));
const mod = (a: number, n: number) => ((a % n) + n) % n;

/** Dónde va una tarjeta que está a `d` lugares del centro. */
const LAYOUT: Record<View, (d: number, s: Size) => Slot> = {
  arc(d, s) {
    const far = Math.abs(d), small = 0.54, width = s.card * RATIO;
    const radius = Math.max(s.card * 1.35, Math.min(s.width * 0.42, s.height * 0.95));
    const turn = (chord: number) => 2 * Math.asin(Math.min(1, chord / (2 * radius)));
    // Las vecinas van giradas y ocupan más ancho: por eso llevan más aire que en las otras vistas.
    const first = turn((width * (1 + small)) / 2 + width * 0.24), rest = turn(width * small + width * 0.14);
    const angle = Math.sign(d) * (Math.min(far, 1) * first + Math.max(far - 1, 0) * rest);
    return {
      transform: `translate(${radius * Math.sin(angle)}px, ${radius * (1 - Math.cos(angle))}px) rotate(${angle}rad) scale(${mix(1, small, far)})`,
      veil: mix(0, 0.22, far), z: 100 - Math.round(far * 2), seen: Math.abs(angle) < 2,
    };
  },
  focus(d, s) {
    const far = Math.abs(d), small = 0.72, width = s.card * RATIO;
    const x = Math.sign(d) * (Math.min(far, 1) * ((width * (1 + small)) / 2 + 14) + Math.max(far - 1, 0) * (width * small + 14));
    return {
      transform: `translate(${x}px, 0) scale(${mix(1, small, far)})`,
      veil: mix(0, 0.4, far), z: 100 - Math.round(far * 2), seen: Math.abs(x) < s.width / 2 + width,
    };
  },
  ring(d, s) {
    const step = (2 * Math.PI) / RING, angle = d * step;
    const radius = (s.card * RATIO + GAP) / (2 * Math.tan(step / 2));
    return {
      transform: `translateZ(${-radius}px) rotateY(${angle}rad) translateZ(${radius}px)`,
      veil: mix(0, 0.62, (1 - Math.cos(angle)) / 2), z: 0, seen: Math.abs(d) <= RING / 2,
    };
  },
};

/**
 * Carrusel de partituras: se arrastra, se toca una tarjeta o se usan las flechas.
 * Se mueve aunque Windows tenga apagadas las animaciones: la vista sin movimiento es la cuadrícula.
 */
export function shelf(on: { open(id: string): void; options(card: PieceCard): void; status(card: PieceCard): HTMLElement }) {
  const track = h("div", { class: "track" });
  const caption = h("div", { class: "caption-text", "aria-live": "polite" });
  const before = h("button", { class: "quiet", "aria-label": "Partitura anterior", onclick: () => go(-1) }, icon("back"));
  const after = h("button", { class: "quiet", "aria-label": "Partitura siguiente", onclick: () => go(1) }, icon("next"));
  const dots = h("div", { class: "dots" });
  const stage = h("div", { class: "stage", role: "group", "aria-label": "Partituras" }, track);
  const node = h("section", { class: "shelf" }, stage,
    h("div", { class: "caption" }, h("div", { class: "turn" }, before, caption, after),
      h("div", { class: "group" },
        h("button", { class: "primary", onclick: () => cards.length && on.open(cards[index()].id) }, "Abrir"),
        h("button", { class: "quiet", "aria-label": "Opciones de la partitura", onclick: () => cards.length && on.options(cards[index()]) }, icon("pencil"))),
      dots));

  const covers = new Map<string, { node: HTMLButtonElement; veil: HTMLElement; img: HTMLImageElement }>();
  let cards: PieceCard[] = [];
  let view: View = "arc";
  let size: Size = { width: 0, height: 0, card: 0 };
  let pos = 0, target = 0, speed = 0, frame = 0, last = 0, shown = "";
  let drag: { x: number; from: number; moved: boolean; at: number; lastX: number; v: number } | null = null;
  let dragged = false, wheel = 0;

  const endless = () => view === "ring" && cards.length >= RING;
  const limit = (p: number) => (endless() ? p : Math.min(cards.length - 1, Math.max(0, p)));
  const index = () => mod(Math.round(target), cards.length);
  function offset(i: number) {
    const d = i - pos;
    return endless() ? mod(d + cards.length / 2, cards.length) - cards.length / 2 : d;
  }

  function measure() {
    size = { width: stage.clientWidth, height: stage.clientHeight, card: 0 };
    const share = { arc: 0.62, focus: 0.86, ring: 0.6 }[view];
    size.card = Math.round(Math.max(120, Math.min(size.height * share, size.width * 0.5, 560)));
    node.style.setProperty("--card", `${size.card}px`);
    paint();
  }

  function paint() {
    if (!cards.length || !size.width) return;
    cards.forEach((card, i) => {
      const c = covers.get(card.id)!, slot = LAYOUT[view](offset(i), size);
      c.node.style.visibility = slot.seen ? "" : "hidden";
      if (!slot.seen) return;
      if (!c.img.src) c.img.src = file(card.cover);
      c.node.style.transform = `translate(-50%, -50%) ${slot.transform}`;
      c.node.style.zIndex = String(slot.z);
      c.veil.style.opacity = slot.veil.toFixed(3);
    });
    describe(mod(Math.round(limit(pos)), cards.length));
  }

  function describe(i: number) {
    const card = cards[i], key = [card.id, card.title, card.read, card.empty, card.failed, card.suspicious, cards.length].join("|");
    if (key === shown) return;
    const other = !shown.startsWith(card.id + "|");
    shown = key;
    caption.replaceChildren(h("h2", { title: card.title }, card.title), on.status(card));
    if (other) caption.animate([{ opacity: 0, transform: "translateY(8px)" }, { opacity: 1, transform: "none" }], { duration: 260, easing: "ease-out" });
    before.disabled = !endless() && i === 0;
    after.disabled = !endless() && i === cards.length - 1;
    dots.hidden = cards.length < 2;
    if (cards.length > 12) dots.replaceChildren(`${i + 1} de ${cards.length}`);
    else dots.replaceChildren(...cards.map((_, k) => h("i", { class: k === i ? "on" : "" })));
    cards.forEach((c, k) => {
      const cover = covers.get(c.id)!.node;
      cover.tabIndex = k === i ? 0 : -1;
      cover.setAttribute("aria-label", k === i ? `Abrir ${c.title}` : `Ver ${c.title}`);
    });
  }

  /** Resorte: llega con un rebote apenas visible y conserva el impulso del arrastre. */
  function tick(now: number) {
    let left = Math.min(0.05, (now - last) / 1000);
    last = now;
    for (; left > 0; left -= 0.004) {
      const dt = Math.min(left, 0.004);
      speed += ((target - pos) * 150 - speed * 21) * dt;
      pos += speed * dt;
    }
    const still = Math.abs(target - pos) < 0.0008 && Math.abs(speed) < 0.004;
    if (still) { pos = target; speed = 0; }
    paint();
    frame = still ? 0 : requestAnimationFrame(tick);
  }
  function run() {
    if (!frame) { last = performance.now(); frame = requestAnimationFrame(tick); }
  }
  function halt() { cancelAnimationFrame(frame); frame = 0; }
  function go(by: number) {
    if (!cards.length) return;
    target = limit(Math.round(target) + by);
    run();
  }

  function press(card: PieceCard) {
    if (dragged) return;
    const d = Math.round(offset(cards.indexOf(card)) + pos - target);
    if (d) go(d); else on.open(card.id);
  }

  stage.addEventListener("pointerdown", (e) => {
    dragged = false;
    if (e.button || cards.length < 2) return;
    drag = { x: e.clientX, from: pos, moved: false, at: e.timeStamp, lastX: e.clientX, v: 0 };
  });
  stage.addEventListener("pointermove", (e) => {
    if (!drag) return;
    if (!drag.moved) {
      if (Math.abs(e.clientX - drag.x) < 7) return;
      drag.moved = dragged = true;
      drag.x = e.clientX;
      drag.from = pos;
      halt();
      stage.setPointerCapture(e.pointerId);
      stage.classList.add("dragging");
    }
    const unit = size.card * RATIO, want = drag.from - (e.clientX - drag.x) / unit, inside = limit(want);
    pos = inside + (want - inside) * 0.3;
    const dt = Math.max(1, e.timeStamp - drag.at) / 1000;
    drag.v = drag.v * 0.6 + (-(e.clientX - drag.lastX) / unit / dt) * 0.4;
    drag.at = e.timeStamp;
    drag.lastX = e.clientX;
    paint();
  });
  const release = (e: PointerEvent) => {
    if (!drag) return;
    const { moved, v, at } = drag;
    drag = null;
    stage.classList.remove("dragging");
    if (!moved) return;
    speed = e.timeStamp - at > 80 ? 0 : Math.max(-14, Math.min(14, v));
    target = limit(Math.round(pos + speed * 0.16));
    run();
  };
  stage.addEventListener("pointerup", release);
  stage.addEventListener("pointercancel", release);
  stage.addEventListener("wheel", (e) => {
    e.preventDefault();
    wheel += (Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY) * (e.deltaMode ? 33 : 1);
    const by = Math.trunc(wheel / 80);
    if (by) { wheel -= by * 80; go(by); }
  }, { passive: false });
  const keys = (e: KeyboardEvent) => {
    if (!node.isConnected || node.hidden || document.querySelector("dialog") || (e.target as HTMLElement).closest?.("input, select")) return;
    const by = { ArrowLeft: -1, ArrowRight: 1, Home: -cards.length, End: cards.length }[e.key];
    if (!by || (endless() && Math.abs(by) > 1)) return;
    e.preventDefault();
    go(by);
  };
  addEventListener("keydown", keys);
  const watch = new ResizeObserver(measure);
  watch.observe(stage);

  return {
    node,
    current: () => (cards.length ? cards[index()].id : ""),
    /** Cambia la lista sin perder la partitura que está al centro. */
    set(next: PieceCard[], centre: string) {
      const old = cards.map((c) => c.id).join();
      cards = next;
      for (const [id, c] of covers) if (!next.some((n) => n.id === id)) { c.node.remove(); covers.delete(id); }
      for (const card of next) {
        if (covers.has(card.id)) continue;
        const img = h("img", { alt: "", draggable: "false" }), veil = h("span", { class: "veil" });
        const cover = h("button", { class: "cover", onclick: () => { const now = cards.find((c) => c.id === card.id); if (now) press(now); } }, img, veil);
        covers.set(card.id, { node: cover, veil, img });
        track.append(cover);
      }
      if (old !== next.map((c) => c.id).join()) {
        halt();
        drag = null;
        speed = 0;
        pos = target = Math.max(0, next.findIndex((c) => c.id === centre));
        shown = "";
      }
      paint();
    },
    look(next: View) {
      if (cards.length) { halt(); speed = 0; pos = target = index(); }
      view = next;
      node.dataset.view = next;
      shown = "";
      measure();
    },
    stop() { halt(); watch.disconnect(); removeEventListener("keydown", keys); },
  };
}
