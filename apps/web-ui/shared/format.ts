// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure formatting and fingerprint grouping helpers shared by desktop and portal UIs.

export function formatBytes(bytesInput: string | number | bigint): string {
  let value: bigint;
  try {
    value = typeof bytesInput === "bigint" ? bytesInput : BigInt(bytesInput);
  } catch {
    return "0 B";
  }
  if (value < 0n) {
    return "0 B";
  }
  if (value < 1024n) {
    return `${value.toString()} B`;
  }
  const units = ["KiB", "MiB", "GiB", "TiB"] as const;
  let scaled = Number(value) / 1024;
  let unitIdx = 0;
  while (scaled >= 1024 && unitIdx < units.length - 1) {
    scaled /= 1024;
    unitIdx += 1;
  }
  const unit = units[unitIdx] ?? "TiB";
  return `${scaled >= 100 ? scaled.toFixed(0) : scaled >= 10 ? scaled.toFixed(1) : scaled.toFixed(2)} ${unit}`;
}

export function formatCountdownMs(remainingMs: number): string {
  const clamped = Math.max(0, Math.ceil(remainingMs / 1000));
  const mins = Math.floor(clamped / 60);
  const secs = clamped % 60;
  if (mins > 0) {
    return `${mins}:${String(secs).padStart(2, "0")}`;
  }
  return `${secs}s`;
}

export interface FingerprintCell {
  readonly text: string;
  readonly highlight: "first16" | "middle" | "last16";
}

export function formatFingerprintMatrix(hex: string): FingerprintCell[][] {
  const normalized = hex.toLowerCase();
  if (!/^[0-9a-f]{64}$/.test(normalized)) {
    return [];
  }
  const rows: FingerprintCell[][] = [];
  for (let row = 0; row < 4; row += 1) {
    const cells: FingerprintCell[] = [];
    for (let col = 0; col < 4; col += 1) {
      const idx = row * 4 + col;
      const start = idx * 4;
      const text = normalized.slice(start, start + 4);
      const highlight: FingerprintCell["highlight"] =
        row === 0 ? "first16" : row === 3 ? "last16" : "middle";
      cells.push({ text, highlight });
    }
    rows.push(cells);
  }
  return rows;
}

export function shortPeerId(peerId: string): string {
  if (peerId.length <= 16) {
    return peerId;
  }
  return `${peerId.slice(0, 8)}…${peerId.slice(-6)}`;
}

export function ratioFromDecimalStrings(done: string, total: string): number {
  try {
    const d = BigInt(done);
    const t = BigInt(total);
    if (t <= 0n || d <= 0n) {
      return 0;
    }
    if (d >= t) {
      return 1;
    }
    return Number((d * 10000n) / t) / 10000;
  } catch {
    return 0;
  }
}

export function safeTimestampLabel(utcMsStr: string): string {
  try {
    const ms = Number(BigInt(utcMsStr));
    if (!Number.isFinite(ms) || ms <= 0) {
      return "--:--";
    }
    const date = new Date(ms);
    return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}:${String(date.getSeconds()).padStart(2, "0")}`;
  } catch {
    return "--:--";
  }
}

export function encodeUploadFileName(name: string): string {
  const bytes = new TextEncoder().encode(name);
  let out = "";
  for (const b of bytes) {
    if (b >= 0x21 && b <= 0x7e && b !== 0x25 && b !== 0x2f && b !== 0x5c) {
      out += String.fromCharCode(b);
    } else {
      out += `%${b.toString(16).toUpperCase().padStart(2, "0")}`;
    }
  }
  return out;
}
