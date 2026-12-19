// SPDX-License-Identifier: MIT OR Apache-2.0
// Static offline fixtures and canonical metadata aligned with DEC-004, DEC-006, DEC-016 and 03-screens spec.

import {
  getConnTierMeta,
  isChatAllowedForTier,
  type ConnTier,
} from "./components/conn_tier_badge.js";
import { splitFingerprintGroups } from "./components/fingerprint_grid.js";
import { getTrustStatePresentation } from "./components/trust_state_view.js";
import type { IconName } from "./icons.js";

export { splitFingerprintGroups };

export type ViewId = "radar" | "queue" | "trust" | "web" | "diag" | "settings";
export type ThemeMode = "light" | "dark";
export type AppearancePref = "system" | "light" | "dark";
export type MaterialTier = "glass" | "balanced" | "solid";
export type ViewportMode = "desktop" | "mobile";
export type PathPresetId = "t0-lan" | "t0-ipv6" | "t1-holepunch" | "t2-peer" | "t3-server" | "t4-exhausted";
export type QueueScenarioId = "normal" | "partial-fail" | "same-mtime" | "corrupted-meta" | "unsupported-fs";
export type TrustState = "Untrusted" | "Pending" | "Trusted" | "Revoked" | "MismatchLocked";
export type DiagScenarioId = "O1" | "O3" | "O4" | "O5";
export type DiskStateId = "atomic-ok" | "low-space" | "unsupported-fs";
export type EgressPolicy = "block" | "prompt" | "allow-marked";

export interface NavItem {
  readonly id: ViewId;
  readonly label: string;
  readonly shortLabel: string;
  readonly icon: IconName;
}

export const NAV_ITEMS: readonly NavItem[] = [
  { id: "radar", label: "设备雷达", shortLabel: "设备雷达", icon: "radar" },
  { id: "queue", label: "传输队列", shortLabel: "传输队列", icon: "queue" },
  { id: "trust", label: "信任配对", shortLabel: "信任配对", icon: "shield-check" },
  { id: "web", label: "Web 门户", shortLabel: "Web 门户", icon: "globe" },
  { id: "diag", label: "R3 诊断", shortLabel: "R3 诊断", icon: "diag" },
  { id: "settings", label: "设置与备份", shortLabel: "设置与备份", icon: "settings" },
];

export interface PathMeta {
  readonly id: PathPresetId;
  readonly tier: ConnTier;
  readonly shortTab: string;
  readonly badgeLabel: string;
  readonly icon: IconName;
  readonly toneClass: "direct" | "holepunch" | "relay" | "server-relay" | "unknown";
  readonly transportDesc: string;
  readonly egressLabel: string;
  readonly egressUnknown: boolean;
  readonly chatAllowed: boolean;
  readonly chatLockCopy: string;
  readonly fileHint: string;
  readonly relayQuota: string;
  readonly peerNote?: string;
}

export const DEC016_RELAY_COPY = getConnTierMeta(2).disabledReason ?? "";
export const DEC016_UNREACHABLE_COPY = getConnTierMeta(4).disabledReason ?? "";

