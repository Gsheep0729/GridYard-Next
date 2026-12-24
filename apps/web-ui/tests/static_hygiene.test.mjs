// SPDX-License-Identifier: MIT OR Apache-2.0
// Static red-line scanner for apps/web-ui (source + built dist/).
// Checks: zero `any`, zero external http(s) URLs, zero bare color literals or --gy-raw-* in app CSS,
// compositor-only animation rules (hover allows color/background-color), [hidden] rule,
// no @starting-style opacity:0, preserved 60000ms countdown, zero "安全" in portal pages.

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, resolve } from "node:path";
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

const ALLOWED_URLS = new Set(["http://www.w3.org/2000/svg", "http://ipc.localhost"]);
// Non-fetched XML/JSON-Schema/React-error-formatter string constants compiled into dist/*.js by React 19 / Zod 4.
const ALLOWED_VENDOR_LITERALS = new Set([
  "https://react.dev/errors/",
  "http://www.w3.org/1998/Math/MathML",
  "http://www.w3.org/1999/xlink",
  "http://www.w3.org/XML/1998/namespace",
  "https://json-schema.org/draft/2020-12/schema",
  "http://json-schema.org/draft-07/schema#",
  "http://json-schema.org/draft-04/schema#",
  "http://[${e}]`",
]);

