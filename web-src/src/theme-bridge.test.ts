import { readFileSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const p = path.join(dir, name);
    if (statSync(p).isDirectory()) return sources(p);
    return /\.(tsx?|css)$/.test(name) && !name.endsWith(".test.ts") ? [p] : [];
  });
}

describe("theme bridge", () => {
  it("defines_every_vscode_variable_the_pages_use", () => {
    const src = path.resolve(import.meta.dirname);
    const used = new Set<string>();
    for (const file of sources(src)) {
      for (const m of readFileSync(file, "utf8").matchAll(/var\((--vscode-[a-zA-Z0-9-]+)/g)) used.add(m[1]);
    }
    const css = readFileSync(path.join(src, "theme-bridge.css"), "utf8");
    const defined = new Set([...css.matchAll(/^\s*(--vscode-[a-zA-Z0-9-]+)\s*:/gm)].map((m) => m[1]));
    expect([...used].filter((v) => !defined.has(v))).toEqual([]);
    expect(used.size).toBeGreaterThan(50);
  });
});
