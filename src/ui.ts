type Child = Node | string | null | undefined | false;
type Props = Record<string, unknown>;

/** Crea un elemento. `on*` agrega eventos; lo demás son atributos. */
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, props: Props = {}, ...children: Child[]) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === null || value === false) continue;
    if (key.startsWith("on")) node.addEventListener(key.slice(2).toLowerCase(), value as EventListener);
    else node.setAttribute(key, value === true ? "" : String(value));
  }
  for (const child of children) if (child) node.append(child);
  return node;
}

const PATHS: Record<string, string> = {
  play: '<path d="M8 5v14l11-7z" fill="currentColor" stroke="none"/>',
  pause: '<path d="M7 5h4v14H7zM13 5h4v14h-4z" fill="currentColor" stroke="none"/>',
  start: '<path d="M6 5v14M19 5v14L9 12z"/>',
  back: '<path d="M15 5l-7 7 7 7"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  minus: '<path d="M5 12h14"/>',
  up: '<path d="M5 15l7-7 7 7"/>',
  down: '<path d="M5 9l7 7 7-7"/>',
  metronome: '<path d="M9 4h6l4 16H5zM7 15h10M12 15l5-9"/>',
  loop: '<path d="M4 11V9a3 3 0 013-3h12M16 3l3 3-3 3M20 13v2a3 3 0 01-3 3H5M8 21l-3-3 3-3"/>',
  pencil: '<path d="M4 20l1-4L16 5l3 3L8 19zM14 7l3 3"/>',
  trash: '<path d="M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13"/>',
  undo: '<path d="M8 5L4 9l4 4M4 9h10a5 5 0 010 10h-3"/>',
  ear: '<path d="M4 10v4h4l5 4V6L8 10zM16 9a4 4 0 010 6M18.500 6.500a8 8 0 010 11"/>',
  check: '<path d="M5 13l4 4L19 7"/>',
  next: '<path d="M9 5l7 7-7 7"/>',
  arc: '<path d="M9 5h6v8H9zM4.500 9.500l2-1M3 15l2.500-3M19.500 9.500l-2-1M21 15l-2.500-3"/>',
  focus: '<path d="M8 4h8v16H8zM4 7v10M20 7v10"/>',
  ring: '<ellipse cx="12" cy="12" rx="9" ry="4.500"/><path d="M9.500 13h5v6h-5z" fill="currentColor"/>',
  grid: '<path d="M5 5h5v5H5zM14 5h5v5h-5zM5 14h5v5H5zM14 14h5v5h-5z"/>',
  close: '<path d="M6 6l12 12M18 6L6 18"/>',
  count: '<path d="M5 8l2-1v9M11 8.500a2 2 0 013.500 1.500c0 2-3.500 3-3.500 6h4M19 7v6M19 16v.5"/>',
  repeat: '<path d="M19 4v16M15 4v16"/><circle cx="10" cy="9" r="1.300" fill="currentColor"/><circle cx="10" cy="15" r="1.300" fill="currentColor"/>',
};

