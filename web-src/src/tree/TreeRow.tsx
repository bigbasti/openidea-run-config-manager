import type { MouseEvent, PointerEvent } from "react";

import { ACTIONS } from "./actions";
import { brandIcon, Glyph } from "./icons";
import type { Phase, TreeNode } from "./types";

/** VS Code tree metrics: 8 px per level, a 16 px twistie, a 16 px icon. */
export const INDENT = 8;

/** The codicon-like glyph and colour of each run state (precedence and colours of the VS Code tree). */
const STATE_GLYPH: Record<Phase, { glyph: string; className: string }> = {
  queued: { glyph: "clock", className: "tone-muted" },
  preparing: { glyph: "sync", className: "tone-info spin" },
  starting: { glyph: "loader", className: "spin" },
  running: { glyph: "play", className: "tone-success" },
  rebuilding: { glyph: "sync", className: "tone-warning spin" },
  failed: { glyph: "error", className: "tone-danger" },
  skipped: { glyph: "circle-slash", className: "tone-muted" },
  stopping: { glyph: "loader", className: "spin" },
  // The plugin was reloaded and lost control of the run (it may still be alive).
  detached: { glyph: "warning", className: "tone-warning" },
};

function RowIcon({ node, dark }: { node: TreeNode; dark: boolean }) {
  if (node.state === "running" && node.debugging) {
    // Started with Debug (the VS Code tree's green debug glyph).
    return <Glyph name="debug" className="state-running tone-success" />;
  }
  if (node.state === "running" && node.reattached) {
    // Re-attached to a process that survived a plugin reload (the VS Code tree's green plug).
    return <Glyph name="plug" className="state-running tone-success" />;
  }
  if (node.state) {
    const s = STATE_GLYPH[node.state];
    return <Glyph name={s.glyph} className={`state-${node.state} ${s.className}`} />;
  }
  if (node.icon === "folder") return <Glyph name="folder" />;
  if (node.icon === "warning") return <Glyph name="warning" className={node.kind === "dep" ? "tone-warning" : undefined} />;
  const icon = brandIcon(node.icon, dark);
  return icon ? <img className="brand" src={icon.src} data-icon={icon.file} alt="" draggable={false} /> : <span className="glyph" />;
}

interface Props {
  node: TreeNode;
  depth: number;
  expanded: boolean;
  selected: boolean;
  hovered: boolean;
  dark: boolean;
  onHover: (key: string | null) => void;
  onClick: () => void;
  onDoubleClick: () => void;
  onToggle: () => void;
  onAction: (action: string) => void;
  onContextMenu: (e: MouseEvent) => void;
  /** Starts a possible drag (configurations and folders). */
  onPointerDown?: (e: PointerEvent) => void;
  /** The row is being dragged. */
  dragged?: boolean;
  /** Where a drop on this row lands: right before it, or into it (a folder). */
  drop?: "before" | "into";
}

export function TreeRow({ node, depth, expanded, selected, hovered, dark, onHover, onClick, onDoubleClick, onToggle, onAction, onContextMenu, onPointerDown, dragged, drop }: Props) {
  const classes = ["row", selected ? "selected" : "", hovered ? "hovered" : "", dragged ? "dragged" : "", drop ? `drop-${drop}` : ""]
    .filter(Boolean)
    .join(" ");
  const showActions = (hovered || selected) && node.actions.length > 0;
  return (
    <div
      className={classes}
      role="treeitem"
      aria-level={depth + 1}
      aria-selected={selected}
      aria-expanded={node.children ? expanded : undefined}
      title={node.tooltip}
      data-key={node.key}
      onPointerDown={onPointerDown}
      onMouseEnter={() => onHover(node.key)}
      onMouseLeave={() => onHover(null)}
      onClick={onClick}
      onDoubleClick={onDoubleClick}
      onContextMenu={onContextMenu}
    >
      <span className="indent" style={{ width: depth * INDENT }}>
        {Array.from({ length: depth }, (_, i) => (
          <span key={i} className="guide" style={{ left: i * INDENT }} />
        ))}
      </span>
      <span
        className={node.children ? (expanded ? "twistie expanded" : "twistie") : "twistie leaf"}
        onClick={(e) => {
          if (!node.children) return;
          e.stopPropagation();
          onToggle();
        }}
      >
        {node.children && <Glyph name="chevron" />}
      </span>
      <span className="row-icon">
        <RowIcon node={node} dark={dark} />
      </span>
      <span className="label-container">
        <span className="label">{node.label}</span>
        {node.description && <span className="description">{node.description}</span>}
      </span>
      {showActions && (
        <span className="inline-actions">
          {node.actions.map((a) => {
            const info = ACTIONS[a] ?? { title: a, glyph: "play" };
            return (
              <button
                key={a}
                type="button"
                className="icon-button"
                title={info.title}
                aria-label={info.title}
                onClick={(e) => {
                  e.stopPropagation();
                  onAction(a);
                }}
                onDoubleClick={(e) => e.stopPropagation()}
              >
                <Glyph name={info.glyph} className={info.tone} />
              </button>
            );
          })}
        </span>
      )}
    </div>
  );
}
