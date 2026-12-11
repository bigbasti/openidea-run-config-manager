/**
 * The collapsible JSON tree of the VS Code response panel (`JSON_TREE_RENDERER` of
 * `HttpRequestRunner.ts`), as React: objects and arrays toggle with ▾ / ▸ and show
 * "N keys" / "N items" when collapsed.
 */
import { useState } from "react";

type Json = null | boolean | number | string | Json[] | { [k: string]: Json };

function Leaf({ value }: { value: Json }) {
  if (value === null) return <span className="tok-null">null</span>;
  if (typeof value === "string") return <span className="tok-string">{JSON.stringify(value)}</span>;
  if (typeof value === "number") return <span className="tok-number">{String(value)}</span>;
  if (typeof value === "boolean") return <span className="tok-boolean">{String(value)}</span>;
  return null;
}

function Container({ value }: { value: Json[] | { [k: string]: Json } }) {
  const [collapsed, setCollapsed] = useState(false);
  const isArray = Array.isArray(value);
  const entries: [string | number, Json][] = isArray ? value.map((v, i) => [i, v]) : Object.entries(value);
  const [open, close] = isArray ? ["[", "]"] : ["{", "}"];
  if (entries.length === 0) return <span className="tok-punctuation">{open + close}</span>;
  const n = entries.length;
  return (
    <span className={"json-container" + (collapsed ? " json-collapsed" : "")}>
      <span className="json-toggle" role="button" aria-label={collapsed ? "Expand" : "Collapse"} onClick={() => setCollapsed((c) => !c)}>
        {collapsed ? "▸" : "▾"}
      </span>
      <span className="tok-punctuation">{open}</span>
      <span className="json-summary">{isArray ? `${n} item${n === 1 ? "" : "s"}` : `${n} key${n === 1 ? "" : "s"}`}</span>
      <div className="json-children">
        {entries.map(([k, v], i) => (
          <div className="json-row" key={String(k)}>
            {!isArray && (
              <>
                <span className="tok-property">{JSON.stringify(k)}</span>
                <span className="tok-punctuation">: </span>
              </>
            )}
            <JsonValue value={v} />
            {i < n - 1 && <span className="tok-punctuation">,</span>}
          </div>
        ))}
      </div>
      <span className="tok-punctuation">{close}</span>
    </span>
  );
}

export function JsonValue({ value }: { value: Json }) {
  if (value !== null && typeof value === "object") return <Container value={value} />;
  return <Leaf value={value} />;
}

export function JsonTree({ value }: { value: unknown }) {
  return (
    <div className="json-root">
      <div className="json-row">
        <JsonValue value={value as Json} />
      </div>
    </div>
  );
}
