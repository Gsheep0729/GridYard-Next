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
  await buildDesktop();
  await buildPortal();
  console.log("Built dist/desktop and dist/portal successfully.");
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
