import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { PlaceholdersApp } from "./PlaceholdersApp";

let handlers: Array<(text: string) => void>;
let posted: ReturnType<typeof vi.fn>;
let closed: ReturnType<typeof vi.fn>;

beforeEach(() => {
  handlers = [];
  posted = vi.fn();
  closed = vi.fn();
  window.openidea = {
    postMessage: posted,
    onMessage: (fn) => handlers.push(fn),
    theme: { dark: true, vars: {} },
    onThemeChange: () => {},
    dialog: { close: closed },
  };
});

const sent = () => posted.mock.calls.map(([t]) => JSON.parse(t as string));
const deliver = (msg: object) => act(() => handlers.forEach((h) => h(JSON.stringify(msg))));
const rows = [
  { name: "ENV", default: "dev", value: "prod" },
  { name: "PATH", default: "orders", value: "orders" },
];

describe("PlaceholdersApp", () => {
  it("lists_the_placeholders_prefilled", () => {
    render(<PlaceholdersApp />);
    expect(sent()).toEqual([{ cmd: "ready" }]);
    deliver({ cmd: "placeholders", name: "Get orders", rows });
    expect(screen.getByText("Get orders")).toBeTruthy();
    expect((screen.getByLabelText("ENV") as HTMLInputElement).value).toBe("prod");
    expect((screen.getByLabelText("PATH") as HTMLInputElement).value).toBe("orders");
    expect(screen.getByText("Default: dev")).toBeTruthy();
  });

  it("run_sends_the_edited_values_and_closes", () => {
    render(<PlaceholdersApp />);
    deliver({ cmd: "placeholders", name: "x", rows });
    fireEvent.change(screen.getByLabelText("ENV"), { target: { value: "test" } });
    fireEvent.click(screen.getByRole("button", { name: "Run" }));
    expect(sent().at(-1)).toEqual({ cmd: "run", values: { ENV: "test", PATH: "orders" } });
    // Closed by the plugin once it has the values (a close first could lose the run).
    expect(closed).not.toHaveBeenCalled();
    expect((screen.getByRole("button", { name: "Run" }) as HTMLButtonElement).disabled).toBe(true);
    deliver({ cmd: "close" });
    expect(closed).toHaveBeenCalled();
  });

  it("enter_submits", () => {
    render(<PlaceholdersApp />);
    deliver({ cmd: "placeholders", name: "x", rows });
    fireEvent.submit(screen.getByLabelText("PATH").closest("form")!);
    expect(sent().at(-1)).toEqual({ cmd: "run", values: { ENV: "prod", PATH: "orders" } });
  });

  it("cancel_sends_cancel_and_closes", () => {
    render(<PlaceholdersApp />);
    deliver({ cmd: "placeholders", name: "x", rows });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(sent().at(-1)).toEqual({ cmd: "cancel" });
    expect(closed).toHaveBeenCalled();
  });
});
