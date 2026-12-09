import { useState } from 'react';
import { EnvFilePreviewDialog } from './EnvFilePreviewDialog';
import { IconButton } from '../ui/IconButton';
import { ListRow, ListTable } from '../ui/ListTable';
import { Glyph } from '../../tree/icons';

// Per-file load status as reported by the extension. Fed in via props
// (App.tsx subscribes to the `envFilesLoaded` inbound and forwards the
// metadata down). Variables come along so the eye-icon dialog renders
// without an extra round-trip per click.
export interface EnvFileStatus {
  path: string;
  loaded: boolean;
  count: number;
  variables: Record<string, string>;
  error?: 'missing' | 'parse-error' | 'read-error';
  errorDetail?: string;
}

interface Props {
  label: string;
  files: string[];
  // Status keyed by path so multiple identical-path entries (rare but
  // possible) all render their state. Length-mismatched arrays would be
  // brittle, hence the keyed shape.
  status: Map<string, EnvFileStatus>;
  onAdd: () => void;
  onRemove: (index: number) => void;
  // Wired to Field's focus/blur callbacks so this composite control can
  // drive the help panel the same way the regular text inputs do —
  // clicking inside the list (or the Add button) surfaces the
  // envFileList field's help text. Without these, focus lived on
  // <button>s the help panel ignored.
  onFocus?: () => void;
  onBlur?: () => void;
}

// The .env files table, directly above the env-vars table: one row per file with its path and
// load status, and a toolbar to add a file (the IDE's file picker), remove the selected one or
// preview its variables. Missing files show a warning instead of a count, so the user sees at a
// glance which files would silently be skipped at run time.
export function EnvFileList({ label, files, status, onAdd, onRemove, onFocus, onBlur }: Props) {
  const [previewIdx, setPreviewIdx] = useState<number | null>(null);
  const [selected, setSelected] = useState<number | null>(null);
  const sel = selected !== null && selected < files.length ? selected : null;
  const selStatus = sel !== null ? status.get(files[sel]) : undefined;

  return (
    // onFocus/onBlur on the wrapper catch focus from any child button —
    // they bubble in React. That covers the toolbar and rows without
    // per-element wiring.
    <div
      onFocus={onFocus}
      onBlur={onBlur}
      // Clicking on a row (which doesn't move browser focus) still
      // nudges the help panel so users see docs when they only click.
      onClick={onFocus}
    >
      <ListTable
        label={label}
        addLabel="Add .env file"
        removeLabel="Remove .env file"
        onAdd={onAdd}
        onRemove={() => { if (sel !== null) { onRemove(sel); setSelected(null); } }}
        canRemove={sel !== null}
        tools={
          <IconButton
            icon="eye"
            label="Show variables"
            tooltip={sel === null
              ? 'Select a file to show its variables'
              : selStatus?.loaded
                ? 'Show variables loaded from this file (values masked by default for secret-looking keys)'
                : 'No variables to show — file is missing or unreadable'}
            disabled={!selStatus?.loaded}
            onClick={() => setPreviewIdx(sel)}
          />
        }
        columns={[]}
        template="minmax(0, 1fr) auto"
        rowCount={files.length}
        empty="No .env files"
      >
        {files.map((p, idx) => {
          const s = status.get(p);
          const missing = s?.error === 'missing';
          const errored = s?.error && s.error !== 'missing';
          return (
            <ListRow
              key={`${idx}-${p}`}
              selected={idx === sel}
              onSelect={() => setSelected(idx)}
              tone={missing ? 'warning' : errored ? 'danger' : undefined}
            >
              <span className="rcm-cell-text rcm-mono" title={p} tabIndex={0}>{p}</span>
              <span className="rcm-cell-status">
                {(missing || errored) && <Glyph name="warning" />}
                {missing ? 'file not found'
                  : errored ? (s?.error ?? 'error')
                  : s ? `${s.count} variable${s.count === 1 ? '' : 's'}`
                  : 'loading…'}
              </span>
            </ListRow>
          );
        })}
      </ListTable>
      {previewIdx !== null && files[previewIdx] && (() => {
        const s = status.get(files[previewIdx]);
        return s?.loaded ? (
          <EnvFilePreviewDialog
            filePath={files[previewIdx]}
            variables={s.variables}
            onClose={() => setPreviewIdx(null)}
          />
        ) : null;
      })()}
    </div>
  );
}
