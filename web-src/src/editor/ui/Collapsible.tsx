// An IDE-style collapsible group (IntelliJ's CollapsibleTitledSeparator): chevron, title and a
// separator line. Collapsed content stays mounted (`hidden`), so editors keep their local state.
import { useEffect, useId, useState, type ReactNode } from 'react';
import { Glyph } from '../../tree/icons';

interface Props {
  title: string;
  defaultOpen: boolean;
  /** Opens the group (e.g. a field inside has an error); the user can close it again. */
  forceOpen?: boolean;
  children: ReactNode;
}

export function Collapsible({ title, defaultOpen, forceOpen, children }: Props) {
  const [open, setOpen] = useState(defaultOpen);
  const id = useId();
  useEffect(() => {
    if (forceOpen) setOpen(true);
  }, [forceOpen]);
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
