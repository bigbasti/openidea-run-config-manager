// A native select drawn as the IDE's combo box: its own frame and chevron, no OS arrow.
import type { ReactNode } from 'react';
import { Glyph } from '../../tree/icons';

export function SelectBox({ children }: { children: ReactNode }) {
  return (
    <span className="rcm-select">
      {children}
      <Glyph name="chevron" className="rcm-select-chevron" />
    </span>
  );
}
