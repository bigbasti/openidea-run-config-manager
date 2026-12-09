// The configuration type under the IDE's title bar: its brand icon and label (e.g. "npm / Node.js").
import { useEffect, useState } from 'react';
import { isDark, onThemeChange } from '../../bridge/openidea';
import { brandIcon, Glyph } from '../../tree/icons';
import { typeInfo } from './typeInfo';

export function TypeBadge({ kind }: { kind: string | undefined }) {
  const [dark, setDark] = useState(isDark);
  useEffect(() => onThemeChange(setDark), []);
  const { label, brand } = typeInfo(kind);
  const icon = brand ? brandIcon(brand, dark) : undefined;
  return (
    <div className="rcm-type" data-kind={kind}>
      {icon ? <img className="rcm-type-icon" src={icon.src} alt="" draggable={false} /> : <Glyph name="terminal" />}
      <span className="rcm-type-label">{label}</span>
    </div>
  );
}
