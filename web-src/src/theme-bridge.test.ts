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
    // The scan finds the copied form's many inline styles (the dialog's own stylesheet uses the
    // IDE's `--openidea-*` variables directly since Task 25).
    expect(used.size).toBeGreaterThan(40);
  });

  it("dialog_stylesheet_takes_every_colour_from_the_ide", () => {
    const css = readFileSync(path.resolve(import.meta.dirname, "editor/styles.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    // No literal colours: hex, rgb()/hsl(), or named colours other than CSS system colours.
    expect(css.match(/#[0-9a-fA-F]{3,8}\b/g)).toBeNull();
    expect(css.match(/\b(rgba?|hsla?)\(/g)).toBeNull();
    expect(css.match(/:\s*(white|black|red|green|blue|gray|grey|orange|yellow)\b/g)).toBeNull();
    expect(css).toContain("var(--openidea-bg-elevated");
  });
});
