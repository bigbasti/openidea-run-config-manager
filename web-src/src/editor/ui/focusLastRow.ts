import type { RefObject } from 'react';

/** After a row is added, the IDE's tables start editing it: focus the new row's first field. */
export function focusLastRow(container: RefObject<HTMLElement | null>): void {
  setTimeout(() => {
    const rows = container.current?.querySelectorAll<HTMLElement>('.rcm-table-row');
    const last = rows?.[rows.length - 1];
    last?.querySelector<HTMLInputElement>('input.rcm-cell')?.focus();
  }, 0);
}
