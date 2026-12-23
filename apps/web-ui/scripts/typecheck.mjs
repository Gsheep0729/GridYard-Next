// SPDX-License-Identifier: MIT OR Apache-2.0
// Runs the repository's offline TypeScript 7.0.2 compiler in strict mode on apps/web-ui.

import { spawnSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");
const repoRoot = resolve(webUiRoot, "../..");
const tscBin = resolve(repoRoot, "target/phase0/tool-installs/typescript/node_modules/.bin/tsc");

const result = spawnSync(tscBin, ["-p", resolve(webUiRoot, "tsconfig.json")], {
  stdio: "inherit",
  cwd: webUiRoot,
});

if (result.error) {
  console.error(result.error);
  process.exit(1);
}
process.exit(result.status ?? 1);
