import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { dropFor, TreeView } from "./TreeView";
import type { TreeModel, TreeNode } from "./types";

let handlers: Array<(text: string) => void>;
let themeHandlers: Array<(theme: { dark: boolean; vars: Record<string, string> }) => void>;
let posted: ReturnType<typeof vi.fn>;

function install(dark: boolean) {
  handlers = [];
  themeHandlers = [];
  posted = vi.fn();
  window.openidea = {
    postMessage: posted,
    onMessage: (fn) => handlers.push(fn),
    theme: { dark, vars: {} },
    onThemeChange: (fn) => themeHandlers.push(fn),
  };
}

function sent(): unknown[] {
  return posted.mock.calls.map(([text]) => JSON.parse(text as string));
}

function node(n: Partial<TreeNode> & Pick<TreeNode, "key" | "label">): TreeNode {
  return { kind: "config", icon: "bash", children: false, actions: ["run", "edit", "clone", "delete"], buildActions: [], ...n };
}

function model(nodes: TreeNode[], extra: Partial<TreeModel> = {}): TreeModel {
  return { root: "/p", status: { kind: "ok" }, platform: "mac", anyRunning: false, nodes, ...extra };
}

function deliver(m: TreeModel, ready = true) {
  act(() => handlers.forEach((h) => h(JSON.stringify({ cmd: "tree", model: m, ready }))));
}

const sample = model([
  node({ key: "grp:Backend", kind: "group", label: "Backend", description: "(2)", icon: "folder", children: true, expanded: true, actions: ["add-item", "run-group-sequential"] }),
  node({ key: "cfg:1", label: "API", parent: "grp:Backend", icon: "spring-boot" }),
  node({ key: "cfg:2", label: "Web", parent: "grp:Backend", icon: "react", state: "starting", description: "Starting…", actions: ["restart", "stop", "edit", "clone", "delete"] }),
]);

function row(label: string): HTMLElement {
  return screen.getByText(label).closest("[role=treeitem]") as HTMLElement;
}

