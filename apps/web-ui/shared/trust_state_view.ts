// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure, DOM-free presentation mapping and fail-closed transition guard for trust_pins.json states.

export type TrustBackendState =
  | "Untrusted"
  | "Pending"
  | "Trusted"
  | "Revoked"
  | "MismatchLocked"
  | "StoreCorruptOrUnreadable";

export interface TrustStatePresentation {
  readonly state: TrustBackendState;
  readonly badgeLabel: string;
  readonly tone: "neutral" | "info" | "success" | "danger" | "warning";
  readonly requiresOutOfBandConfirm: boolean;
  readonly canDirectTrust: boolean;
  readonly canSendFiles: boolean;
  readonly canUseChatIfDirect: boolean;
  readonly allowsAutoAccept: boolean;
  readonly isFailClosed: boolean;
}

const TRUST_PRESENTATIONS: Readonly<Record<TrustBackendState, TrustStatePresentation>> = {
  Untrusted: {
    state: "Untrusted",
    badgeLabel: "未信任",
    tone: "neutral",
    requiresOutOfBandConfirm: true,
    canDirectTrust: false,
    canSendFiles: false,
    canUseChatIfDirect: false,
    allowsAutoAccept: false,
    isFailClosed: true,
  },
  Pending: {
    state: "Pending",
    badgeLabel: "待确认 · 核对指纹",
    tone: "info",
    requiresOutOfBandConfirm: true,
    canDirectTrust: false,
    canSendFiles: false,
    canUseChatIfDirect: false,
    allowsAutoAccept: false,
    isFailClosed: true,
  },
  Trusted: {
    state: "Trusted",
    badgeLabel: "已信任",
    tone: "success",
    requiresOutOfBandConfirm: false,
    canDirectTrust: false,
    canSendFiles: true,
    canUseChatIfDirect: true,
    allowsAutoAccept: false,
    isFailClosed: false,
  },
  Revoked: {
    state: "Revoked",
    badgeLabel: "已吊销",
    tone: "warning",
    requiresOutOfBandConfirm: true,
    canDirectTrust: false,
    canSendFiles: false,
    canUseChatIfDirect: false,
    allowsAutoAccept: false,
    isFailClosed: true,
  },
  MismatchLocked: {
    state: "MismatchLocked",
    badgeLabel: "指纹错配 · 已锁定",
    tone: "danger",
    requiresOutOfBandConfirm: true,
    canDirectTrust: false,
    canSendFiles: false,
    canUseChatIfDirect: false,
    allowsAutoAccept: false,
    isFailClosed: true,
  },
  StoreCorruptOrUnreadable: {
    state: "StoreCorruptOrUnreadable",
    badgeLabel: "信任库损坏 · 已锁定",
    tone: "danger",
    requiresOutOfBandConfirm: true,
    canDirectTrust: false,
    canSendFiles: false,
    canUseChatIfDirect: false,
    allowsAutoAccept: false,
    isFailClosed: true,
  },
};

export function getTrustStatePresentation(state: TrustBackendState): TrustStatePresentation {
  return TRUST_PRESENTATIONS[state];
}

export function canTransitionToTrusted(
  current: TrustBackendState,
  outOfBandConfirmed: boolean,
): { readonly allowed: boolean; readonly nextState: TrustBackendState; readonly reason: string } {
  switch (current) {
    case "MismatchLocked":
      return {
        allowed: false,
        nextState: "MismatchLocked",
        reason: "指纹错配锁定态严禁直通 Trusted，须先经带外核验解除并吊销（Revoked）后重新配对。",
      };
    case "Revoked":
      return {
        allowed: false,
        nextState: "Revoked",
        reason: "已吊销态严禁直通 Trusted，须先进入 Pending 并重新核验完整 64 位指纹。",
      };
    case "StoreCorruptOrUnreadable":
      return {
        allowed: false,
        nextState: "StoreCorruptOrUnreadable",
        reason: "信任库损坏或不可读，fail-closed 禁止写入信任记录，须先修复存储。",
      };
    case "Untrusted":
    case "Pending":
      if (outOfBandConfirmed) {
        return {
          allowed: true,
          nextState: "Trusted",
          reason: "已完成完整 64 位指纹带外核验并显式确认，允许转入 Trusted。",
        };
      }
      return {
        allowed: false,
        nextState: current,
        reason: "须先完成完整 64 位指纹带外核验并显式勾选确认。",
      };
    case "Trusted":
      return {
        allowed: true,
        nextState: "Trusted",
        reason: "当前已处于 Trusted 态（仍禁止免确认自动接收）。",
      };
  }
}

export function canSelectFanoutPeer(
  trustState: TrustBackendState,
  trustStoreReadable: boolean,
): boolean {
  return trustStoreReadable === true && trustState === "Trusted";
}

export function getFanoutBlockReason(
  trustState: TrustBackendState,
  trustStoreReadable: boolean,
): string | null {
  if (!trustStoreReadable || trustState === "StoreCorruptOrUnreadable") {
    return "配对记录不可读";
  }
  switch (trustState) {
    case "Trusted":
      return null;
    case "MismatchLocked":
      return "身份不一致已锁定";
    case "Untrusted":
    case "Pending":
    case "Revoked":
      return "未配对";
  }
}
