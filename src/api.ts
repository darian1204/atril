import { convertFileSrc, invoke } from "@tauri-apps/api/core";

export const TPQ = 10080;

export interface Pitch { step: number; alter: number; octave: number }
export interface Note {
  id: number; measure: number; part: number; staff: number; voice: number;
  onset: number; dur: number; figure: number; dots: number; tuplet: [number, number] | null;
  pitch: Pitch | null; doubtful?: boolean; clefOctave?: number; grace: boolean; trill: boolean; tieStart: boolean; x: number; y: number;
}
export interface Measure {
  system: number; beats: number; beatType: number; fifths: number; x0: number; x1: number; reviewed: boolean;
}
export interface StaffBox { part: number; staff: number; x0: number; x1: number; y0: number; y1: number }
export interface PageData { systems: { staffs: StaffBox[] }[]; measures: Measure[]; notes: Note[]; parts: { staves: number }[] }
export type PageState = "pending" | "reading" | "ready" | "empty" | "error";
export interface PageView {
  index: number; image: string | null; width: number; height: number;
  state: PageState; data: PageData | null; suspicious: boolean[];
}
export interface Piece {
  id: string; title: string; doc: string; pages: number[]; bpm: number; instrument: string; part: number; repeats: boolean;
}
export interface PieceCard extends Piece { cover: string; read: number; empty: number; failed: number; suspicious: number }
export interface Doc { id: string; name: string; pages: number; pdf: boolean }
export interface Step { page: number; measure: number; start: number; len: number }
export interface CursorPoint { tick: number; page: number; system: number; x: number }
export interface Timeline { steps: Step[]; cursor: CursorPoint[]; end: number; parts: number[] }
export interface Position {
  /** Pulso que se oye; en la cuenta de entrada todavía es menor que `from`. */
  tick: number; from: number; to: number; region: [number, number] | null;
  playing: boolean; rate: number; noAudio: boolean;
  /** Falso si al motor le falta aplicar una orden: la posición todavía es la de antes. */
  settled: boolean;
}
export interface EditResult { page: PageView; selected: number | null; canUndo: boolean }
export interface Progress { piece: string; index: number; state: PageState; message: string | null; fraction: number | null }

export type Change =
  | { op: "step" | "octave"; id: number; by: number }
  | { op: "alter"; id: number; alter: number }
  | { op: "figure"; id: number; figure: number }
  | { op: "dots"; id: number; dots: number }
  | { op: "triplet" | "trill" | "tie" | "rest" | "insertAfter" | "addToChord" | "delete"; id: number }
  | { op: "reviewed"; measure: number; reviewed: boolean }
  | { op: "time"; measure: number; beats: number; beat_type: number };

export const file = (path: string) => convertFileSrc(path);

export const api = {
  list: () => invoke<PieceCard[]>("library_list"),
  importDoc: (path: string) => invoke<Doc>("doc_import", { path }),
  thumb: (doc: string, page: number) => invoke<string>("doc_thumb", { doc, page }),
  discardDoc: (id: string) => invoke<void>("doc_discard", { id }),
  create: (doc: string, title: string, pages: number[]) => invoke<Piece>("piece_create", { doc, title, pages }),
  rename: (id: string, title: string) => invoke<void>("piece_rename", { id, title }),
  discard: (id: string) => invoke<void>("piece_discard", { id }),
  open: (id: string) => invoke<{ piece: Piece; pages: PageView[] }>("piece_open", { id }),
  close: () => invoke<void>("piece_close"),
  retry: (id: string, index: number) => invoke<void>("page_retry", { id, index }),
  reread: (index: number) => invoke<void>("page_reread", { index }),
  prepare: (p: Piece, speed: number) =>
    invoke<Timeline>("prepare", { bpm: p.bpm, speed, instrument: p.instrument, part: p.part, repeats: p.repeats }),
  edit: (index: number, change: Change) => invoke<EditResult>("page_edit", { index, change }),
  undo: () => invoke<EditResult>("page_undo"),
  check: () => invoke<boolean[][]>("check_pages"),
  play: (countIn: number, until?: number) => invoke<void>("play", { countIn, until }),
  pause: () => invoke<void>("pause"),
  seek: (tick: number) => invoke<void>("seek", { tick: Math.round(tick) }),
  tempo: (bpm: number) => invoke<void>("tempo", { bpm }),
  loop: (region: [number, number] | null) => invoke<void>("set_loop", { region }),
  mute: (staff: number, muted: boolean) => invoke<void>("mute", { staff, muted }),
  metronome: (on: boolean) => invoke<void>("metronome", { on }),
  volume: (value: number) => invoke<void>("volume", { value }),
  preview: (midi: number, clefOctave = 0) => invoke<void>("preview", { midi, clefOctave }),
  position: () => invoke<Position>("position"),
};
