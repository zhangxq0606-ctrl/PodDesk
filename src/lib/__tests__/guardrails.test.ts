import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const SRC_ROOT = resolve(import.meta.dirname, "../..");

function collectSourceFiles(dir: string, out: string[] = []): string[] {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = resolve(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "__tests__") continue;
      collectSourceFiles(full, out);
    } else if (entry.isFile() && /\.(ts|tsx)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

describe("frontend engineering and design guardrails", () => {
  it("forbids native window.confirm, window.alert, and window.prompt calls", () => {
    const files = collectSourceFiles(SRC_ROOT);
    const violations: string[] = [];
    for (const file of files) {
      const content = readFileSync(file, "utf8");
      if (/\bwindow\.(confirm|alert|prompt)\s*\(/.test(content)) {
        violations.push(file.slice(SRC_ROOT.length + 1));
      }
    }
    expect(violations).toEqual([]);
  });

  it("keeps src/dev/ThemeLabBar strictly lazy-loaded under DEV gate", () => {
    const files = collectSourceFiles(SRC_ROOT).filter((f) => !f.includes(`${resolve(SRC_ROOT, "dev")}`));
    const staticImports: string[] = [];
    for (const file of files) {
      const content = readFileSync(file, "utf8");
      if (/from\s+["'][^"']*\/dev\/|import\s+["'][^"']*\/dev\//.test(content)) {
        staticImports.push(file.slice(SRC_ROOT.length + 1));
      }
    }
    expect(staticImports).toEqual([]);
  });

  it("never terminates --font-serif with a bare serif fallback", () => {
    const baseCss = readFileSync(resolve(SRC_ROOT, "styles/base.css"), "utf8");
    const match = baseCss.match(/--font-serif\s*:\s*([^;]+);/);
    expect(match).not.toBeNull();
    const stack = (match?.[1] ?? "").trim();
    expect(stack.endsWith("sans-serif")).toBe(true);
    expect(/,\s*serif\s*$/i.test(stack)).toBe(false);
  });

  it("keeps index.html free of inline scripts for strict CSP", () => {
    const html = readFileSync(resolve(SRC_ROOT, "../index.html"), "utf8");
    const inlineScripts = html.match(/<script(?![^>]*\bsrc=)[^>]*>/gi) ?? [];
    expect(inlineScripts).toEqual([]);
  });
});
