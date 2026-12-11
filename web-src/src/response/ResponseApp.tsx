/**
 * The HTTP Response tool window (the VS Code extension's response side panel): the response of
 * the last HTTP request set to "Run window + response panel" — method and URL, status, time, size,
 * headers and the body (a collapsible JSON tree for JSON) — with a chooser of the earlier ones.
 */
import { useEffect, useMemo, useRef, useState } from "react";

import { onMessage, post } from "../bridge/openidea";
import { JsonTree } from "./JsonTree";

export interface ResponseSummary {
  id: string;
  name: string;
  method: string;
  url: string;
  status: number | null;
  error: boolean;
  time: number;
}

export interface HttpResponse {
  id: string;
  name: string;
  method: string;
  url: string;
  time: number;
  durationMs: number;
  status?: number;
  statusLine?: string;
  headers?: [string, string][];
  contentType?: string;
  size?: number;
  body?: string;
  truncated?: boolean;
  error?: string;
}

const REASONS: Record<number, string> = {
  100: "Continue", 101: "Switching Protocols", 200: "OK", 201: "Created", 202: "Accepted", 204: "No Content",
  206: "Partial Content", 301: "Moved Permanently", 302: "Found", 303: "See Other", 304: "Not Modified",
  307: "Temporary Redirect", 308: "Permanent Redirect", 400: "Bad Request", 401: "Unauthorized", 403: "Forbidden",
  404: "Not Found", 405: "Method Not Allowed", 406: "Not Acceptable", 408: "Request Timeout", 409: "Conflict",
  410: "Gone", 413: "Payload Too Large", 415: "Unsupported Media Type", 422: "Unprocessable Entity",
  429: "Too Many Requests", 500: "Internal Server Error", 501: "Not Implemented", 502: "Bad Gateway",
  503: "Service Unavailable", 504: "Gateway Timeout",
};

/** The status line's reason phrase, else the standard one (HTTP/2 has none). */
export function statusText(r: HttpResponse): string {
  const fromLine = r.statusLine?.split(" ").slice(2).join(" ").trim();
  return fromLine || (r.status ? REASONS[r.status] ?? "" : "");
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString();
}

function Body({ r }: { r: HttpResponse }) {
  const json = /json/i.test(r.contentType ?? "");
  const parsed = useMemo(() => {
    if (!json || r.body === undefined) return undefined;
    try {
      return { value: JSON.parse(r.body) as unknown };
    } catch {
      return undefined;
    }
  }, [json, r.body]);
  if (!r.body) return <div className="muted">Empty body.</div>;
  if (parsed) return <JsonTree value={parsed.value} />;
  return <pre className="code">{r.body}</pre>;
}

export function ResponseApp() {
  const [items, setItems] = useState<ResponseSummary[] | null>(null);
  const [response, setResponse] = useState<HttpResponse | null>(null);
  // Messages of another project's window are dropped (the root comes with the first one).
  const root = useRef<string | null>(null);

  useEffect(() => {
    onMessage((msg) => {
      if (msg.cmd !== "responses") return;
      const from = typeof msg.root === "string" ? msg.root : null;
      if (root.current === null) root.current = from;
      if (from !== root.current) return;
      setItems((msg.items as ResponseSummary[]) ?? []);
      setResponse((msg.response as HttpResponse | null) ?? null);
    });
    post({ cmd: "ready" });
  }, []);

  if (items === null) return <div className="empty">Loading…</div>;
  if (!response) {
    return (
      <div className="empty">
        No response yet. Set <b>Show response in</b> of an HTTP request configuration to <b>Run window + response panel</b> and
        run it: its status, headers and body show here.
      </div>
    );
  }
  const r = response;
  const cls = r.status ? `status-${Math.floor(r.status / 100)}xx` : "status-err";
  return (
    <div className="response">
      <div className="bar">
        {items.length > 1 && (
          <select aria-label="Response" value={r.id} onChange={(e) => post({ cmd: "select", id: e.target.value })}>
            {items.map((i) => (
              <option key={i.id} value={i.id}>
                {`${clock(i.time)}  ${i.name} — ${i.method} ${i.error ? "failed" : (i.status ?? "")}`}
              </option>
            ))}
          </select>
        )}
        <span className="spacer" />
        {r.body !== undefined && (
          <>
            <button className="secondary" onClick={() => post({ cmd: "copyBody", id: r.id })}>Copy body</button>
            <button className="secondary" onClick={() => post({ cmd: "openInEditor", id: r.id })}>Open in editor</button>
          </>
        )}
      </div>
      <h2>
        {r.method} {r.url}
      </h2>
      <div className="meta">
        {r.error ? (
          <span className="status-err">Failed</span>
        ) : (
          <span className={cls}>
            {r.status} {statusText(r)}
          </span>
        )}
        {" · "}
        {r.durationMs} ms
        {r.size !== undefined && <> · {formatBytes(r.size)}</>}
        {" · "}
        <span className="muted">{r.name}</span>
      </div>
      {r.error ? (
        <pre className="code error">{r.error}</pre>
      ) : (
        <>
          <h3>Headers</h3>
          <table>
            <tbody>
              {(r.headers ?? []).map(([k, v], i) => (
                <tr key={i}>
                  <td>{k}</td>
                  <td>{v}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <h3>Body</h3>
          {r.truncated && <div className="note">The body was cut at 4 MB; the Run tool window has all of it.</div>}
          <Body r={r} />
        </>
      )}
    </div>
  );
}