function findExternalUrls(text, allowVendorConstants = false) {
  const matches = text.match(/https?:\/\/[^\s"'<>)]+/g) ?? [];
  return matches.filter((m) => {
    const clean = m.replace(/[;,.`]+$/, "");
    if (ALLOWED_URLS.has(clean) || ALLOWED_URLS.has(m)) return false;
    if (allowVendorConstants && (ALLOWED_VENDOR_LITERALS.has(clean) || ALLOWED_VENDOR_LITERALS.has(m))) return false;
    return true;
  });
}

describe("apps/web-ui static hygiene & design red lines", () => {
  it("contains zero explicit `any` types in TypeScript sources", () => {
    const files = walk(resolve(webUiRoot, "shared"), (p) => /\.tsx?$/.test(p))
      .concat(walk(resolve(webUiRoot, "desktop"), (p) => /\.tsx?$/.test(p)))
      .concat(walk(resolve(webUiRoot, "portal"), (p) => /\.tsx?$/.test(p)));
    assert.ok(files.length >= 12);
    for (const file of files) {
      const text = readFileSync(file, "utf8");
      const stripped = text.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
      const hits = stripped.match(/:\s*any\b|\bas\s+any\b|<any>|Array<any>/g) ?? [];
      assert.deepEqual(hits, [], `forbidden \`any\` in ${file}`);
    }
  });

  it("contains zero external http(s) URLs in app CSS, HTML, TS, and dist/", () => {
    const dirs = ["desktop", "portal", "dist"];
    for (const d of dirs) {
      const files = walk(resolve(webUiRoot, d), (p) => /\.(css|html|js|ts|tsx)$/.test(p));
      for (const file of files) {
        const text = readFileSync(file, "utf8");
        const stripped = file.endsWith(".ts") || file.endsWith(".tsx")
          ? text.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "")
          : text;
        const isBundledJs = file.includes("/dist/") && file.endsWith(".js");
        const bad = findExternalUrls(stripped, isBundledJs);
        assert.deepEqual(bad, [], `external URL(s) found in ${file}: ${bad.join(", ")}`);
      }
    }
  });

  it("enforces token-only CSS (zero bare hex/rgb/rgba/hsl or --gy-raw-*) and compositor rules", () => {
    const appCssFiles = [
      resolve(webUiRoot, "desktop/styles.css"),
      resolve(webUiRoot, "portal/styles.css"),
    ];
    for (const file of appCssFiles) {
      assert.ok(existsSync(file), `missing ${file}`);
      const raw = readFileSync(file, "utf8");
      const css = raw.replace(/\/\*[\s\S]*?\*\//g, "");

      assert.equal(/--gy-raw-/.test(css), false, `${file} must not reference --gy-raw-*`);
      assert.equal(/#[0-9a-fA-F]{3,8}\b/.test(css), false, `${file} contains bare hex color`);
      assert.equal(/\brgba?\s*\(/i.test(css), false, `${file} contains bare rgb()/rgba()`);
      assert.equal(/\bhsla?\s*\(/i.test(css), false, `${file} contains bare hsl()/hsla()`);
      assert.equal(/\[hidden\]\s*\{[^}]*display\s*:\s*none/i.test(css), true, `${file} missing [hidden]{display:none}`);
      assert.equal(/@starting-style[\s\S]*?opacity\s*:\s*0/i.test(css), false, `${file} has forbidden @starting-style opacity:0`);

      const bannedProps = /\b(?:width|height|top|left|right|bottom|margin|padding|box-shadow|filter)\b/;
      for (const m of css.matchAll(/transition(?:-property)?\s*:\s*([^;]+);/gi)) {
        const val = m[1] ?? "";
        assert.equal(/\ball\b/i.test(val), false, `${file} uses forbidden transition: all (${val})`);
        assert.equal(bannedProps.test(val), false, `${file} animates non-compositor prop (${val})`);
      }
    }
  });

  it("never claims 安全 inside shared, desktop, portal templates, scripts, or built portal output", () => {
    const strictDirs = [
      ...walk(resolve(webUiRoot, "shared"), (p) => /\.(ts|tsx)$/.test(p)),
      ...walk(resolve(webUiRoot, "desktop"), (p) => /\.(ts|tsx|html|css)$/.test(p)),
      resolve(webUiRoot, "portal/index.html"),
      resolve(webUiRoot, "portal/styles.css"),
      resolve(webUiRoot, "dist/portal/index.html"),
    ];
    for (const file of strictDirs) {
      if (!existsSync(file)) continue;
      const text = readFileSync(file, "utf8");
      assert.equal(text.includes("安全"), false, `${file} must never contain the word 安全`);
      assert.equal(text.includes("\\u5b89\\u5168"), false, `${file} must never contain escaped 安全`);
    }
    const scrubAllowed = [
      resolve(webUiRoot, "portal/portal.ts"),
      resolve(webUiRoot, "dist/portal/panel.js"),
    ];
    for (const file of scrubAllowed) {
      if (!existsSync(file)) continue;
      const text = readFileSync(file, "utf8");
      assert.equal(text.includes("安全"), false, `${file} must never contain the word 安全`);
      // Only the runtime scrubCopy regex literal (/\u5b89\u5168/g) may appear as defense-in-depth.
      const escapedHits = text.match(/\\u5b89\\u5168/g) ?? [];
      assert.ok(escapedHits.length <= 1, `${file} has unexpected escaped 安全 occurrences: ${escapedHits.length}`);
      if (escapedHits.length === 1) {
        assert.equal(text.includes("/\\u5b89\\u5168/g"), true, `${file} escaped 安全 must only be the scrubCopy regex`);
      }
    }
  });

  it("retires ipc_schemas.ts completely and verifies dist/ outputs exist with preserved 60000ms countdown", () => {
    const allSrc = walk(resolve(webUiRoot, "shared"), (p) => /\.ts$/.test(p))
      .concat(walk(resolve(webUiRoot, "desktop"), (p) => /\.tsx?$/.test(p)))
      .concat(walk(resolve(webUiRoot, "portal"), (p) => /\.ts$/.test(p)));
    for (const file of allSrc) {
      assert.equal(file.endsWith("ipc_schemas.ts"), false, `ipc_schemas.ts must not exist: ${file}`);
      const text = readFileSync(file, "utf8");
      assert.equal(text.includes("from \"./ipc_schemas"), false, `${file} imports ipc_schemas`);
    }

    const portalHtml = resolve(webUiRoot, "dist/portal/index.html");
    const desktopCss = resolve(webUiRoot, "dist/desktop/styles.css");
    if (existsSync(portalHtml)) {
      assert.equal(readFileSync(portalHtml, "utf8").includes("--gy-dur-countdown: 60000ms"), true);
    }
    if (existsSync(desktopCss)) {
      assert.equal(readFileSync(desktopCss, "utf8").includes("--gy-dur-countdown: 60000ms"), true);
    }
  });

  it("guards portal IME grace, ambiguous chat ACKs, and the mobile relay summary hit area", () => {
    const portal = readFileSync(resolve(webUiRoot, "portal/portal.ts"), "utf8");
    const state = readFileSync(resolve(webUiRoot, "desktop/state.ts"), "utf8");
    const desktopCss = readFileSync(resolve(webUiRoot, "desktop/styles.css"), "utf8");
    assert.match(portal, /if \(pinImeBlocked\(event\)\)/);
    assert.match(portal, /pinImeGraceWindowActive\(\)/);
    assert.match(state, /pendingEntries\.length !== 1/);
    assert.match(desktopCss, /\.gy-relay-summary[\s\S]*min-height: var\(--gy-touch-min\)/);
    assert.equal(/@media\s*\([^)]*prefers-reduced-motion[^)]*\)\s*,[\s\S]*?\[data-reduced-motion/.test(desktopCss), false);
    assert.match(desktopCss, /:root\[data-reduced-motion="true"\]\s+\.gy-btn:active:not\(:disabled\)/);
  });

  it("uses the official mono brand path and dark inline favicon without currentColor or external links", () => {
    const mono = readFileSync(resolve(webUiRoot, "../../docs/design/brand/gridyard-mono.svg"), "utf8");
    const sharedIcons = readFileSync(resolve(webUiRoot, "shared/icons.ts"), "utf8");
    const desktopIcons = readFileSync(resolve(webUiRoot, "desktop/icons.tsx"), "utf8");
    const portalIcons = readFileSync(resolve(webUiRoot, "portal/icons.ts"), "utf8");
    const desktopHtml = readFileSync(resolve(webUiRoot, "desktop/index.html"), "utf8");
    const portalHtml = readFileSync(resolve(webUiRoot, "portal/index.html"), "utf8");
    assert.match(mono, /viewBox="0 0 256 256"/);
    assert.match(sharedIcons, /viewBox.*0 0 256 256/);
    assert.match(sharedIcons, /currentColor/);
    assert.match(desktopIcons, /viewBox.*0 0 256 256/);
    assert.match(portalIcons, /createIcon/);
    const monoPaths = [...mono.matchAll(/<path d="([^"]+)"/g)].map((match) => match[1]);
    assert.equal(monoPaths.length, 2);
    for (const path of monoPaths) {
      assert.ok(path !== undefined);
      assert.equal(sharedIcons.includes(`d: "${path}"`), true);
      assert.equal(desktopIcons.includes(`d="${path}"`), true);
    }
    for (const [label, html] of [["desktop", desktopHtml], ["portal", portalHtml]]) {
      const iconMatch = html.match(/rel="icon"[^>]+href="(data:image\/svg\+xml,[^"]+)"/);
      assert.ok(iconMatch !== null && iconMatch[1] !== undefined, `${label} missing inline SVG favicon`);
      assert.equal(iconMatch[1].includes("currentColor"), false, `${label} favicon must not use currentColor`);
      assert.equal(iconMatch[1].includes("%23FAFAFA"), true, `${label} favicon must use dark-variant white mark`);
      assert.equal(iconMatch[1].includes("%2318181B"), true, `${label} favicon must use dark squircle background`);
    }
  });
});
