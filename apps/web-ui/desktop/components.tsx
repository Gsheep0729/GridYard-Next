// SPDX-License-Identifier: MIT OR Apache-2.0
// Reusable desktop UI primitives: TierBadge, TrustBadge, FingerprintGrid (64-hex zero truncation),
// GPU scaleX ProgressBar, ToastStack, HttpCompatAlertDialog (04 §1.5), SasPairingDialog, MismatchRevokeDialog.

import { useEffect, useRef, useState } from "react";
import type { CSSProperties, JSX, KeyboardEvent, RefObject } from "react";

import { getConnTierMeta } from "../shared/conn_tier_badge.js";
import type { ConnTier } from "../shared/conn_tier_badge.js";
import {
  diffFingerprints,
  FINGERPRINT_GROUP_COUNT,
  isValidFingerprintHex,
} from "../shared/fingerprint_grid.js";
import { formatFingerprintMatrix } from "../shared/format.js";
import { HTTP_COMPAT_CONFIRM_PHRASE } from "../shared/schemas.js";
import type { ToastItem } from "../shared/toast_queue.js";
import { quantizeProgress } from "../shared/transfer_reducer.js";
import { getTrustStatePresentation } from "../shared/trust_state_view.js";
import type { TrustBackendState } from "../shared/trust_state_view.js";

import { Icon } from "./icons.js";
import type { DesktopIconName } from "./icons.js";

function tierIconName(tier: ConnTier): DesktopIconName {
  switch (tier) {
    case 0:
      return "tier-direct";
    case 1:
      return "tier-holepunch";
    case 2:
      return "tier-relay";
    case 3:
      return "tier-server";
    case 4:
      return "tier-unreachable";
  }
}

function tierBadgeClass(tier: ConnTier): string {
  switch (tier) {
    case 0:
      return "gy-badge gy-badge-direct";
    case 1:
      return "gy-badge gy-badge-holepunch";
    case 2:
      return "gy-badge gy-badge-relay";
    case 3:
      return "gy-badge gy-badge-server-relay";
    case 4:
      return "gy-badge gy-badge-neutral";
  }
}

export function TierBadge({ tier }: { readonly tier: ConnTier | null }): JSX.Element {
  const meta = getConnTierMeta(tier);
  return (
    <span className={tier === null ? "gy-badge gy-badge-neutral" : tierBadgeClass(tier)}>
      {tier !== null && <Icon name={tierIconName(tier)} size={13} />}
      <span>
        {meta.shortCode} {meta.label}
      </span>
    </span>
  );
}

function trustIconName(state: TrustBackendState): DesktopIconName {
  switch (state) {
    case "Untrusted":
      return "shield";
    case "Pending":
      return "shield-clock";
    case "Trusted":
      return "shield-check";
    case "Revoked":
      return "shield-off";
    case "MismatchLocked":
    case "StoreCorruptOrUnreadable":
      return "shield-alert";
  }
}

export function TrustBadge({ state }: { readonly state: TrustBackendState }): JSX.Element {
  const info = getTrustStatePresentation(state);
  return (
    <span className={`gy-badge gy-badge-${info.tone}`}>
      <Icon name={trustIconName(state)} size={13} />
      <span>{info.badgeLabel}</span>
    </span>
  );
}

interface ProgressBarProps {
  readonly ratio: number;
  readonly variant?: "default" | "paused" | "error" | "success";
  readonly label: string;
}

export function ProgressBar({
  ratio,
  variant = "default",
  label,
}: ProgressBarProps): JSX.Element {
  const q = quantizeProgress(ratio);
  const style: CSSProperties & Record<"--progress", string> = {
    "--progress": q.scaleX.toFixed(4),
  };
  const variantClass =
    variant === "default" ? "" : ` gy-progress-fill-${variant}`;
  return (
    <div
      className="gy-progress-track"
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(q.ariaValueNow)}
    >
      <div className={`gy-progress-fill${variantClass}`} style={style} />
    </div>
  );
}

