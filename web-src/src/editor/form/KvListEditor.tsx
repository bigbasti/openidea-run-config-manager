import { useEffect, useRef, useState } from 'react';
import { ListRow, ListTable } from '../ui/ListTable';
import { focusLastRow } from '../ui/focusLastRow';

// Same row shape as HttpKvRow in src/shared/types.ts. Kept inline here
// so the webview doesn't pull the extension's types module just for one
// shape (vite would cope, but keeping the boundary clean is cheap).
export interface KvListRow {
  key: string;
  value: string;
  enabled: boolean;
}

interface Props {
  label: string;
  value: KvListRow[];
  onChange: (next: KvListRow[]) => void;
  onFocus?: () => void;
  onBlur?: () => void;
  placeholder?: string;
}

// Like KvEditor, but the underlying value is an ordered list with per-row
// enabled flags — needed for HTTP request headers / query params / form
// fields where Postman/Bruno's UX is "keep this row, just don't send it
// this time". Local state holds rows with stable ids so React keys don't
// remount inputs when the user clears a key field; cf. KvEditor's same
// trick. Empty rows aren't filtered out (rows are explicitly the user's
// list — we shouldn't drop them mid-edit), only published unchanged.

interface InternalRow extends KvListRow {
  id: number;
}

let nextId = 1;
const freshId = () => nextId++;

function rowsFromList(list: KvListRow[]): InternalRow[] {
  return list.map(r => ({ id: freshId(), key: r.key, value: r.value, enabled: r.enabled !== false }));
}

function listFromRows(rows: InternalRow[]): KvListRow[] {
  return rows.map(r => ({ key: r.key, value: r.value, enabled: r.enabled }));
}

function sameList(a: KvListRow[], b: KvListRow[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i].key !== b[i].key || a[i].value !== b[i].value || a[i].enabled !== b[i].enabled) return false;
  }
  return true;
}

export function KvListEditor({ label, value, onChange, onFocus, onBlur, placeholder }: Props) {
  const [rows, setRows] = useState<InternalRow[]>(() => rowsFromList(value));
  const [selected, setSelected] = useState<number | null>(null);
  const tableRef = useRef<HTMLDivElement>(null);
  const lastSynced = useRef<KvListRow[]>(value);

  // Re-seed when the value prop changes from outside (init / config
  // switch / configPatch) so rows from the previous edit don't bleed
  // into the next. Mirrors the KvEditor trick.
  useEffect(() => {
    if (!sameList(value, lastSynced.current)) {
      lastSynced.current = value;
      setRows(rowsFromList(value));
    }
  }, [value]);

  // Publish upward whenever the local rows produce a different list
  // shape than what we last emitted.
  useEffect(() => {
    const projected = listFromRows(rows);
    if (!sameList(projected, lastSynced.current)) {
      lastSynced.current = projected;
      onChange(projected);
    }
  }, [rows, onChange]);

  const updateKey = (id: number, key: string) =>
    setRows(prev => prev.map(r => r.id === id ? { ...r, key } : r));
  const updateValue = (id: number, val: string) =>
    setRows(prev => prev.map(r => r.id === id ? { ...r, value: val } : r));
  const toggleEnabled = (id: number, enabled: boolean) =>
    setRows(prev => prev.map(r => r.id === id ? { ...r, enabled } : r));
  const remove = (id: number) => {
    setRows(prev => prev.filter(r => r.id !== id));
    setSelected(null);
  };
  const add = () => {
    const id = freshId();
    setRows(prev => [...prev, { id, key: '', value: '', enabled: true }]);
    setSelected(id);
    focusLastRow(tableRef);
  };

  return (
    <div ref={tableRef}>
      <ListTable
        label={label}
        addLabel="Add row"
        removeLabel="Remove row"
        onAdd={add}
        onRemove={() => { if (selected !== null) remove(selected); }}
        canRemove={selected !== null && rows.some(r => r.id === selected)}
        columns={['', 'Name', 'Value']}
        template="20px minmax(0, 2fr) minmax(0, 3fr)"
        rowCount={rows.length}
        empty="No rows"
      >
        {rows.map((row, i) => (
          // Disabled rows are kept but not sent; muted so the state is obvious at a glance.
          <ListRow key={row.id} selected={row.id === selected} onSelect={() => setSelected(row.id)} muted={!row.enabled}>
            <input
              type="checkbox"
              checked={row.enabled}
              onChange={e => toggleEnabled(row.id, e.target.checked)}
              title={row.enabled ? 'Disable this row (kept but not sent)' : 'Enable this row'}
              aria-label={`Row ${i + 1} enabled`}
            />
            <input
              className="rcm-cell"
              value={row.key}
              onChange={e => updateKey(row.id, e.target.value)}
              placeholder={placeholder ?? 'KEY'}
              aria-label={`Row ${i + 1} name`}
              onFocus={onFocus}
              onBlur={onBlur}
            />
            <input
              className="rcm-cell"
              value={row.value}
              onChange={e => updateValue(row.id, e.target.value)}
              placeholder="value"
              aria-label={`Row ${i + 1} value`}
              onFocus={onFocus}
              onBlur={onBlur}
            />
          </ListRow>
        ))}
      </ListTable>
    </div>
  );
}
