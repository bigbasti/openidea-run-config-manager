/**
 * The webview API of the copied VS Code Monitor view (`acquireVsCodeApi()`), on the IDE's frame
 * bridge: `postMessage` sends JSON text to the plugin; the plugin's `batch` messages are unpacked
 * into window `message` events, as VS Code delivers them. Messages of another project's window are
 * dropped (`root`, learnt from the first `monitor.list`).
 *
 * The plugin posts a run's stored history right after `monitor.list`, before React has mounted that
 * run's view, so messages of a run whose view isn't listening yet are kept and replayed when it is
 * (`attachView`, called by `MonitorApp` once the view's effects ran).
 */
import { onMessage, post } from "../bridge/openidea";

export interface VsCodeApi {
  postMessage(msg: unknown): void;
  getState<T>(): T;
  setState<T>(s: T): void;
}

let api: VsCodeApi | undefined;
let root: string | null = null;
/** The run whose view listens, and the messages of other runs, kept for their view. */
let listening: string | null = null;
let pending = new Map<string, unknown[]>();
const PENDING_CAP = 2000;

function dispatch(data: unknown): void {
  window.dispatchEvent(new MessageEvent("message", { data }));
}

function keep(data: unknown): void {
  const id = (data as { configId?: unknown } | null)?.configId;
  if (typeof id !== "string" || id === listening) return;
  const list = pending.get(id) ?? [];
  list.push(data);
  if (list.length > PENDING_CAP) list.shift();
  pending.set(id, list);
}

/**
 * The view of `configId` listens now: replays what arrived for it before. Messages kept for other
 * runs go (the plugin sends a run's history again when it is selected).
 */
export function attachView(configId: string): () => void {
  listening = configId;
  const replay = pending.get(configId) ?? [];
  pending = new Map();
  for (const data of replay) dispatch(data);
  return () => {
    if (listening === configId) listening = null;
  };
}

export function getVsCodeApi(): VsCodeApi {
  if (!api) {
    let state: unknown;
    api = {
      postMessage: (msg: unknown) => post(msg as object),
      getState: <T,>() => state as T,
      setState: <T,>(s: T) => {
        state = s;
      },
    };
    onMessage((msg) => {
      const from = typeof msg.root === "string" ? msg.root : null;
      if (msg.cmd === "monitor.list") {
        if (root === null && from !== null) root = from;
        if (from !== root) return;
        dispatch(msg);
        return;
      }
      if (msg.cmd !== "batch" || (root !== null && from !== root) || !Array.isArray(msg.messages)) return;
      for (const data of msg.messages) {
        keep(data);
        dispatch(data);
      }
    });
  }
  return api;
}

/** Tests install a fresh `window.openidea` per case. */
export function resetMonitorApiForTest(): void {
  api = undefined;
  root = null;
  listening = null;
  pending = new Map();
}
