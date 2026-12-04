#!/usr/bin/env node
/** Verify production dist/ output excludes dev-only ThemeLab artifacts (LAB_HITS=0). */

import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const distDir = join(root, "dist");
const FORBIDDEN_RE = /ThemeLabBar|data-lab|theme-lab-bar/;

function walk(dir, out = []) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      walk(full, out);
    } else if (entry.isFile() && /\.(html|js|css)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

if (!statSync(distDir, { throwIfNoEntry: false })?.isDirectory()) {
  console.error("LAB_CHECK_FAILED: dist/ directory missing");
  process.exit(1);
}

const hits = [];
for (const file of walk(distDir)) {
  const text = readFileSync(file, "utf8");
  if (FORBIDDEN_RE.test(text)) {
    hits.push(file.slice(root.length + 1));
  }
}

if (hits.length > 0) {
  console.error(`LAB_CHECK_FAILED (LAB_HITS=${hits.length}): ${hits.join(", ")}`);
  process.exit(1);
}

console.log("LAB_CHECK_OK (LAB_HITS=0)");
