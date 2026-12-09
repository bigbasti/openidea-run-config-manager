import { Fragment, useEffect, useLayoutEffect, useRef, useState } from "react";

import type { MenuEntry } from "./actions";

interface Props {
  x: number;
  y: number;
  groups: MenuEntry[][];
  onPick: (action: string) => void;
  onClose: () => void;
}

/** A VS Code-style context menu: groups separated by lines, closed by Escape or a click elsewhere. */
export function ContextMenu({ x, y, groups, onPick, onClose }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: x, top: y });
  const shown = groups.filter((g) => g.length > 0);

  // Keep the menu inside the frame.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    setPos({
      left: Math.max(0, Math.min(x, window.innerWidth - width - 4)),
      top: Math.max(0, Math.min(y, window.innerHeight - height - 4)),
    });
  }, [x, y]);

  useEffect(() => {
    ref.current?.focus();
    const away = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose();
    };
    const blur = () => onClose();
    window.addEventListener("mousedown", away, true);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("mousedown", away, true);
      window.removeEventListener("blur", blur);
    };
  }, [onClose]);

  return (
    <div
      ref={ref}
      className="context-menu"
      role="menu"
      tabIndex={-1}
      style={{ left: pos.left, top: pos.top }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        }
      }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {shown.map((group, i) => (
        <Fragment key={i}>
          {i > 0 && <div className="menu-separator" role="separator" />}
          {group.map((entry) => (
            <div
              key={entry.action}
              className="menu-item"
              role="menuitem"
              onClick={() => {
                onClose();
                onPick(entry.action);
              }}
            >
              {entry.label}
            </div>
          ))}
        </Fragment>
      ))}
    </div>
  );
}
