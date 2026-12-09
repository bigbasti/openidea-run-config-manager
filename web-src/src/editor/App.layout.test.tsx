// The IDE-native layout of the editor dialog (Task 25): one footer with Save and no Cancel, Enter
// saves, Escape is left to the IDE, collapsible groups, labelled icon buttons, the help column, and
// structure snapshots of three forms built from the golden detection contexts.
import { act, fireEvent, prettyDOM, render, screen, within } from "@testing-library/react";
import fs from "node:fs";
import path from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { resetVsCodeApiForTest } from "../bridge/openidea";

let handlers: Array<(text: string) => void>;
let posted: ReturnType<typeof vi.fn>;
let close: ReturnType<typeof vi.fn>;

const sent = (): Array<Record<string, unknown>> => posted.mock.calls.map(([text]) => JSON.parse(text as string));
const saves = () => sent().filter((m) => m.cmd === "save");

function deliver(msg: unknown) {
  act(() => handlers.forEach((h) => h(JSON.stringify(msg))));
}

const GOLDEN = path.resolve(import.meta.dirname, "../../../tests/golden");
const golden = (kind: string) => JSON.parse(fs.readFileSync(path.join(GOLDEN, `${kind}.context.json`), "utf8"));

const base = { id: "1", projectPath: "", workspaceFolder: "p", env: {}, programArgs: "", vmArgs: "" };
const custom = (extra: Record<string, unknown> = {}) => ({
  ...base,
  name: "P Custom Command",
  type: "custom-command",
  typeOptions: { command: "make", cwd: "", shell: "default", interactive: false, colorOutput: true },
  ...extra,
});

async function open(kind: string, config: Record<string, unknown>, context: Record<string, unknown> = { dependencyOptions: [] }) {
  const { App } = await import("./App");
  const view = render(<App />);
  deliver({ cmd: "init", mode: "create", kind, context, pending: [], config, workspaceFolderPath: "/p" });
  return view;
}

/** The DOM for review: glyphs keep only their name (`data-glyph`), brand images lose their data URL. */
function outline(container: HTMLElement): string {
  const copy = container.cloneNode(true) as HTMLElement;
  copy.querySelectorAll(".glyph").forEach((g) => (g.innerHTML = ""));
  copy.querySelectorAll("img").forEach((i) => i.setAttribute("src", "(brand icon)"));
  // React's generated ids depend on what rendered before; number them in document order.
  const ids = new Map<string, string>();
  const stable = (id: string) => ids.get(id) ?? (ids.set(id, `id-${ids.size + 1}`), ids.get(id)!);
  copy.querySelectorAll("[aria-controls]").forEach((e) => e.setAttribute("aria-controls", stable(e.getAttribute("aria-controls")!)));
  copy.querySelectorAll("[id^=':']").forEach((e) => (e.id = stable(e.id)));
  return prettyDOM(copy, Infinity, { highlight: false }) as string;
}

function group(title: string): HTMLElement {
  return screen.getByRole("button", { name: title });
}

