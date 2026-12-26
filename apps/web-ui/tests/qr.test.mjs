// SPDX-License-Identifier: MIT OR Apache-2.0
// Golden-sample unit tests for offline QR encoder wrapper (shared/qr.ts) and vendored qrcodegen.ts v1.8.0.

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");
const tempDir = mkdtempSync(resolve(tmpdir(), "gy-qr-test-"));
process.on("exit", () => {
  rmSync(tempDir, { recursive: true, force: true });
});

async function loadQr() {
  const outfile = resolve(tempDir, "qr.mjs");
  await build({
    entryPoints: [resolve(webUiRoot, "shared/qr.ts")],
    bundle: true,
    format: "esm",
    platform: "node",
    target: ["node22"],
    outfile,
    logLevel: "silent",
  });
  return import(pathToFileURL(outfile).href);
}

const qr = await loadQr();

function assertValidSinglePathQrSvg(result, expectedQuietZone = 4) {
  assert.ok(Number.isInteger(result.version) && result.version >= 1 && result.version <= 40);
  assert.equal(result.modules, 17 + result.version * 4);
  const total = result.modules + expectedQuietZone * 2;
  const re = new RegExp(
    `^<svg xmlns="http://www\\.w3\\.org/2000/svg" viewBox="0 0 ${total} ${total}" role="img" shape-rendering="crispEdges"><path d="([^"]+)" fill="currentColor"/></svg>$`,
  );
  const match = result.svg.match(re);
  assert.ok(match !== null && match[1] !== undefined, `unexpected SVG structure: ${result.svg.slice(0, 160)}`);
  assert.equal(result.svg.includes("style="), false);
  assert.equal(result.svg.includes("<image"), false);
  assert.equal(result.svg.includes("href="), false);
  assert.ok(match[1].startsWith(`M${expectedQuietZone},${expectedQuietZone}h7v1h-7z`), "top-left finder top row missing");
}

describe("offline QR encoder (B10 qrcodegen.ts v1.8.0 + shared/qr.ts)", () => {
  it("encodes longest LAN HTTPS portal URLs deterministically into single-path SVG", () => {
    const ipv6Url = "https://[fd12:3456:789a:bcde:0123:4567:89ab:cdef]:65535/";
    const ipv4Url = "https://192.168.100.254:8443/";
    const r6a = qr.encodePortalQrSvg(ipv6Url);
    const r6b = qr.encodePortalQrSvg(ipv6Url);
    const r4 = qr.encodePortalQrSvg(ipv4Url);

    assertValidSinglePathQrSvg(r6a, 4);
    assert.deepEqual(r6a, r6b);
    assertValidSinglePathQrSvg(r4, 4);
  });

  it("encodes longest 230-char GY1- connect card in Alphanumeric mode within version 9 at EC-M", () => {
    const alphabet = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    const maxCard = `GY1-${alphabet.repeat(7)}01`;
    assert.equal(maxCard.length, 230);
    const res = qr.encodeQrSvg(maxCard, { ecc: "M", quietZone: 4 });
    assertValidSinglePathQrSvg(res, 4);
    assert.ok(res.version <= 9, `expected version <= 9 for 230-char GY1- card, got ${res.version}`);
    assert.deepEqual(res, qr.encodeQrSvg(maxCard));
  });

  it("rejects plaintext http:// and malformed portal URLs", () => {
    const rejected = [
      "http://192.168.1.10:8080/",
      "HTTP://192.168.1.10:8080/",
      "http://[::1]:8080/",
      "https://",
      "https://user:pass@192.168.1.10:8443/",
      "javascript:alert(1)",
      "",
      "https://192.168.1.10:8443/ ",
      " https://192.168.1.10:8443/",
      "https://192.168.1.10:8443/\n",
    ];
    for (const bad of rejected) {
      assert.throws(() => qr.encodePortalQrSvg(bad), `expected portal QR to reject ${JSON.stringify(bad)}`);
    }
  });

  it("supports all ECC levels and valid quietZone values while rejecting invalid inputs", () => {
    for (const ecc of ["L", "M", "Q", "H"]) {
      const r = qr.encodeQrSvg("GY1-0123456789", { ecc, quietZone: 2 });
      assertValidSinglePathQrSvg(r, 2);
    }
    const qz0 = qr.encodeQrSvg("GY1-0123456789", { quietZone: 0 });
    assertValidSinglePathQrSvg(qz0, 0);

    assert.throws(() => qr.encodeQrSvg(""));
    assert.throws(() => qr.encodeQrSvg("ok", { quietZone: -1 }));
    assert.throws(() => qr.encodeQrSvg("ok", { quietZone: 1.5 }));
    assert.throws(() => qr.encodeQrSvg("ok", { quietZone: 33 }));
  });

  it("preserves MIT license header in vendored qrcodegen.ts", () => {
    const vendorSrc = readFileSync(resolve(webUiRoot, "shared/vendor/qrcodegen.ts"), "utf8");
    assert.equal(vendorSrc.includes("Copyright (c) Project Nayuki. (MIT License)"), true);
    assert.equal(vendorSrc.includes("Permission is hereby granted, free of charge"), true);
    assert.equal(vendorSrc.includes("v1.8.0"), true);
  });
});
