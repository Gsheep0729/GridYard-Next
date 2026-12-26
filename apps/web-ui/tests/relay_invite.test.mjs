// SPDX-License-Identifier: MIT OR Apache-2.0
// Unit tests for shared/relay_invite.ts (GYR1- compact encode/decode + QR Version 14/15-M gold sample).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { build } from "esbuild";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");
const tempDir = mkdtempSync(resolve(tmpdir(), "gy-relay-invite-"));
process.on("exit", () => {
  rmSync(tempDir, { recursive: true, force: true });
});

async function loadTs(relPath, outName) {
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

const relay = await loadTs("shared/relay_invite.ts", "relay_invite");
const qr = await loadTs("shared/qr.ts", "qr");

const SAMPLE = {
  relay_addr: "192.168.1.10:35200",
  session_id: "0123456789abcdef0123456789abcdef",
  ticket_id: "fedcba9876543210fedcba9876543210",
  role: "sender",
  expires_at_ms: "1766640060000",
  mac_hex: "a".repeat(64),
};

describe("GYR1- relay invite codec", () => {
  it("round-trips valid IPv4 and IPv6 ULA invites without padding or whitespace", () => {
    const code = relay.encodeRelayInvite(SAMPLE);
    assert.ok(code.startsWith("GYR1-"));
    assert.ok(!code.includes("="));
    assert.ok(!code.includes("+"));
    assert.ok(!code.includes("/"));
    assert.deepEqual(relay.decodeRelayInvite(`  ${code}\n`), SAMPLE);

    const joinCmd = relay.toJoinRelayCommand(relay.decodeRelayInvite(code));
    assert.deepEqual(joinCmd, {
      type: "join_relay",
      relay_addr: SAMPLE.relay_addr,
      pairing_id: SAMPLE.session_id,
      ticket_id: SAMPLE.ticket_id,
      role: SAMPLE.role,
      expires_at_ms: SAMPLE.expires_at_ms,
      mac_hex: SAMPLE.mac_hex,
    });

    const v6 = { ...SAMPLE, relay_addr: "[fd00:1234:5678:9abc:def0:1234:5678:9abc]:65535", role: "receiver" };
    const v6Code = relay.encodeRelayInvite(v6);
    assert.deepEqual(relay.decodeRelayInvite(v6Code), v6);
  });

  it("fits max-length IPv6 ULA GYR1- gold sample in QR ecc='M' without downgrading ECC", () => {
    const maxV6 = {
      relay_addr: "[fd12:3456:789a:bcde:f012:3456:789a:bcde]:65535",
      session_id: "f".repeat(32),
      ticket_id: "e".repeat(32),
      role: "receiver",
      expires_at_ms: "18446744073709551615",
      mac_hex: "d".repeat(64),
    };
    const encoded = relay.encodeRelayInvite(maxV6);
    assert.ok(encoded.length <= 412, `unexpected GYR1 length: ${encoded.length}`);
    const rendered = qr.encodeQrSvg(encoded, { ecc: "M" });
    assert.ok(rendered.svg.includes("<svg"));
    assert.ok(rendered.version <= 16, `expected QR <= v16-M, got v${rendered.version}`);
  });

  it("rejects malformed, public IP, DNS, padding, numeric timestamp, zero session, and oversized invites without echoing secrets", () => {
    const encodeRaw = (obj) => {
      const json = JSON.stringify(obj);
      return `GYR1-${Buffer.from(json, "utf8").toString("base64url")}`;
    };
    const badInputs = [
      "NOT_GYR1",
      "GYR1-bad====",
      `GYR1-${"A".repeat(1400)}`,
      encodeRaw({ ...SAMPLE, relay_addr: "8.8.8.8:35200" }),
      encodeRaw({ ...SAMPLE, relay_addr: "relay.example.com:35200" }),
      encodeRaw({ ...SAMPLE, relay_addr: "192.168.1.10:0" }),
      encodeRaw({ ...SAMPLE, session_id: "0".repeat(32) }),
      encodeRaw({ ...SAMPLE, ticket_id: "short" }),
      encodeRaw({ ...SAMPLE, role: "admin" }),
      encodeRaw({ ...SAMPLE, expires_at_ms: 1766640060000 }),
      encodeRaw({ ...SAMPLE, mac_hex: "A".repeat(64) }),
      encodeRaw({ ...SAMPLE, extra: true }),
    ];
    for (const bad of badInputs) {
      assert.throws(
        () => relay.decodeRelayInvite(bad),
        (err) => {
          assert.ok(err instanceof relay.RelayInviteFormatError);
          assert.equal(err.message, "邀请码格式无效");
          assert.ok(!err.message.includes("GYR1-"));
          assert.ok(!err.message.includes(SAMPLE.mac_hex));
          assert.ok(!err.message.includes(SAMPLE.ticket_id));
          return true;
        },
      );
    }
  });
});
