import { useEffect, useRef, useState } from 'react';
import { type KvListRow } from './KvListEditor';
import { COMMON_HEADERS, valueSuggestionsForKey } from './httpHeaderSuggestions';
import { SuggestionDropdown } from './SuggestionDropdown';
import { IconButton } from '../ui/IconButton';
import { ListRow, ListTable } from '../ui/ListTable';
import { focusLastRow } from '../ui/focusLastRow';

interface Props {
  label: string;
  value: KvListRow[];
  onChange: (next: KvListRow[]) => void;
  onFocus?: () => void;
  onBlur?: () => void;
}

// Internal row shape with a stable numeric id. Same trick as KvListEditor:
// stable ids prevent React from remounting inputs during intermediate states
// (e.g. when the user clears the key field mid-paste).
interface InternalRow extends KvListRow {
  id: number;
}

let nextId = 1;
const freshId = () => nextId++;

function rowsFromList(list: KvListRow[]): InternalRow[] {
  return list.map(r => ({
    id: freshId(),
    key: r.key,
    value: r.value,
    enabled: r.enabled !== false,
  }));
}

function listFromRows(rows: InternalRow[]): KvListRow[] {
  return rows.map(r => ({ key: r.key, value: r.value, enabled: r.enabled }));
}

function sameList(a: KvListRow[], b: KvListRow[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (
      a[i].key !== b[i].key ||
      a[i].value !== b[i].value ||
      a[i].enabled !== b[i].enabled
    )
      return false;
  }
  return true;
}

// Which dropdown is currently open. Only one at a time.
type OpenDropdown = { rowId: number; which: 'key' | 'value'; anchor: HTMLElement } | null;

export function HttpHeadersEditor({ label, value, onChange, onFocus, onBlur }: Props) {
  const [selected, setSelected] = useState<number | null>(null);
  const tableRef = useRef<HTMLDivElement>(null);
  const [rows, setRows] = useState<InternalRow[]>(() => rowsFromList(value));
  const lastSynced = useRef<KvListRow[]>(value);
  const [openDropdown, setOpenDropdown] = useState<OpenDropdown>(null);

  // Re-seed when the value prop changes from outside (init / config switch /
  // configPatch). Mirrors the same pattern in KvListEditor.
  useEffect(() => {
    if (!sameList(value, lastSynced.current)) {
      lastSynced.current = value;
      setRows(rowsFromList(value));
    }
  }, [value]);

  // Publish upward when local rows produce a different list.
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

  // The list opens from the cell (input + button) it belongs to.
  const toggleDropdown = (rowId: number, which: 'key' | 'value', from: HTMLElement) => {
    const anchor = (from.closest('.rcm-cell-group') as HTMLElement | null) ?? from;
    setOpenDropdown(prev =>
      prev?.rowId === rowId && prev.which === which
        ? null
        : { rowId, which, anchor },
    );
  };

  const closeDropdown = () => setOpenDropdown(null);

  return (
    <div ref={tableRef}>
      <ListTable
        label={label}
        addLabel="Add header"
        removeLabel="Remove header"
        onAdd={add}
        onRemove={() => { if (selected !== null) remove(selected); }}
        canRemove={selected !== null && rows.some(r => r.id === selected)}
        columns={['', 'Name', 'Value']}
        template="20px minmax(0, 2fr) minmax(0, 3fr)"
        rowCount={rows.length}
        empty="No headers"
      >
        {rows.map((row, i) => {
          const valueSuggestions = valueSuggestionsForKey(row.key);
          const keyDropdownOpen = openDropdown?.rowId === row.id && openDropdown.which === 'key';
          const valueDropdownOpen = openDropdown?.rowId === row.id && openDropdown.which === 'value';
          return (
            <ListRow key={row.id} selected={row.id === selected} onSelect={() => setSelected(row.id)} muted={!row.enabled}>
              <input
                type="checkbox"
                checked={row.enabled}
                onChange={e => toggleEnabled(row.id, e.target.checked)}
                title={row.enabled ? 'Disable this row (kept but not sent)' : 'Enable this row'}
                aria-label={`Header ${i + 1} enabled`}
              />
              <div className="rcm-cell-group" data-enter-local={keyDropdownOpen ? '' : undefined}>
                <input
                  className="rcm-cell"
                  value={row.key}
                  onChange={e => updateKey(row.id, e.target.value)}
                  placeholder="Header name"
                  aria-label={`Header ${i + 1} name`}
                  onFocus={onFocus}
                  onBlur={onBlur}
                />
                <IconButton icon="sparkle" label="Pick a common header name" expanded={keyDropdownOpen} onClick={e => toggleDropdown(row.id, 'key', e.currentTarget)} />
                {keyDropdownOpen && (
                  <SuggestionDropdown
                    label="Header name suggestions"
                    anchor={openDropdown!.anchor}
                    items={COMMON_HEADERS}
                    onSelect={item => updateKey(row.id, item)}
                    onClose={closeDropdown}
                  />
                )}
              </div>
              <div className="rcm-cell-group" data-enter-local={valueDropdownOpen ? '' : undefined}>
                <input
                  className="rcm-cell"
                  value={row.value}
                  onChange={e => updateValue(row.id, e.target.value)}
                  placeholder="value"
                  aria-label={`Header ${i + 1} value`}
                  onFocus={onFocus}
                  onBlur={onBlur}
                />
                {/* Only when there are suggestions for this header's name. */}
                {valueSuggestions.length > 0 && (
                  <IconButton icon="sparkle" label={`Pick a common value for ${row.key}`} expanded={valueDropdownOpen} onClick={e => toggleDropdown(row.id, 'value', e.currentTarget)} />
                )}
                {valueDropdownOpen && (
                  <SuggestionDropdown
                    label="Header value suggestions"
                    anchor={openDropdown!.anchor}
                    items={valueSuggestions}
                    onSelect={item => updateValue(row.id, item)}
                    onClose={closeDropdown}
                  />
                )}
              </div>
            </ListRow>
          );
        })}
      </ListTable>
    </div>
  );
}
