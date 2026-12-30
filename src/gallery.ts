import { getCurrentWebview } from "@tauri-apps/api/webview";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { api, file, type Doc, type PieceCard, type Progress } from "./api";
import { shelf, type View } from "./shelf";
import { CHEER, fractionOf, justFinished, meter, setMeter } from "./progress";
import { checkButton, updateButton, version } from "./update";
import { dialog, fail, h, hold, icon, plural, segmented, toast } from "./ui";

const VIEWS: [View | "grid", string, string][] = [
  ["arc", "Arco", "arc"], ["focus", "Foco", "focus"], ["ring", "Anillo", "ring"], ["grid", "Cuadrícula", "grid"],
];
/** La partitura que estaba al centro, para volver a ella al salir de una pieza. */
let centre = "";

async function about() {
  const node = dialog(`Atril ${await version()}`, [
    h("p", {}, "Lee partituras y las toca. Todo se queda en este equipo."),
    h("p", {}, "Uses homr (https://github.com/liebharc/homr), licensed under AGPL-3.0. Modelos de lectura: CC BY-SA 4.0."),
    h("p", {}, "Sonidos: GeneralUser GS, de S. Christian Collins."),
    h("p", {}, "PDF: PDFium (BSD-3-Clause / Apache-2.0). App: Tauri, RustySynth y cpal."),
    h("p", {}, "Atril es software libre (AGPL-3.0). Código: https://github.com/darian1204/atril"),
  ], [checkButton(), h("span", { class: "grow" }), h("button", { class: "primary", onclick: () => node.close() }, "Cerrar")]);
}

