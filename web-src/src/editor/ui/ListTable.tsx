// An IDE-style table editor (IntelliJ's environment variables table): a framed panel with a
// +/− toolbar, a column header and compact rows. The row the user last focused or clicked is the
// selection that − removes.
import type { ReactNode } from 'react';
import { IconButton } from './IconButton';

interface Props {
  label: string;
  addLabel: string;
  removeLabel: string;
  onAdd: () => void;
  onRemove: () => void;
  canRemove: boolean;
  /** Extra toolbar buttons after + and −. */
  tools?: ReactNode;
  /** Column headers; empty when the table has none. */
  columns: string[];
  /** CSS grid columns of the header and every row. */
  template: string;
  empty?: string;
  children: ReactNode;
  rowCount: number;
}

export function ListTable({ label, addLabel, removeLabel, onAdd, onRemove, canRemove, tools, columns, template, empty, children, rowCount }: Props) {
  return (
    <div className="rcm-table" style={{ ['--rcm-table-cols' as string]: template }}>
      <div className="rcm-table-toolbar" role="toolbar" aria-label={label}>
        <IconButton icon="plus" label={addLabel} onClick={onAdd} />
        <IconButton icon="minus" label={removeLabel} onClick={onRemove} disabled={!canRemove} />
        {tools}
      </div>
      <div className="rcm-table-grid" role="table" aria-label={label}>
        {columns.length > 0 && rowCount > 0 && (
          <div className="rcm-table-head" role="row">
            {columns.map((c, i) => <span key={i} role="columnheader">{c}</span>)}
          </div>
        )}
        {children}
        {rowCount === 0 && empty && <div className="rcm-table-empty">{empty}</div>}
      </div>
    </div>
  );
}

interface RowProps {
  selected: boolean;
  onSelect: () => void;
  muted?: boolean;
  tone?: 'warning' | 'danger';
  children: ReactNode;
}

export function ListRow({ selected, onSelect, muted, tone, children }: RowProps) {
  return (
    <div
      role="row"
      className="rcm-table-row"
      aria-selected={selected}
      data-muted={muted ? '' : undefined}
      data-tone={tone}
      onFocus={onSelect}
      onMouseDown={onSelect}
    >
      {children}
    </div>
  );
}
