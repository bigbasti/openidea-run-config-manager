import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { ResponseApp, statusText, type HttpResponse } from "./ResponseApp";

let handlers: Array<(text: string) => void>;
let posted: ReturnType<typeof vi.fn>;

beforeEach(() => {
  handlers = [];
  posted = vi.fn();
  window.openidea = { postMessage: posted, onMessage: (fn) => handlers.push(fn), theme: { dark: true, vars: {} }, onThemeChange: () => {} };
});

const sent = () => posted.mock.calls.map(([t]) => JSON.parse(t as string));
const deliver = (m: object) => act(() => handlers.forEach((h) => h(JSON.stringify(m))));

const ok: HttpResponse = {
  id: "r2", name: "Create order", method: "POST", url: "https://api.example.com/orders", time: 1796975846419, durationMs: 182,
  status: 201, statusLine: "HTTP/1.1 201 Created", headers: [["Content-Type", "application/json"], ["Location", "/orders/4711"]] as [string, string][],
  contentType: "application/json", size: 41, body: '{"id":4711,"items":[{"sku":"TR-17"}],"paid":true}', truncated: false,
};
const items = [
  { id: "r2", name: "Create order", method: "POST", url: ok.url, status: 201, error: false, time: ok.time },
  { id: "r1", name: "Health", method: "GET", url: "http://localhost/health", status: null, error: true, time: ok.time - 1000 },
];

describe("ResponseApp", () => {
  it("says_how_to_get_a_response_here", () => {
    render(<ResponseApp />);
    expect(sent()).toEqual([{ cmd: "ready" }]);
    deliver({ cmd: "responses", root: "/p", items: [], selected: null, response: null });
    expect(screen.getByText(/No response yet/)).toBeTruthy();
  });

  it("shows_status_headers_and_a_collapsible_json_body", () => {
    const { container } = render(<ResponseApp />);
    deliver({ cmd: "responses", root: "/p", items, selected: "r2", response: ok });
    expect(screen.getByText("POST https://api.example.com/orders")).toBeTruthy();
    expect(screen.getByText("201 Created").className).toBe("status-2xx");
    expect(screen.getByText("/orders/4711")).toBeTruthy();
    expect(screen.getByText('"sku"')).toBeTruthy();
    expect(screen.getByText("true").className).toBe("tok-boolean");
    // Collapse the root object: its summary shows.
    fireEvent.click(screen.getAllByLabelText("Collapse")[0]!);
    expect(container.querySelector(".json-collapsed")).toBeTruthy();
    // Another project's window: ignored.
    deliver({ cmd: "responses", root: "/other", items: [], selected: null, response: null });
    expect(screen.getByText("POST https://api.example.com/orders")).toBeTruthy();
  });

  it("chooses_earlier_responses_and_sends_the_body_actions", () => {
    render(<ResponseApp />);
    deliver({ cmd: "responses", root: "/p", items, selected: "r2", response: ok });
    fireEvent.change(screen.getByLabelText("Response"), { target: { value: "r1" } });
    expect(sent()).toContainEqual({ cmd: "select", id: "r1" });
    fireEvent.click(screen.getByText("Open in editor"));
    fireEvent.click(screen.getByText("Copy body"));
    expect(sent()).toContainEqual({ cmd: "openInEditor", id: "r2" });
    expect(sent()).toContainEqual({ cmd: "copyBody", id: "r2" });
  });

  it("shows_curls_error_and_plain_text_bodies", () => {
    render(<ResponseApp />);
    deliver({ cmd: "responses", root: "/p", items, selected: "r1", response: { ...items[1], durationMs: 3, error: "curl: (7) Failed to connect" } });
    expect(screen.getByText("Failed")).toBeTruthy();
    expect(screen.getByText("curl: (7) Failed to connect")).toBeTruthy();
    deliver({ cmd: "responses", root: "/p", items, selected: "r2", response: { ...ok, contentType: "text/plain", body: "plain words", truncated: true } });
    expect(screen.getByText("plain words").tagName).toBe("PRE");
    expect(screen.getByText(/cut at 4 MB/)).toBeTruthy();
  });

  it("names_the_status_without_a_reason_phrase", () => {
    expect(statusText({ ...ok, statusLine: "HTTP/2 404", status: 404 })).toBe("Not Found");
    expect(statusText({ ...ok, statusLine: "HTTP/1.1 418 I'm a teapot", status: 418 })).toBe("I'm a teapot");
  });
});