interface FingerprintGridProps {
  readonly hex: string;
  readonly compareHex?: string | null;
  readonly title?: string;
  readonly onCopy?: (value: string) => void;
}

export function FingerprintGrid({
  hex,
  compareHex = null,
  title = "完整 64 位 DER SHA-256 指纹",
  onCopy,
}: FingerprintGridProps): JSX.Element {
  const normalized = hex.toLowerCase();
  if (!isValidFingerprintHex(normalized)) {
    return (
      <div className="gy-fp-box">
        <span className="gy-fp-tag">{title}</span>
        <span className="gy-muted-text">尚未获取到合法的 64 位小写 hex 指纹</span>
      </div>
    );
  }
  const matrix = formatFingerprintMatrix(normalized);
  const diff = compareHex !== null ? diffFingerprints(normalized, compareHex.toLowerCase()) : null;

  return (
    <div className="gy-fp-box">
      <div className="gy-row-between">
        <span className="gy-fp-tag">{title}</span>
        {onCopy !== undefined && (
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            aria-label="复制 64 位完整 SHA-256 指纹"
            onClick={() => onCopy(normalized)}
          >
            <Icon name="copy" size={14} />
            <span>复制完整指纹</span>
          </button>
        )}
      </div>
      <div className="gy-fp-grid" aria-label={normalized}>
        {matrix.map((row, rowIdx) => (
          <div className="gy-fp-row" key={rowIdx}>
            {row.map((cell, colIdx) => {
              const cellIdx = rowIdx * 4 + colIdx;
              const isDiff = diff?.valid === true && diff.diffMask[cellIdx] === true;
              const isEdge = cell.highlight === "first16" || cell.highlight === "last16";
              const cls = isDiff
                ? "gy-fp-cell gy-fp-cell-diff"
                : isEdge
                  ? "gy-fp-cell gy-fp-cell-edge"
                  : "gy-fp-cell";
              const groupNumber = cellIdx + 1;
              const cellAriaLabel = isDiff
                ? `第 ${groupNumber} 组 ${cell.text}，不一致`
                : `第 ${groupNumber} 组 ${cell.text}`;
              return (
                <span className={cls} aria-label={cellAriaLabel} key={colIdx}>
                  {cell.text}
                </span>
              );
            })}
            {rowIdx === 0 && <span className="gy-fp-tag">前 16 位</span>}
            {rowIdx === 3 && <span className="gy-fp-tag">后 16 位</span>}
          </div>
        ))}
      </div>
    </div>
  );
}

interface ToastStackProps {
  readonly items: readonly ToastItem[];
  readonly suppressed?: boolean;
  readonly onDismiss: (id: string) => void;
}

export function ToastStack({
  items,
  suppressed = false,
  onDismiss,
}: ToastStackProps): JSX.Element | null {
  if (suppressed || items.length === 0) {
    return null;
  }
  return (
    <div className="gy-toast-stack" aria-live="polite" aria-atomic="true">
      {items.map((item) => (
        <div
          key={item.id}
          role="status"
          className={`gy-toast gy-toast-${item.tone}`}
        >
          <span>{item.message}</span>
          <button
            type="button"
            className="gy-btn gy-btn-ghost gy-btn-sm"
            aria-label="关闭提示"
            onClick={() => onDismiss(item.id)}
          >
            <Icon name="x" size={14} />
          </button>
        </div>
      ))}
    </div>
  );
}

interface HttpCompatAlertDialogProps {
  readonly open: boolean;
  readonly httpsUrls?: readonly string[];
  readonly onKeepHttps: () => void;
  readonly onConfirmEnable: (confirmationPhrase: typeof HTTP_COMPAT_CONFIRM_PHRASE) => void;
}

/**
 * Mandatory non-bypassable alertdialog per 04 §1.5:
 * - Solid surface (--gy-surface-solid), NO glass.
 * - Initial focus strictly on「保持 HTTPS 默认档」.
 * - Backdrop click ignored (neither closes nor confirms).
 * - Esc keeps HTTPS.
 * - Danger button NOT bound to default Enter; requires unchecked risk checkbox.
 */
