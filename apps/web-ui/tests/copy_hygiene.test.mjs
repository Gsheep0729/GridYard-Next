// SPDX-License-Identifier: MIT OR Apache-2.0
// Automated ratchet gates G1, G2, G3, G4, G5, G10, G13 for apps/web-ui (DESIGN.md §5).
// Phase 3 IA refactor backlog items are locked at exact measured counts (actual <= baseline)
// so regressions fail immediately without faking zero or weakening rules.

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");

function walk(dir, filter) {
  if (!existsSync(dir)) return [];
  const out = [];
  for (const entry of readdirSync(dir)) {
    const full = resolve(dir, entry);
    const st = statSync(full);
    if (st.isDirectory()) {
      out.push(...walk(full, filter));
    } else if (filter(full)) {
      out.push(full);
    }
  }
  return out;
}

const UI_FILES = [
  ...walk(resolve(webUiRoot, "desktop"), (p) => /\.(tsx|html)$/.test(p)),
  ...walk(resolve(webUiRoot, "portal"), (p) => /\.(ts|html)$/.test(p)),
  resolve(webUiRoot, "shared/error_catalog.ts"),
  resolve(webUiRoot, "shared/trust_state_view.ts"),
  resolve(webUiRoot, "shared/conn_tier_badge.ts"),
];

const G1_LEAK_RE =
  /\bDEC-\d+\b|::|\bfail-closed\b|\bu64\b|\bR3\b|\bobservedFacts\b|\bclaimedRootCause\b|\bpairing_id\b|\bticket_id\b|\bmac_hex\b|\bexpires_at_ms\b|\bMismatchLocked\b|\bStoreCorruptOrUnreadable\b|\bgridyard-[a-z-]+\b|\bTier\d\b/g;
// Appendix C.2 #5 relaxed rule: forbid decorative " · " and " | "; allow normal "/".
const G2_SEP_RE = / · | \| /g;
const G3_EMOJI_RE = /\p{Extended_Pictographic}/gu;
// Appendix C.2 #5 relaxed rule: enforce token values on colors, radii, font-size, padding, gap, margin;
// allow layout widths and @media breakpoints in px, plus 0/1px/2px borders and focus rings.
const G5_CORE_PROP_RE =
  /^(?:color|background(?:-color)?|border(?:-(?:top|right|bottom|left))?(?:-color)?|outline-color|fill|stroke|border(?:-(?:top|bottom)-(?:left|right))?-radius|font-size|padding(?:-(?:top|right|bottom|left))?|margin(?:-(?:top|right|bottom|left))?|(?:row-|column-)?gap)$/;

const RATCHET_BASELINES = {
  G1: 39,
  G2: 28,
  G3: 0,
  G4: 9,
  G5: 4,
  G10: 1,
  G13: 2,
};

