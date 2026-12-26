// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure MiB / GiB conversion helpers for resume_quota_bytes preference input (zero DTO changes).

import { isDecimalU64 } from "../../shared/schemas.js";

export type QuotaUnit = "MiB" | "GiB";

export const MIB_BYTES = 1_048_576n;
export const GIB_BYTES = 1_073_741_824n;
export const MAX_QUOTA_GIB = 1_048_576n; // 1 PiB cap
export const MAX_QUOTA_MIB = MAX_QUOTA_GIB * 1024n;
export const QUOTA_UNALIGNED_HINT = "原值非整倍数，保存后将按当前单位取整";
const MAX_U64 = 18446744073709551615n;

export interface QuotaInputValue {
  readonly amount: string;
  readonly unit: QuotaUnit;
  readonly exact: boolean;
}

export type QuotaConvertResult =
  | { readonly ok: true; readonly bytes: string }
  | { readonly ok: false; readonly error: string };

export function bytesToQuotaInput(bytesStr: string): QuotaInputValue {
  if (!isDecimalU64(bytesStr)) {
    return { amount: "0", unit: "GiB", exact: false };
  }
  const n = BigInt(bytesStr);
  if (n === 0n) {
    return { amount: "0", unit: "GiB", exact: true };
  }
  if (n >= GIB_BYTES && n % GIB_BYTES === 0n) {
    return { amount: (n / GIB_BYTES).toString(), unit: "GiB", exact: true };
  }
  if (n >= MIB_BYTES && n % MIB_BYTES === 0n) {
    return { amount: (n / MIB_BYTES).toString(), unit: "MiB", exact: true };
  }
  const rounded = (n + MIB_BYTES / 2n) / MIB_BYTES;
  const clamped = rounded < 1n ? 1n : rounded;
  return { amount: clamped.toString(), unit: "MiB", exact: false };
}

export function isQuotaInputUnaligned(bytesStr: string): boolean {
  return !bytesToQuotaInput(bytesStr).exact;
}

export function quotaInputToBytes(amountStr: string, unit: QuotaUnit): QuotaConvertResult {
  const trimmed = amountStr.trim();
  if (trimmed.length === 0 || !/^\d+$/.test(trimmed)) {
    return { ok: false, error: "续传配额须为非负整数（不支持小数或符号）" };
  }
  const value = BigInt(trimmed);
  const maxForUnit = unit === "GiB" ? MAX_QUOTA_GIB : MAX_QUOTA_MIB;
  if (value > maxForUnit) {
    return {
      ok: false,
      error: unit === "GiB" ? "续传配额不能超过 1048576 GiB" : "续传配额不能超过 1073741824 MiB",
    };
  }
  const scale = unit === "GiB" ? GIB_BYTES : MIB_BYTES;
  const bytesBig = value * scale;
  if (bytesBig > MAX_U64) {
    return { ok: false, error: "续传配额数值超出支持范围" };
  }
  const bytes = bytesBig.toString();
  if (!isDecimalU64(bytes)) {
    return { ok: false, error: "续传配额数值无效" };
  }
  return { ok: true, bytes };
}
