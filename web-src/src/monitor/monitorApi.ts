/**
 * The webview API of the copied VS Code Monitor view (`acquireVsCodeApi()`), on the IDE's frame
 * bridge: `postMessage` sends JSON text to the plugin; the plugin's `batch` messages are unpacked
 * into window `message` events, as VS Code delivers them. Messages of another project's window are
 * dropped (`root`, learnt from the first `monitor.list`).
 */
import { onMessage, post } from "../bridge/openidea";

export interface VsCodeApi {
  postMessage(msg: unknown): void;
  getState<T>(): T;
  setState<T>(s: T): void;
}

let api: VsCodeApi | undefined;
let root: string | null = null;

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
        window.dispatchEvent(new MessageEvent("message", { data: msg }));
        return;
      }
      if (msg.cmd !== "batch" || (root !== null && from !== root) || !Array.isArray(msg.messages)) return;
      for (const data of msg.messages) window.dispatchEvent(new MessageEvent("message", { data }));
    });
  }
  return api;
}

/** Tests install a fresh `window.openidea` per case. */
export function resetMonitorApiForTest(): void {
  api = undefined;
  root = null;
}