export const PATH_PRESETS: Readonly<Record<PathPresetId, PathMeta>> = {
  "t0-lan": {
    id: "t0-lan",
    tier: 0,
    shortTab: "T0 局域网",
    badgeLabel: "直连 · 局域网",
    icon: "tier-direct",
    toneClass: "direct",
    transportDesc: "TCP + TLS 1.3 + yamux",
    egressLabel: "同子网 LAN（不出校）",
    egressUnknown: false,
    chatAllowed: isChatAllowedForTier(0),
    chatLockCopy: "",
    fileHint: "局域网直传，经对方接收确认后原子落盘。",
    relayQuota: "—（直连未启用中继）",
  },
  "t0-ipv6": {
    id: "t0-ipv6",
    tier: 0,
    shortTab: "T0 IPv6",
    badgeLabel: "直连 · 可路由",
    icon: "tier-routed",
    toneClass: "direct",
    transportDesc: "IPv6 单播 + QUIC",
    egressLabel: "全局 IPv6（留域待核实）",
    egressUnknown: true,
    chatAllowed: isChatAllowedForTier(0),
    chatLockCopy: "",
    fileHint: "直连可用；因全局 IPv6 无法仅靠前缀证明不出校，受未知留域路径策略约束。",
    relayQuota: "—（直连未启用中继）",
  },
  "t1-holepunch": {
    id: "t1-holepunch",
    tier: 1,
    shortTab: "T1 打洞直连",
    badgeLabel: "直连 · 打洞",
    icon: "tier-holepunch",
    toneClass: "holepunch",
    transportDesc: "DCUtR 协同打洞 + QUIC",
    egressLabel: "校内跨网段直连",
    egressUnknown: false,
    chatAllowed: isChatAllowedForTier(1),
    chatLockCopy: "",
    fileHint: "探测预算 ≤32 pkt/s、≤3s 收敛后已建立端到端直连。",
    relayQuota: "—（直连未启用中继）",
  },
  "t2-peer": {
    id: "t2-peer",
    tier: 2,
    shortTab: "T2 Peer Relay",
    badgeLabel: "中继 · 临时宿主",
    icon: "tier-relay",
    toneClass: "relay",
    transportDesc: "单层 E2E TLS 1.3（经授权宿主）",
    egressLabel: "经校内临时宿主转发（零落盘）",
    egressUnknown: false,
    chatAllowed: isChatAllowedForTier(2),
    chatLockCopy: DEC016_RELAY_COPY,
    fileHint: "经临时中继发送文件（限速 / 零落盘）",
    relayQuota: "配额 512 MiB · TTL 30 分钟",
    peerNote: "仅当存在双方均可 TCP 触达且由其使用者显式授权开启【临时中继宿主】的节点时可用。",
  },
  "t3-server": {
    id: "t3-server",
    tier: 3,
    shortTab: "T3 Server Relay",
    badgeLabel: "中继 · 校内服",
    icon: "tier-server",
    toneClass: "server-relay",
    transportDesc: "TCP / WSS 443 · 双角色票据",
    egressLabel: "经 gridyard-server 透传密文",
    egressUnknown: false,
    chatAllowed: isChatAllowedForTier(3),
    chatLockCopy: DEC016_RELAY_COPY,
    fileHint: "经校内服中继发送文件（双角色票据 / 密文透传）",
    relayQuota: "配额 2 GiB · TTL 60 分钟",
  },
  "t4-exhausted": {
    id: "t4-exhausted",
    tier: 4,
    shortTab: "T4 耗尽",
    badgeLabel: "不可达 · 诊断",
    icon: "tier-unreachable",
    toneClass: "unknown",
    transportDesc: "无可达通道（已耗尽 Tier 0–3）",
    egressLabel: "无法判定",
    egressUnknown: true,
    chatAllowed: isChatAllowedForTier(4),
    chatLockCopy: DEC016_UNREACHABLE_COPY,
    fileHint: "当前无可达传输路径，请打开 R3 诊断卡片查看已观测事实与未知项。",
    relayQuota: "无可用中继宿主或校内服",
  },
};

export const PATH_ORDER: readonly PathPresetId[] = [
  "t0-lan",
  "t0-ipv6",
  "t1-holepunch",
  "t2-peer",
  "t3-server",
  "t4-exhausted",
];

export interface PeerDevice {
  readonly id: string;
  readonly name: string;
  readonly roleLabel: string;
  readonly address: string;
  readonly deviceIcon: IconName;
  readonly defaultPath: PathPresetId;
  readonly trustState: TrustState;
  readonly dropAllowed: boolean;
  readonly dropBlockReason?: string;
}

