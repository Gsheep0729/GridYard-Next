// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure timeline merging, file categorization, time bucketing, and local GY1- card helpers.

import { CARD_MAX_NAME_BYTES, encodeCard } from "../../shared/connect_card.js";
import { formatBytes } from "../../shared/format.js";
import type { LanCandidate } from "../../shared/schemas.js";
import type { DesktopIconName } from "../icons.js";
import type {
  ChatMessageEntry,
  DesktopState,
  SystemTimelineEvent,
  TransferRecord,
} from "../state.js";

export type TimelineItem =
  | { readonly kind: "chat"; readonly id: string; readonly timestampMs: number; readonly entry: ChatMessageEntry }
  | { readonly kind: "transfer"; readonly id: string; readonly timestampMs: number; readonly record: TransferRecord }
  | { readonly kind: "system"; readonly id: string; readonly timestampMs: number; readonly event: SystemTimelineEvent };

function parseUtcMs(raw: string): number {
  try {
    const val = Number(BigInt(raw));
    return Number.isFinite(val) ? val : 0;
  } catch {
    return 0;
  }
}

export function buildPeerTimeline(
  peerId: string,
  chatMessages: readonly ChatMessageEntry[],
  transfers: Readonly<Record<string, TransferRecord>>,
  transferOrder: readonly string[],
  systemEvents: readonly SystemTimelineEvent[],
): readonly TimelineItem[] {
  const seen = new Set<string>();
  const items: TimelineItem[] = [];

  for (const msg of chatMessages) {
    const id = `chat:${msg.msgId}`;
    if (seen.has(id)) {
      continue;
    }
    seen.add(id);
    items.push({ kind: "chat", id, timestampMs: parseUtcMs(msg.utcMs), entry: msg });
  }

  for (const sid of transferOrder) {
    const rec = transfers[sid];
    if (rec === undefined || rec.peerId !== peerId) {
      continue;
    }
    const id = `transfer:${rec.sessionId}`;
    if (seen.has(id)) {
      continue;
    }
    seen.add(id);
    items.push({ kind: "transfer", id, timestampMs: rec.transferStartedAtMs, record: rec });
  }

  for (const ev of systemEvents) {
    const id = `sys:${ev.id}`;
    if (seen.has(id)) {
      continue;
    }
    seen.add(id);
    items.push({ kind: "system", id, timestampMs: ev.timestampMs, event: ev });
  }

  items.sort((a, b) => {
    if (a.timestampMs !== b.timestampMs) {
      return a.timestampMs - b.timestampMs;
    }
    return a.id.localeCompare(b.id);
  });

  return items;
}

export type FileCategory = "all" | "doc" | "image" | "media" | "archive" | "folder" | "other";

export const FILE_CATEGORY_LABELS: readonly { readonly id: FileCategory; readonly label: string }[] = [
  { id: "all", label: "全部" },
  { id: "doc", label: "文档" },
  { id: "image", label: "图片" },
  { id: "media", label: "音视频" },
  { id: "archive", label: "压缩包" },
  { id: "folder", label: "文件夹" },
  { id: "other", label: "其他" },
];

export const FILE_CATEGORY_ICON: Readonly<Record<Exclude<FileCategory, "all">, DesktopIconName>> = {
  doc: "file-doc",
  image: "file-image",
  media: "file-media",
  archive: "file-archive",
  folder: "folder",
  other: "file",
};

