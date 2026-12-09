import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import { createPortal } from 'react-dom';

interface Props {
  items: string[];
  /** Names the list for assistive technology. */
  label: string;
  /** The element the list opens under (or above, when there is no room below). */
  anchor: HTMLElement;
  onSelect: (item: string) => void;
  onClose: () => void;
}

const MAX_HEIGHT = 240;
const GAP = 2;

/** Where the list goes: under the anchor, or above it when below has less room than above. */
function placement(anchor: HTMLElement): CSSProperties {
  const r = anchor.getBoundingClientRect();
  const below = window.innerHeight - r.bottom - GAP;
  const above = r.top - GAP;
  const up = below < MAX_HEIGHT && above > below;
  return {
    position: 'fixed',
    left: r.left,
    minWidth: r.width,
    maxHeight: Math.max(80, Math.min(MAX_HEIGHT, up ? above : below)),
    ...(up ? { bottom: window.innerHeight - r.top + GAP } : { top: r.bottom + GAP }),
  };
}

// Generic suggestion dropdown. Rendered in a portal on the page's body with `position: fixed`,
// placed from the anchor, so the tables' scrolling and clipping never cut it off. Closes when the
// user clicks outside, picks an item, or presses Escape (which then stays with the page, so the
// IDE does not close the whole dialog).
export function SuggestionDropdown({ items, label, anchor, onSelect, onClose }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [style, setStyle] = useState<CSSProperties>(() => placement(anchor));

  // Follow the anchor when the form scrolls or the dialog is resized.
  useLayoutEffect(() => {
    const place = () => setStyle(placement(anchor));
    place();
    window.addEventListener('scroll', place, true);
    window.addEventListener('resize', place);
    return () => {
      window.removeEventListener('scroll', place, true);
      window.removeEventListener('resize', place);
    };
  }, [anchor]);

  // Close on outside mousedown (not click), so the dismissal fires before a focusout on the input.
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (!ref.current?.contains(t) && !anchor.contains(t)) onClose();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      e.preventDefault();
      onClose();
    };
    document.addEventListener('mousedown', onDown);
    window.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDown);
      window.removeEventListener('keydown', onKey);
    };
  }, [onClose, anchor]);

  if (items.length === 0) return null;

  return createPortal(
    <div ref={ref} className="rcm-popup" role="listbox" aria-label={label} data-enter-local="" style={style}>
      {items.map((item, index) => (
        <button
          key={`${index}-${item}`}
          type="button"
          role="option"
          aria-selected={false}
          className="rcm-popup-item"
          onMouseDown={e => {
            // Before the document mousedown handler, which would close the list first.
            e.stopPropagation();
            e.preventDefault();
            onSelect(item);
            onClose();
          }}
        >
          {item}
        </button>
      ))}
    </div>,
    document.body,
  );
}
