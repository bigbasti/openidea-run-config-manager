/**
 * The Request Placeholders dialog: before an HTTP request with `{NAME:DEFAULT}` placeholders runs
 * from the tree, one row per name, prefilled with the last value used (else the default). Run sends
 * the values (the plugin remembers them and starts the request); Cancel starts nothing.
 */
import { useEffect, useState } from "react";

import { bridge, onMessage, post } from "../bridge/openidea";

export interface PlaceholderRow {
  name: string;
  default: string;
  value: string;
}

function close(): void {
  bridge()?.dialog?.close();
}

export function PlaceholdersApp() {
  const [name, setName] = useState<string | null>(null);
  const [rows, setRows] = useState<PlaceholderRow[]>([]);
  const [values, setValues] = useState<Record<string, string>>({});

  useEffect(() => {
    onMessage((msg) => {
      if (msg.cmd !== "placeholders") return;
      const next = (msg.rows as PlaceholderRow[]) ?? [];
      setName(typeof msg.name === "string" ? msg.name : "");
      setRows(next);
      setValues(Object.fromEntries(next.map((r) => [r.name, r.value])));
    });
    post({ cmd: "ready" });
  }, []);

  if (name === null) return <div className="empty">Loading…</div>;

  const run = () => {
    post({ cmd: "run", values });
    close();
  };
  const cancel = () => {
    post({ cmd: "cancel" });
    close();
  };

  return (
    <form
      className="placeholders"
      onSubmit={(e) => {
        e.preventDefault();
        run();
      }}
    >
      <h2>{name}</h2>
      <p className="muted">Values for the placeholders of this request. They are remembered for the next run.</p>
      <div className="rows">
        {rows.map((r, i) => (
          <div className="row" key={r.name}>
            <label htmlFor={`ph-${i}`}>{r.name}</label>
            <div className="field">
              <input
                id={`ph-${i}`}
                autoFocus={i === 0}
                value={values[r.name] ?? ""}
                spellCheck={false}
                onChange={(e) => setValues((v) => ({ ...v, [r.name]: e.target.value }))}
              />
              <span className="muted hint">{r.default ? `Default: ${r.default}` : "No default"}</span>
            </div>
          </div>
        ))}
      </div>
      <div className="buttons">
        <button type="button" className="secondary" onClick={cancel}>
          Cancel
        </button>
        <button type="submit" className="primary">
          Run
        </button>
      </div>
    </form>
  );
}
