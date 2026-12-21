import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, PointerEvent as ReactPointerEvent } from "react";

import { isDark, onMessage, onThemeChange, post } from "../bridge/openidea";
import { menuFor } from "./actions";
import { Glyph } from "./icons";
import { ContextMenu } from "./ContextMenu";
import { Toolbar } from "./Toolbar";
import { TreeRow } from "./TreeRow";
import type { PageMessage, TreeModel, TreeNode } from "./types";

function send(msg: PageMessage) {
  post(msg);
}

interface Visible {
  node: TreeNode;
  depth: number;
  /** A blank row goes before the first top-level folder when loose rows precede it (VS Code spacer). */
  spacer: boolean;
  /** A divider line goes before the OpenIDEA Run Configs group when the plugin's own rows precede it. */
  separator: boolean;
}

/** Pixels the pointer moves before a press on a row becomes a drag. */
const DRAG_THRESHOLD = 4;
/** Distance from the tree's top / bottom edge that scrolls it during a drag. */
const SCROLL_EDGE = 24;

/** Where a drag would drop: onto a row (`before` a configuration, `into` a folder) or at the top level. */
export interface DropAt {
  /** The row under the pointer; `null` for empty space below the rows. */
  key: string | null;
  mode: "before" | "into" | "root";
}

/** The folder path of a `grp:` key. */
const groupPath = (key: string) => key.slice("grp:".length);

/**
 * The drop of `source` on `target` (`null`: empty space), as the plugin performs it (`handleDrop` of
 * the VS Code tree): a configuration goes before a configuration (into its folder), into a folder,
 * or anywhere else to the top level; a folder is nested into a folder, or else goes to the top
 * level. `null` when nothing would happen (a row onto itself, a folder into its own subtree).
 */
export function dropFor(source: TreeNode, target: TreeNode | null, byKey: Map<string, TreeNode>): DropAt | null {
  if (target?.key === source.key) return null;
  if (source.kind === "group") {
    // Nothing of the folder's own subtree can take it.
    for (let n: TreeNode | undefined = target ?? undefined; n; n = n.parent ? byKey.get(n.parent) : undefined) {
      if (n.key === source.key) return null;
    }
    if (target?.kind === "group") {
      const path = groupPath(source.key);
      const parent = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
      return groupPath(target.key) === parent ? null : { key: target.key, mode: "into" };
    }
    // Already at the top level: dropping there changes nothing.
    return groupPath(source.key).includes("/") ? { key: target?.key ?? null, mode: "root" } : null;
  }
  if (target?.kind === "config") return { key: target.key, mode: "before" };
  if (target?.kind === "group") return { key: target.key, mode: "into" };
  return { key: target?.key ?? null, mode: "root" };
}

function StatusBanner({ model }: { model: TreeModel }) {
  const { status } = model;
  if (status.kind === "no-shell") {
    const program = model.platform === "windows" ? "powershell" : "sh";
    return (
      <div className="banner banner-warning">
        <p>
          Running configurations needs permission to run <code>{program}</code>.
        </p>
        <button type="button" className="link-button" onClick={() => send({ cmd: "toolbar", id: "permissions" })}>
          Open Permissions
        </button>
      </div>
    );
  }
  if (status.kind === "broken") {
    return (
      <div className="banner banner-error">
        <p>run.json has an error — showing the last good configurations.</p>
        <div className="banner-detail">{status.error}</div>
        <button type="button" className="link-button" onClick={() => send({ cmd: "toolbar", id: "open-run-json" })}>
          Open run.json
        </button>
      </div>
    );
  }
  return null;
}

/** Shown above the tree while the project has no configurations of the plugin's own. */
function EmptyHint() {
  return (
    <div className="empty" role="note">
      <p className="empty-title">No run configurations yet</p>
      <p>
        Use the{" "}
        <button type="button" className="inline-plus" title="Add Run Configuration" aria-label="Add Run Configuration" onClick={() => send({ cmd: "toolbar", id: "add" })}>
          <Glyph name="plus" />
        </button>{" "}
        button above to create run configurations for your project. They will appear here, and you can start them right from here.
      </p>
      <button type="button" className="link-button" onClick={() => send({ cmd: "toolbar", id: "auto-create" })}>
        Or auto-create them from the project
      </button>
    </div>
  );
}

