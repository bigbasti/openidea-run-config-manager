/**
 * The Find Blocking Ports dialog (port of the VS Code `PortViewerPanel` page): every listening TCP
 * port, the configurations' ports first (green: the configuration runs; red: something else holds
 * its port), filterable and sortable, with Kill. The plugin asks before killing (`kill` message).
 */
import { useEffect, useMemo, useState } from "react";

import { onMessage, post } from "../bridge/openidea";

export interface PortRow {
  port: number;
  address: string;
  pid: number;
  processName: string;
  protocol: string;
  configName?: string;
  configRunning?: boolean;
  group: "config" | "other";
}

type SortKey = "port" | "address" | "pid" | "processName" | "protocol" | "configName";

const COLUMNS: { key: SortKey | ""; label: string }[] = [
  { key: "port", label: "Port" },
  { key: "address", label: "Address" },
  { key: "pid", label: "PID" },
  { key: "processName", label: "Process" },
  { key: "protocol", label: "Proto" },
  { key: "configName", label: "Config" },
  { key: "", label: "Actions" },
];

const PORT_HINT =
  'No configuration ports detected. Tip: open a run configuration and set the optional "Port" field so this list can tell which processes belong to your configurations. Framework defaults alone (8080 for Spring Boot, 3000 for npm, …) are not reliable.';

/** Rows matching `filter` (port, address, PID, process, configuration, protocol). */
export function filterRows(rows: PortRow[], filter: string): PortRow[] {
  const f = filter.trim().toLowerCase();
  if (!f) return rows;
  return rows.filter(
    (r) =>
      String(r.port).includes(f) ||
      r.address.toLowerCase().includes(f) ||
      String(r.pid).includes(f) ||
      r.processName.toLowerCase().includes(f) ||
      (r.configName ?? "").toLowerCase().includes(f) ||
      r.protocol.includes(f),
  );
}

export function sortRows(rows: PortRow[], key: SortKey, dir: 1 | -1): PortRow[] {
  const val = (r: PortRow) => {
    const v = r[key];
    return typeof v === "string" ? v.toLowerCase() : (v ?? "");
  };
  return [...rows].sort((a, b) => {
    const va = val(a);
    const vb = val(b);
    return va < vb ? -dir : va > vb ? dir : 0;
  });
}

function Group(props: {
  title: string;
  rows: PortRow[];
  initiallyOpen: boolean;
  empty: string;
  hint: boolean;
  sort: { key: SortKey; dir: 1 | -1 };
  onSort: (key: SortKey) => void;
}) {
  const [open, setOpen] = useState(props.initiallyOpen);
  useEffect(() => setOpen(props.initiallyOpen), [props.initiallyOpen]);
  return (
    <section className="group">
      <button type="button" className={open ? "group-header" : "group-header collapsed"} aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="arrow">▼</span> {props.title} <span className="count">({props.rows.length})</span>
      </button>
      {open && (
        <>
          <div className="table" role="table" aria-label={props.title}>
            <div className="row head" role="row">
              {COLUMNS.map((c) => (
                <div
                  key={c.label}
                  role="columnheader"
                  className={c.key ? "th sortable" : "th"}
                  onClick={c.key ? () => props.onSort(c.key as SortKey) : undefined}
                >
                  {c.label}
                  {c.key === props.sort.key && <span className="sort-arrow">{props.sort.dir === 1 ? "▲" : "▼"}</span>}
                </div>
              ))}
            </div>
            {props.rows.map((r) => (
              <div
                key={`${r.port}|${r.address}|${r.pid}`}
                role="row"
                className={r.group === "config" ? (r.configRunning ? "row config-running" : "row config-idle") : "row"}
              >
                <div className="td">{r.port}</div>
                <div className="td">{r.address}</div>
                <div className="td">{r.pid || ""}</div>
                <div className="td">{r.processName}</div>
                <div className="td">{r.protocol}</div>
                <div className="td">
                  {r.configName && <span className={r.configRunning ? "tag tag-green" : "tag tag-red"}>{r.configName}</span>}
                </div>
                <div className="td">
                  {r.pid > 0 && (
                    <button
                      type="button"
                      className="danger"
                      title={`Kill ${r.processName || "process"} (PID ${r.pid})`}
                      onClick={() => post({ cmd: "kill", pid: r.pid, processName: r.processName })}
                    >
                      Kill
                    </button>
                  )}
                </div>
              </div>
            ))}
          </div>
          {props.rows.length === 0 && <div className={props.hint ? "empty hint" : "empty"}>{props.empty}</div>}
        </>
      )}
    </section>
  );
}

export function PortsView() {
  const [rows, setRows] = useState<PortRow[] | null>(null);
  const [anyExplicit, setAnyExplicit] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(true);
  const [filter, setFilter] = useState("");
  const [sort, setSort] = useState<{ key: SortKey; dir: 1 | -1 }>({ key: "port", dir: 1 });

  useEffect(() => {
    onMessage((msg) => {
      if (msg.cmd === "ports") {
        setRows(Array.isArray(msg.rows) ? (msg.rows as PortRow[]) : []);
        setAnyExplicit(msg.anyExplicit !== false);
        setError(typeof msg.error === "string" ? msg.error : null);
        setBusy(false);
      } else if (msg.cmd === "busy") {
        setBusy(true);
      }
    });
    post({ cmd: "ready" });
  }, []);

  const refresh = () => {
    setBusy(true);
    post({ cmd: "refresh" });
  };

  const shown = useMemo(() => sortRows(filterRows(rows ?? [], filter), sort.key, sort.dir), [rows, filter, sort]);
  const config = shown.filter((r) => r.group === "config");
  const other = shown.filter((r) => r.group === "other");
  const hasConfig = (rows ?? []).some((r) => r.group === "config");
  const showHint = !filter && !hasConfig && !anyExplicit;
  const configEmpty = filter
    ? "No ports in this group matching the filter."
    : showHint
      ? PORT_HINT
      : "None of your configured ports are currently listening.";
  const onSort = (key: SortKey) => setSort((s) => (s.key === key ? { key, dir: s.dir === 1 ? -1 : 1 } : { key, dir: 1 }));

  return (
    <main className="ports">
      <h2>Listening Ports</h2>
      <div className="toolbar">
        <div className="filter-wrap">
          <input
            aria-label="Filter"
            placeholder="Filter by port, process, PID, address…"
            autoComplete="off"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
          />
          {filter && (
            <button type="button" className="clear-btn" title="Clear filter" onClick={() => setFilter("")}>
              ✕
            </button>
          )}
        </div>
        <button type="button" className="primary" onClick={refresh} disabled={busy}>
          {busy ? "Scanning…" : "Refresh"}
        </button>
      </div>
      {error && <div className="error" role="alert">{error}</div>}
      {rows === null ? (
        <div className="empty">Scanning listening ports…</div>
      ) : (
        <>
          <Group title="Configuration Ports" rows={config} initiallyOpen={hasConfig} empty={configEmpty} hint={showHint} sort={sort} onSort={onSort} />
          <Group
            title="Other Ports"
            rows={other}
            initiallyOpen={!hasConfig}
            empty={`No ports in this group${filter ? " matching the filter" : ""}.`}
            hint={false}
            sort={sort}
            onSort={onSort}
          />
        </>
      )}
    </main>
  );
}