describe("TreeView", () => {
  beforeEach(() => install(true));

  it("renders_rows_with_icon_label_description", () => {
    render(<TreeView />);
    expect(sent()).toEqual([{ cmd: "ready" }]);
    deliver(sample);
    expect(screen.getByText("RUN CONFIGURATIONS")).toBeTruthy();
    const web = row("Web");
    expect(within(web).getByText("Starting…").className).toContain("description");
    expect(web.querySelector(".state-starting")).toBeTruthy();
    const api = row("API");
    expect(api.querySelector("img")?.getAttribute("data-icon")).toBe("spring-boot.svg");
    expect(within(row("Backend")).getByText("(2)")).toBeTruthy();
    expect(screen.getAllByRole("treeitem").map((r) => r.getAttribute("aria-level"))).toEqual(["1", "2", "2"]);
  });

  it("collapses_and_persists_expansion", () => {
    render(<TreeView />);
    deliver(sample);
    fireEvent.click(row("Backend"));
    expect(screen.queryByText("API")).toBeNull();
    expect(sent()).toContainEqual({ cmd: "toggle", key: "grp:Backend", expanded: false });
  });

  it("inline_actions_visible_only_on_hover", () => {
    render(<TreeView />);
    deliver(sample);
    const api = row("API");
    expect(within(api).queryByTitle("Run")).toBeNull();
    fireEvent.mouseEnter(api);
    expect(within(api).getByTitle("Run")).toBeTruthy();
    expect(within(api).getAllByRole("button").map((b) => b.getAttribute("title"))).toEqual(["Run", "Edit", "Clone", "Delete"]);
    fireEvent.mouseLeave(api);
    expect(within(api).queryByTitle("Run")).toBeNull();
  });

  it("inline_click_posts_action", () => {
    render(<TreeView />);
    deliver(sample);
    const api = row("API");
    fireEvent.mouseEnter(api);
    fireEvent.click(within(api).getByTitle("Run"));
    expect(sent()).toContainEqual({ cmd: "action", action: "run", key: "cfg:1" });
    const web = row("Web");
    fireEvent.mouseEnter(web);
    expect(within(web).getAllByRole("button").map((b) => b.getAttribute("title"))).toEqual(["Restart", "Stop", "Edit", "Clone", "Delete"]);
  });

  it("context_menu_entries_for_group", () => {
    render(<TreeView />);
    deliver(sample);
    fireEvent.contextMenu(row("Backend"), { clientX: 10, clientY: 10 });
    const menu = screen.getByRole("menu");
    // VS Code sorts menu groups by id: `1_actions` (add) comes before `1_run`.
    expect(within(menu).getAllByRole("menuitem").map((m) => m.textContent)).toEqual([
      "Add Sub-folder or Configuration…",
      "Run All Sequentially",
      "Run All in Parallel",
      "Debug All Sequentially",
      "Debug All in Parallel",
      "Stop All",
      "Rename Group…",
      "Delete Group",
    ]);
    expect(within(menu).getAllByRole("separator")).toHaveLength(2);
    fireEvent.click(within(menu).getByText("Run All in Parallel"));
    expect(sent()).toContainEqual({ cmd: "action", action: "run-group-parallel", key: "grp:Backend" });
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("context_menu_entries_for_config", () => {
    render(<TreeView />);
    deliver(model([node({ key: "cfg:1", label: "API", buildActions: [{ id: "maven.clean", label: "Maven: Clean" }] })]));
    fireEvent.contextMenu(row("API"));
    const items = within(screen.getByRole("menu")).getAllByRole("menuitem").map((m) => m.textContent);
    expect(items).toEqual(["Run", "Run in Terminal", "Maven: Clean", "Edit", "Clone", "Delete", "Add to Group…"]);
    fireEvent.click(screen.getByText("Maven: Clean"));
    expect(sent()).toContainEqual({ cmd: "action", action: "build:maven.clean", key: "cfg:1" });
    fireEvent.contextMenu(row("API"));
    fireEvent.click(screen.getByText("Run in Terminal"));
    expect(sent()).toContainEqual({ cmd: "action", action: "run-in-terminal", key: "cfg:1" });
  });

  it("context_menu_shows_build_section", () => {
    render(<TreeView />);
    const build = [
      { id: "gradle.clean", label: "Gradle: Clean" },
      { id: "gradle.build", label: "Gradle: Build (assemble)" },
      { id: "gradle.test", label: "Gradle: Test" },
    ];
    deliver(model([node({ key: "cfg:1", label: "API", state: "running", actions: ["restart", "stop", "edit", "clone", "delete"], buildActions: build })]));
    fireEvent.contextMenu(row("API"));
    let menu = screen.getByRole("menu");
    // Entries sit between Restart and Edit, in their own separated section.
    expect(Array.from(menu.children).map((c) => (c.getAttribute("role") === "separator" ? "|" : c.textContent))).toEqual([
      "Stop", "Restart", "|", "Gradle: Clean", "Gradle: Build (assemble)", "Gradle: Test", "|", "Edit", "Clone", "Delete", "|", "Add to Group…",
    ]);
    fireEvent.click(within(menu).getByText("Gradle: Test"));
    expect(sent()).toContainEqual({ cmd: "action", action: "build:gradle.test", key: "cfg:1" });
    // No build actions: no empty section, no double separator.
    deliver(model([node({ key: "cfg:2", label: "Plain" })]));
    fireEvent.contextMenu(row("Plain"));
    menu = screen.getByRole("menu");
    expect(within(menu).getAllByRole("separator")).toHaveLength(2);
  });

  it("detached_row_offers_stop_and_forget", () => {
    render(<TreeView />);
    const description = "May be detached \u2014 if Stop doesn't work, use the Run tool window";
    deliver(model([node({ key: "cfg:1", label: "API", state: "detached", description, actions: ["restart", "stop", "forget", "edit", "clone", "delete"] })]));
    const api = row("API");
    expect(within(api).getByText(description)).toBeTruthy();
    expect(api.querySelector(".state-detached.tone-warning")).toBeTruthy();
    fireEvent.mouseEnter(api);
    expect(within(api).getAllByRole("button").map((b) => b.getAttribute("title"))).toEqual(["Restart", "Stop", "Forget", "Edit", "Clone", "Delete"]);
    fireEvent.contextMenu(api);
    const items = within(screen.getByRole("menu")).getAllByRole("menuitem").map((m) => m.textContent);
    expect(items).toEqual(["Stop", "Restart", "Forget", "Edit", "Clone", "Delete", "Add to Group…"]);
    fireEvent.click(screen.getByText("Forget"));
    expect(sent()).toContainEqual({ cmd: "action", action: "forget", key: "cfg:1" });
  });

  it("reattached_row_shows_the_green_plug", () => {
    render(<TreeView />);
    deliver(model([
      node({ key: "cfg:1", label: "API", state: "running", reattached: true, description: "Reattached", actions: ["restart", "stop", "edit", "clone", "delete"] }),
      node({ key: "cfg:2", label: "DB", state: "running", actions: ["restart", "stop", "edit", "clone", "delete"] }),
    ]));
    const api = row("API");
    expect(within(api).getByText("Reattached")).toBeTruthy();
    const glyph = api.querySelector(".state-running.tone-success");
    expect(glyph?.getAttribute("data-glyph")).toBe("plug");
    expect(row("DB").querySelector(".state-running.tone-success")?.getAttribute("data-glyph")).toBe("play");
  });

  it("stop_all_hidden_when_nothing_running", () => {
    render(<TreeView />);
    deliver(sample);
    const titles = () => within(screen.getByRole("toolbar")).getAllByRole("button").map((b) => b.getAttribute("title"));
    expect(titles()).toEqual(["Add Run Configuration", "Auto-create Configurations", "Refresh", "Open run.json", "Find Blocking Ports"]);
    deliver({ ...sample, anyRunning: true });
    expect(titles()).toEqual(["Add Run Configuration", "Auto-create Configurations", "Stop All Running", "Refresh", "Open run.json", "Find Blocking Ports"]);
    fireEvent.click(within(screen.getByRole("toolbar")).getByTitle("Stop All Running"));
    expect(sent()).toContainEqual({ cmd: "toolbar", id: "stop-all" });
  });

  it("enter_runs_selected", () => {
    render(<TreeView />);
    deliver(sample);
    const tree = screen.getByRole("tree");
    fireEvent.click(row("API"));
    fireEvent.keyDown(tree, { key: "Enter" });
    expect(sent()).toContainEqual({ cmd: "action", action: "run", key: "cfg:1" });
    fireEvent.keyDown(tree, { key: "ArrowUp" });
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(screen.queryByText("API")).toBeNull();
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: "F2" });
    expect(sent()).toContainEqual({ cmd: "action", action: "edit", key: "cfg:1" });
    fireEvent.keyDown(tree, { key: "Delete" });
    expect(sent()).toContainEqual({ cmd: "action", action: "delete", key: "cfg:1" });
    fireEvent.doubleClick(row("API"));
    expect(sent().filter((m) => JSON.stringify(m) === JSON.stringify({ cmd: "action", action: "run", key: "cfg:1" }))).toHaveLength(2);
  });

  it("dark_theme_uses_dark_icon", () => {
    render(<TreeView />);
    deliver(sample);
    const img = () => row("API").querySelector("img");
    expect(img()?.getAttribute("data-icon")).toBe("spring-boot.svg");
    const darkSrc = img()?.getAttribute("src");
    act(() => themeHandlers.forEach((h) => h({ dark: false, vars: {} })));
    expect(img()?.getAttribute("data-icon")).toBe("spring-boot-light.svg");
    expect(img()?.getAttribute("src")).not.toBe(darkSrc);
  });

  it("shows_status_banners", () => {
    render(<TreeView />);
    deliver(model([node({ key: "cfg:1", label: "API" })], { status: { kind: "no-shell" }, platform: "windows" }));
    expect(screen.getByText(/needs permission to run/).textContent).toContain("powershell");
    expect(screen.getByText("API")).toBeTruthy();
    fireEvent.click(screen.getByText("Open Permissions"));
    expect(sent()).toContainEqual({ cmd: "toolbar", id: "permissions" });
    deliver(model([], { status: { kind: "broken", error: "Invalid JSON: EOF" } }));
    expect(screen.getByText(/Invalid JSON: EOF/)).toBeTruthy();
  });

  it("ignores_trees_of_other_projects", () => {
    render(<TreeView />);
    deliver(model([node({ key: "cfg:x", label: "Other" })], { root: "/other" }), false);
    expect(screen.queryByText("Other")).toBeNull();
    deliver(sample);
    deliver(model([node({ key: "cfg:x", label: "Other" })], { root: "/other" }), false);
    expect(screen.queryByText("Other")).toBeNull();
    expect(screen.getByText("API")).toBeTruthy();
  });

  it("debug_in_the_config_menu_and_a_debug_run_glyph", () => {
    render(<TreeView />);
    deliver(
      model([
        node({ key: "cfg:1", label: "API", icon: "spring-boot", actions: ["run", "debug", "edit", "clone", "delete"] }),
        node({ key: "cfg:2", label: "Web", state: "running", debugging: true, description: "Debug", actions: ["restart", "stop", "edit", "clone", "delete"] }),
      ]),
    );
    fireEvent.mouseEnter(row("API"));
    expect(within(row("API")).getAllByRole("button").map((b) => b.getAttribute("title"))).toEqual(["Run", "Debug", "Edit", "Clone", "Delete"]);
    fireEvent.contextMenu(row("API"), { clientX: 10, clientY: 10 });
    const menu = screen.getByRole("menu");
    expect(within(menu).getAllByRole("menuitem").map((m) => m.textContent).slice(0, 3)).toEqual(["Run", "Debug", "Run in Terminal"]);
    fireEvent.click(within(menu).getByText("Debug"));
    expect(sent()).toContainEqual({ cmd: "action", action: "debug", key: "cfg:1" });
    expect(row("Web").querySelector("[data-glyph=debug]")?.className).toContain("tone-success");
  });
});

