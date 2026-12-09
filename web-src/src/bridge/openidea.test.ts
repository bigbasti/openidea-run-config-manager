import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { getVsCodeApi, resetVsCodeApiForTest } from "./openidea";
import { registerSchema, schemaFor } from "../schemas";
import type { FormSchema } from "../shared/formSchema";

let handlers: Array<(text: string) => void>;
let posted: ReturnType<typeof vi.fn>;
let close: ReturnType<typeof vi.fn>;
let received: unknown[];
const listener = (e: MessageEvent) => received.push(e.data);

function install() {
  handlers = [];
  posted = vi.fn();
  close = vi.fn();
  received = [];
  window.openidea = {
    postMessage: posted,
    onMessage: (fn) => handlers.push(fn),
    theme: { dark: false, vars: {} },
    onThemeChange: () => {},
    dialog: { close },
  };
  resetVsCodeApiForTest();
  window.addEventListener("message", listener);
}

function deliver(msg: unknown) {
  handlers.forEach((h) => h(JSON.stringify(msg)));
}

describe("openidea bridge (editor)", () => {
  beforeEach(install);
  afterEach(() => window.removeEventListener("message", listener));

  it("init_gets_schema_from_context", () => {
    getVsCodeApi();
    const context = { dependencyOptions: [{ value: "rcm:a", label: "A", group: "Run configurations" }] };
    deliver({ cmd: "init", mode: "create", kind: "custom-command", context, config: { name: "x" }, pending: [] });
    expect(received).toHaveLength(1);
    const data = received[0] as { cmd: string; schema: FormSchema; config: unknown };
    expect(data.cmd).toBe("init");
    expect(data.config).toEqual({ name: "x" });
    expect(data.schema).toEqual(schemaFor("custom-command", context));
  });

  it("schema_update_uses_a_registered_stub", () => {
    const stub: FormSchema = { common: [], typeSpecific: [{ kind: "text", key: "typeOptions.x", label: "X" }], advanced: [] };
    registerSchema("go", (ctx) => ({ ...stub, common: ctx.extra ? [{ kind: "text", key: "name", label: "Name" }] : [] }));
    getVsCodeApi();
    deliver({ cmd: "schemaUpdate", kind: "go", context: { extra: true }, pending: ["typeOptions.x"] });
    const data = received[0] as { schema: FormSchema; pending: string[] };
    expect(data.schema.common).toHaveLength(1);
    expect(data.pending).toEqual(["typeOptions.x"]);
  });

  it("unknown_kind_on_init_is_reported_and_closes", () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    getVsCodeApi();
    deliver({ cmd: "init", mode: "create", kind: "http-request", context: {}, config: {} });
    expect(received).toEqual([]);
    expect(posted).toHaveBeenCalledWith(JSON.stringify({ cmd: "pageError", message: 'No form for configuration type "http-request" yet.' }));
    expect(close).toHaveBeenCalledTimes(1);
    logged.mockRestore();
  });

  it("unknown_kind_on_schema_update_becomes_a_form_error", () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    getVsCodeApi();
    deliver({ cmd: "schemaUpdate", kind: "http-request", context: {}, pending: [] });
    expect(received).toEqual([{ cmd: "error", message: 'No form for configuration type "http-request" yet.' }]);
    expect(close).not.toHaveBeenCalled();
    logged.mockRestore();
  });

  it("close_closes_dialog", () => {
    getVsCodeApi();
    deliver({ cmd: "close" });
    expect(close).toHaveBeenCalledTimes(1);
    expect(received).toEqual([]);
  });

  it("saved_closes_dialog", () => {
    getVsCodeApi();
    deliver({ cmd: "saved" });
    expect(close).toHaveBeenCalledTimes(1);
    expect(received).toEqual([{ cmd: "saved" }]);
  });

  it("cancel_closes_dialog", () => {
    getVsCodeApi().postMessage({ cmd: "cancel" });
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("post_message_stringifies", () => {
    const api = getVsCodeApi();
    api.postMessage({ cmd: "save", config: { name: "a" } });
    expect(posted).toHaveBeenCalledWith(JSON.stringify({ cmd: "save", config: { name: "a" } }));
  });

  it("other_messages_pass_through_and_state_is_kept", () => {
    const api = getVsCodeApi();
    deliver({ cmd: "folderPicked", path: "api" });
    expect(received).toEqual([{ cmd: "folderPicked", path: "api" }]);
    api.setState({ a: 1 });
    expect(api.getState()).toEqual({ a: 1 });
    expect(getVsCodeApi()).toBe(api);
  });
});