export const PEER_DEVICES: readonly PeerDevice[] = [
  {
    id: "lab-pc-04",
    name: "实验室台式机-04",
    roleLabel: "有线 · 实验室 302",
    address: "10.24.18.42:49200",
    deviceIcon: "monitor",
    defaultPath: "t0-lan",
    trustState: "Trusted",
    dropAllowed: true,
  },
  {
    id: "laptop-a2",
    name: "教学楼笔记本-A2",
    roleLabel: "无线 · 二教 4F",
    address: "2001:db8:cafe:12::a2",
    deviceIcon: "laptop",
    defaultPath: "t0-ipv6",
    trustState: "Trusted",
    dropAllowed: true,
  },
  {
    id: "dorm-mac-09",
    name: "宿舍工作机-09",
    roleLabel: "跨 VLAN · 北区",
    address: "10.24.71.109:49200",
    deviceIcon: "laptop",
    defaultPath: "t1-holepunch",
    trustState: "Pending",
    dropAllowed: false,
    dropBlockReason: "尚未完成 64 位指纹核验确认（Pending）",
  },
  {
    id: "relay-host-s1",
    name: "有线助教机-S1",
    roleLabel: "临时宿主中继可达",
    address: "经宿主 10.24.18.10",
    deviceIcon: "server",
    defaultPath: "t2-peer",
    trustState: "Trusted",
    dropAllowed: true,
  },
  {
    id: "archive-node-03",
    name: "教研归档机-03",
    roleLabel: "信任已锁定",
    address: "10.24.99.31:49200",
    deviceIcon: "monitor",
    defaultPath: "t3-server",
    trustState: "MismatchLocked",
    dropAllowed: false,
    dropBlockReason: "信任状态已锁定（MismatchLocked），禁止投放与传输",
  },
];

export interface BatchFileItem {
  readonly id: string;
  readonly name: string;
  readonly sizeLabel: string;
  readonly status: "saved" | "failed" | "incomplete";
  readonly detail: string;
  readonly progress: number;
}

export const BATCH_10_FILES: readonly BatchFileItem[] = [
  { id: "f1", name: "01_raw.csv", sizeLabel: "320 MiB", status: "saved", detail: "已保存（同名避让，另存为 01_raw (1).csv）", progress: 1 },
  { id: "f2", name: "02_meta.json", sizeLabel: "12 KiB", status: "saved", detail: "已原子发布并校验", progress: 1 },
  { id: "f3", name: "03_calibration.bin", sizeLabel: "410 MiB", status: "saved", detail: "已原子发布并校验", progress: 1 },
  { id: "f4", name: "04_summary.pdf", sizeLabel: "4.8 MiB", status: "saved", detail: "已原子发布并校验", progress: 1 },
  { id: "f5", name: "05_notes.md", sizeLabel: "28 KiB", status: "saved", detail: "已原子发布并校验", progress: 1 },
  { id: "f6", name: "06_weights.bin", sizeLabel: "1.20 GiB", status: "failed", detail: "失败：源文件已变更（manifest_mismatch）· .part 已清理 ≤500ms", progress: 0.42 },
  { id: "f7", name: "07_log.txt", sizeLabel: "86 MiB", status: "incomplete", detail: "未完成（待处理 / 已中止）", progress: 0.18 },
  { id: "f8", name: "08_spectrum.npy", sizeLabel: "540 MiB", status: "incomplete", detail: "未完成（排队中）", progress: 0 },
  { id: "f9", name: "09_frames.tar", sizeLabel: "620 MiB", status: "incomplete", detail: "未完成（排队中）", progress: 0 },
  { id: "f10", name: "10_checksums.txt", sizeLabel: "4 KiB", status: "incomplete", detail: "未完成（排队中）", progress: 0 },
];

export interface StageStep {
  readonly stage: 1 | 2 | 3 | 4;
  readonly label: string;
  readonly senderCopy: string;
  readonly progress: number;
}

export const FOUR_STAGE_STEPS: readonly StageStep[] = [
  { stage: 1, label: "① 请求受理", senderCopy: "对方已受理，准备发送", progress: 0.12 },
  { stage: 2, label: "② 写缓冲与排空", senderCopy: "正在传输（已发出 64.2%，未完成前不写入正式目录）", progress: 0.642 },
  { stage: 3, label: "③ 逐文件原子发布", senderCopy: "对方已保存 1 / 1 个文件（等待整单确认帧）", progress: 0.94 },
  { stage: 4, label: "④ 整单确认", senderCopy: "对方已完整保存", progress: 1 },
];

