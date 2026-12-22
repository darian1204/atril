import { listen } from "@tauri-apps/api/event";
import type { Progress } from "./api";
import { h } from "./ui";

/** Cuánto tarda en irse la palomita de "Lista". */
export const CHEER = 2400;

// Se guarda aquí para que la galería y la pieza sepan por dónde va una lectura que ya había empezado.
const reading = new Map<string, { index: number; fraction: number }>();
const finished = new Map<string, number>();

void listen<Progress>("reading", ({ payload: p }) => {
  if (p.state === "reading") {
    const before = reading.get(p.piece);
    reading.set(p.piece, { index: p.index, fraction: p.fraction ?? (before?.index === p.index ? before.fraction : 0) });
    return;
  }
  reading.delete(p.piece);
  if (p.state === "ready" || p.state === "empty") finished.set(p.piece, performance.now());
});

/** Avance de la página que se está leyendo, de 0 a 1. */
export function fractionOf(piece: string, index?: number) {
  const now = reading.get(piece);
  return now && (index === undefined || now.index === index) ? now.fraction : 0;
}
export const justFinished = (piece: string) => performance.now() - (finished.get(piece) ?? -Infinity) < CHEER;

/** Anillo que se llena con el avance y termina en una palomita. */
export function meter(fraction: number, done = false) {
  const node = h("span", { class: `meter${done ? " done" : ""}`, "aria-hidden": "true" });
  node.innerHTML = '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/><circle class="fill" cx="12" cy="12" r="9" pathLength="1"/><path d="M8 12.500l3 3 5.500-6" pathLength="1"/></svg>';
  setMeter(node, fraction);
  return node;
}
export const setMeter = (node: HTMLElement, fraction: number) => node.style.setProperty("--done", String(Math.min(1, Math.max(0, fraction))));