describe("dropFor", () => {
  const nodes = [
    node({ key: "grp:A", kind: "group", label: "A", icon: "folder", children: true, actions: [] }),
    node({ key: "grp:A/B", kind: "group", label: "B", icon: "folder", parent: "grp:A", children: true, actions: [] }),
    node({ key: "cfg:1", label: "One", parent: "grp:A/B" }),
    node({ key: "grp:C", kind: "group", label: "C", icon: "folder", children: true, actions: [] }),
    node({ key: "cfg:2", label: "Two" }),
    node({ key: "type:npm", kind: "type", label: "npm", icon: "npm", children: true, actions: [] }),
  ];
  const by = new Map(nodes.map((n) => [n.key, n]));
  const n = (k: string) => by.get(k)!;

  it("config_lands_before_a_config_into_a_folder_or_at_the_top_level", () => {
    expect(dropFor(n("cfg:2"), n("cfg:1"), by)).toEqual({ key: "cfg:1", mode: "before" });
    expect(dropFor(n("cfg:2"), n("grp:C"), by)).toEqual({ key: "grp:C", mode: "into" });
    expect(dropFor(n("cfg:1"), n("type:npm"), by)).toEqual({ key: "type:npm", mode: "root" });
    expect(dropFor(n("cfg:1"), null, by)).toEqual({ key: null, mode: "root" });
    expect(dropFor(n("cfg:1"), n("cfg:1"), by)).toBeNull();
  });

  it("folder_nests_but_never_into_its_own_subtree", () => {
    expect(dropFor(n("grp:C"), n("grp:A/B"), by)).toEqual({ key: "grp:A/B", mode: "into" });
    expect(dropFor(n("grp:A"), n("grp:A/B"), by)).toBeNull();
    expect(dropFor(n("grp:A"), n("cfg:1"), by)).toBeNull();
    expect(dropFor(n("grp:A/B"), n("grp:A"), by)).toBeNull();
    expect(dropFor(n("grp:A/B"), null, by)).toEqual({ key: null, mode: "root" });
    expect(dropFor(n("grp:C"), null, by)).toBeNull();
  });
});