// Canonical 64-char lowercase hex DER SHA-256 test vectors (zero truncation!).
export const FP_PINNED_HEX = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
export const FP_MISMATCH_HEX = "9f86d081884c7d659a2feaa0c55ad015c7424f1b2b0b822cd15d6c15b0f0e91a";
export const FP_WEB_CERT_HEX = "4b227777d4dd1fc61c6f884f48641d02b4d121d3fd328cb08b5531fcacdabf8a";
export const DEMO_WEB_PIN = "482910";

export interface TrustMeta {
  readonly state: TrustState;
  readonly backendState: string;
  readonly label: string;
  readonly icon: IconName;
  readonly toneClass: "unknown" | "accent" | "direct" | "warning" | "danger";
  readonly summary: string;
}

export const TRUST_STATES: readonly TrustState[] = [
  "Untrusted",
  "Pending",
  "Trusted",
  "Revoked",
  "MismatchLocked",
];

export const TRUST_META: Readonly<Record<TrustState, TrustMeta>> = {
  Untrusted: {
    state: "Untrusted",
    backendState: "NotPaired",
    label: getTrustStatePresentation("Untrusted").badgeLabel,
    icon: "shield",
    toneClass: "unknown",
    summary: "尚未与该设备核对指纹。不允许免确认接收、业务文件或直连聊天。",
  },
  Pending: {
    state: "Pending",
    backendState: "NotPaired（核对中）",
    label: getTrustStatePresentation("Pending").badgeLabel,
    icon: "shield-clock",
    toneClass: "accent",
    summary: "请在对方设备或证书详情中逐行比对全部 64 位小写 hex 指纹并手动勾选确认。",
  },
  Trusted: {
    state: "Trusted",
    backendState: "TrustedMatch",
    label: getTrustStatePresentation("Trusted").badgeLabel,
    icon: "shield-check",
    toneClass: "direct",
    summary: "握手公钥与本地钉扎指纹完全一致。允许发起/接收文件（仍须接收确认）与直连聊天。",
  },
  Revoked: {
    state: "Revoked",
    backendState: "Revoked（显式吊销）",
    label: getTrustStatePresentation("Revoked").badgeLabel,
    icon: "shield-off",
    toneClass: "warning",
    summary: "该设备信任记录已于 2026-12-18 19:40 被显式吊销，自动重连与业务传输已停用。",
  },
  MismatchLocked: {
    state: "MismatchLocked",
    backendState: "TrustedMismatch",
    label: getTrustStatePresentation("MismatchLocked").badgeLabel,
    icon: "shield-alert",
    toneClass: "danger",
    summary: "检测到对方公钥与本地钉扎记录不一致。全部传输与静默重连已锁定，严禁直通已信任态。",
  },
};

export interface DiagScenario {
  readonly id: DiagScenarioId;
  readonly label: string;
  readonly targetName: string;
  readonly timestamp: string;
  readonly errorCode: string;
  readonly facts: readonly string[];
  readonly unknowns: readonly string[];
  readonly nextSteps: readonly string[];
}

