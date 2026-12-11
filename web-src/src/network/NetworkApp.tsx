/**
 * The Network tool window: a chooser of the network-monitored runs and the VS Code Network Monitor
 * panel of the chosen one (remounted per run, as VS Code opens one panel per run).
 */
import { useEffect, useState } from "react";

import { attachView, getVsCodeApi, noteOf, subscribe } from "./netApi";
import { NetworkMonitorView } from "./NetworkMonitorView";

export interface NetworkRun {
  configId: string;
  name: string;
}

export function NetworkApp() {
  const [runs, setRuns] = useState<NetworkRun[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [, setTick] = useState(0);

  useEffect(() => {
    const handler = (e: MessageEvent) => {
      const msg = e.data as Record<string, unknown>;
      if (msg?.cmd !== "net.list") return;
      const list = Array.isArray(msg.runs) ? (msg.runs as NetworkRun[]) : [];
      setRuns(list);
      setSelected(typeof msg.selected === "string" ? msg.selected : (list[0]?.configId ?? null));
    };
    window.addEventListener("message", handler);
    const unsubscribe = subscribe(() => setTick((t) => t + 1));
    getVsCodeApi().postMessage({ cmd: "ready" });
    return () => {
      window.removeEventListener("message", handler);
      unsubscribe();
    };
  }, []);

  // After the panel's own effects (children first): it listens, so it gets the current snapshot.
  const shown = runs && runs.length > 0 ? (runs.find((r) => r.configId === selected) ?? runs[0]!).configId : null;
  useEffect(() => (shown === null ? undefined : attachView(shown)), [shown]);

  if (runs === null) return <div className="net-empty">Loading…</div>;
  if (runs.length === 0) {
    return (
      <div className="net-empty">
        No run has the network monitor. Right-click a Spring Boot configuration in the Run Configurations window and choose{" "}
        <b>Run with Network Monitor</b> or <b>Debug with Network Monitor</b>: the HTTP requests the app serves and the calls it
        makes show here, with headers, bodies and timing.
      </div>
    );
  }
  const run = runs.find((r) => r.configId === shown) ?? runs[0]!;
  const note = noteOf(run.configId);
  return (
    <div className="net-app">
      {runs.length > 1 && (
        <div className="net-bar">
          <select
            aria-label="Network-monitored run"
            value={run.configId}
            onChange={(e) => {
              setSelected(e.target.value);
              getVsCodeApi().postMessage({ cmd: "select", configId: e.target.value });
            }}
          >
            {runs.map((r) => (
              <option key={r.configId} value={r.configId}>
                {r.name}
              </option>
            ))}
          </select>
        </div>
      )}
      {note && <div className="net-note">{note}</div>}
      <NetworkMonitorView key={run.configId} configId={run.configId} configName={run.name} />
    </div>
  );
}
