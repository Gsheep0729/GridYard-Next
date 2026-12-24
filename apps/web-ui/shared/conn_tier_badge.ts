// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure, DOM-free Tier 0-4 connectivity metadata (DEC-004 / DEC-016) and R3 facts-vs-unknowns diagnostic model.

export type ConnTier = 0 | 1 | 2 | 3 | 4;

export interface ConnTierMeta {
  readonly tier: ConnTier | null;
  readonly shortCode: string;
  readonly label: string;
  readonly isDirect: boolean;
  readonly chatAllowed: boolean;
  readonly disabledReason: string | null;
}

export interface R3DiagnosticModel {
  readonly observedFacts: readonly string[];
  readonly unknownItems: readonly string[];
  readonly guessesAllowed: false;
}

const RELAY_CHAT_DISABLED_REASON = "当前为中继路径，按开发期路径策略在线聊天仅限直连";
const UNREACHABLE_CHAT_DISABLED_REASON =
  "当前尚未建立直连路径，在线聊天已停用；可查看历史记录或打开 R3 诊断卡片。";
const UNKNOWN_TIER_META: ConnTierMeta = {
  tier: null,
  shortCode: "未知",
  label: "路径未知",
  isDirect: false,
  chatAllowed: false,
  disabledReason: "尚未取得真实连接路径，在线聊天已停用；请等待后端路径事实。",
};

const CONN_TIER_MAP: Readonly<Record<ConnTier, ConnTierMeta>> = {
  0: {
    tier: 0,
    shortCode: "T0",
    label: "直连 · 局域网/可路由",
    isDirect: true,
    chatAllowed: true,
    disabledReason: null,
  },
  1: {
    tier: 1,
    shortCode: "T1",
    label: "直连 · 打洞",
    isDirect: true,
    chatAllowed: true,
    disabledReason: null,
  },
  2: {
    tier: 2,
    shortCode: "T2",
    label: "中继 · 临时宿主",
    isDirect: false,
    chatAllowed: false,
    disabledReason: RELAY_CHAT_DISABLED_REASON,
  },
  3: {
    tier: 3,
    shortCode: "T3",
    label: "中继 · 校内服",
    isDirect: false,
    chatAllowed: false,
    disabledReason: RELAY_CHAT_DISABLED_REASON,
  },
  4: {
    tier: 4,
    shortCode: "T4",
    label: "不可达 · 诊断",
    isDirect: false,
    chatAllowed: false,
    disabledReason: UNREACHABLE_CHAT_DISABLED_REASON,
  },
};

export function getConnTierMeta(tier: ConnTier | null): ConnTierMeta {
  return tier === null ? UNKNOWN_TIER_META : CONN_TIER_MAP[tier];
}

export function isChatAllowedForTier(tier: ConnTier | null): boolean {
  return getConnTierMeta(tier).chatAllowed;
}

function sanitizeDistinctLines(lines: readonly string[]): readonly string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of lines) {
    const trimmed = raw.trim();
    if (!trimmed || seen.has(trimmed)) {
      continue;
    }
    seen.add(trimmed);
    out.push(trimmed);
  }
  return out;
}

export function buildR3Diagnostic(
  facts: readonly string[],
  unknowns: readonly string[],
): R3DiagnosticModel {
  return {
    observedFacts: sanitizeDistinctLines(facts),
    unknownItems: sanitizeDistinctLines(unknowns),
    guessesAllowed: false,
  };
}
