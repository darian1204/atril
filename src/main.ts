import "./style.css";
import { api } from "./api";
import { gallery } from "./gallery";
import { player } from "./player";
import { fail } from "./ui";

const root = document.querySelector<HTMLElement>("#app")!;
let leave: () => void = () => {};
let turn = 0;

async function show(screen: () => Promise<() => void>) {
  const mine = ++turn;
  leave();
  leave = () => {};
  try {
    const stop = await screen();
    if (mine === turn) leave = stop; else stop();
  } catch (e) {
    fail(e);
    if (mine === turn && screen !== home) void show(home);
  }
}

const home = () => gallery(root, (id) => void show(() => player(root, id, () => { void api.close(); void show(home); })));
void show(home);
