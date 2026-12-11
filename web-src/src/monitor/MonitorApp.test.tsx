import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { MonitorApp } from "./MonitorApp";
import { resetMonitorApiForTest } from "./monitorApi";

let handlers: Array<(text: string) => void>;
let posted: ReturnType<typeof vi.fn>;

beforeEach(() => {
  handlers = [];
  posted = vi.fn();
  window.openidea = { postMessage: posted, onMessage: (fn) => handlers.push(fn), theme: { dark: true, vars: {} }, onThemeChange: () => {} };
  resetMonitorApiForTest();
});

const sent = () => posted.mock.calls.map(([t]) => JSON.parse(t as string));
const deliver = (msg: object) => act(() => handlers.forEach((h) => h(JSON.stringify(msg))));
const runs = [
  { configId: "a", name: "Api", ownPackage: "de.acme.api" },
  { configId: "b", name: "Billing", ownPackage: "" },
];

describe("MonitorApp", () => {
  it("says_how_to_start_monitoring_when_nothing_is_monitored", () => {
    render(<MonitorApp />);
    expect(sent()).toEqual([{ cmd: "ready" }]);
    deliver({ cmd: "monitor.list", root: "/p", runs: [], selected: null });
    expect(screen.getByText(/No run is monitored/)).toBeTruthy();
  });

  it("shows_the_selected_run_its_status_and_its_metrics", () => {
    render(<MonitorApp />);
    deliver({ cmd: "monitor.list", root: "/p", runs, selected: "a" });
    deliver({ cmd: "batch", root: "/p", messages: [{ cmd: "monitor.status", configId: "a", status: "connecting", port: 41000, error: null }] });
    expect(screen.getByRole("status").textContent).toBe("Connecting to JMX… · JMX 127.0.0.1:41000");
    deliver({ cmd: "batch", root: "/p", messages: [{ cmd: "monitor.status", configId: "a", status: "live", port: 41000, error: null }] });
    expect(screen.getByRole("status").textContent).toContain("Live");
    // Another window's project: ignored.
    deliver({ cmd: "batch", root: "/other", messages: [{ cmd: "monitor.status", configId: "a", status: "lost", port: 1, error: "x" }] });
    expect(screen.getByRole("status").textContent).toContain("Live");
    deliver({ cmd: "batch", root: "/p", messages: [{ cmd: "monitor.ended", configId: "a" }] });
    expect(screen.getByRole("status").textContent).toContain("Run ended");
  });

  it("switches_runs_through_the_chooser", () => {
    render(<MonitorApp />);
    deliver({ cmd: "monitor.list", root: "/p", runs, selected: "a" });
    fireEvent.change(screen.getByLabelText("Monitored run"), { target: { value: "b" } });
    expect(sent()).toContainEqual({ cmd: "select", configId: "b" });
  });

  it("shows_why_it_is_not_connected", () => {
    const { container } = render(<MonitorApp />);
    deliver({ cmd: "monitor.list", root: "/p", runs: [runs[0]], selected: "a" });
    deliver({ cmd: "batch", root: "/p", messages: [{ cmd: "monitor.status", configId: "a", status: "connecting", port: 41000, error: "No JMX connection on port 41000 yet." }] });
    expect(screen.getByText("No JMX connection on port 41000 yet.")).toBeTruthy();
    expect(container.querySelector(".monitor-bar b")?.textContent).toBe("Api");
  });

  it("keeps_the_history_that_arrives_before_the_view_listens", () => {
    render(<MonitorApp />);
    const t = Date.now();
    const tick = { type: "metrics", t, heapUsed: 300 * 1024 * 1024, heapCommitted: 512 * 1024 * 1024, heapMax: 512 * 1024 * 1024, nonHeapUsed: 0, cpuLoad: 0.25, threadCount: 23, gcCount: 0, gcTime: 0 };
    // As the plugin answers `ready`: the list and the stored history back to back, before React
    // has mounted the run's view.
    act(() =>
      handlers.forEach((h) => {
        h(JSON.stringify({ cmd: "monitor.list", root: "/p", runs: [runs[0]], selected: "a" }));
        h(JSON.stringify({ cmd: "batch", root: "/p", messages: [{ cmd: "monitor.tick", configId: "a", metrics: tick, startTime: t - 1000 }] }));
      }),
    );
    expect(screen.queryByText("No data yet")).toBeNull();
    expect(screen.getAllByText("300 MB").length).toBeGreaterThan(0);
  });
});