export function icon(name: string) {
  const span = h("span", { class: "icon", "aria-hidden": "true" });
  span.innerHTML = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${PATHS[name]}</svg>`;
  return span;
}

/** Dibujo de una figura: 0 = redonda … 6 = semifusa. */
export function figure(kind: number) {
  const span = h("span", { class: "icon figure", "aria-hidden": "true" });
  const hollow = kind < 2;
  const flags = Array.from({ length: Math.max(0, kind - 2) }, (_, i) => {
    const y = 3 + i * 3.6;
    return `<path d="M13.200 ${y}c.6 2.600 4.300 3 3.600 6.600" fill="none"/>`;
  }).join("");
  span.innerHTML = `<svg viewBox="0 0 22 26" stroke="currentColor" stroke-width="1.500" stroke-linecap="round">
    <ellipse cx="9.500" cy="21" rx="${kind ? 4 : 5.200}" ry="${kind ? 2.900 : 3.300}" transform="rotate(${kind ? -22 : 0} 9.500 21)" fill="${hollow ? "none" : "currentColor"}"/>
    ${kind ? '<path d="M13.200 20V3"/>' : ""}${flags}</svg>`;
  return span;
}

export function toast(message: string, kind: "info" | "error" = "info") {
  document.querySelector(".toast")?.remove();
  const node = h("div", { class: `toast ${kind}`, role: kind === "error" ? "alert" : "status" }, message);
  // Una ventana abierta tapa todo lo que está fuera de ella.
  (document.querySelector("dialog[open]") ?? document.body).append(node);
  setTimeout(() => node.remove(), kind === "error" ? 7000 : 3500);
}

export const fail = (error: unknown) => toast(error instanceof Error ? error.message : String(error), "error");

/** Ventana con foco atrapado; se cierra con Escape. */
export function dialog(title: string, body: Node[], actions: HTMLElement[], wide = false) {
  const node = h("dialog", { class: wide ? "wide" : "", "aria-label": title },
    h("h2", {}, title), ...body, h("footer", {}, ...actions));
  const moveToast = (to: HTMLElement) => { const notice = document.querySelector(".toast"); if (notice) to.append(notice); };
  node.addEventListener("close", () => { moveToast(document.body); node.remove(); });
  document.body.append(node);
  node.showModal();
  moveToast(node);
  return node;
}

/** Opciones en una sola barra; la marca se desliza hasta la elegida. */
export function segmented<T extends string>(label: string, options: [T, string, string?][], pick: (value: T) => void, extra = "") {
  const thumb = h("span", { class: "thumb-slide", "aria-hidden": "true" });
  const buttons = options.map(([value, name, drawing]) =>
    h("button", { title: drawing && name, "aria-label": name, "data-value": value, onclick: () => pick(value) }, drawing && icon(drawing), h("span", {}, name)));
  const node = h("div", { class: `segmented ${extra}`, role: "group", "aria-label": label }, thumb, ...buttons);
  let placed = false;
  const place = (slide: boolean) => {
    const on = buttons.find((b) => b.getAttribute("aria-pressed") === "true");
    if (!on?.offsetWidth) { placed = false; return; }
    thumb.style.transition = slide && placed ? "" : "none";
    thumb.style.width = `${on.offsetWidth}px`;
    thumb.style.transform = `translateX(${on.offsetLeft}px)`;
    placed = true;
  };
  new ResizeObserver(() => place(false)).observe(node);
  return {
    node,
    set(value: T) {
      if (buttons.some((b) => b.dataset.value === value && b.getAttribute("aria-pressed") === "true")) return;
      buttons.forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.value === value)));
      place(true);
    },
  };
}

/** Botón que solo actúa si se mantiene presionado; al soltar antes, se arrepiente. */
export function hold(label: string, drawing: string, action: () => void, time = 1000) {
  const fill = h("span", { class: "hold-fill", "aria-hidden": "true" });
  const node = h("button", { class: "danger hold" }, fill, icon(drawing), h("span", {}, label));
  let filling: Animation | null = null;
  const press = () => {
    if (filling || node.disabled) return;
    const run = fill.animate([{ transform: "scaleX(0)" }, { transform: "scaleX(1)" }], { duration: time, fill: "forwards" });
    filling = run;
    run.onfinish = () => {
      if (filling === run) { node.disabled = true; action(); }
      else run.cancel();
    };
  };
  const release = () => {
    if (!filling || node.disabled) return;
    const run = filling;
    filling = null;
    run.updatePlaybackRate(-4);
    run.play();
  };
  node.addEventListener("pointerdown", (e) => { if (!e.button) press(); });
  for (const end of ["pointerup", "pointerleave", "pointercancel", "blur", "keyup"]) node.addEventListener(end, release);
  node.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); if (!e.repeat) press(); } });
  node.addEventListener("contextmenu", (e) => e.preventDefault());
  return node;
}

export const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;