export function HttpCompatAlertDialog({
  open,
  httpsUrls = [],
  onKeepHttps,
  onConfirmEnable,
}: HttpCompatAlertDialogProps): JSX.Element | null {
  const [acknowledged, setAcknowledged] = useState(false);
  const fallbackHttpsUrls = httpsUrls
    .map((u) => u.trim())
    .filter((u) => /^https:\/\/.+:\d+/i.test(u));
  const safeBtnRef = useRef<HTMLButtonElement | null>(null);
  const dangerBtnRef = useRef<HTMLButtonElement | null>(null);
  const checkboxRef = useRef<HTMLInputElement | null>(null);
  const lastFocusRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (!open) {
      setAcknowledged(false);
      return;
    }
    lastFocusRef.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const timer = window.setTimeout(() => {
      safeBtnRef.current?.focus();
    }, 0);
    return () => {
      window.clearTimeout(timer);
      lastFocusRef.current?.focus();
    };
  }, [open]);

  if (!open) {
    return null;
  }

  const handleKeyDown = (ev: KeyboardEvent<HTMLDivElement>): void => {
    if (ev.nativeEvent.isComposing || ev.keyCode === 229) {
      return;
    }
    if (ev.key === "Escape") {
      ev.preventDefault();
      ev.stopPropagation();
      onKeepHttps();
      return;
    }
    if (ev.key === "Tab") {
      const focusables: HTMLElement[] = [];
      if (checkboxRef.current !== null) {
        focusables.push(checkboxRef.current);
      }
      if (safeBtnRef.current !== null) {
        focusables.push(safeBtnRef.current);
      }
      if (acknowledged && dangerBtnRef.current !== null) {
        focusables.push(dangerBtnRef.current);
      }
      if (focusables.length > 0) {
        const currentIdx =
          document.activeElement instanceof HTMLElement
            ? focusables.indexOf(document.activeElement)
            : -1;
        ev.preventDefault();
        const nextIdx = ev.shiftKey
          ? currentIdx <= 0
            ? focusables.length - 1
            : currentIdx - 1
          : currentIdx < 0 || currentIdx >= focusables.length - 1
            ? 0
            : currentIdx + 1;
        focusables[nextIdx]?.focus();
      }
      return;
    }
    // Danger button must never be triggered via default Enter shortcut inside alertdialog.
    if (ev.key === "Enter" && ev.target !== safeBtnRef.current) {
      if (
        ev.target === dangerBtnRef.current ||
        !(ev.target instanceof HTMLInputElement)
      ) {
        ev.preventDefault();
        ev.stopPropagation();
      }
    }
  };

  return (
    <div
      className="gy-modal-backdrop"
      role="presentation"
      onClick={(ev) => {
        // Backdrop click is strictly blocked for high-risk alertdialog.
        if (ev.target === ev.currentTarget) {
          ev.preventDefault();
          ev.stopPropagation();
        }
      }}
    >
      <div
        className="gy-alertdialog"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="gy-http-compat-title"
        aria-describedby="gy-http-compat-desc"
        onKeyDown={handleKeyDown}
      >
        <h2 id="gy-http-compat-title" className="gy-modal-title">
          <Icon name="alert" size={20} />
          <span>确认开启明文 HTTP 兼容模式？</span>
        </h2>
        <p id="gy-http-compat-desc" className="gy-card-desc">
          默认已关闭。开启后仅在局域网临时监听明文 HTTP，最长 <strong>10 分钟</strong>后自动关闭，且不会沿用 HTTPS 档的 PIN 或会话令牌。
        </p>
        <ul className="gy-risk-list">
          <li>
            <strong>非 Secure Context</strong>：浏览器加密上下文失效，<code>crypto.subtle</code> 等加密能力不可用。
          </li>
          <li>
            <strong>明文局域网传输，无防篡改加密</strong>：PIN、文件字节流与消息在局域网内明文可见。
          </li>
          <li>
            <strong>存在中间人（MITM）与窃听风险</strong>：仅限可信近距离临时互传，传输结束后请立即切回 HTTPS。
          </li>
        </ul>
        {fallbackHttpsUrls.length > 0 && (
          <div className="gy-https-fallback-box">
            <span className="gy-label">可切回的 HTTPS 地址（含端口）</span>
            <ul className="gy-https-url-list">
              {fallbackHttpsUrls.map((url) => (
                <li key={url} className="gy-mono">
                  {url}
                </li>
              ))}
            </ul>
          </div>
        )}
        <div className="gy-phrase-box">
          确认契约串：{HTTP_COMPAT_CONFIRM_PHRASE}
        </div>
        <label className="gy-checkbox-row">
          <input
            ref={checkboxRef}
            type="checkbox"
            checked={acknowledged}
            onChange={(ev) => setAcknowledged(ev.target.checked)}
          />
          <span>我已了解上述明文传输、非加密上下文与中间人风险，仅在可信近距离环境临时开启。</span>
        </label>
        <div className="gy-row-between">
          <button
            ref={safeBtnRef}
            type="button"
            className="gy-btn gy-btn-primary"
            onClick={onKeepHttps}
          >
            <Icon name="lock" size={15} />
            <span>保持 HTTPS 默认档</span>
          </button>
          <button
            ref={dangerBtnRef}
            type="button"
            className="gy-btn gy-btn-danger"
            disabled={!acknowledged}
            aria-disabled={!acknowledged}
            onClick={() => {
              if (!acknowledged) {
                return;
              }
              onConfirmEnable(HTTP_COMPAT_CONFIRM_PHRASE);
            }}
          >
            <Icon name="unlock" size={15} />
            <span>确认开启明文 HTTP</span>
          </button>
        </div>
      </div>
    </div>
  );
}

