import { useEffect, useRef, useState } from 'react';
import { ListRow, ListTable } from '../ui/ListTable';
import { focusLastRow } from '../ui/focusLastRow';

interface Props {
  label: string;
  value: Record<string, string>;
  onChange: (next: Record<string, string>) => void;
  onFocus?: () => void;
  onBlur?: () => void;
}

// Internal row shape. We track a stable id per row (the React `key`) so
// React doesn't remount inputs when the user clears a key field — the old
// implementation used the array index, which shifted on every re-render
// caused by the `.filter(empty-keys)` step and triggered a cascade:
//
//   1. User clicks "Add variable" (row seeded with KEY_2).
//   2. User Ctrl+A in the key field, then Ctrl+V (paste).
//   3. Paste fires onChange('') first, then onChange(pastedText).
//   4. The empty-string intermediate made filter() drop the row.
//   5. Parent re-rendered with one fewer row; React reused key=0 for the
//      surviving row, remounting its inputs on the wrong data.
//   6. The follow-up onChange hit the now-missing row index, corrupting
//      everything.
//
// Solution: keep rows in local state with stable ids, only push to the
// parent as a Record when keys look valid. Duplicate keys inside the
// editor are allowed locally (the last one wins in the emitted Record)
// so the user can finish typing before we collapse.
interface Row {
  id: number;
  k: string;
  v: string;
}

let nextId = 1;
const freshId = () => nextId++;

function rowsFromRecord(r: Record<string, string>): Row[] {
  return Object.entries(r).map(([k, v]) => ({ id: freshId(), k, v }));
}

function recordFromRows(rows: Row[]): Record<string, string> {
  // Drop rows with empty keys when publishing upward. Later duplicates
  // win over earlier ones — matches how `Object.fromEntries` behaves.
  const out: Record<string, string> = {};
  for (const r of rows) {
    if (r.k.length === 0) continue;
    out[r.k] = r.v;
  }
  return out;
}

// Cheap structural equality — avoids an upward onChange when the emitted
// record hasn't changed (e.g. user typed in an empty-key row).
function sameRecord(a: Record<string, string>, b: Record<string, string>): boolean {
  const ak = Object.keys(a);
  const bk = Object.keys(b);
  if (ak.length !== bk.length) return false;
  for (const k of ak) if (a[k] !== b[k]) return false;
  return true;
}

export function KvEditor({ label, value, onChange, onFocus, onBlur }: Props) {
  const [rows, setRows] = useState<Row[]>(() => rowsFromRecord(value));
  const [selected, setSelected] = useState<number | null>(null);
  const tableRef = useRef<HTMLDivElement>(null);

  // Track the last record we either emitted upward or seeded from. When the
  // `value` prop changes to something that isn't the echo of our own last
  // emission, it came from the outside — init message, config switch (the
  // singleton panel is reused when the user clicks another config without
  // closing), configPatch from streaming detection — and local rows must
  // resync. Previously we only seeded on mount, so env rows from config 1
  // bled into config 2 because KvEditor never unmounted between edits.
  const lastSynced = useRef(value);
  useEffect(() => {
    if (!sameRecord(value, lastSynced.current)) {
      lastSynced.current = value;
      setRows(rowsFromRecord(value));
    }
  }, [value]);

  // When rows change, emit upward — but only when the projected record
  // differs, so transient empty-key states don't churn the parent.
  useEffect(() => {
    const projected = recordFromRows(rows);
    if (!sameRecord(projected, lastSynced.current)) {
      lastSynced.current = projected;
      onChange(projected);
    }
  }, [rows, onChange]);

  const updateKey = (id: number, k: string) =>
    setRows(prev => prev.map(r => r.id === id ? { ...r, k } : r));
  const updateValue = (id: number, v: string) =>
    setRows(prev => prev.map(r => r.id === id ? { ...r, v } : r));
  const remove = (id: number) => {
    setRows(prev => prev.filter(r => r.id !== id));
    setSelected(null);
  };
  const add = () => {
    const id = freshId();
    setRows(prev => [...prev, { id, k: '', v: '' }]);
    setSelected(id);
    focusLastRow(tableRef);
  };

  return (
    <div ref={tableRef}>
      <ListTable
        label={label}
        addLabel="Add variable"
        removeLabel="Remove variable"
        onAdd={add}
        onRemove={() => { if (selected !== null) remove(selected); }}
        canRemove={selected !== null && rows.some(r => r.id === selected)}
        columns={['Name', 'Value']}
        template="minmax(0, 2fr) minmax(0, 3fr)"
        rowCount={rows.length}
        empty="No variables"
      >
        {rows.map((row, i) => (
          <ListRow key={row.id} selected={row.id === selected} onSelect={() => setSelected(row.id)}>
            <input
              className="rcm-cell"
              value={row.k}
              onChange={e => updateKey(row.id, e.target.value)}
              placeholder="KEY"
              aria-label={`Variable ${i + 1} name`}
              onFocus={onFocus}
              onBlur={onBlur}
            />
            <input
              className="rcm-cell"
              value={row.v}
              onChange={e => updateValue(row.id, e.target.value)}
              placeholder="value"
              aria-label={`Variable ${i + 1} value`}
              onFocus={onFocus}
              onBlur={onBlur}
            />
          </ListRow>
        ))}
      </ListTable>
    </div>
  );
}