describe("editor dialog layout", () => {
  beforeEach(() => {
    handlers = [];
    posted = vi.fn();
    close = vi.fn();
    window.openidea = {
      postMessage: posted,
      onMessage: (fn) => handlers.push(fn),
      theme: { dark: false, vars: {} },
      onThemeChange: () => {},
      dialog: { close },
    };
    resetVsCodeApiForTest();
    vi.resetModules();
  });

  it("has_one_footer_with_save_and_no_cancel", async () => {
    const { container } = await open("custom-command", custom());
    const footers = container.querySelectorAll("footer");
    expect(footers).toHaveLength(1);
    const buttons = within(footers[0] as HTMLElement).getAllByRole("button");
    expect(buttons.map((b) => b.textContent)).toEqual(["Save"]);
    expect(screen.getAllByRole("button", { name: "Save" })).toHaveLength(1);
    expect(screen.queryByRole("button", { name: /cancel/i })).toBeNull();
    // The IDE's title bar is the only title: no page heading repeats it.
    expect(container.querySelector("h1, h2")).toBeNull();
    expect(container.querySelector("[title='Run Configuration']")).toBeNull();
  });

  it("shows_save_errors_in_the_footer_status", async () => {
    const { container } = await open("custom-command", custom());
    deliver({ cmd: "fieldErrors", errors: [{ fieldKey: "typeOptions.command", message: "Command is required." }] });
    const status = container.querySelector("footer [role=status]");
    expect(status?.textContent?.trim()).toBe("Can't save: 1 field needs attention.");
    expect(screen.getByRole("alert").textContent?.trim()).toBe("Command is required.");
  });

  it("enter_in_a_field_saves", async () => {
    await open("custom-command", custom());
    fireEvent.keyDown(screen.getByDisplayValue("P Custom Command"), { key: "Enter" });
    expect(saves()).toHaveLength(1);
    expect(saves()[0]).toMatchObject({ config: { name: "P Custom Command" } });
  });

  it("enter_in_a_textarea_or_with_a_modifier_does_not_save", async () => {
    await open("custom-command", custom());
    fireEvent.keyDown(screen.getByDisplayValue("make"), { key: "Enter" });
    fireEvent.keyDown(screen.getByDisplayValue("P Custom Command"), { key: "Enter", shiftKey: true });
    fireEvent.keyDown(screen.getByRole("button", { name: "Advanced" }), { key: "Enter" });
    expect(saves()).toHaveLength(0);
  });

  it("escape_is_left_to_the_ide", async () => {
    await open("custom-command", custom());
    const input = screen.getByDisplayValue("P Custom Command");
    const notPrevented = fireEvent.keyDown(input, { key: "Escape" });
    expect(notPrevented).toBe(true);
    expect(sent().some((m) => m.cmd === "cancel")).toBe(false);
    expect(close).not.toHaveBeenCalled();
  });

  it("groups_start_open_except_an_empty_advanced", async () => {
    await open("custom-command", custom());
    expect(group("Run configuration").getAttribute("aria-expanded")).toBe("true");
    const advanced = group("Advanced");
    expect(advanced.getAttribute("aria-expanded")).toBe("false");
    const body = document.getElementById(advanced.getAttribute("aria-controls")!)!;
    expect(body.hidden).toBe(true);
    fireEvent.click(advanced);
    expect(advanced.getAttribute("aria-expanded")).toBe("true");
    expect(body.hidden).toBe(false);
  });

  it("advanced_starts_open_when_it_holds_values", async () => {
    await open("custom-command", custom({ env: { MODE: "dev" } }));
    expect(group("Advanced").getAttribute("aria-expanded")).toBe("true");
  });

  it("a_field_error_opens_its_group", async () => {
    await open("custom-command", custom());
    expect(group("Advanced").getAttribute("aria-expanded")).toBe("false");
    deliver({ cmd: "fieldErrors", errors: [{ fieldKey: "env", message: "Bad key." }] });
    expect(group("Advanced").getAttribute("aria-expanded")).toBe("true");
  });

  it("a_field_error_reopens_its_group_on_every_save_attempt", async () => {
    await open("custom-command", custom());
    const errors = { cmd: "fieldErrors", errors: [{ fieldKey: "env", message: "Bad key." }] };
    deliver(errors);
    fireEvent.click(group("Advanced"));
    expect(group("Advanced").getAttribute("aria-expanded")).toBe("false");
    deliver(errors);
    expect(group("Advanced").getAttribute("aria-expanded")).toBe("true");
  });

  it("paired_fields_keep_their_required_marks_and_spinners", async () => {
    const { container } = await open("http-request", { ...base, name: "H", type: "http-request", typeOptions: { method: "GET", url: "" } }, golden("http-request"));
    deliver({ cmd: "schemaUpdate", kind: "http-request", context: golden("http-request"), pending: ["typeOptions.method"] });
    const row = container.querySelector(".rcm-field[data-key='typeOptions.url']") as HTMLElement;
    const labels = [...row.querySelectorAll(".rcm-label label")].map((l) => l.getAttribute("for"));
    expect(labels).toEqual(["rcm-f-typeOptions-method", "rcm-f-typeOptions-url"]);
    expect(screen.getByLabelText("Method").tagName).toBe("SELECT");
    expect(row.querySelectorAll(".rcm-req")).toHaveLength(1); // URL is required, Method is not
    expect(row.querySelector(".rcm-pending")).toBeTruthy();
  });

  it("required_fields_tell_assistive_technology", async () => {
    await open("custom-command", custom());
    expect(screen.getByLabelText("Name").getAttribute("aria-required")).toBe("true");
    expect(screen.getByLabelText("Project path").getAttribute("aria-required")).toBeNull();
  });

  it("a_required_select_tells_assistive_technology", async () => {
    await open("npm", { ...base, name: "Web", type: "npm", typeOptions: { scriptName: "start", packageManager: "npm" } }, golden("npm"));
    const script = screen.getByLabelText("Script");
    expect(script.tagName).toBe("SELECT");
    expect(script.getAttribute("aria-required")).toBe("true");
  });

  it("paired_fields_tell_assistive_technology_which_is_required", async () => {
    await open("http-request", { ...base, name: "H", type: "http-request", typeOptions: { method: "GET", url: "" } }, golden("http-request"));
    expect(screen.getByLabelText("URL").getAttribute("aria-required")).toBe("true");
    expect(screen.getByLabelText("Method").getAttribute("aria-required")).toBeNull();
  });

  it("checkboxes_keep_their_spinner", async () => {
    const { container } = await open("custom-command", custom());
    deliver({ cmd: "schemaUpdate", kind: "custom-command", context: { dependencyOptions: [] }, pending: ["closeTerminalOnExit"] });
    const row = container.querySelector(".rcm-field[data-key='closeTerminalOnExit']") as HTMLElement;
    expect(row.querySelector(".rcm-check .rcm-pending")).toBeTruthy();
  });

  it("icon_buttons_have_accessible_labels_and_tooltips", async () => {
    const { container } = await open("custom-command", custom({ env: { MODE: "dev" } }));
    const icons = [...container.querySelectorAll<HTMLButtonElement>(".rcm-icon-btn")];
    expect(icons.length).toBeGreaterThan(5);
    for (const b of icons) {
      expect(b.getAttribute("aria-label")?.trim()).toBeTruthy();
      expect(b.getAttribute("title")?.trim()).toBeTruthy();
      expect(b.textContent?.trim()).toBe("");
    }
    // Browse, Inspect and the table toolbars are icon buttons now.
    expect(screen.getAllByRole("button", { name: "Browse…" }).length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: "Inspect tokens" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add variable" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Remove variable" })).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Browse…" })[0]);
    expect(sent().at(-1)).toMatchObject({ cmd: "pickFolder" });
  });

  it("env_table_adds_and_removes_the_selected_row", async () => {
    await open("custom-command", custom({ env: { MODE: "dev", PORT: "1" } }));
    const remove = screen.getByRole("button", { name: "Remove variable" }) as HTMLButtonElement;
    expect(remove.disabled).toBe(true);
    fireEvent.focus(screen.getByDisplayValue("MODE"));
    expect(remove.disabled).toBe(false);
    fireEvent.click(remove);
    expect(screen.queryByDisplayValue("MODE")).toBeNull();
    fireEvent.click(screen.getByText("Save"));
    expect(saves().at(-1)).toMatchObject({ config: { env: { PORT: "1" } } });
  });

  it("help_shows_for_the_focused_field", async () => {
    await open("custom-command", custom());
    const help = screen.getByRole("complementary", { name: "Help" });
    expect(help.textContent).toContain("Click a field to see help and examples here.");
    fireEvent.focus(screen.getByLabelText(/^Name/));
    const panel = screen.getByRole("complementary", { name: "Help" });
    expect(within(panel).getByRole("heading", { name: "Name" })).toBeTruthy();
    expect(panel.textContent).toContain("Display name shown in the sidebar.");
    expect(within(panel).getByText("Seed DB").tagName).toBe("CODE");
  });

  it("detection_hints_are_inline_not_boxes", async () => {
    const { container } = await open("npm", { ...base, name: "Web", type: "npm", typeOptions: { scriptName: "start", packageManager: "npm" } }, golden("npm"));
    const hint = container.querySelector(".rcm-hint");
    expect(hint?.textContent?.trim()).toBe("Detected: Angular (angular.json)");
    expect(hint?.querySelector("[data-glyph=info]")).toBeTruthy();
  });

  describe.each([
    ["npm", { name: "Web", typeOptions: { scriptName: "start", packageManager: "npm" } }],
    ["spring-boot", { name: "Api", typeOptions: { launchMode: "maven", profiles: "" } }],
    ["http-request", { name: "Health", typeOptions: { method: "GET", url: "http://localhost:8080/health" } }],
  ])("%s form", (kind, cfg) => {
    it("matches_the_structure_snapshot", async () => {
      const { container } = await open(kind, { ...base, type: kind, ...cfg }, golden(kind));
      expect(outline(container)).toMatchSnapshot();
    });
  });
});
