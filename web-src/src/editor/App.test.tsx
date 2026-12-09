import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { resetVsCodeApiForTest } from "../bridge/openidea";

let handlers: Array<(text: string) => void>;
let posted: ReturnType<typeof vi.fn>;
let close: ReturnType<typeof vi.fn>;

function sent(): Array<Record<string, unknown>> {
  return posted.mock.calls.map(([text]) => JSON.parse(text as string));
}

function deliver(msg: unknown) {
  act(() => handlers.forEach((h) => h(JSON.stringify(msg))));
}

describe("editor App", () => {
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

  it("renders_the_custom_command_form_and_saves", async () => {
    const { App } = await import("./App");
    render(<App />);
    expect(sent()).toEqual([{ cmd: "ready" }]);
    const config = { id: "1", name: "P Custom Command", type: "custom-command", projectPath: "", workspaceFolder: "p", env: {}, programArgs: "", vmArgs: "",
      typeOptions: { command: "make", cwd: "", shell: "default", interactive: false, colorOutput: true } };
    deliver({ cmd: "init", mode: "create", kind: "custom-command", context: { dependencyOptions: [] }, pending: [], config, workspaceFolderPath: "/p" });
    // The IDE's title bar names the dialog; the page shows the type under it.
    expect(document.querySelector(".rcm-type")?.textContent).toBe("Custom Command");
    expect(screen.getByDisplayValue("P Custom Command")).toBeTruthy();
    fireEvent.click(screen.getByText("Save"));
    expect(sent().at(-1)).toMatchObject({ cmd: "save", config: { name: "P Custom Command" } });
    // No Cancel of its own: the IDE's Close and Escape cancel.
    expect(screen.queryByText("Cancel")).toBeNull();
    expect(close).not.toHaveBeenCalled();
    deliver({ cmd: "saved" });
    expect(close).toHaveBeenCalledTimes(1);
  });
});
