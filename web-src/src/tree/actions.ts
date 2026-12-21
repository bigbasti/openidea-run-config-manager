/** Titles and glyphs of the inline buttons, toolbar and context menu (the VS Code command titles). */

import type { TreeNode } from "./types";

export interface ActionInfo {
  title: string;
  glyph: string;
  /** Extra class for a coloured glyph. */
  tone?: string;
}

export const ACTIONS: Record<string, ActionInfo> = {
  run: { title: "Run", glyph: "play" },
  debug: { title: "Debug", glyph: "debug" },
  stop: { title: "Stop", glyph: "stop" },
  restart: { title: "Restart", glyph: "restart", tone: "tone-info" },
  forget: { title: "Forget", glyph: "circle-slash" },
  edit: { title: "Edit", glyph: "edit" },
  clone: { title: "Clone", glyph: "copy" },
  delete: { title: "Delete", glyph: "trash" },
  fix: { title: "Fix Invalid Configuration", glyph: "wrench" },
  open: { title: "Open run.json", glyph: "go-to-file" },
  "add-item": { title: "Add Sub-folder or Configuration…", glyph: "plus" },
  "run-group-sequential": { title: "Run All Sequentially", glyph: "run-all" },
  "edit-native": { title: "Edit OpenIDEA Run Configurations…", glyph: "edit" },
};

export interface ToolbarButton extends ActionInfo {
  id: string;
  /** A toggle button's state. */
  pressed?: boolean;
}

/** The OpenIDEA Run Configs toggle: shown when the project has any; `undefined` when it has none. */
export interface NativeToggle {
  count: number;
  shown: boolean;
}

/** The view title buttons, in the VS Code `navigation@n` order, then the OpenIDEA Run Configs toggle. */
export function toolbarButtons(anyRunning: boolean, native?: NativeToggle): ToolbarButton[] {
  const all: ToolbarButton[] = [
    { id: "add", title: "Add Run Configuration", glyph: "plus" },
    { id: "auto-create", title: "Auto-create Configurations", glyph: "sparkle" },
    { id: "stop-all", title: "Stop All Running", glyph: "stop-all" },
    { id: "refresh", title: "Refresh", glyph: "refresh" },
    { id: "open-run-json", title: "Open run.json", glyph: "json" },
    { id: "find-blocking-ports", title: "Find Blocking Ports", glyph: "plug" },
  ];
  if (native && native.count > 0) {
    all.push({
      id: "toggle-native",
      title: native.shown ? "Hide OpenIDEA Run Configs" : `Show OpenIDEA Run Configs (${native.count})`,
      glyph: native.shown ? "eye" : "eye-closed",
      pressed: native.shown,
    });
  }
  return all.filter((b) => b.id !== "stop-all" || anyRunning);
}

export interface MenuEntry {
  label: string;
  action: string;
}

/**
 * Right-click menu of a row: the `view/item/context` groups of the VS Code extension (sorted by group
 * id as VS Code shows them). Debug is offered where the plugin put a `debug`
 * action on the row (types with a debugger); Run / Debug with Monitoring and Open Monitor View where the
 * plugin marks the row `monitorable` / `monitored`; Run / Debug with Network Monitor and Open Network
 * Monitor where it marks it `netMonitorable` / `netMonitored` (Spring Boot). The `2_build` group is the node's
 * `buildActions` (Maven / Gradle / npm / pip / go quick actions, computed by the plugin).
 */
export function menuFor(node: TreeNode): MenuEntry[][] {
  switch (node.kind) {
    case "config": {
      const live = node.actions.includes("stop");
      const grouped = node.parent?.startsWith("grp:") ?? false;
      // A detached run: Forget drops the row's run state (the Run tool window stops the process).
      const forget = node.actions.includes("forget") ? [{ label: "Forget", action: "forget" }] : [];
      return [
        live
          ? [
              { label: "Stop", action: "stop" },
              { label: "Restart", action: "restart" },
              ...(node.monitored ? [{ label: "Open Monitor View", action: "open-monitor" }] : []),
              ...(node.netMonitored ? [{ label: "Open Network Monitor", action: "open-net-monitor" }] : []),
              ...forget,
            ]
          : [
              { label: "Run", action: "run" },
              ...(node.actions.includes("debug") ? [{ label: "Debug", action: "debug" }] : []),
              ...(node.monitorable ? [{ label: "Run with Monitoring", action: "run-monitored" }] : []),
              ...(node.monitorable && node.actions.includes("debug") ? [{ label: "Debug with Monitoring", action: "debug-monitored" }] : []),
              ...(node.netMonitorable ? [{ label: "Run with Network Monitor", action: "run-net-monitored" }] : []),
              ...(node.netMonitorable && node.actions.includes("debug") ? [{ label: "Debug with Network Monitor", action: "debug-net-monitored" }] : []),
              { label: "Run in Terminal", action: "run-in-terminal" },
              ...forget,
            ],
        node.buildActions.map((b) => ({ label: b.label, action: `build:${b.id}` })),
        [
          { label: "Edit", action: "edit" },
          { label: "Clone", action: "clone" },
          { label: "Delete", action: "delete" },
        ],
        grouped ? [{ label: "Remove from Group", action: "remove-from-group" }] : [{ label: "Add to Group…", action: "add-to-group" }],
      ];
    }
    case "group":
      return [
        [{ label: "Add Sub-folder or Configuration…", action: "add-item" }],
        [
          { label: "Run All Sequentially", action: "run-group-sequential" },
          { label: "Run All in Parallel", action: "run-group-parallel" },
          { label: "Debug All Sequentially", action: "debug-group-sequential" },
          { label: "Debug All in Parallel", action: "debug-group-parallel" },
          { label: "Stop All", action: "stop-group" },
        ],
        [
          { label: "Rename Group…", action: "rename-group" },
          { label: "Delete Group", action: "delete-group" },
        ],
      ];
    case "native":
      return [
        [
          { label: "Run", action: "run" },
          ...(node.actions.includes("debug") ? [{ label: "Debug", action: "debug" }] : []),
          { label: "Restart", action: "restart" },
          { label: "Stop", action: "stop" },
        ],
        [{ label: "Edit in OpenIDEA…", action: "edit" }],
      ];
    case "native-group":
      return [[{ label: "Edit OpenIDEA Run Configurations…", action: "edit-native" }]];
    case "invalid":
      return [
        [
          { label: "Fix Invalid Configuration", action: "fix" },
          { label: "Open run.json", action: "open" },
        ],
        [{ label: "Delete", action: "delete" }],
      ];
    default:
      return [];
  }
}
