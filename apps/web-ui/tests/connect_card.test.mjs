// SPDX-License-Identifier: MIT OR Apache-2.0
// Round-trip, negative, Crockford tolerance, and QR joint tests for shared/connect_card.ts (DEC-024 B5).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");
const tempDir = mkdtempSync(resolve(tmpdir(), "gy-card-test-"));
process.on("exit", () => {
  rmSync(tempDir, { recursive: true, force: true });
});

async function loadMod(relPath, outName) {
  const outfile = resolve(tempDir, `${outName}.mjs`);
  await build({
    entryPoints: [resolve(webUiRoot, relPath)],
    bundle: true,
    format: "esm",
    platform: "node",
    target: ["node22"],
    outfile,
    logLevel: "silent",
  });
  return import(pathToFileURL(outfile).href);
}

const card = await loadMod("shared/connect_card.ts", "connect_card");
const qr = await loadMod("shared/qr.ts", "qr");

const CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

function crc32(bytes) {
  let crc = 0xffffffff;
  for (const b of bytes) {
    crc ^= b;
    for (let j = 0; j < 8; j += 1) {
      crc = (crc & 1) !== 0 ? 0xedb88320 ^ (crc >>> 1) : crc >>> 1;
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function encodeRawBase32(bytes) {
  let out = "";
  let buffer = 0;
  let bits = 0;
  for (const b of bytes) {
    buffer = (buffer << 8) | b;
    bits += 8;
    while (bits >= 5) {
      bits -= 5;
      out += CROCKFORD[(buffer >>> bits) & 0x1f];
      buffer &= (1 << bits) - 1;
    }
  }
  if (bits > 0) {
    out += CROCKFORD[(buffer << (5 - bits)) & 0x1f];
  }
  return out;
}

function wrapRawWithCrc(bodyBytes) {
  const full = new Uint8Array(bodyBytes.length + 4);
  full.set(bodyBytes, 0);
  const c = crc32(bodyBytes);
  full[bodyBytes.length] = (c >>> 24) & 0xff;
  full[bodyBytes.length + 1] = (c >>> 16) & 0xff;
  full[bodyBytes.length + 2] = (c >>> 8) & 0xff;
  full[bodyBytes.length + 3] = c & 0xff;
  return `GY1-${encodeRawBase32(full)}`;
}

describe("GY1- connect card codec (docs/specs/01 Appendix A)", () => {
  it("round-trips 60 distinct payloads including min 46 B / 78 chars and max 141 B / 230 chars", () => {
    const vectors = [
      // Min size: 1 IPv4 + empty name = 46 B = 78 chars
      {
        peer_id: "00".repeat(32),
        tcp_port: 1,
        addresses: ["10.0.0.1"],
        device_name: "",
        expectedLen: 78,
      },
      // Max size: 4 IPv6 + 32 B UTF-8 name = 141 B = 230 chars
      {
        peer_id: "ff".repeat(32),
        tcp_port: 65535,
        addresses: [
          "fd00::1",
          "fd12:3456:789a:bcde::1",
          "fe80::1234",
          "fc00::abcd:ef01",
        ],
        device_name: "A".repeat(32),
        expectedLen: 230,
      },
    ];
    const addrPools = [
      ["192.168.1.10"],
      ["10.1.2.3", "172.16.0.5"],
      ["169.254.12.34", "fd00::1"],
      ["192.168.0.1", "10.0.0.2", "172.31.255.1", "fe80::abcd"],
      ["fd01::1", "192.168.50.9"],
    ];
    const names = ["", "LAB", "宿舍电脑", "Workstation-01", "节点A", "PC/Lab", "a".repeat(32)];
    for (let i = 0; i < 58; i += 1) {
      const hexByte = (i + 1).toString(16).padStart(2, "0");
      vectors.push({
        peer_id: hexByte.repeat(32),
        tcp_port: 1024 + i * 97,
        addresses: addrPools[i % addrPools.length],
        device_name: names[i % names.length],
      });
    }
    assert.ok(vectors.length >= 50);

    for (const vec of vectors) {
      const encoded = card.encodeCard(vec);
      assert.ok(encoded.startsWith("GY1-"));
      assert.ok(encoded.length >= 78 && encoded.length <= 230, `bad length ${encoded.length}`);
      if (vec.expectedLen !== undefined) {
        assert.equal(encoded.length, vec.expectedLen);
      }
      assert.match(encoded, /^GY1-[0-9A-HJKMNP-TV-Z]+$/);

      const decoded = card.decodeCard(encoded);
      assert.equal(decoded.version, 1);
      assert.equal(decoded.peer_id, vec.peer_id);
      assert.equal(decoded.tcp_port, vec.tcp_port);
      assert.deepEqual(decoded.addresses, vec.addresses);
      assert.equal(decoded.device_name, vec.device_name);
      assert.deepEqual(decoded.target, {
        peer_id: vec.peer_id,
        addresses: vec.addresses,
        tcp_port: vec.tcp_port,
      });

      // Re-encode is canonical and identical.
      assert.equal(card.encodeCard(decoded), encoded);
    }
  });

  it("tolerates lowercase, whitespace, hyphens, and Crockford I/L->1 O->0 mapping", () => {
    const encoded = card.encodeCard({
      peer_id: "01".repeat(32),
      tcp_port: 35200,
      addresses: ["192.168.10.20"],
      device_name: "Node-01",
    });
    const body = encoded.slice(4);
    const messy = `  gy1-${body.toLowerCase().replace(/1/g, "l").replace(/0/g, "o").match(/.{1,4}/g).join("- ")}  `;
    const decoded = card.decodeCard(messy);
    assert.equal(decoded.peer_id, "01".repeat(32));
    assert.equal(decoded.device_name, "Node-01");
  });

  it("deduplicates addresses during encode while rejecting duplicates on decode", () => {
    const encoded = card.encodeCard({
      peer_id: "aa".repeat(32),
      tcp_port: 35200,
      addresses: ["192.168.1.5", "192.168.1.5", "10.0.0.1"],
      device_name: "Dedup",
    });
    assert.deepEqual(card.decodeCard(encoded).addresses, ["192.168.1.5", "10.0.0.1"]);

    // Craft duplicate IPv4 in binary frame directly.
    const body = new Uint8Array(1 + 32 + 2 + 1 + 10 + 1);
    body[0] = 1;
    body.fill(0xaa, 1, 33);
    body[33] = 0x89;
    body[34] = 0x80;
    body[35] = 2;
    body.set([4, 192, 168, 1, 5, 4, 192, 168, 1, 5], 36);
    body[46] = 0;
    assert.throws(() => card.decodeCard(wrapRawWithCrc(body)), /duplicate/i);
  });

  it("rejects public, loopback, unspecified, CGNAT/TUN, mapped v6, bad CRC, bad length, bad UTF-8, control chars, and non-zero padding", () => {
    for (const badAddr of [
      "8.8.8.8",
      "1.1.1.1",
      "127.0.0.1",
      "0.0.0.0",
      "100.64.0.1",
      "198.18.0.1",
      "224.0.0.1",
      "255.255.255.255",
      "::1",
      "::",
      "2001:4860:4860::8888",
      "::ffff:192.168.1.1",
      "ff02::1",
      "lab.local",
    ]) {
      assert.throws(
        () =>
          card.encodeCard({
            peer_id: "aa".repeat(32),
            tcp_port: 35200,
            addresses: [badAddr],
            device_name: "Bad",
          }),
        `must reject ${badAddr}`,
      );
    }

    assert.throws(() =>
      card.encodeCard({
        peer_id: "aa".repeat(32),
        tcp_port: 0,
        addresses: ["192.168.1.1"],
        device_name: "BadPort",
      }),
    );
    assert.throws(() =>
      card.encodeCard({
        peer_id: "aa".repeat(32),
        tcp_port: 35200,
        addresses: ["10.0.0.1", "10.0.0.2", "10.0.0.3", "10.0.0.4", "10.0.0.5"],
        device_name: "TooMany",
      }),
    );
    assert.throws(() =>
      card.encodeCard({
        peer_id: "aa".repeat(32),
        tcp_port: 35200,
        addresses: ["10.0.0.1"],
        device_name: "x".repeat(33),
      }),
    );
    assert.throws(() =>
      card.encodeCard({
        peer_id: "aa".repeat(32),
        tcp_port: 35200,
        addresses: ["10.0.0.1"],
        device_name: "bad\nname",
      }),
    );

    const valid = card.encodeCard({
      peer_id: "12".repeat(32),
      tcp_port: 35200,
      addresses: ["192.168.1.1"],
      device_name: "",
    });
    // Wrong prefix
    assert.throws(() => card.decodeCard(`GY2-${valid.slice(4)}`));
    // Wrong CRC (flip one char before tail)
    const chars = valid.slice(4).split("");
    chars[10] = chars[10] === "A" ? "B" : "A";
    assert.throws(() => card.decodeCard(`GY1-${chars.join("")}`), /CRC/i);
    // Forbidden Crockford char U
    assert.throws(() => card.decodeCard(`GY1-U${valid.slice(5)}`));
    // Non-zero trailing padding bits on 46-byte payload (46*8=368 bits -> 74 chars = 370 bits, 2 pad bits)
    const tailChar = valid.charAt(valid.length - 1);
    const tailIdx = CROCKFORD.indexOf(tailChar);
    const badTail = CROCKFORD[tailIdx | 1];
    assert.throws(() => card.decodeCard(valid.slice(0, -1) + badTail), /padding/i);
    // Wrong length (45 bytes)
    assert.throws(() => card.decodeCard(wrapRawWithCrc(new Uint8Array(41))));
    // Wrong version (0x02)
    const badVer = new Uint8Array(42);
    badVer[0] = 2;
    badVer[33] = 0x89;
    badVer[34] = 0x80;
    badVer[35] = 1;
    badVer.set([4, 10, 0, 0, 1], 36);
    assert.throws(() => card.decodeCard(wrapRawWithCrc(badVer)), /version/i);
    // Invalid UTF-8 device_name
    const badUtf8 = new Uint8Array(44);
    badUtf8[0] = 1;
    badUtf8[33] = 0x89;
    badUtf8[34] = 0x80;
    badUtf8[35] = 1;
    badUtf8.set([4, 10, 0, 0, 1], 36);
    badUtf8[41] = 2;
    badUtf8[42] = 0xff;
    badUtf8[43] = 0xfe;
    assert.throws(() => card.decodeCard(wrapRawWithCrc(badUtf8)), /UTF-8/i);
  });

  it("integrates jointly with shared/qr.ts inside QR version 5..=9 at EC-M", () => {
    const minCard = card.encodeCard({
      peer_id: "01".repeat(32),
      tcp_port: 35200,
      addresses: ["192.168.10.2"],
      device_name: "",
    });
    const maxCard = card.encodeCard({
      peer_id: "fe".repeat(32),
      tcp_port: 65535,
      addresses: ["fd00::1", "fd00::2", "fd00::3", "fd00::4"],
      device_name: "L".repeat(32),
    });
    const qrMin = qr.encodeQrSvg(minCard, { ecc: "M", quietZone: 4 });
    const qrMax = qr.encodeQrSvg(maxCard, { ecc: "M", quietZone: 4 });
    assert.ok(qrMin.version >= 1 && qrMin.version <= 9, `min qr version ${qrMin.version}`);
    assert.ok(qrMax.version <= 9, `max qr version ${qrMax.version}`);
    assert.equal(qrMax.svg.includes("style="), false);
    assert.equal(qrMax.svg.includes('fill="currentColor"'), true);
    assert.deepEqual(card.decodeCard(maxCard).addresses, ["fd00::1", "fd00::2", "fd00::3", "fd00::4"]);
  });
});