interface SasPairingDialogProps {
  readonly peerId: string;
  readonly deviceName: string;
  readonly code: string;
  readonly onConfirm: (peerId: string) => void;
  readonly onMismatch: (peerId: string) => void;
  readonly onCancel: (peerId: string) => void;
}

function useDialogFocusTrap(
  open: boolean,
  onClose: () => void,
  focusableRefs: readonly RefObject<HTMLElement | null>[],
): (event: KeyboardEvent<HTMLDivElement>) => void {
  const lastFocusRef = useRef<HTMLElement | null>(null);
  const composingRef = useRef(false);
  const lastCompositionEndMsRef = useRef<number | null>(null);

  useEffect(() => {
    if (!open) {
      lastFocusRef.current?.focus();
      return;
    }
    lastFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const onCompositionStart = (): void => {
      composingRef.current = true;
    };
    const onCompositionEnd = (): void => {
      composingRef.current = false;
      lastCompositionEndMsRef.current = Date.now();
    };
    window.addEventListener("compositionstart", onCompositionStart, true);
    window.addEventListener("compositionend", onCompositionEnd, true);
    return () => {
      window.removeEventListener("compositionstart", onCompositionStart, true);
      window.removeEventListener("compositionend", onCompositionEnd, true);
      lastFocusRef.current?.focus();
    };
  }, [open]);

  return (event) => {
    const inGraceWindow =
      lastCompositionEndMsRef.current !== null &&
      Date.now() - lastCompositionEndMsRef.current < 80;
    const imeActive =
      composingRef.current || event.nativeEvent.isComposing || event.keyCode === 229 || inGraceWindow;
    if (event.key === "Escape") {
      if (imeActive) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      onClose();
      return;
    }
    if (event.key !== "Tab") {
      if (
        !imeActive &&
        event.key === "Enter" &&
        event.target instanceof HTMLButtonElement &&
        event.target.getAttribute("data-danger") === "true"
      ) {
        event.preventDefault();
        event.stopPropagation();
      }
      return;
    }
    const focusables = focusableRefs
      .map((ref) => ref.current)
      .filter((element): element is HTMLElement => element !== null && !element.hasAttribute("disabled"));
    if (focusables.length === 0) {
      return;
    }
    const activeElement = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const currentIndex = activeElement === null ? -1 : focusables.indexOf(activeElement);
    const nextIndex = event.shiftKey
      ? currentIndex <= 0 ? focusables.length - 1 : currentIndex - 1
      : currentIndex < 0 || currentIndex >= focusables.length - 1 ? 0 : currentIndex + 1;
    event.preventDefault();
    focusables[nextIndex]?.focus();
  };
}

