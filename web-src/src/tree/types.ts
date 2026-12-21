/** The tree model the plugin posts as `{ cmd: "tree", model, ready? }` (mirrors `src/view/tree.rs`). */

export type StatusKind = "ok" | "missing" | "broken" | "no-shell";

export type Platform = "mac" | "linux" | "windows";

export type Phase = "queued" | "preparing" | "starting" | "running" | "rebuilding" | "failed" | "skipped" | "stopping" | "detached";

/**
 * `group`: a user folder; `type`: the bucket of ungrouped configurations of one type (more than one);
 * `config`; `invalid`: an entry of run.json that failed validation; `dep`: a `dependsOn` entry;
 * `native-group`: the "OpenIDEA Run Configs" group; `native`: one of OpenIDEA's own saved configurations
 * (`.openidea/run.toml`), started through the IDE, its run state unknown.
 */
export type NodeKind = "group" | "type" | "config" | "invalid" | "dep" | "native-group" | "native";

export interface BuildAction {
  id: string;
  label: string;
}

export interface TreeNode {
  key: string;
  kind: NodeKind;
  label: string;
  description?: string;
  tooltip?: string;
  /** Brand name (`icons/<brand>.svg`), `folder` or `warning`. */
  icon: string;
  state?: Phase;
  /** Running, re-attached by pid after a plugin reload ("Reattached", plug glyph). */
  reattached?: boolean;
  /** A live run started with Debug (green debug glyph). */
  debugging?: boolean;
  /** Run / Debug with Monitoring is offered (an idle JVM configuration). */
  monitorable?: boolean;
  /** A live run with monitoring: Open Monitor View is offered. */
  monitored?: boolean;
  /** Run / Debug with Network Monitor is offered (an idle Spring Boot configuration). */
  netMonitorable?: boolean;
  /** A live run with the network monitor: Open Network Monitor is offered. */
  netMonitored?: boolean;
  parent?: string;
  children: boolean;
  /** Present when `children`: the persisted expand state. */
  expanded?: boolean;
  /** Inline buttons, in order. */
  actions: string[];
  buildActions: BuildAction[];
}

export interface TreeModel {
  /** The project root the model belongs to. */
  root: string;
  status: { kind: StatusKind; error?: string };
  platform: Platform;
  anyRunning: boolean;
  /** OpenIDEA's own saved configurations of the project (also while they are hidden). */
  nativeCount?: number;
  /** The tree lists them (the toolbar's eye button). */
  showNative?: boolean;
  nodes: TreeNode[];
}

/** Messages of the page to the plugin. */
export type PageMessage =
  | { cmd: "ready" }
  | { cmd: "action"; action: string; key: string }
  | { cmd: "toolbar"; id: string }
  | { cmd: "toggle"; key: string; expanded: boolean }
  /** A row (`config` or `group`) dragged onto another row, or onto empty space (`target: null`). */
  | { cmd: "drop"; source: string; target: string | null };
