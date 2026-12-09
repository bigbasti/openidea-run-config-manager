import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { TreeView } from "./TreeView";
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
    expect(titles()).toEqual(["Add Run Configuration", "Auto-create Configurations", "Refresh", "Open run.json"]);
    deliver({ ...sample, anyRunning: true });
    expect(titles()).toEqual(["Add Run Configuration", "Auto-create Configurations", "Stop All Running", "Refresh", "Open run.json"]);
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
});