function extractVisibleText(file, content) {
  const parts = [];
  if (file.endsWith(".html")) {
    const stripped = content
      .replace(/<script[\s\S]*?<\/script>/gi, "")
      .replace(/<style[\s\S]*?<\/style>/gi, "")
      .replace(/<!--[\s\S]*?-->/g, "");
    for (const m of stripped.matchAll(/>([^<]+)</g)) {
      const raw = m[1] ?? "";
      if (raw.trim().length > 0) parts.push(raw);
    }
    for (const m of stripped.matchAll(/(?:aria-label|title|placeholder)="([^"]+)"/g)) {
      if (m[1]) parts.push(m[1]);
    }
    return parts;
  }
  const noComments = content.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
  if (file.endsWith(".tsx")) {
    for (const m of noComments.matchAll(
      /(?:<[A-Za-z][A-Za-z0-9.-]*(?:\s+[^<>]*)?>|<\/[A-Za-z][A-Za-z0-9.-]*>)([^<>{}]+)(?=<|\{)/g,
    )) {
      const raw = m[1] ?? "";
      const trimmed = raw.trim();
      if (!trimmed && !G2_SEP_RE.test(raw)) continue;
      G2_SEP_RE.lastIndex = 0;
      if (/^[)\]};,?&|:=]/.test(trimmed)) continue;
      if (/[\u4e00-\u9fffA-Za-z0-9]/.test(trimmed) || / · | \| /.test(raw)) parts.push(raw);
    }
  }
  for (const m of noComments.matchAll(/(["'`])((?:\\.|(?!\1)[^\\\n])*)\1/g)) {
    const s = m[2] ?? "";
    if (/[\u4e00-\u9fff]/.test(s)) parts.push(s);
  }
  for (const m of noComments.matchAll(/(?:aria-label|title|placeholder)="([^"\n]+)"/g)) {
    const s = m[1] ?? "";
    if (!/[\u4e00-\u9fff]/.test(s)) parts.push(s);
  }
  return parts;
}

function scanCoreCssViolations(cssText) {
  const css = cssText.replace(/\/\*[\s\S]*?\*\//g, "");
  const hits = [];
  for (const m of css.matchAll(/([a-z-]+)\s*:\s*([^;{}]+);/gi)) {
    const prop = (m[1] ?? "").toLowerCase();
    const val = (m[2] ?? "").trim();
    if (!G5_CORE_PROP_RE.test(prop)) continue;
    const stripped = val.replace(/var\([^)]+\)/g, "");
    const colorHits = stripped.match(/#[0-9a-fA-F]{3,8}\b|\brgba?\s*\(|\bhsla?\s*\(/gi) ?? [];
    const numHits = [...stripped.matchAll(/(?<![a-zA-Z0-9_-])-?(?:\d+\.?\d*|\.\d+)(?:px|rem|em)\b/gi)]
      .map((x) => x[0])
      .filter((n) => n !== "0px" && n !== "1px" && n !== "2px" && n !== "0rem" && n !== "0em");
    if (colorHits.length > 0 || numHits.length > 0) {
      hits.push(`${prop}: ${val}`);
    }
  }
  return hits;
}

describe("G1-G5, G10, G13 copy & style ratchet gates (DESIGN.md §5)", () => {
  it("G1: internal/source-term leaks stay at or below baseline", () => {
    const hits = [];
    for (const file of UI_FILES) {
      const rel = relative(webUiRoot, file);
      for (const seg of extractVisibleText(file, readFileSync(file, "utf8"))) {
        for (const m of seg.matchAll(G1_LEAK_RE)) {
          hits.push(`${rel}: ${m[0]}`);
        }
      }
    }
    assert.ok(
      hits.length <= RATCHET_BASELINES.G1,
      `G1 regression: ${hits.length} > baseline ${RATCHET_BASELINES.G1}\n${hits.join("\n")}`,
    );
  });

  it("G2: decorative ' · ' / ' | ' separators stay at or below baseline while '/' is allowed", () => {
    for (const ok of ["3 / 10", "12.4 MB/s", "Wi-Fi/网线"]) {
      assert.deepEqual(ok.match(G2_SEP_RE) ?? [], [], `G2 must allow '/': ${ok}`);
    }
    const hits = [];
    for (const file of UI_FILES) {
      const rel = relative(webUiRoot, file);
      for (const seg of extractVisibleText(file, readFileSync(file, "utf8"))) {
        for (const m of seg.matchAll(G2_SEP_RE)) {
          hits.push(`${rel}: ${JSON.stringify(m[0])} in ${seg.trim().slice(0, 50)}`);
        }
      }
    }
    assert.ok(
      hits.length <= RATCHET_BASELINES.G2,
      `G2 regression: ${hits.length} > baseline ${RATCHET_BASELINES.G2}\n${hits.join("\n")}`,
    );
  });

  it("G3: user-visible Emoji functional icons stay at or below baseline (0)", () => {
    const hits = [];
    for (const file of UI_FILES) {
      const rel = relative(webUiRoot, file);
      for (const seg of extractVisibleText(file, readFileSync(file, "utf8"))) {
        for (const m of seg.matchAll(G3_EMOJI_RE)) {
          hits.push(`${rel}: ${m[0]}`);
        }
      }
    }
    assert.ok(
      hits.length <= RATCHET_BASELINES.G3,
      `G3 regression: ${hits.length} > baseline ${RATCHET_BASELINES.G3}\n${hits.join("\n")}`,
    );
  });

  it("G4: non-token inline style={{ ... }} usages stay at or below baseline", () => {
    const hits = [];
    for (const file of walk(resolve(webUiRoot, "desktop"), (p) => p.endsWith(".tsx"))) {
      const rel = relative(webUiRoot, file);
      const src = readFileSync(file, "utf8").replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
      for (const m of src.matchAll(/style=\{\{([\s\S]*?)\}\}/g)) {
        const body = m[1] ?? "";
        const keys = [...body.matchAll(/(?:["']([^"']+)["']|([a-zA-Z0-9_-]+))\s*:/g)].map(
          (x) => x[1] ?? x[2] ?? "",
        );
        if (keys.some((k) => !k.startsWith("--gy-"))) {
          hits.push(`${rel}: ${keys.join(",")}`);
        }
      }
    }
    assert.ok(
      hits.length <= RATCHET_BASELINES.G4,
      `G4 regression: ${hits.length} > baseline ${RATCHET_BASELINES.G4}\n${hits.join("\n")}`,
    );
  });

  it("G5: core CSS properties stay tokenized at or below baseline while layout widths/breakpoints allow px", () => {
    const allowedSample = `
      .panel { width: 280px; min-width: 56px; max-width: 320px; border: 1px solid var(--gy-border-subtle); padding: 0; }
      @media (max-width: 760px) { .panel { outline-width: 2px; } }
    `;
    assert.deepEqual(scanCoreCssViolations(allowedSample), []);

    const hits = [];
    for (const rel of ["desktop/styles.css", "portal/styles.css"]) {
      const css = readFileSync(resolve(webUiRoot, rel), "utf8");
      for (const hit of scanCoreCssViolations(css)) {
        hits.push(`${rel}: ${hit}`);
      }
    }
    assert.ok(
      hits.length <= RATCHET_BASELINES.G5,
      `G5 regression: ${hits.length} > baseline ${RATCHET_BASELINES.G5}\n${hits.join("\n")}`,
    );
  });

  it("G10: shortPeerId calls in rendering paths stay at or below baseline", () => {
    const hits = [];
    for (const file of [
      ...walk(resolve(webUiRoot, "desktop"), (p) => p.endsWith(".tsx")),
      ...walk(resolve(webUiRoot, "portal"), (p) => p.endsWith(".ts")),
    ]) {
      const rel = relative(webUiRoot, file);
      const src = readFileSync(file, "utf8").replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
      for (const m of src.matchAll(/\bshortPeerId\s*\(/g)) {
        hits.push(`${rel}: ${m[0]}`);
      }
    }
    assert.ok(
      hits.length <= RATCHET_BASELINES.G10,
      `G10 regression: ${hits.length} > baseline ${RATCHET_BASELINES.G10}\n${hits.join("\n")}`,
    );
  });

  it("G13: default-state colored badges (Trusted / Tier0) stay at or below baseline", () => {
    const hits = [];
    const trustSrc = readFileSync(resolve(webUiRoot, "shared/trust_state_view.ts"), "utf8");
    if (/Trusted:\s*\{[\s\S]*?tone:\s*"success"/.test(trustSrc)) {
      hits.push("shared/trust_state_view.ts: Trusted -> tone:success");
    }
    const compSrc = readFileSync(resolve(webUiRoot, "desktop/components.tsx"), "utf8");
    if (/case\s+0:\s*return\s+"gy-badge gy-badge-direct"/.test(compSrc)) {
      hits.push("desktop/components.tsx: Tier0 -> gy-badge-direct");
    }
    assert.ok(
      hits.length <= RATCHET_BASELINES.G13,
      `G13 regression: ${hits.length} > baseline ${RATCHET_BASELINES.G13}\n${hits.join("\n")}`,
    );
  });
});
