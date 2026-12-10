import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { filterRows, PortsView, sortRows, type PortRow } from "./PortsView";

let handlers: Array<(text: string) => void>;
let posted: ReturnType<typeof vi.fn>;

beforeEach(() => {
  handlers = [];
  posted = vi.fn();
  window.openidea = {
    postMessage: posted,
    onMessage: (fn) => handlers.push(fn),
    theme: { dark: true, vars: {} },
    onThemeChange: () => {},
  };
});

const sent = () => posted.mock.calls.map(([t]) => JSON.parse(t as string));
const deliver = (msg: object) => act(() => handlers.forEach((h) => h(JSON.stringify(msg))));

const rows: PortRow[] = [
  { port: 8080, address: "*", pid: 42, processName: "java", protocol: "tcp6", configName: "Api", configRunning: true, group: "config" },
  { port: 3000, address: "*", pid: 7, processName: "node", protocol: "tcp", configName: "Web", configRunning: false, group: "config" },
  { port: 22, address: "0.0.0.0", pid: 0, processName: "", protocol: "tcp", group: "other" },
];

describe("PortsView", () => {
  it("asks_for_the_ports_and_shows_both_groups", () => {
    render(<PortsView />);
    expect(sent()).toEqual([{ cmd: "ready" }]);
    expect(screen.getByText("Scanning listening ports…")).toBeTruthy();
    deliver({ cmd: "ports", rows, anyExplicit: true });
    const config = screen.getByRole("table", { name: "Configuration Ports" });
    const api = within(config).getByText("Api").closest("[role=row]") as HTMLElement;
    expect(api.className).toContain("config-running");
    expect(within(config).getByText("Web").closest("[role=row]")!.className).toContain("config-idle");
    // Other Ports starts collapsed when configuration ports exist.
    expect(screen.queryByRole("table", { name: "Other Ports" })).toBeNull();
    fireEvent.click(screen.getByText("Other Ports"));
    expect(within(screen.getByRole("table", { name: "Other Ports" })).getByText("0.0.0.0")).toBeTruthy();
  });

  it("kills_through_the_plugin_and_only_with_a_pid", () => {
    render(<PortsView />);
    deliver({ cmd: "ports", rows, anyExplicit: true });
    fireEvent.click(screen.getByTitle("Kill java (PID 42)"));
    expect(sent()).toContainEqual({ cmd: "kill", pid: 42, processName: "java" });
    fireEvent.click(screen.getByText("Other Ports"));
    expect(within(screen.getByRole("table", { name: "Other Ports" })).queryByText("Kill")).toBeNull();
  });

  it("refreshes_filters_and_sorts", () => {
    render(<PortsView />);
    deliver({ cmd: "ports", rows, anyExplicit: true });
    fireEvent.click(screen.getByText("Refresh"));
    expect(sent()).toContainEqual({ cmd: "refresh" });
    expect((screen.getByText("Scanning…") as HTMLButtonElement).disabled).toBe(true);
    deliver({ cmd: "ports", rows, anyExplicit: true });
    fireEvent.change(screen.getByLabelText("Filter"), { target: { value: "node" } });
    const config = screen.getByRole("table", { name: "Configuration Ports" });
    expect(within(config).queryByText("Api")).toBeNull();
    expect(within(config).getByText("Web")).toBeTruthy();
    fireEvent.click(screen.getByTitle("Clear filter"));
    expect(within(screen.getByRole("table", { name: "Configuration Ports" })).getByText("Api")).toBeTruthy();
  });

  it("hints_at_the_port_field_when_no_configuration_declares_one", () => {
    render(<PortsView />);
    deliver({ cmd: "ports", rows: [rows[2]], anyExplicit: false });
    fireEvent.click(screen.getByText("Configuration Ports"));
    expect(screen.getByText(/set the optional "Port" field/)).toBeTruthy();
  });

  it("shows_a_scan_error", () => {
    render(<PortsView />);
    deliver({ cmd: "ports", rows: [], anyExplicit: false, error: "The ports could not be listed: denied" });
    expect(screen.getByRole("alert").textContent).toContain("denied");
  });
});

describe("filterRows / sortRows", () => {
  it("filter_matches_every_column", () => {
    expect(filterRows(rows, "80").map((r) => r.port)).toEqual([8080]);
    expect(filterRows(rows, "WEB").map((r) => r.port)).toEqual([3000]);
    expect(filterRows(rows, "tcp6").map((r) => r.port)).toEqual([8080]);
    expect(filterRows(rows, " ")).toHaveLength(3);
  });

  it("sort_by_number_or_text_in_both_directions", () => {
    expect(sortRows(rows, "port", 1).map((r) => r.port)).toEqual([22, 3000, 8080]);
    expect(sortRows(rows, "processName", -1).map((r) => r.processName)).toEqual(["node", "java", ""]);
  });
});