export async function gallery(root: HTMLElement, enter: (id: string) => void) {
  const openPiece = (id: string) => { centre = id; enter(id); };
  const saved = localStorage.getItem("vista");
  let view = VIEWS.find(([v]) => v === saved)?.[0] ?? "arc";
  const carousel = shelf({ open: openPiece, options: (card) => options(card), status: (card) => status(card) });
  const views = segmented("Vista de la galería", VIEWS, (v) => look(v), "views");
  const grid = h("div", { class: "grid" });
  const search = h("input", { type: "search", placeholder: "Buscar", "aria-label": "Buscar partitura", oninput: () => draw() });
  const add = h("button", { class: "primary", "aria-label": "Agregar partitura", onclick: () => pick() }, icon("plus"), h("span", {}, "Agregar", h("span", { class: "wide-only" }, " partitura")));
  root.replaceChildren(
    h("main", { class: "gallery" },
      h("header", {}, h("img", { src: "/atril.svg", alt: "", width: 44, height: 44 }), h("h1", {}, "Atril"), search, views.node,
        updateButton(), h("button", { class: "quiet", onclick: about }, "Acerca de"), add),
      carousel.node, grid));

  let cards: PieceCard[] = [];
  let busy = false;

  async function refresh() {
    cards = await api.list();
    draw();
  }

  const readingText = (card: PieceCard, done: number) =>
    `Leyendo ${Math.round(done * 100)} %` + (card.pages.length > 1 ? ` · ${card.read} de ${card.pages.length}` : "");

  function status(card: PieceCard): HTMLElement {
    const total = card.pages.length;
    if (card.read + card.failed < total) {
      const done = (card.read + fractionOf(card.id)) / total;
      return h("p", { class: "status live", "data-piece": card.id }, meter(done), h("span", {}, readingText(card, done)));
    }
    if (card.failed) return h("p", { class: "status warn" }, `${plural(card.failed, "página", "páginas")} sin leer`);
    if (card.empty === total) return h("p", { class: "status warn" }, "Sin pentagramas");
    if (justFinished(card.id)) {
      const node = h("p", { class: "status live" }, meter(1, true), h("span", {}, "Lista para tocar"));
      setTimeout(() => { if (node.isConnected) node.replaceWith(status(card)); }, CHEER + 50);
      return node;
    }
    if (card.suspicious) return h("p", { class: "status warn" }, `${plural(card.suspicious, "compás", "compases")} por revisar`);
    return h("p", { class: "status" }, plural(card.pages.length, "página", "páginas"));
  }

  function look(next: View | "grid") {
    view = next;
    localStorage.setItem("vista", next);
    views.set(next);
    draw();
    if (next !== "grid") carousel.look(next);
  }

  const fold = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "").toLocaleLowerCase("es");

  function draw() {
    const wanted = fold(search.value.trim());
    const shown = cards.filter((c) => fold(c.title).includes(wanted));
    search.hidden = cards.length < 2;
    views.node.hidden = !cards.length;
    const turning = view !== "grid" && shown.length > 0;
    carousel.node.hidden = !turning;
    // Una clase y no `:has()`: el WebView de la tablet (Huawei) no lo entiende.
    carousel.node.parentElement!.classList.toggle("turning", turning);
    grid.hidden = turning;
    if (turning) { carousel.set(shown, carousel.current() || centre); return; }
    if (!cards.length) {
      grid.replaceChildren(h("div", { class: "empty" },
        h("p", { class: "big" }, "Agrega tu primera partitura"),
        h("p", {}, "Elige un PDF o una imagen, o arrástralo aquí. Atril lo lee y lo toca.")));
      return;
    }
    if (!shown.length) {
      grid.replaceChildren(h("p", { class: "empty" }, "Ninguna partitura tiene ese nombre."));
      return;
    }
    grid.replaceChildren(...shown.map((card) =>
      h("article", { class: "card" },
        h("button", { class: "cover", "aria-label": `Abrir ${card.title}`, onclick: () => openPiece(card.id) },
          h("img", { src: file(card.cover), alt: "", loading: "lazy" })),
        h("div", { class: "info" }, h("h2", { title: card.title }, card.title), status(card)),
        h("button", { class: "quiet", "aria-label": `Opciones de ${card.title}`, onclick: () => options(card) }, icon("pencil")))));
  }

  function options(card: PieceCard) {
    const title = h("input", { type: "text", value: card.title, "aria-label": "Título" });
    const save = async () => {
      try { await api.rename(card.id, title.value); node.close(); await refresh(); } catch (e) { fail(e); }
    };
    title.addEventListener("keydown", (e) => { if (e.key === "Enter") void save(); });
    const node = dialog("Partitura", [h("label", {}, "Título", title),
      h("p", { class: "status" }, "Si la quitas, sale de la galería con sus correcciones. Tu archivo original no se toca.")], [
      hold("Mantén para quitar", "trash", async () => {
        try { await api.discard(card.id); node.close(); await refresh(); toast(`Se quitó “${card.title}”`); } catch (e) { node.close(); fail(e); }
      }),
      h("span", { class: "grow" }),
      h("button", { onclick: () => node.close() }, "Cancelar"),
      h("button", { class: "primary", onclick: save }, "Guardar"),
    ]);
    title.select();
  }

  async function pick() {
    // Android filtra por tipo de archivo, no por extensión.
    const extensions = /Android/.test(navigator.userAgent) ? ["application/pdf", "image/*"] : ["pdf", "png", "jpg", "jpeg", "webp", "bmp"];
    const path = await open({ multiple: false, filters: [{ name: "Partituras", extensions }] });
    if (path) await bring(path);
  }

  async function bring(path: string) {
    if (busy) return;
    busy = true;
    add.disabled = true;
    try {
      const doc = await api.importDoc(path);
      if (doc.pages === 1) openPiece((await api.create(doc.id, doc.name, [0])).id);
      else choosePages(doc);
    } catch (e) { fail(e); } finally { busy = false; add.disabled = false; }
  }

  /** Un PDF puede traer varias piezas: se elige de qué página a qué página va cada una. */
  function choosePages(doc: Doc) {
    let from = 0, to = doc.pages - 1, next: "from" | "to" = "from";
    const title = h("input", { type: "text", value: doc.name, "aria-label": "Título de la pieza" });
    const summary = h("p", { class: "summary", role: "status" });
    const thumbs = Array.from({ length: doc.pages }, (_, i) =>
      h("button", { class: "thumb", "aria-label": `Página ${i + 1}`, onclick: () => tap(i) }, h("img", { alt: "" }), h("span", {}, String(i + 1))));
    const seen = new IntersectionObserver((entries) => {
      for (const e of entries) {
        if (!e.isIntersecting) continue;
        seen.unobserve(e.target);
        const i = thumbs.indexOf(e.target as HTMLButtonElement);
        api.thumb(doc.id, i).then((p) => { thumbs[i].querySelector("img")!.src = file(p); }, fail);
      }
    }, { rootMargin: "200px" });
    thumbs.forEach((t) => seen.observe(t));

    function tap(i: number) {
      if (next === "from" || i < from) { from = to = i; next = "to"; } else { to = i; next = "from"; }
      mark();
    }
    function mark() {
      thumbs.forEach((t, i) => {
        const on = i >= from && i <= to;
        t.classList.toggle("on", on);
        t.setAttribute("aria-pressed", String(on));
      });
      const count = to - from + 1;
      summary.textContent = (count === 1 ? `Página ${from + 1}` : `Páginas ${from + 1} a ${to + 1}`)
        + (next === "to" ? ". Toca la última página de la pieza." : ` (${count}).`);
    }
    mark();
    let created = "";
    const create = async (another: boolean) => {
      try {
        const piece = await api.create(doc.id, title.value, Array.from({ length: to - from + 1 }, (_, i) => from + i));
        created ||= piece.id;
        if (!another) { node.close(); openPiece(piece.id); return; }
        toast(`Se agregó “${piece.title}”. Elige la siguiente.`);
        from = to = Math.min(to + 1, doc.pages - 1);
        next = "to";
        title.value = "";
        title.placeholder = "Título de la siguiente pieza";
        mark();
        void refresh();
      } catch (e) { fail(e); }
    };
    const node = dialog("¿Qué páginas son de esta pieza?", [
      h("p", {}, "Toca la primera y luego la última. Si el PDF trae varias piezas, agrégalas una por una."),
      h("label", {}, "Título", title), h("div", { class: "thumbs" }, ...thumbs), summary,
    ], [
      h("button", { onclick: () => node.close() }, "Cerrar"),
      h("span", { class: "grow" }),
      h("button", { onclick: () => create(true) }, "Agregar y elegir otra"),
      h("button", { class: "primary", onclick: () => create(false) }, "Agregar y abrir"),
    ], true);
    node.addEventListener("close", () => {
      seen.disconnect();
      if (!created) void api.discardDoc(doc.id).catch(() => {});
      else if (root.contains(grid)) void refresh();
    });
  }

  const stops = await Promise.all([
    listen<Progress>("reading", ({ payload: p }) => {
      if (p.state !== "reading") { void refresh().catch(fail); return; }
      const card = cards.find((c) => c.id === p.piece);
      if (!card || p.fraction === null) return;
      const done = (card.read + p.fraction) / card.pages.length;
      for (const node of root.querySelectorAll<HTMLElement>(`[data-piece="${p.piece}"]`)) {
        setMeter(node.firstElementChild as HTMLElement, done);
        node.lastElementChild!.textContent = readingText(card, done);
      }
    }),
    getCurrentWebview().onDragDropEvent((e) => {
      root.classList.toggle("dropping", e.payload.type === "enter" || e.payload.type === "over");
      if (e.payload.type === "drop" && e.payload.paths[0] && !document.querySelector("dialog")) void bring(e.payload.paths[0]);
    }),
  ]);
  look(view);
  await refresh().catch(fail);
  return () => { centre = carousel.current() || centre; carousel.stop(); stops.forEach((s) => s()); root.classList.remove("dropping"); };
}