export function SasPairingDialog({
  peerId,
  deviceName,
  code,
  onConfirm,
  onMismatch,
  onCancel,
}: SasPairingDialogProps): JSX.Element {
  const [checked, setChecked] = useState(false);
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const mismatchRef = useRef<HTMLButtonElement | null>(null);
  const confirmRef = useRef<HTMLButtonElement | null>(null);
  const checkRef = useRef<HTMLInputElement | null>(null);
  const handleDialogKeyDown = useDialogFocusTrap(true, () => onCancel(peerId), [checkRef, cancelRef, mismatchRef, confirmRef]);

  useEffect(() => {
    setChecked(false);
    const timer = window.setTimeout(() => cancelRef.current?.focus(), 0);
    return () => window.clearTimeout(timer);
  }, [peerId, code]);

  return (
    <div
      className="gy-modal-backdrop"
      role="presentation"
      onKeyDown={handleDialogKeyDown}
    >
      <div
        className="gy-modal-sheet"
        role="dialog"
        aria-modal="true"
        aria-labelledby="gy-sas-title"
      >
        <h2 id="gy-sas-title" className="gy-modal-title">
          <Icon name="shield-clock" size={20} />
          <span>核对配对校验码 · {deviceName}</span>
        </h2>
        <p className="gy-card-desc">
          请在对方设备屏幕核对下方 6 位 SAS 校验码完全一致后再确认信任。若任何一位不符，请点击“报告不匹配”以锁定。
        </p>
        <div className="gy-row">
          <span className="gy-pin-display">{code}</span>
        </div>
        <FingerprintGrid hex={peerId} title="对端身份指纹（64 位小写 hex）" />
        <label className="gy-checkbox-row">
          <input
            ref={checkRef}
            type="checkbox"
            checked={checked}
            onChange={(ev) => setChecked(ev.target.checked)}
          />
          <span>我已在对方设备上逐位核对校验码与指纹完全一致</span>
        </label>
        <div className="gy-row-between">
          <div className="gy-row">
            <button
              ref={cancelRef}
              type="button"
              className="gy-btn"
              onClick={() => onCancel(peerId)}
            >
              取消
            </button>
            <button
              ref={mismatchRef}
              type="button"
              className="gy-btn gy-btn-danger"
              data-danger="true"
              onClick={() => onMismatch(peerId)}
            >
              <Icon name="shield-alert" size={14} />
              <span>报告不匹配</span>
            </button>
          </div>
          <button
            ref={confirmRef}
            type="button"
            className="gy-btn gy-btn-primary"
            disabled={!checked}
            aria-disabled={!checked}
            onClick={() => {
              if (checked) {
                onConfirm(peerId);
              }
            }}
          >
            <Icon name="shield-check" size={14} />
            <span>确认信任</span>
          </button>
        </div>
      </div>
    </div>
  );
}

interface MismatchRevokeDialogProps {
  readonly peerId: string;
  readonly deviceName: string;
  readonly pinnedFingerprint?: string | null;
  readonly receivedFingerprint?: string | null;
  readonly persistFailed?: boolean;
  readonly onCancel: () => void;
  readonly onConfirmRevoke: (peerId: string) => void;
}

