/**
 * The webview API of the copied VS Code Network Monitor panel (`acquireVsCodeApi()`), on the IDE's
 * frame bridge.
 *
 * The plugin sends the shown run's exchanges as `net.reset` + `net.update` messages (list exchanges
 * without body text, in chunks, then only what changed). This keeps the run's snapshot and hands it
 * to the panel as the `net.snapshot` message VS Code posts; `net.exchange` (the bodies) passes
 * through. The panel's commands go to the plugin with the shown run's `configId` (VS Code's panel
 * was bound to one run). Messages of another project's window are dropped (`root`, learnt from the
 * first `net.list`).
 */
import { onMessage, post } from "../bridge/openidea";
import type { NetworkExchange, NetworkMonitorSnapshot } from "./types";

export interface VsCodeApi {
  postMessage(msg: unknown): void;
  getState<T>(): T;
  setState<T>(s: T): void;
}

interface Meta {
  status: NetworkMonitorSnapshot["status"];
  hello: NetworkMonitorSnapshot["hello"];
  config: NetworkMonitorSnapshot["config"];
  dropped: number;
  totalSeen: number;
  error?: string | null;
  port?: number;
}

interface RunData {
  meta: Meta;
  exchanges: Map<string, NetworkExchange>;
  ended: boolean;
}

let api: VsCodeApi | undefined;
let root: string | null = null;
let shown: string | null = null;
const runs = new Map<string, RunData>();
const listeners = new Set<() => void>();

function dispatch(data: unknown): void {
  window.dispatchEvent(new MessageEvent("message", { data }));
}

/** The panel's snapshot of `configId` (`stopped` once the run ended). */
export function snapshotOf(configId: string): NetworkMonitorSnapshot | null {
  const r = runs.get(configId);
  if (!r) return null;
  return {
    configId,
    status: r.ended ? "stopped" : r.meta.status,
    hello: r.meta.hello,
    config: r.meta.config,
    exchanges: Array.from(r.exchanges.values()),
    dropped: r.meta.dropped,
    totalSeen: r.meta.totalSeen,
  };
}

/** Why the run isn't live (the plugin's note), for the bar above the panel. */
export function noteOf(configId: string): string | null {
  const r = runs.get(configId);
  return r && !r.ended && r.meta.status !== "live" ? (r.meta.error ?? null) : null;
}

function publish(configId: string): void {
  const snapshot = snapshotOf(configId);
  if (snapshot) dispatch({ cmd: "net.snapshot", snapshot });
  listeners.forEach((l) => l());
}

/** Calls `fn` whenever a run's data changes (the app's status bar). */
export function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** The panel of `configId` listens now: it gets the current snapshot. */
export function attachView(configId: string): () => void {
  shown = configId;
  publish(configId);
  return () => {
    if (shown === configId) shown = null;
  };
}

function handle(msg: Record<string, unknown>): void {
  const id = typeof msg.configId === "string" ? msg.configId : null;
  switch (msg.cmd) {
    case "net.list":
      dispatch(msg);
      return;
    case "net.reset":
      if (!id) return;
      runs.set(id, { meta: msg.meta as Meta, exchanges: new Map(), ended: false });
      publish(id);
      return;
    case "net.update": {
      if (!id) return;
      const r = runs.get(id);
      if (!r) return;
      if (msg.meta) r.meta = msg.meta as Meta;
      for (const x of (msg.upserts as NetworkExchange[] | undefined) ?? []) r.exchanges.set(x.id, x);
      for (const x of (msg.removed as string[] | undefined) ?? []) r.exchanges.delete(x);
      publish(id);
      return;
    }
    case "net.ended": {
      const r = id ? runs.get(id) : undefined;
      if (r && id) {
        r.ended = true;
        publish(id);
      }
      return;
    }
    case "net.exchange":
      dispatch(msg);
      return;
  }
}

export function getVsCodeApi(): VsCodeApi {
  if (!api) {
    let state: unknown;
    api = {
      postMessage: (msg: unknown) => {
        const m = msg as Record<string, unknown>;
        post(m.cmd === "ready" || m.cmd === "select" || m.configId ? m : { ...m, configId: shown });
      },
      getState: <T,>() => state as T,
      setState: <T,>(s: T) => {
        state = s;
      },
    };
    onMessage((msg) => {
      const from = typeof msg.root === "string" ? msg.root : null;
      if (msg.cmd === "net.list" && root === null && from !== null) root = from;
      if (root !== null && from !== root) return;
      handle(msg);
    });
  }
  return api;
}

/** Tests install a fresh `window.openidea` per case. */
export function resetNetApiForTest(): void {
  api = undefined;
  root = null;
  shown = null;
  runs.clear();
  listeners.clear();
}
