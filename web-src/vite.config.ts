/**
 * Builds the pages into ../web (gitignored; build.sh runs this before packaging).
 * Relative URLs throughout: the IDE serves the pages from the plugin package under its own scheme.
 */
import path from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  base: "./",
  plugins: [react()],
  build: {
    outDir: path.resolve(import.meta.dirname, "../web"),
    emptyOutDir: true,
    target: "es2022",
    sourcemap: false,
    rollupOptions: {
      input: {
        tree: path.resolve(import.meta.dirname, "tree.html"),
        editor: path.resolve(import.meta.dirname, "editor.html"),
        ports: path.resolve(import.meta.dirname, "ports.html"),
        monitor: path.resolve(import.meta.dirname, "monitor.html"),
        network: path.resolve(import.meta.dirname, "network.html"),
        response: path.resolve(import.meta.dirname, "response.html"),
        placeholders: path.resolve(import.meta.dirname, "placeholders.html"),
      },
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test-setup.ts"],
  },
});
