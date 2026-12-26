// SPDX-License-Identifier: MIT OR Apache-2.0
// Reusable desktop UI primitives: TierBadge, TrustBadge, FingerprintGrid (64-hex zero truncation),
// GPU scaleX ProgressBar, ToastStack, HttpCompatAlertDialog (04 §1.5), SasPairingDialog, MismatchRevokeDialog.

import { useEffect, useRef, useState } from "react";
import type { CSSProperties, JSX, KeyboardEvent } from "react";

import {
  createImeGuardState, handleCompositionEnd, handleCompositionStart, shouldSubmitOnKeydown,
} from "../shared/ime_guard.js";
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
import { encodePortalQrSvg, encodeQrSvg } from "../shared/qr.js";
import { getTrustStatePresentation } from "../shared/trust_state_view.js";
import type { TrustBackendState } from "../shared/trust_state_view.js";

import { Icon } from "./icons.js";
import { portalOrigins } from "./portal_addresses.js";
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

function tierBadgeClass(tier: ConnTier): string | null {
  switch (tier) {
    case 0:
      return null;
    case 1:
      return "gy-badge gy-badge-holepunch";
    case 2:
    case 3:
      return "gy-badge gy-badge-relay";
    case 4:
      return "gy-badge gy-badge-neutral";
  }
}

export function TierBadge({ tier }: { readonly tier: ConnTier | null }): JSX.Element | null {
  if (tier === null || tier === 0) {
    return null;
  }
  const cls = tierBadgeClass(tier);
  if (cls === null) {
    return null;
  }
  const meta = getConnTierMeta(tier);
  return (
    <span className={cls}>
      <Icon name={tierIconName(tier)} size={13} />
      <span>{tier === 3 ? "经中继" : meta.label}</span>
    </span>
  );
}

export function ChangeReceiveDirAction({ running, pick }: {
  readonly running: boolean;
  readonly pick: () => Promise<void>;
}): JSX.Element {
  return (
    <div className="gy-row">
      {running && <span>请先关闭手机传文件，再更改目录。</span>}
      <button type="button" className="gy-btn gy-btn-sm" disabled={running} onClick={() => void pick()}>
        换一个接收文件夹
      </button>
    </div>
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

export function TrustBadge({
  state,
  showDefault = false,
}: {
  readonly state: TrustBackendState;
  readonly showDefault?: boolean;
}): JSX.Element | null {
  const info = getTrustStatePresentation(state);
  if (state === "Trusted" && !showDefault) {
    return null;
  }
  if (state === "Trusted") {
    return <span className="gy-muted-text">{info.badgeLabel}</span>;
  }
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
  const style: CSSProperties & Record<"--gy-progress", string> = {
    "--gy-progress": q.scaleX.toFixed(4),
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
  title = "完整 64 位设备指纹（SHA-256）",
  onCopy,
}: FingerprintGridProps): JSX.Element {
  const normalized = hex.toLowerCase();
  if (!isValidFingerprintHex(normalized)) {
    return (
      <div className="gy-fp-box">
        <span className="gy-fp-tag">{title}</span>
        <span className="gy-muted-text">启动后显示 64 位连接证书指纹</span>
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
              const cls = `gy-fp-cell${isEdge ? " gy-fp-cell-edge" : ""}${isDiff ? " gy-fp-cell-diff" : ""}`;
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
          </div>
        ))}
      </div>
      <span className="gy-fp-tag">
        {diff === null
          ? "首末行底色高亮前 16 位与后 16 位，供肉眼核对"
          : "首末行描边标记前/后 16 位；红底红字为不一致分组"}
      </span>
    </div>
  );
}

interface FingerprintDisclosureProps {
  readonly hex: string;
  readonly title?: string;
  readonly defaultExpanded?: boolean;
  readonly onCopy?: (value: string) => void;
}

export const FINGERPRINT_DISCLOSURE_LABEL = "展开核对完整设备指纹（64 位）";

export function FingerprintDisclosure({
  hex,
  title = "完整 64 位设备指纹",
  defaultExpanded = false,
  onCopy,
}: FingerprintDisclosureProps): JSX.Element {
  const [expanded, setExpanded] = useState(defaultExpanded);
  return (
    <div className="gy-fp-disclosure">
      <button
        type="button"
        className="gy-btn gy-btn-ghost gy-btn-sm gy-fp-disclosure-trigger"
        aria-expanded={expanded}
        onClick={() => setExpanded((prev) => !prev)}
      >
        <Icon name={expanded ? "chevron-down" : "chevron-right"} size={14} />
        <span>
          {expanded ? "收起完整设备指纹（64 位）" : FINGERPRINT_DISCLOSURE_LABEL}
        </span>
      </button>
      {expanded && (
        <FingerprintGrid hex={hex} title={title} onCopy={onCopy} />
      )}
    </div>
  );
}

