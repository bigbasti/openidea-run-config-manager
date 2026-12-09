// A small toolbar-style button showing one glyph, like the IDE's action buttons inside fields
// (TextFieldWithBrowseButton) and table toolbars. `label` is both the tooltip and the accessible name.
import type { MouseEvent, ReactNode } from 'react';
import { Glyph } from '../../tree/icons';

interface Props {
  icon: string;
  label: string;
  onClick?: (e: MouseEvent<HTMLButtonElement>) => void;
  disabled?: boolean;
  busy?: boolean;
  pressed?: boolean;
  expanded?: boolean;
  /** Overrides the tooltip when it should say more than the accessible name. */
  tooltip?: string;
  className?: string;
  children?: ReactNode;
}

export function IconButton({ icon, label, onClick, disabled, busy, pressed, expanded, tooltip, className, children }: Props) {
  return (
    <button
      type="button"
      className={className ? `rcm-icon-btn ${className}` : 'rcm-icon-btn'}
      title={tooltip ?? label}
      aria-label={label}
      aria-busy={busy || undefined}
      aria-pressed={pressed}
      aria-expanded={expanded}
      disabled={disabled}
      onClick={onClick}
    >
      <Glyph name={busy ? 'loader' : icon} className={busy ? 'rcm-spin' : undefined} />
      {children}
    </button>
  );
}
