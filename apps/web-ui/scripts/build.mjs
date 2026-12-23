// SPDX-License-Identifier: MIT OR Apache-2.0
// Builds apps/web-ui/dist/{desktop,portal}/ using esbuild and splices
// docs/design/tokens.css directly (zero manual copy drift).

import { build } from "esbuild";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");
const repoRoot = resolve(webUiRoot, "../..");

const tokensCssPath = resolve(repoRoot, "docs/design/tokens.css");
const tokensCss = readFileSync(tokensCssPath, "utf8");

function ensureDir(dir) {
  mkdirSync(dir, { recursive: true });
}

async function buildDesktop() {
  const outDir = resolve(webUiRoot, "dist/desktop");
  ensureDir(outDir);

  await build({
    entryPoints: [resolve(webUiRoot, "desktop/main.tsx")],
    bundle: true,
    format: "esm",
    platform: "browser",
    target: ["es2022"],
    outfile: resolve(outDir, "app.js"),
    minify: true,
    sourcemap: false,
    legalComments: "none",
    define: {
      "process.env.NODE_ENV": '"production"',
    },
  });

  const desktopCss = readFileSync(resolve(webUiRoot, "desktop/styles.css"), "utf8");
  const combinedCss = `${tokensCss}\n\n/* ===== Desktop App Styles ===== */\n${desktopCss}\n`;
  writeFileSync(resolve(outDir, "styles.css"), combinedCss, "utf8");

  const html = readFileSync(resolve(webUiRoot, "desktop/index.html"), "utf8");
  writeFileSync(resolve(outDir, "index.html"), html, "utf8");
}

async function buildPortal() {
  const outDir = resolve(webUiRoot, "dist/portal");
  ensureDir(outDir);

  await build({
    entryPoints: [resolve(webUiRoot, "portal/portal.ts")],
    bundle: true,
    format: "iife",
    platform: "browser",
    target: ["es2020"],
    outfile: resolve(outDir, "panel.js"),
    minify: true,
    sourcemap: false,
    legalComments: "none",
    define: {
      "process.env.NODE_ENV": '"production"',
    },
  });

  const portalCss = readFileSync(resolve(webUiRoot, "portal/styles.css"), "utf8");
  const combinedCss = `${tokensCss}\n\n/* ===== LAN Web Portal Styles ===== */\n${portalCss}\n`;
  writeFileSync(resolve(outDir, "styles.css"), combinedCss, "utf8");

  // gridyard-web-portal CSP uses `style-src 'unsafe-inline'` (no 'self') and `script-src 'self'`.
  // Inline the combined CSS into dist/portal/index.html while keeping external `/panel.js`.
  const htmlTemplate = readFileSync(resolve(webUiRoot, "portal/index.html"), "utf8");
  const inlinedHtml = htmlTemplate.replace(
    "/*__INLINE_PORTAL_CSS__*/",
    () => combinedCss,
  );
  if (inlinedHtml === htmlTemplate) {
    throw new Error("portal/index.html missing /*__INLINE_PORTAL_CSS__*/ marker");
  }
  writeFileSync(resolve(outDir, "index.html"), inlinedHtml, "utf8");
}

async function main() {
  const args = process.argv.slice(2);
  let syncPortal = false;
  let checkPortal = false;
  for (const arg of args) {
    if (arg === "--sync-portal") {
      syncPortal = true;
    } else if (arg === "--check-portal") {
      checkPortal = true;
    } else {
      throw new Error(`Unknown flag: ${arg} (expected --sync-portal or --check-portal)`);
    }
  }
  if (syncPortal && checkPortal) {
    throw new Error("Cannot combine --sync-portal and --check-portal in the same invocation.");
  }

  await buildDesktop();
  await buildPortal();

  const portalDistDir = resolve(webUiRoot, "dist/portal");
  const portalCrateSrcDir = resolve(repoRoot, "crates/gridyard-web-portal/src");
  const portalFiles = ["index.html", "panel.js"];

  if (syncPortal) {
    ensureDir(portalCrateSrcDir);
    for (const file of portalFiles) {
      const src = resolve(portalDistDir, file);
      const dst = resolve(portalCrateSrcDir, file);
      writeFileSync(dst, readFileSync(src));
    }
    console.log("Built dist/desktop and dist/portal, and synced portal assets into crates/gridyard-web-portal/src/.");
    return;
  }

  if (checkPortal) {
    const drifted = [];
    for (const file of portalFiles) {
      const src = resolve(portalDistDir, file);
      const dst = resolve(portalCrateSrcDir, file);
      let dstBuf;
      try {
        dstBuf = readFileSync(dst);
      } catch {
        drifted.push(`${file} (missing in crates/gridyard-web-portal/src/)`);
        continue;
      }
      const srcBuf = readFileSync(src);
      if (Buffer.compare(srcBuf, dstBuf) !== 0) {
        drifted.push(`${file} (dist=${srcBuf.length} B vs crate=${dstBuf.length} B)`);
      }
    }
    if (drifted.length > 0) {
      throw new Error(
        `Embedded portal assets drifted from dist/portal/: ${drifted.join(", ")}. Run: node scripts/build.mjs --sync-portal`,
      );
    }
    console.log("Built dist/desktop and dist/portal; embedded portal assets match byte-for-byte.");
    return;
  }

  console.log("Built dist/desktop and dist/portal successfully.");
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
