/**
 * The IDE's frame bridge (`window.openidea`, injected before the page's scripts) and JSON helpers
 * shared by both pages. Messages travel as JSON text in both directions.
 */

import type { RunConfigType } from "../shared/types";
import { schemaFor } from "../schemas";

export interface OpenideaTheme {
  dark: boolean;
  vars: Readonly<Record<string, string>>;
}

export interface OpenideaBridge {
  postMessage(text: string): void;
  onMessage(fn: (text: string) => void): void;
  readonly theme: OpenideaTheme | null;
  onThemeChange(fn: (theme: OpenideaTheme) => void): void;
  /** Only a dialog's page has it. */
  readonly dialog?: { close(): void };
}

declare global {
  interface Window {
    openidea?: OpenideaBridge;
  }
}

export function bridge(): OpenideaBridge | undefined {
  return window.openidea;
}

/** Sends `msg` to the plugin as JSON text (dropped outside the IDE). */
export function post(msg: object): void {
  bridge()?.postMessage(JSON.stringify(msg));
}

/** Calls `fn` with every message of the plugin that parses as a JSON object. */
export function onMessage(fn: (msg: Record<string, unknown>) => void): void {
  bridge()?.onMessage((text) => {
    let msg: unknown;
    try {
      msg = JSON.parse(text);
    } catch {
      return;
    }
    if (msg && typeof msg === "object") fn(msg as Record<string, unknown>);
  });
}

/** Is the IDE theme dark (dark is assumed outside the IDE)? */
export function isDark(): boolean {
  return bridge()?.theme?.dark ?? true;
}

export function onThemeChange(fn: (dark: boolean) => void): void {
  bridge()?.onThemeChange((theme) => fn(theme.dark));
}

// ---- editor dialog: the VS Code webview API the copied form expects ----

/** The `acquireVsCodeApi()` surface `App.tsx` uses. */
export interface VsCodeApi {
  postMessage(msg: unknown): void;
  getState<T>(): T;
  setState<T>(s: T): void;
}

let api: VsCodeApi | undefined;

function closeDialog(): void {
  bridge()?.dialog?.close();
}

/**
 * A message of the plugin, as the form expects it: `init` / `schemaUpdate` carry the adapter's
 * `kind` and detection `context`, and the page builds the form (`schemaFor`) here.
 */
function toInbound(msg: Record<string, unknown>): unknown {
  if (msg.cmd !== "init" && msg.cmd !== "schemaUpdate") return msg;
  try {
    const context = (msg.context ?? {}) as Record<string, unknown>;
    return { ...msg, schema: schemaFor(msg.kind as RunConfigType, context) };
  } catch (e) {
    console.error("[run-config-manager] form schema:", e);
    return { cmd: "error", message: e instanceof Error ? e.message : String(e) };
  }
}

/**
 * The webview API of the editor page: `postMessage` sends JSON text to the plugin (`cancel` also
 * closes the dialog); the plugin's messages arrive as window `message` events, `saved` closing
 * the dialog first. State lives in memory.
 */
export function getVsCodeApi(): VsCodeApi {
  if (!api) {
    let state: unknown;
    api = {
      postMessage(msg: unknown) {
        post(msg as object);
        if ((msg as { cmd?: unknown } | null)?.cmd === "cancel") closeDialog();
      },
      getState: <T,>() => state as T,
      setState: <T,>(s: T) => {
        state = s;
      },
    };
    onMessage((msg) => {
      if (msg.cmd === "saved") closeDialog();
      window.dispatchEvent(new MessageEvent("message", { data: toInbound(msg) }));
    });
  }
  return api;
}

/** Tests install a fresh `window.openidea` per case. */
export function resetVsCodeApiForTest(): void {
  api = undefined;
}
