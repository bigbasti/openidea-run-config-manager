/**
 * The Monitor tool window: a chooser of the monitored runs, the agent's connection state, and the
 * VS Code Monitor view of the chosen run (remounted per run, as VS Code opens one panel per run).
 */
import { useEffect, useState } from "react";

import { attachView, getVsCodeApi } from "./monitorApi";
import { MonitorView } from "./MonitorView";

export interface MonitoredRun {
  configId: string;
  name: string;
  ownPackage: string;
}

interface Status {
  status: "connecting" | "live" | "lost";
  port?: number;
  error?: string | null;
}

const STATUS_TEXT: Record<Status["status"], string> = {
  connecting: "Connecting to JMX…",
  live: "Live",
  lost: "Connection lost",
};

export function MonitorApp() {
  const [runs, setRuns] = useState<MonitoredRun[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [status, setStatus] = useState<Record<string, Status>>({});
  const [ended, setEnded] = useState<Record<string, boolean>>({});

  useEffect(() => {
    const handler = (e: MessageEvent) => {
      const msg = e.data as Record<string, unknown>;
      if (msg?.cmd === "monitor.list") {
        const list = Array.isArray(msg.runs) ? (msg.runs as MonitoredRun[]) : [];
        setRuns(list);
        setSelected(typeof msg.selected === "string" ? msg.selected : (list[0]?.configId ?? null));
      } else if (msg?.cmd === "monitor.status" && typeof msg.configId === "string") {
        const id = msg.configId;
        setStatus((s) => ({ ...s, [id]: { status: msg.status as Status["status"], port: msg.port as number, error: msg.error as string | null } }));
        setEnded((m) => (m[id] ? { ...m, [id]: false } : m));
      } else if (msg?.cmd === "monitor.ended" && typeof msg.configId === "string") {
        const id = msg.configId;
        setEnded((m) => ({ ...m, [id]: true }));
      }
    };
    window.addEventListener("message", handler);
    getVsCodeApi().postMessage({ cmd: "ready" });
    return () => window.removeEventListener("message", handler);
  }, []);

  // After the view's own effects (children first): it listens, so what came before it is replayed.
  const shown = runs && runs.length > 0 ? (runs.find((r) => r.configId === selected) ?? runs[0]!).configId : null;
  useEffect(() => (shown === null ? undefined : attachView(shown)), [shown]);

  if (runs === null) return <div className="monitor-empty">Loading…</div>;
  if (runs.length === 0) {
    return (
      <div className="monitor-empty">
        No run is monitored. Right-click a Spring Boot, Java, Quarkus or Tomcat configuration in the Run Configurations window
        and choose <b>Run with Monitoring</b> or <b>Debug with Monitoring</b>: heap, CPU, threads, GC, the class histogram and
        Spring Boot actuator data show here while it runs.
      </div>
    );
  }
  const run = runs.find((r) => r.configId === selected) ?? runs[0]!;
  const st = status[run.configId];
  return (
    <div>
      <div className="monitor-bar">
        {runs.length > 1 ? (
          <select
            aria-label="Monitored run"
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
        ) : (
          <b>{run.name}</b>
        )}
        {st && (
          <span className={`monitor-status ${st.status}`} role="status">
            {ended[run.configId] ? "Run ended" : STATUS_TEXT[st.status]}
            {st.port ? ` · JMX 127.0.0.1:${st.port}` : ""}
          </span>
        )}
      </div>
      {st?.error && st.status !== "live" && <div className="monitor-note">{st.error}</div>}
      <MonitorView key={run.configId} configId={run.configId} configName={run.name} ownPackage={run.ownPackage} />
    </div>
  );
}
