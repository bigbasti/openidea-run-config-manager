import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent } from "react";

import { isDark, onMessage, onThemeChange, post } from "../bridge/openidea";
import { menuFor } from "./actions";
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

function EmptyHint() {
  return (
    <div className="empty">
      <p>No run configurations yet.</p>
      <button type="button" className="link-button" onClick={() => send({ cmd: "toolbar", id: "add" })}>
        Add Run Configuration
      </button>
      <button type="button" className="link-button" onClick={() => send({ cmd: "toolbar", id: "auto-create" })}>
        Auto-create Configurations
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
        out.push({ node: n, depth, spacer: firstFolder && out.length > 0 });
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
        if (cur?.kind === "config" || cur?.kind === "invalid") act("edit", cur.key);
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

  const showEmpty = model !== null && (model.status.kind === "missing" || (model.nodes.length === 0 && model.status.kind !== "broken"));

  return (
    <div className="view">
      <Toolbar anyRunning={model?.anyRunning ?? false} onClick={(id) => send({ cmd: "toolbar", id })} />
      {model && <StatusBanner model={model} />}
      {showEmpty && <EmptyHint />}
      <div className="tree" role="tree" tabIndex={0} ref={treeRef} onKeyDown={onKeyDown} aria-label="Run Configurations">
        {visible.map(({ node, depth, spacer }) => (
          <Fragment key={node.key}>
            {spacer && <div className="spacer" aria-hidden="true" />}
            <TreeRow
              node={node}
              depth={depth}
              expanded={isExpanded(node)}
              selected={selected === node.key}
              hovered={hovered === node.key}
              dark={dark}
              onHover={setHovered}
              onClick={() => {
                setSelected(node.key);
                treeRef.current?.focus();
                if (node.kind === "group" || node.kind === "type") toggle(node);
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
      {menu && menuNode && (
        <ContextMenu x={menu.x} y={menu.y} groups={menuFor(menuNode)} onPick={(a) => act(a, menuNode.key)} onClose={closeMenu} />
      )}
    </div>
  );
}
