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
    badgeLabel: "未配对",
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
    badgeLabel: "配对中",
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
    badgeLabel: "已配对",
    tone: "neutral",
    requiresOutOfBandConfirm: false,
    canDirectTrust: false,
    canSendFiles: true,
    canUseChatIfDirect: true,
    allowsAutoAccept: false,
    isFailClosed: false,
  },
  Revoked: {
    state: "Revoked",
    badgeLabel: "已解除配对",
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
    badgeLabel: "身份不一致，已暂停",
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
    badgeLabel: "配对记录读不出来",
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
        reason: "身份不一致已暂停，不可直接恢复已配对状态，须先解除锁定并重新配对。",
      };
    case "Revoked":
      return {
        allowed: false,
        nextState: "Revoked",
        reason: "已解除配对状态不可直接恢复，须重新发起配对并核对设备指纹。",
      };
    case "StoreCorruptOrUnreadable":
      return {
        allowed: false,
        nextState: "StoreCorruptOrUnreadable",
        reason: "配对记录读不出来，已暂停写入新记录，请先备份并重建配对记录。",
      };
    case "Untrusted":
    case "Pending":
      if (outOfBandConfirmed) {
        return {
          allowed: true,
          nextState: "Trusted",
          reason: "已完成配对码与设备指纹核对并显式确认，允许设为已配对。",
        };
      }
      return {
        allowed: false,
        nextState: current,
        reason: "请先完成配对码与设备指纹核对并勾选确认。",
      };
    case "Trusted":
      return {
        allowed: true,
        nextState: "Trusted",
        reason: "当前已配对（仍须逐次确认接收文件）。",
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