/** The "Run Configurations" tool window. */
export function TreeView() {
  const [model, setModel] = useState<TreeModel | null>(null);
  const [overrides, setOverrides] = useState<Record<string, boolean>>({});
  const [selected, setSelected] = useState<string | null>(null);
  const [hovered, setHovered] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; key: string } | null>(null);
  const [dark, setDark] = useState(isDark());
  const root = useRef<string | null>(null);
  const treeRef = useRef<HTMLDivElement>(null);
  /** A press on a draggable row; `active` once the pointer moved past the threshold. */
  const press = useRef<{ node: TreeNode; x: number; y: number; active: boolean } | null>(null);
  /** The click that ends a drag is not a click on the row. */
  const swallowClick = useRef(false);
  const [drag, setDrag] = useState<{ node: TreeNode; x: number; y: number; at: DropAt | null } | null>(null);

  useEffect(() => {
    onMessage((msg) => {
      if (msg.cmd !== "tree") return;
      const m = msg.model as TreeModel;
      // Plugin events reach every window: keep the tree of this window's project only. The answer to
      // `ready` names it.
      if (msg.ready === true) root.current = m.root;
      if (root.current === null || m.root !== root.current) return;
      setModel(m);
      setOverrides({});
    });
    onThemeChange(setDark);
    send({ cmd: "ready" });
  }, []);

  const byKey = useMemo(() => new Map((model?.nodes ?? []).map((n) => [n.key, n])), [model]);
  const isExpanded = useCallback((n: TreeNode) => overrides[n.key] ?? n.expanded ?? false, [overrides]);

  const visible = useMemo(() => {
    const kids = new Map<string | undefined, TreeNode[]>();
    for (const n of model?.nodes ?? []) {
      const list = kids.get(n.parent) ?? [];
      list.push(n);
      kids.set(n.parent, list);
    }
    const out: Visible[] = [];
    let folders = false;
    const walk = (parent: string | undefined, depth: number) => {
      for (const n of kids.get(parent) ?? []) {
        const firstFolder = depth === 0 && n.kind === "group" && !folders;
        if (firstFolder) folders = true;
        const separator = depth === 0 && n.kind === "native-group" && out.length > 0;
        out.push({ node: n, depth, spacer: firstFolder && out.length > 0, separator });
        if (n.children && isExpanded(n)) walk(n.key, depth + 1);
      }
    };
    walk(undefined, 0);
    return out;
  }, [model, isExpanded]);

  const toggle = (n: TreeNode, expanded = !isExpanded(n)) => {
    if (!n.children || expanded === isExpanded(n)) return;
    setOverrides((o) => ({ ...o, [n.key]: expanded }));
    send({ cmd: "toggle", key: n.key, expanded });
  };

  const act = (action: string, key: string) => send({ cmd: "action", action, key });

  /** The drop under the pointer; `undefined` outside the tree (the drag is then cancelled). */
  const dropAt = useCallback(
    (source: TreeNode, x: number, y: number): DropAt | null | undefined => {
      const el = document.elementFromPoint(x, y);
      if (!el || !treeRef.current?.contains(el)) return undefined;
      const key = el.closest<HTMLElement>("[data-key]")?.dataset.key;
      return dropFor(source, key ? (byKey.get(key) ?? null) : null, byKey);
    },
    [byKey],
  );

  const onRowPointerDown = (e: ReactPointerEvent, n: TreeNode) => {
    swallowClick.current = false;
    if (e.button !== 0 || (n.kind !== "config" && n.kind !== "group")) return;
    if ((e.target as HTMLElement).closest("button, .twistie")) return;
    press.current = { node: n, x: e.clientX, y: e.clientY, active: false };
  };

  useEffect(() => {
    const cancel = () => {
      press.current = null;
      setDrag(null);
    };
    const move = (e: PointerEvent) => {
      const p = press.current;
      if (!p) return;
      if (!p.active) {
        if (Math.hypot(e.clientX - p.x, e.clientY - p.y) < DRAG_THRESHOLD) return;
        p.active = true;
        setMenu(null);
      }
      const tree = treeRef.current;
      if (tree) {
        const r = tree.getBoundingClientRect();
        if (e.clientY < r.top + SCROLL_EDGE) tree.scrollTop -= 8;
        else if (e.clientY > r.bottom - SCROLL_EDGE) tree.scrollTop += 8;
      }
      setDrag({ node: p.node, x: e.clientX, y: e.clientY, at: dropAt(p.node, e.clientX, e.clientY) ?? null });
    };
    const up = (e: PointerEvent) => {
      const p = press.current;
      press.current = null;
      if (!p?.active) return;
      swallowClick.current = true;
      setDrag(null);
      const at = dropAt(p.node, e.clientX, e.clientY);
      if (at) send({ cmd: "drop", source: p.node.key, target: at.key });
    };
    const key = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape" && press.current?.active) {
        e.stopPropagation();
        cancel();
      }
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", key, true);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", key, true);
    };
  }, [dropAt]);

  const onKeyDown = (e: KeyboardEvent) => {
    if (!model || menu) return;
    const i = visible.findIndex((v) => v.node.key === selected);
    const cur = i >= 0 ? visible[i].node : undefined;
    const select = (j: number) => {
      const v = visible[Math.max(0, Math.min(visible.length - 1, j))];
      if (v) setSelected(v.node.key);
    };
    switch (e.key) {
      case "ArrowDown":
        select(i + 1);
        break;
      case "ArrowUp":
        select(i < 0 ? 0 : i - 1);
        break;
      case "ArrowLeft":
        if (cur?.children && isExpanded(cur)) toggle(cur, false);
        else if (cur?.parent) setSelected(cur.parent);
        break;
      case "ArrowRight":
        if (cur?.children && !isExpanded(cur)) toggle(cur, true);
        else if (cur?.children) select(i + 1);
        break;
      case "Enter":
        // Runs what can run; opens or closes a folder.
        if (cur?.actions.includes("run")) act("run", cur.key);
        else if (cur) toggle(cur);
        break;
      case "F2":
        if (cur?.kind === "config" || cur?.kind === "invalid" || cur?.kind === "native") act("edit", cur.key);
        else if (cur?.kind === "group") act("rename-group", cur.key);
        break;
      case "Delete":
      case "Backspace":
        if (cur?.kind === "config" || cur?.kind === "invalid") act("delete", cur.key);
        else if (cur?.kind === "group") act("delete-group", cur.key);
        break;
      default:
        return;
    }
    e.preventDefault();
  };

  const menuNode = menu ? byKey.get(menu.key) : undefined;
  const closeMenu = useCallback(() => {
    setMenu(null);
    treeRef.current?.focus();
  }, []);

  // OpenIDEA's own configurations alone still get the hint: the plugin has none yet.
  const ownNodes = model?.nodes.filter((n) => n.kind !== "native-group" && n.kind !== "native").length ?? 0;
  const showEmpty = model !== null && model.status.kind !== "broken" && (model.status.kind === "missing" || ownNodes === 0);

  const rootDrop = drag?.at?.mode === "root";
  return (
    <div className={drag ? "view dragging" : "view"}>
      <Toolbar
        anyRunning={model?.anyRunning ?? false}
        native={model?.nativeCount ? { count: model.nativeCount, shown: model.showNative ?? true } : undefined}
        onClick={(id) => send({ cmd: "toolbar", id })}
      />
      {model && <StatusBanner model={model} />}
      {showEmpty && <EmptyHint />}
      <div
        className={rootDrop ? "tree drop-root" : "tree"}
        role="tree"
        tabIndex={0}
        ref={treeRef}
        onKeyDown={onKeyDown}
        aria-label="Run Configurations"
      >
        {visible.map(({ node, depth, spacer, separator }) => (
          <Fragment key={node.key}>
            {spacer && <div className="spacer" aria-hidden="true" />}
            {separator && <div className="native-separator" role="separator" />}
            <TreeRow
              node={node}
              depth={depth}
              expanded={isExpanded(node)}
              selected={selected === node.key}
              hovered={hovered === node.key}
              dark={dark}
              onHover={setHovered}
              onPointerDown={(e) => onRowPointerDown(e, node)}
              dragged={drag?.node.key === node.key}
              drop={drag?.at?.key === node.key && drag.at.mode !== "root" ? drag.at.mode : undefined}
              onClick={() => {
                if (swallowClick.current) {
                  swallowClick.current = false;
                  return;
                }
                setSelected(node.key);
                treeRef.current?.focus();
                if (node.kind === "group" || node.kind === "type" || node.kind === "native-group") toggle(node);
              }}
              onDoubleClick={() => {
                if (node.actions.includes("run")) act("run", node.key);
              }}
              onToggle={() => toggle(node)}
              onAction={(a) => act(a, node.key)}
              onContextMenu={(e) => {
                e.preventDefault();
                setSelected(node.key);
                if (menuFor(node).some((g) => g.length > 0)) setMenu({ x: e.clientX, y: e.clientY, key: node.key });
              }}
            />
          </Fragment>
        ))}
      </div>
      {drag && (
        <div className="drag-ghost" style={{ left: drag.x + 12, top: drag.y + 8 }} aria-hidden="true">
          {drag.node.label}
        </div>
      )}
      {menu && menuNode && (
        <ContextMenu x={menu.x} y={menu.y} groups={menuFor(menuNode)} onPick={(a) => act(a, menuNode.key)} onClose={closeMenu} />
      )}
    </div>
  );
}
