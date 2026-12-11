import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { NetworkApp } from "./NetworkApp";
import { resetNetApiForTest } from "./netApi";

let handlers: Array<(text: string) => void>;
let posted: ReturnType<typeof vi.fn>;

beforeEach(() => {
  handlers = [];
  posted = vi.fn();
  window.openidea = { postMessage: posted, onMessage: (fn) => handlers.push(fn), theme: { dark: true, vars: {} }, onThemeChange: () => {} };
  resetNetApiForTest();
});

const sent = () => posted.mock.calls.map(([t]) => JSON.parse(t as string));
const deliver = (...msgs: object[]) => act(() => msgs.forEach((m) => handlers.forEach((h) => h(JSON.stringify(m)))));
const meta = { status: "live", hello: { type: "hello", id: "a", pid: 1, javaVersion: "21", springBootVersion: "3.3.1", agentVersion: "1" }, config: null, dropped: 0, totalSeen: 2 };

function ex(id: string, method: string, url: string, status: number | null) {
  return {
    id, parentId: null, direction: "inbound", client: "servlet", method, url, startTime: 1796975846419, thread: "t",
    requestHeaders: [], responseHeaders: [], status, error: null, durationMs: 12, ttfbMs: 10,
    requestBody: null, responseBody: null, remoteAddress: null, timeouts: null, state: status === null ? "pending" : "complete",
  };
}

describe("NetworkApp", () => {
  it("says_how_to_start_it_when_no_run_has_the_network_monitor", () => {
    render(<NetworkApp />);
    expect(sent()).toEqual([{ cmd: "ready" }]);
    deliver({ cmd: "net.list", root: "/p", runs: [], selected: null });
    expect(screen.getByText(/No run has the network monitor/)).toBeTruthy();
  });

  it("shows_the_exchanges_that_arrive_in_chunks_before_the_panel_listens", () => {
    render(<NetworkApp />);
    // As the plugin answers `ready`: the list, the reset and the chunks back to back.
    deliver(
      { cmd: "net.list", root: "/p", runs: [{ configId: "a", name: "Shop API" }], selected: "a" },
      { cmd: "net.reset", root: "/p", configId: "a", meta },
      { cmd: "net.update", root: "/p", configId: "a", upserts: [ex("1", "GET", "http://localhost:8080/api/orders", 200)], removed: [] },
      { cmd: "net.update", root: "/p", configId: "a", meta, upserts: [ex("2", "POST", "http://localhost:8080/api/orders", 500)], removed: [] },
    );
    expect(screen.getByText("Shop API")).toBeTruthy();
    expect(screen.getByText("Live")).toBeTruthy();
    expect(screen.getByText(/2 total/)).toBeTruthy();
    expect(screen.getAllByText("/api/orders").length).toBe(2);
    // A removed exchange goes; another project's window is ignored.
    deliver({ cmd: "net.update", root: "/p", configId: "a", upserts: [], removed: ["1"] });
    deliver({ cmd: "net.update", root: "/other", configId: "a", upserts: [ex("9", "GET", "http://x/other", 200)], removed: [] });
    expect(screen.getAllByText("/api/orders").length).toBe(1);
    expect(screen.queryByText("/other")).toBeNull();
  });

  it("sends_the_panels_commands_with_the_run_and_shows_the_end", () => {
    render(<NetworkApp />);
    deliver(
      { cmd: "net.list", root: "/p", runs: [{ configId: "a", name: "Shop API" }, { configId: "b", name: "Billing" }], selected: "a" },
      { cmd: "net.reset", root: "/p", configId: "a", meta },
    );
    fireEvent.click(screen.getByText("Export HAR"));
    expect(sent()).toContainEqual({ cmd: "net.exportHar", configId: "a" });
    fireEvent.change(screen.getByLabelText("Network-monitored run"), { target: { value: "b" } });
    expect(sent()).toContainEqual({ cmd: "select", configId: "b" });
    deliver({ cmd: "net.list", root: "/p", runs: [{ configId: "a", name: "Shop API" }], selected: "a" }, { cmd: "net.ended", root: "/p", configId: "a" });
    expect(screen.getByText("Stopped")).toBeTruthy();
  });

  it("notes_why_it_is_not_live", () => {
    render(<NetworkApp />);
    deliver(
      { cmd: "net.list", root: "/p", runs: [{ configId: "a", name: "Shop API" }], selected: "a" },
      { cmd: "net.reset", root: "/p", configId: "a", meta: { ...meta, status: "connecting", hello: null, error: "The network monitor's receiver could not listen on 127.0.0.1:47000: Address already in use" } },
    );
    expect(screen.getByText("Waiting for agent…")).toBeTruthy();
    expect(screen.getByText(/could not listen/)).toBeTruthy();
  });
});
