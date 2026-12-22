import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { dialog, fail, h, toast } from "./ui";

export interface Update { version: string; notes: string }
type Answer = { kind: "found"; value: Update | null } | { kind: "progress"; value: number } | { kind: "error" | "offline"; value: string };

declare global {
  interface Window {
    /** Solo existe en la tablet; ver `Actualizador.kt`. */
    AtrilTablet?: { check(): void; install(): void };
    atrilUpdate?: (answer: Answer) => void;
  }
}

const tablet = window.AtrilTablet;
let found: Update | null = null;
let checking: Promise<Update | null> | null = null;
let installing = false;

let gotCheck: { resolve(u: Update | null): void; reject(e: string): void } | null = null;
let gotInstall: { progress(n: number): void; reject(e: string): void } | null = null;
window.atrilUpdate = (a) => {
  if (a.kind === "found") gotCheck?.resolve(a.value);
  else if (a.kind === "offline") gotCheck?.reject(a.value);
  else if (a.kind === "progress") gotInstall?.progress(a.value);
  else gotInstall?.reject(a.value);
};

export const version = getVersion;

/** Busca una versión nueva; `null` si ya es la última. */
export function check() {
  checking ??= (tablet
    ? new Promise<Update | null>((resolve, reject) => { gotCheck = { resolve, reject }; tablet.check(); })
    : invoke<Update | null>("update_check")
  ).then((u) => (found = u)).finally(() => { checking = null; });
  return checking;
}

/** No regresa si sale bien: la app se cierra para instalarse. */
async function install(progress: (percent: number) => void) {
  if (tablet) return new Promise<void>((_, reject) => { gotInstall = { progress, reject }; tablet.install(); });
  const stop = await listen<number>("updating", (e) => progress(e.payload));
  try { await invoke<void>("update_install"); } finally { stop(); }
}

/** Botón que aparece solo si hay versión nueva. Se busca una vez al abrir, sin avisar si no hay internet. */
export function updateButton() {
  const node = h("button", { class: "update", hidden: true, onclick: () => found && offer(found) });
  const show = () => { if (found) { node.textContent = `Actualizar a ${found.version}`; node.hidden = false; } };
  if (found) show(); else void check().then(show, () => {});
  return node;
}

/** El botón de "Acerca de". */
export function checkButton() {
  const node = h("button", { onclick: async () => {
    node.disabled = true;
    node.textContent = "Buscando…";
    try {
      const update = await check();
      if (update) { node.closest("dialog")?.close(); offer(update); }
      else toast("Ya tienes la versión más reciente");
    } catch (e) { fail(e); } finally { node.disabled = false; node.textContent = "Buscar actualización"; }
  } }, "Buscar actualización");
  return node;
}

function offer(update: Update) {
  const bar = h("progress", { max: 100, value: 0, hidden: true, "aria-label": "Avance de la descarga" });
  const status = h("p", { class: "status", role: "status" }, tablet
    ? "Tus partituras y correcciones se quedan. Al terminar, abre Atril otra vez."
    : "Tus partituras y correcciones se quedan. Atril se cierra y vuelve a abrir solo.");
  const later = h("button", { onclick: () => node.close() }, "Después");
  const go = h("button", { class: "primary", onclick: async () => {
    if (installing) return;
    installing = true;
    go.disabled = later.disabled = true;
    bar.hidden = false;
    bar.value = 0;
    status.textContent = "Descargando…";
    try {
      await install((percent) => {
        bar.value = percent;
        status.textContent = percent < 100 ? `Descargando ${percent} %` : "Instalando…";
      });
    } catch (e) {
      bar.hidden = true;
      status.textContent = "No se instaló. Atril sigue como estaba.";
      fail(e);
    } finally { installing = false; go.disabled = later.disabled = false; }
  } }, "Actualizar");
  const notes = update.notes.split("\n").map((l) => l.replace(/^[-*]\s*/, "").trim()).filter(Boolean);
  const node = dialog(`Atril ${update.version}`, [
    notes.length ? h("ul", { class: "notes" }, ...notes.map((l) => h("li", {}, l))) : h("p", {}, "Hay una versión nueva."),
    status, bar], [h("span", { class: "grow" }), later, go]);
  // A media descarga no se cierra con Escape.
  node.addEventListener("cancel", (e) => { if (installing) e.preventDefault(); });
}