export const DIAG_SCENARIOS: Readonly<Record<DiagScenarioId, DiagScenario>> = {
  O1: {
    id: "O1",
    label: "O1 · 广播无响应单播通",
    targetName: "实验室台式机-04",
    timestamp: "14:32:10",
    errorCode: "DiscoveryBroadcastSilent",
    facts: [
      "本机接口：wlan0（IPv4 私有网段 / IPv6 链路本地）",
      "UDP 广播发现：发出 2 次探测 / 收到 0 个应答",
      "手动单播 TCP 建连：成功（RTT 4.2 ms）",
      "TLS 1.3 握手与身份指纹校验：匹配已钉扎记录",
      "本轮探测包总数：6 包（速率 ≤32 pkt/s，零公网包）",
    ],
    unknowns: [
      "广播未获应答的具体成因无法从本地判定（可能是 AP 广播抑制、多网卡绑定差异或本机防火墙规则）",
      "未观测到的上游交换机组播策略与 VLAN 配置",
    ],
    nextSteps: [
      "直接使用已验证的手动单播地址或邀请码建立会话。",
      "若需常规自动发现，可在设备卡片保存常用局域网单播入口。",
    ],
  },
  O3: {
    id: "O3",
    label: "O3 · 无线超时均通有线",
    targetName: "教学楼笔记本-A2",
    timestamp: "14:35:02",
    errorCode: "DirectPeerTimeout",
    facts: [
      "两台无线终端直接 TCP 建连：超时（3000 ms）",
      "QUIC / UDP 打洞尝试：预算用尽未建连（3000 ms）",
      "本机 → 有线节点「有线助教机-S1」TCP：连通（RTT 3.1 ms）",
      "对端自报 → 同一有线节点 TCP：连通（RTT 2.9 ms）",
      "已启用临时中继路径：Tier 2（仅密文文件传输，聊天按 DEC-016 禁用）",
    ],
    unknowns: [
      "直连拦截点无法从本地判定（可能是无线 AP 客户端隔离、主机防火墙入站策略或上游 ACL）",
      "上游路由器非对称回程路径与 NAT 映射行为",
    ],
    nextSteps: [
      "保持经双方均可触达且已显式授权的有线临时宿主传输加密文件。",
      "若确需在线聊天或更高吞吐，可在可信环境下改用个人便携热点直连。",
    ],
  },
  O4: {
    id: "O4",
    label: "O4 · IPv6 留域待核实",
    targetName: "教研楼实验机-11",
    timestamp: "14:38:44",
    errorCode: "EgressScopeUnknown",
    facts: [
      "已观测地址类型：全局单播 IPv6（2001:db8:cafe:12::11）",
      "本次可见路由追踪跳点：未观察到外部公网 AS 跳点",
      "端到端 TLS 1.3 直连握手：已建立",
      "当前路径留域标记：留域未知（受用户策略约束）",
    ],
    unknowns: [
      "可见跳点无公网地址无法构成流量停留在校内的严格证明",
      "静默或不响应 ICMP 的中间跳点、隐式隧道与非对称回程路径无法本地确认",
      "上游出口路由表与运营商边界策略",
    ],
    nextSteps: [
      "按当前隐私要求在「设置与备份」中选择【未知留域路径策略】（默认严格阻止或连接前询问）。",
      "若需明确同网段直连，优先使用同子网 IPv4 或经网络管理员确认校内前缀。",
    ],
  },
  O5: {
    id: "O5",
    label: "O5 · 无共同可达路径",
    targetName: "北区机房终端-07",
    timestamp: "14:41:19",
    errorCode: "NoReachablePath",
    facts: [
      "UDP 广播发现：发出 2 次 / 0 应答",
      "单播 TCP 建连：超时（3000 ms）",
      "QUIC / UDP 尝试：超时（3000 ms）",
      "可用临时中继宿主：当前授权探测范围内未发现",
      "校内服 TCP 443：未配置或未响应",
      "末次错误码：NoReachablePath",
    ],
    unknowns: [
      "对端设备当前开机状态、网络连接状态及应用进程是否存活无法判定",
      "对端主机防火墙规则与上游 VLAN / ACL 拦截点",
      "是否存在超出当前授权范围的其他可达路径",
    ],
    nextSteps: [
      "核对对端设备当前 IP/IPv6 与是否已启动 GridYard-Next。",
      "若双方均可访问某台有线电脑，可请其使用者显式授权开启临时 Peer Relay。",
      "仍无共同可达路径时，改用便携热点直连（本软件不自动接管网卡）。",
    ],
  },
};

export const DIAG_ORDER: readonly DiagScenarioId[] = ["O1", "O3", "O4", "O5"];
