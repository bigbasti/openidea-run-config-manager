// An IDE-style collapsible group (IntelliJ's CollapsibleTitledSeparator): chevron, title and a
// separator line. Collapsed content stays mounted (`hidden`), so editors keep their local state.
import { useEffect, useId, useState, type ReactNode } from 'react';
import { Glyph } from '../../tree/icons';

interface Props {
  title: string;
  defaultOpen: boolean;
  /**
   * Opens the group whenever it changes to a new value that is not `undefined`: pass the field
   * errors of each save attempt that hit a field inside, and every such attempt opens it again
   * (the user can still close it in between).
   */
  revealOn?: unknown;
  children: ReactNode;
}

export function Collapsible({ title, defaultOpen, revealOn, children }: Props) {
  const [open, setOpen] = useState(defaultOpen);
  const id = useId();
  useEffect(() => {
    if (revealOn !== undefined) setOpen(true);
  }, [revealOn]);
  return (
    <section className="rcm-group" data-open={open ? '' : undefined}>
      <button
        type="button"
        className="rcm-group-header"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen(o => !o)}
      >
        <Glyph name="chevron" className="rcm-group-chevron" />
        <span className="rcm-group-title">{title}</span>
        <span className="rcm-group-line" aria-hidden="true" />
      </button>
      <div id={id} className="rcm-group-body" hidden={!open}>
        {children}
      </div>
    </section>
  );
}