interface QrCodeSvgProps {
  readonly text: string;
  readonly alt: string;
  readonly portalOnly?: boolean;
}

export function QrCodeSvg({
  text,
  alt,
  portalOnly = false,
}: QrCodeSvgProps): JSX.Element | null {
  if (text.trim().length === 0) {
    return null;
  }
  let svgText: string;
  try {
    const res = portalOnly ? encodePortalQrSvg(text, { ecc: "M" }) : encodeQrSvg(text, { ecc: "M" });
    svgText = res.svg.replace('fill="currentColor"', 'fill="#18181B"');
  } catch {
    return null;
  }
  const src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svgText)}`;
  return (
    <div className="gy-qr-frame">
      <img className="gy-qr-img" src={src} alt={alt} />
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
  const fallbackHttpsUrls = portalOrigins(httpsUrls).map(({ url }) => url);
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
          开启后仅在局域网临时提供不加密连接，最长 <strong>10 分钟</strong>后自动关闭；本次开启期间使用独立的 6 位 PIN，不影响原来的 PIN，到期自动恢复。
        </p>
        <ul className="gy-risk-list">
          <li>
            <strong>不加密时部分浏览器功能会受限</strong>：部分手机浏览器会限制在不加密网页中使用加密类功能。
          </li>
          <li>
            <strong>内容不加密，可能被他人看到</strong>：PIN、文件内容与消息在局域网内以明文传输，可能被截获或篡改。
          </li>
          <li>
            <strong>仅限可信近距离临时互传</strong>：使用完毕后，点击窗口顶部的「立即关闭并切回 HTTPS」。
          </li>
        </ul>
        {fallbackHttpsUrls.length > 0 && (
          <div className="gy-https-fallback-box">
            <span className="gy-label">可切回的加密连接地址（含端口）</span>
            <ul className="gy-https-url-list">
              {fallbackHttpsUrls.map((url) => (
                <li key={url} className="gy-mono">
                  {url}
                </li>
              ))}
            </ul>
          </div>
        )}
        <label className="gy-checkbox-row">
          <input
            ref={checkboxRef}
            type="checkbox"
            checked={acknowledged}
            onChange={(ev) => setAcknowledged(ev.target.checked)}
          />
          <span>我已了解上述不加密与被截获风险，仅在可信近距离环境临时开启。</span>
        </label>
        <div className="gy-row-between">
          <button
            ref={safeBtnRef}
            type="button"
            className="gy-btn gy-btn-primary"
            aria-label="取消，继续用加密连接"
            onClick={onKeepHttps}
          >
            <Icon name="lock" size={15} />
            <span>取消，继续用加密连接</span>
            <span className="gy-sr-only">保持 HTTPS 默认档</span>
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
            <Icon name="alert" size={15} />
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
  readonly pendingFilesCount?: number;
  readonly firstPendingFileName?: string;
  readonly onCopyFingerprint?: (hex: string) => void;
  readonly onConfirm: (peerId: string) => void;
  readonly onMismatch: (peerId: string) => void;
  readonly onCancel: (peerId: string) => void;
}

export function useImeSubmit(submit: () => void) {
  const ime = useRef(createImeGuardState());
  return {
    onCompositionStart() { ime.current = handleCompositionStart(ime.current); },
    onCompositionEnd() { ime.current = handleCompositionEnd(ime.current, Date.now()); },
    onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
      if (event.repeat || !shouldSubmitOnKeydown(ime.current, event.nativeEvent, Date.now())) return;
      event.preventDefault();
      submit();
    },
  };
}

export function useDialogFocusTrap(
  open: boolean,
  onClose: () => void,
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
    // Disclosure, QR and copy controls can appear after the dialog opens.
    const focusables = Array.from(event.currentTarget.querySelectorAll<HTMLElement>(
      "button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), a[href], summary, [tabindex]",
    )).filter((element) => element.tabIndex >= 0 && !element.matches(":disabled") &&
      !element.closest("[inert], [hidden]") && element.getClientRects().length > 0);
    if (focusables.length === 0) {
      event.preventDefault();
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
  pendingFilesCount = 0,
  firstPendingFileName,
  onCopyFingerprint,
  onConfirm,
  onMismatch,
  onCancel,
}: SasPairingDialogProps): JSX.Element {
  const [checked, setChecked] = useState(false);
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const mismatchRef = useRef<HTMLButtonElement | null>(null);
  const confirmRef = useRef<HTMLButtonElement | null>(null);
  const checkRef = useRef<HTMLInputElement | null>(null);
  const handleDialogKeyDown = useDialogFocusTrap(true, () => onCancel(peerId));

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
        className="gy-modal-sheet gy-pairing-sheet"
        role="dialog"
        aria-modal="true"
        aria-labelledby="gy-sas-title"
      >
        <div className="gy-pairing-check" role="region" aria-label="配对码与设备指纹" tabIndex={0}>
          <h2 id="gy-sas-title" className="gy-modal-title">
            <Icon name="shield-clock" size={20} />
            <span>核对配对码（{deviceName}）</span>
          </h2>
          <p className="gy-card-desc">
            请在对方设备屏幕核对下方 6 位配对码完全一致后再确认。若任何一位不符，请点“报告不一致”。
          </p>
          {pendingFilesCount > 0 && (
            <div className="gy-banner gy-banner-info" role="status">
              <span className="gy-banner-content">
                <Icon name="paperclip" size={15} />
                <span className="gy-pairing-files">
                  完成配对后将立即发送这 {pendingFilesCount} 个文件
                  {firstPendingFileName && (
                    <bdi className="gy-path-text" title={firstPendingFileName}>{firstPendingFileName}</bdi>
                  )}
                </span>
              </span>
            </div>
          )}
          <div className="gy-row">
            <span className="gy-pin-display">{code}</span>
          </div>
          <FingerprintDisclosure
            hex={peerId}
            title="对方完整设备指纹（64 位）"
            defaultExpanded={false}
            onCopy={onCopyFingerprint}
          />
        </div>
        <label className="gy-checkbox-row">
          <input
            ref={checkRef}
            type="checkbox"
            checked={checked}
            onChange={(ev) => setChecked(ev.target.checked)}
          />
          <span>我已在对方设备上核对配对码一致</span>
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
              <span>报告不一致</span>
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
            <span>确认配对</span>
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
  const handleDialogKeyDown = useDialogFocusTrap(true, onCancel);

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
          <span>身份不一致，已暂停（{deviceName}）</span>
        </h2>
        <p className="gy-card-desc">
          对方身份与上次配对记录不一致，已断开并暂停互传。请勿直接恢复信任；核实情况后可先解除锁定并清除旧配对记录，再重新配对。
        </p>
        {persistFailed && (
          <div className="gy-banner gy-banner-danger" role="alert">
            <span className="gy-banner-content">
              <Icon name="alert" size={16} />
              <span>
                暂停状态未能保存到本地，请勿继续与该设备互传并先检查本地存储状态。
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
              title="上次配对记录的设备指纹（64 位）"
            />
            <FingerprintGrid
              hex={normalizedReceived}
              compareHex={normalizedPinned}
              title="本次收到的设备指纹（不一致组已高亮标注）"
            />
          </div>
        ) : (
          <div className="gy-stack">
            <span className="gy-muted-text">
              暂未收到成对的设备指纹，无法展示差异对比。
            </span>
            <div className="gy-phrase-box">{peerId}</div>
          </div>
        )}
        <label className="gy-checkbox-row">
          <input
            ref={checkRef}
            type="checkbox"
            checked={checked}
            onChange={(ev) => setChecked(ev.target.checked)}
          />
          <span>我已向对方当面或电话核实情况，确认解除锁定并重新配对</span>
        </label>
        <div className="gy-row-between">
          <button
            ref={cancelRef}
            type="button"
            className="gy-btn gy-btn-primary"
            onClick={onCancel}
          >
            保持暂停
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
            解除锁定并重新配对
          </button>
        </div>
      </div>
    </div>
  );
}

export type EmptyGeoVariant = "conversations" | "fanout" | "files";

export function EmptyGeoMark({
  variant,
  compact = false,
}: {
  readonly variant: EmptyGeoVariant;
  readonly compact?: boolean;
}): JSX.Element {
  const iconName = variant === "conversations" ? "brand" : variant === "fanout" ? "queue" : "folder";
  return (
    <span
      className={`gy-empty-geo gy-empty-geo-${variant}${compact ? " gy-empty-geo-compact" : ""}`}
      aria-hidden="true"
    >
      <span className="gy-empty-geo-frame" />
      <span className="gy-empty-geo-grid" />
      <span className="gy-empty-geo-node gy-empty-geo-node-a" />
      <span className="gy-empty-geo-node gy-empty-geo-node-b" />
      <span className="gy-empty-geo-core">
        <Icon name={iconName} size={compact ? 18 : 22} />
      </span>
    </span>
  );
}
