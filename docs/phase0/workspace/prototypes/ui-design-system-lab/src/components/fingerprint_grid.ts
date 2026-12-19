// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure, DOM-free 64-char lowercase hex DER SHA-256 fingerprint validation, grouping, and diff matrix.

export const FINGERPRINT_HEX_LENGTH = 64;
export const FINGERPRINT_GROUP_SIZE = 4;
export const FINGERPRINT_GROUP_COUNT = 16;

const FINGERPRINT_HEX_RE = /^[0-9a-f]{64}$/;

export interface FingerprintCell {
  readonly index: number;
  readonly row: number;
  readonly col: number;
  readonly value: string;
  readonly comparedValue: string | null;
  readonly isDiff: boolean;
}

export interface FingerprintDiffResult {
  readonly valid: boolean;
  readonly error: string | null;
  readonly primaryGroups: readonly string[];
  readonly compareGroups: readonly string[];
  readonly cells: readonly FingerprintCell[];
  readonly diffCount: number;
  readonly diffMask: readonly boolean[];
}

export function isValidFingerprintHex(hex: string): boolean {
  return FINGERPRINT_HEX_RE.test(hex);
}

export function splitFingerprintGroups(hex: string): readonly string[] {
  if (!isValidFingerprintHex(hex)) {
    return [];
  }
  const groups: string[] = [];
  for (let i = 0; i < FINGERPRINT_HEX_LENGTH; i += FINGERPRINT_GROUP_SIZE) {
    groups.push(hex.slice(i, i + FINGERPRINT_GROUP_SIZE));
  }
  return groups;
}

export function diffFingerprints(
  primaryHex: string,
  compareHex?: string | null,
): FingerprintDiffResult {
  if (!isValidFingerprintHex(primaryHex)) {
    return {
      valid: false,
      error: "主指纹格式非法：须为 64 位小写 hex",
      primaryGroups: [],
      compareGroups: [],
      cells: [],
      diffCount: 0,
      diffMask: [],
    };
  }
  const primaryGroups = splitFingerprintGroups(primaryHex);
  const hasCompare = compareHex !== undefined && compareHex !== null && compareHex.length > 0;
  let compareGroups: readonly string[] = [];
  if (hasCompare) {
    if (!isValidFingerprintHex(compareHex)) {
      return {
        valid: false,
        error: "对比指纹格式非法：须为 64 位小写 hex",
        primaryGroups,
        compareGroups: [],
        cells: [],
        diffCount: 0,
        diffMask: [],
      };
    }
    compareGroups = splitFingerprintGroups(compareHex);
  }

  const cells: FingerprintCell[] = [];
  const diffMask: boolean[] = [];
  let diffCount = 0;

  for (let index = 0; index < FINGERPRINT_GROUP_COUNT; index += 1) {
    const value = primaryGroups[index] ?? "";
    const comparedValue = hasCompare ? (compareGroups[index] ?? "") : null;
    const isDiff = comparedValue !== null && value !== comparedValue;
    if (isDiff) {
      diffCount += 1;
    }
    diffMask.push(isDiff);
    cells.push({
      index,
      row: Math.floor(index / FINGERPRINT_GROUP_SIZE),
      col: index % FINGERPRINT_GROUP_SIZE,
      value,
      comparedValue,
      isDiff,
    });
  }

  return {
    valid: true,
    error: null,
    primaryGroups,
    compareGroups,
    cells,
    diffCount,
    diffMask,
  };
}
