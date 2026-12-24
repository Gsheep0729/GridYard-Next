// SPDX-License-Identifier: MIT OR Apache-2.0
// Runs TypeScript strict checking on apps/web-ui across Linux, Windows, macOS, and CI.
// Resolution order:
//   1. TSC_BIN env override
//   2. Repo offline cache: target/phase0/tool-installs/typescript/node_modules/.bin/tsc(.cmd)
//   3. Local install:      apps/web-ui/node_modules/.bin/tsc(.cmd)
//   4. PATH lookup:        tsc(.cmd)

import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");
const repoRoot = resolve(webUiRoot, "../..");
const isWin = process.platform === "win32";
const binName = isWin ? "tsc.cmd" : "tsc";

const candidates = [
  process.env.TSC_BIN,
  resolve(repoRoot, "target/phase0/tool-installs/typescript/node_modules/.bin", binName),
  resolve(webUiRoot, "node_modules/.bin", binName),
].filter((p) => typeof p === "string" && p.length > 0);

const resolvedBin = candidates.find((p) => existsSync(p)) ?? (isWin ? "tsc.cmd" : "tsc");

const result = spawnSync(resolvedBin, ["-p", resolve(webUiRoot, "tsconfig.json")], {
  stdio: "inherit",
  cwd: webUiRoot,
  shell: isWin,
});

if (result.error) {
  console.error(
    `Failed to run TypeScript compiler (${resolvedBin}). ` +
      "Install TypeScript (e.g. npm install -g typescript@5 or typescript@7) or set TSC_BIN.",
  );
  console.error(result.error);
  process.exit(1);
}
process.exit(result.status ?? 1);