describe("TreeView drag and drop", () => {
  let under: Element | null;

  beforeEach(() => {
    install(true);
    // jsdom has neither PointerEvent nor layout.
    class FakePointerEvent extends MouseEvent {}
    (window as unknown as { PointerEvent: typeof MouseEvent }).PointerEvent ??= FakePointerEvent;
    under = null;
    document.elementFromPoint = vi.fn(() => under);
  });

  const pointer = (type: string, x: number, y: number) => act(() => void window.dispatchEvent(new MouseEvent(type, { clientX: x, clientY: y })));

  function dragRow(label: string, onto: Element | null, end = true) {
    fireEvent.pointerDown(row(label), { button: 0, clientX: 5, clientY: 5 });
    under = onto;
    pointer("pointermove", 5, 40);
    if (end) pointer("pointerup", 5, 40);
  }

  it("dropping_a_config_on_a_config_posts_the_drop_and_swallows_the_click", () => {
    render(<TreeView />);
    deliver(sample);
    dragRow("Web", row("API"), false);
    expect(row("API").className).toContain("drop-before");
    expect(document.querySelector('[data-key="cfg:2"]')?.className).toContain("dragged");
    expect(screen.getByText("Web", { selector: ".drag-ghost" })).toBeTruthy();
    pointer("pointerup", 5, 40);
    fireEvent.click(row("Web"));
    expect(sent()).toContainEqual({ cmd: "drop", source: "cfg:2", target: "cfg:1" });
    expect(row("Web").getAttribute("aria-selected")).toBe("false");
    expect(document.querySelector(".drag-ghost")).toBeNull();
  });

  it("dropping_on_empty_space_moves_to_the_top_level_and_outside_cancels", () => {
    render(<TreeView />);
    deliver(sample);
    dragRow("API", screen.getByRole("tree"), false);
    expect(screen.getByRole("tree").className).toContain("drop-root");
    pointer("pointerup", 5, 40);
    expect(sent()).toContainEqual({ cmd: "drop", source: "cfg:1", target: null });
    dragRow("API", document.body);
    expect(sent().filter((m) => (m as { cmd: string }).cmd === "drop")).toHaveLength(1);
  });

  it("a_small_move_is_a_click_and_escape_cancels_a_drag", () => {
    render(<TreeView />);
    deliver(sample);
    fireEvent.pointerDown(row("Backend"), { button: 0, clientX: 5, clientY: 5 });
    pointer("pointermove", 6, 6);
    pointer("pointerup", 6, 6);
    fireEvent.click(row("Backend"));
    expect(sent()).toContainEqual({ cmd: "toggle", key: "grp:Backend", expanded: false });
    deliver(sample);
    dragRow("API", row("Web"), false);
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    pointer("pointerup", 5, 40);
    expect(sent().some((m) => (m as { cmd: string }).cmd === "drop")).toBe(false);
    expect(row("Web").className).not.toContain("drop-before");
  });
});

