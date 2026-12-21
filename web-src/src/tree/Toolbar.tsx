import { toolbarButtons } from "./actions";
import type { NativeToggle } from "./actions";
import { Glyph } from "./icons";

/** The view's own title bar (`header = "none"`): title left, title buttons right. */
export function Toolbar({ anyRunning, native, onClick }: { anyRunning: boolean; native?: NativeToggle; onClick: (id: string) => void }) {
  return (
    <div className="titlebar">
      <span className="title">RUN CONFIGURATIONS</span>
      <div className="title-actions" role="toolbar" aria-label="Run Configurations actions">
        {toolbarButtons(anyRunning, native).map((b) => (
          <button
            key={b.id}
            type="button"
            className="icon-button"
            title={b.title}
            aria-label={b.title}
            aria-pressed={b.pressed}
            onClick={() => onClick(b.id)}
          >
            <Glyph name={b.glyph} className={b.tone} />
          </button>
        ))}
      </div>
    </div>
  );
}