const DOC_EXTS = new Set(["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "csv", "rtf", "odt"]);
const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "heic", "avif", "ico"]);
const MEDIA_EXTS = new Set(["mp4", "mkv", "mov", "avi", "webm", "mp3", "wav", "flac", "aac", "ogg", "m4a"]);
const ARCHIVE_EXTS = new Set(["zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "zst"]);

export function classifyFileCategory(
  fileName: string,
  isDirectory: boolean,
): Exclude<FileCategory, "all"> {
  if (isDirectory) {
    return "folder";
  }
  const dot = fileName.lastIndexOf(".");
  if (dot <= 0 || dot === fileName.length - 1) {
    return "other";
  }
  const ext = fileName.slice(dot + 1).toLowerCase();
  if (DOC_EXTS.has(ext)) return "doc";
  if (IMAGE_EXTS.has(ext)) return "image";
  if (MEDIA_EXTS.has(ext)) return "media";
  if (ARCHIVE_EXTS.has(ext)) return "archive";
  return "other";
}

export type TimeBucket = "今天" | "昨天" | "近 7 天" | "更早";

export const TIME_BUCKET_ORDER: readonly TimeBucket[] = ["今天", "昨天", "近 7 天", "更早"];

export function getTimeBucket(timestampMs: number, nowMs: number): TimeBucket {
  const nowDate = new Date(nowMs);
  const startOfToday = new Date(nowDate.getFullYear(), nowDate.getMonth(), nowDate.getDate()).getTime();
  if (timestampMs >= startOfToday) {
    return "今天";
  }
  const oneDay = 86_400_000;
  if (timestampMs >= startOfToday - oneDay) {
    return "昨天";
  }
  if (timestampMs >= startOfToday - oneDay * 6) {
    return "近 7 天";
  }
  return "更早";
}

export interface PartitionedLanCandidates {
  readonly recommended: LanCandidate | null;
  readonly secondary: readonly LanCandidate[];
  readonly folded: readonly LanCandidate[];
}

export function partitionLanCandidates(
  candidates: readonly LanCandidate[] | undefined,
): PartitionedLanCandidates {
  const list = candidates ?? [];
  const recommended = list.find((c) => c.kind === "recommended") ?? null;
  const secondary = [
    ...list.filter((c) => c.kind === "recommended" && c !== recommended),
    ...list.filter((c) => c.kind === "secondary"),
  ];
  const folded = list.filter((c) => c.kind === "virtual" || c.kind === "link_local");
  return { recommended, secondary, folded };
}

export function buildLocalConnectCard(state: DesktopState): string | null {
  if (state.deviceId === null || state.listenPort === null || state.listenPort < 1) {
    return null;
  }
  const parts = partitionLanCandidates(state.hostEnv.lan_candidates);
  const ordered: string[] = [];
  if (parts.recommended !== null) {
    ordered.push(parts.recommended.address);
  }
  for (const item of parts.secondary) {
    if (!ordered.includes(item.address)) {
      ordered.push(item.address);
    }
  }
  if (ordered.length === 0) {
    for (const item of parts.folded) {
      if (!ordered.includes(item.address)) {
        ordered.push(item.address);
      }
    }
  }
  const selectedAddrs = ordered.slice(0, 4);
  if (selectedAddrs.length === 0) {
    return null;
  }
  // Local display names may occupy 64 bytes. The optional card label has a
  // smaller byte budget, so only trim between whole Unicode code points.
  let label = "";
  const encoder = new TextEncoder();
  for (const char of state.hostEnv.device_name) {
    if (encoder.encode(label + char).length > CARD_MAX_NAME_BYTES) break;
    label += char;
  }
  try {
    return encodeCard({
      peer_id: state.deviceId,
      addresses: selectedAddrs,
      tcp_port: state.listenPort,
      device_name: label,
    });
  } catch {
    return null;
  }
}

export function formatTimeShort(timestampMs: number): string {
  const d = new Date(timestampMs);
  if (!Number.isFinite(d.getTime())) {
    return "--:--";
  }
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${hh}:${mm}`;
}

export function sanitizeHostDisplayName(raw: string): string {
  return raw.replace(/\s*·\s*/g, " / ").replace(/\s{2,}/g, " ").trim();
}

export interface TransferRateInfo {
  readonly percentText: string;
  readonly speedText: string | null;
  readonly etaText: string | null;
}

export function computeTransferRate(rec: TransferRecord, nowMs: number): TransferRateInfo {
  const percent = Math.max(0, Math.min(100, Math.round(rec.progressRatio * 100)));
  const done = BigInt(rec.bytesDoneTotal ?? "0");
  const elapsedMs = nowMs - rec.transferStartedAtMs;
  if (done <= 0n || elapsedMs < 300 || rec.phase === "Verifying") {
    return { percentText: `${percent}%`, speedText: null, etaText: null };
  }
  const bytesPerMs = Number(done) / elapsedMs;
  const speedBps = BigInt(Math.max(1, Math.round(bytesPerMs * 1000)));
  const total = BigInt(rec.totalBytes);
  const remain = total > done ? total - done : 0n;
  const etaSec = Math.ceil(Number(remain) / Math.max(1, bytesPerMs * 1000));
  const etaText =
    etaSec < 60
      ? `预计还需 ${etaSec} 秒`
      : `预计还需 ${Math.ceil(etaSec / 60)} 分钟`;
  return {
    percentText: `${percent}%`,
    speedText: `${formatBytes(speedBps)}/s`,
    etaText,
  };
}

export function humanizeDiagnosticFact(outcome: string): string {
  switch (outcome) {
    case "response": return "对方已回应设备询问";
    case "no_response": return "未收到设备询问的回应";
    case "send_failed": return "未能发出设备询问";
    case "established": return "连接已建立";
    case "not_established": return "未能建立连接";
    case "identity_mismatch": return "设备身份不一致";
    case "timeout": return "等待回应超时";
    default: return "暂时无法判断连接结果";
  }
}

export function humanizeDiagnosticUnknown(item: string): string {
  if (item.includes("物理路径")) return "无法确认数据经过了哪些网络。";
  if (item.includes("未应答")) return "无法确定未收到回应的原因。";
  if (item.includes("授权目标")) return "没有检查其他设备或连接方式。";
  return "这项检查没有足够的信息。";
}