describe("monitoring menu entries", () => {
  it("offers_run_and_debug_with_monitoring_and_open_monitor_view", async () => {
    const { menuFor } = await import("./actions");
    const idle = node({ key: "cfg:1", label: "API", actions: ["run", "debug", "edit", "clone", "delete"], monitorable: true });
    const labels = (n: TreeNode) => menuFor(n).flat().map((e) => e.label);
    expect(labels(idle)).toEqual(expect.arrayContaining(["Run with Monitoring", "Debug with Monitoring"]));
    expect(labels({ ...idle, monitorable: false })).not.toContain("Run with Monitoring");
    const live = node({ key: "cfg:1", label: "API", actions: ["restart", "stop", "edit", "clone", "delete"], monitored: true });
    expect(labels(live)).toContain("Open Monitor View");
    expect(labels({ ...live, monitored: false })).not.toContain("Open Monitor View");
    const spring = { ...idle, monitorable: true, netMonitorable: true };
    expect(labels(spring)).toEqual(expect.arrayContaining(["Run with Network Monitor", "Debug with Network Monitor"]));
    expect(labels(idle)).not.toContain("Run with Network Monitor");
    expect(labels({ ...live, netMonitored: true })).toContain("Open Network Monitor");
  });
});

describe("OpenIDEA run configurations and the first-run hint", () => {
  beforeEach(() => install(true));

  const natives = [
    node({ key: "oi-group", kind: "native-group", label: "OpenIDEA Run Configs", description: "(2)", icon: "folder", children: true, expanded: true, actions: ["edit-native"] }),
    node({ key: "oi:user:server", kind: "native", label: "Server", parent: "oi-group", icon: "npm", actions: ["run", "debug", "stop"] }),
    node({ key: "oi:user:lint", kind: "native", label: "Lint", parent: "oi-group", icon: "bash", actions: ["run", "stop"] }),
  ];

  it("shows_the_hint_centred_on_top_while_the_plugin_has_no_configurations", () => {
    render(<TreeView />);
    deliver(model([], { status: { kind: "missing" } }));
    const hint = screen.getByRole("note");
    expect(hint.textContent).toContain("No run configurations yet");
    expect(hint.textContent).toContain("button above to create run configurations for your project");
    expect(hint.textContent).toContain("can start them right from here");
    fireEvent.click(within(hint).getByTitle("Add Run Configuration"));
    expect(sent()).toContainEqual({ cmd: "toolbar", id: "add" });
  });

  it("keeps_the_hint_next_to_openidea_configurations_only", () => {
    render(<TreeView />);
    deliver(model(natives, { status: { kind: "missing" } }));
    expect(screen.getByRole("note")).toBeTruthy();
    expect(row("Server")).toBeTruthy();
  });

  it("hides_the_hint_once_the_plugin_has_a_configuration", () => {
    render(<TreeView />);
    deliver(model([node({ key: "cfg:1", label: "API" }), ...natives]));
    expect(screen.queryByRole("note")).toBeNull();
  });

  it("runs_debugs_and_stops_openidea_configurations_inline", () => {
    render(<TreeView />);
    deliver(model(natives));
    const server = row("Server");
    fireEvent.mouseEnter(server);
    fireEvent.click(within(server).getByTitle("Run"));
    fireEvent.click(within(server).getByTitle("Debug"));
    fireEvent.click(within(server).getByTitle("Stop"));
    expect(sent()).toEqual(
      expect.arrayContaining([
        { cmd: "action", action: "run", key: "oi:user:server" },
        { cmd: "action", action: "debug", key: "oi:user:server" },
        { cmd: "action", action: "stop", key: "oi:user:server" },
      ]),
    );
    const lint = row("Lint");
    fireEvent.mouseEnter(lint);
    expect(within(lint).queryByTitle("Debug")).toBeNull();
  });

  it("offers_restart_and_edit_in_the_context_menu_and_collapses_the_group", () => {
    render(<TreeView />);
    deliver(model(natives));
    fireEvent.contextMenu(row("Server"));
    fireEvent.click(screen.getByText("Restart"));
    expect(sent()).toContainEqual({ cmd: "action", action: "restart", key: "oi:user:server" });
    fireEvent.contextMenu(row("Server"));
    fireEvent.click(screen.getByText("Edit in OpenIDEA…"));
    expect(sent()).toContainEqual({ cmd: "action", action: "edit", key: "oi:user:server" });
    fireEvent.click(row("OpenIDEA Run Configs"));
    expect(screen.queryByText("Server")).toBeNull();
    expect(sent()).toContainEqual({ cmd: "toggle", key: "oi-group", expanded: false });
  });

  it("draws_a_separator_line_between_the_plugins_rows_and_openidea_configurations", () => {
    render(<TreeView />);
    deliver(model([node({ key: "cfg:1", label: "API" }), ...natives], { nativeCount: 2, showNative: true }));
    const sep = screen.getByRole("separator");
    expect(sep.className).toBe("native-separator");
    expect(sep.nextElementSibling?.getAttribute("data-key")).toBe("oi-group");
  });

  it("no_separator_when_openidea_configurations_come_first", () => {
    render(<TreeView />);
    deliver(model(natives, { nativeCount: 2, showNative: true }));
    expect(screen.queryByRole("separator")).toBeNull();
  });

  it("toggles_openidea_configurations_from_the_toolbar", () => {
    render(<TreeView />);
    deliver(model([node({ key: "cfg:1", label: "API" }), ...natives], { nativeCount: 2, showNative: true }));
    const hide = screen.getByTitle("Hide OpenIDEA Run Configs");
    expect(hide.getAttribute("aria-pressed")).toBe("true");
    expect(hide.querySelector("[data-glyph]")?.getAttribute("data-glyph")).toBe("eye");
    fireEvent.click(hide);
    expect(sent()).toContainEqual({ cmd: "toolbar", id: "toggle-native" });
    deliver(model([node({ key: "cfg:1", label: "API" })], { nativeCount: 2, showNative: false }));
    const show = screen.getByTitle("Show OpenIDEA Run Configs (2)");
    expect(show.getAttribute("aria-pressed")).toBe("false");
    expect(show.querySelector("[data-glyph]")?.getAttribute("data-glyph")).toBe("eye-closed");
  });

  it("no_toggle_without_openidea_configurations", () => {
    render(<TreeView />);
    deliver(model([node({ key: "cfg:1", label: "API" })], { nativeCount: 0, showNative: true }));
    expect(screen.queryByTitle(/OpenIDEA Run Configs/)).toBeNull();
  });
});