export function MismatchRevokeDialog({
  peerId,
  deviceName,
  pinnedFingerprint = null,
  receivedFingerprint = null,
  persistFailed = false,
  onCancel,
  onConfirmRevoke,
}: MismatchRevokeDialogProps): JSX.Element {
  const [checked, setChecked] = useState(false);
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const checkRef = useRef<HTMLInputElement | null>(null);
  const revokeRef = useRef<HTMLButtonElement | null>(null);
  const handleDialogKeyDown = useDialogFocusTrap(true, onCancel, [checkRef, cancelRef, revokeRef]);

  useEffect(() => {
    setChecked(false);
    const timer = window.setTimeout(() => cancelRef.current?.focus(), 0);
    return () => window.clearTimeout(timer);
  }, [peerId]);

  const normalizedPinned = pinnedFingerprint !== null ? pinnedFingerprint.toLowerCase() : null;
  const normalizedReceived =
    receivedFingerprint !== null ? receivedFingerprint.toLowerCase() : null;
  const hasDualFingerprints =
    normalizedPinned !== null &&
    normalizedReceived !== null &&
    isValidFingerprintHex(normalizedPinned) &&
    isValidFingerprintHex(normalizedReceived);
  const fpDiff = hasDualFingerprints
    ? diffFingerprints(normalizedReceived, normalizedPinned)
    : null;

  return (
    <div
      className="gy-modal-backdrop"
      role="presentation"
      onKeyDown={handleDialogKeyDown}
    >
      <div
        className="gy-alertdialog"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="gy-mismatch-revoke-title"
      >
        <h2 id="gy-mismatch-revoke-title" className="gy-modal-title">
          <Icon name="shield-alert" size={20} />
          <span>解除锁定并吊销 · {deviceName}</span>
        </h2>
        <p className="gy-card-desc">
          约束：<strong>严禁从 MismatchLocked 直通 Trusted</strong>。确认后将先吊销该设备（转为 <code>Revoked</code>），如需继续互传，须在带外核实对方身份后重新发起配对并核对 64 位完整指纹。
        </p>
        {persistFailed && (
          <div className="gy-banner gy-banner-danger" role="alert">
            <span className="gy-banner-content">
              <Icon name="alert" size={16} />
              <span>
                锁定记录持久化失败（TrustMismatchPersistFailed）：本地信任库写入异常，请勿继续与该设备互传并优先检查存储状态。
              </span>
            </span>
          </div>
        )}
        {hasDualFingerprints && fpDiff?.valid === true ? (
          <div className="gy-stack">
            <div className="gy-row-between">
              <span className="gy-label">双指纹差异核对</span>
              <span className="gy-badge gy-badge-danger gy-tabular">
                差异组数：{fpDiff.diffCount} / {FINGERPRINT_GROUP_COUNT} 组
              </span>
            </div>
            <FingerprintGrid
              hex={normalizedPinned}
              title="已钉扎公钥指纹（64 位小写 hex）"
            />
            <FingerprintGrid
              hex={normalizedReceived}
              compareHex={normalizedPinned}
              title="本次收到公钥指纹（与已钉扎对比，不一致组已高亮标注）"
            />
            <span className="gy-muted-text gy-mono">设备 ID：{peerId}</span>
          </div>
        ) : (
          <div className="gy-stack">
            <span className="gy-muted-text">
              后端尚未上报成对的已钉扎 / 本次收到公钥指纹，暂无法展示差异对比矩阵。
            </span>
            <div className="gy-phrase-box">设备 ID：{peerId}</div>
          </div>
        )}
        <label className="gy-checkbox-row">
          <input
            ref={checkRef}
            type="checkbox"
            checked={checked}
            onChange={(ev) => setChecked(ev.target.checked)}
          />
          <span>我已通过可信带外方式核实情况，确认吊销旧记录（不直接信任）</span>
        </label>
        <div className="gy-row-between">
          <button
            ref={cancelRef}
            type="button"
            className="gy-btn gy-btn-primary"
            onClick={onCancel}
          >
            保持锁定
          </button>
          <button
            ref={revokeRef}
            type="button"
            className="gy-btn gy-btn-danger"
            data-danger="true"
            disabled={!checked}
            aria-disabled={!checked}
            onClick={() => {
              if (checked) {
                onConfirmRevoke(peerId);
              }
            }}
          >
            确认吊销（转为 Revoked）
          </button>
        </div>
      </div>
    </div>
  );
}
