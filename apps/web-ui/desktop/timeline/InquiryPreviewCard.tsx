// SPDX-License-Identifier: MIT OR Apache-2.0
// Reusable inquiry / GY1- connect card preview with default-collapsed 64-hex fingerprint.

import type { JSX } from "react";

import { FingerprintDisclosure } from "../components.js";
import { Icon } from "../icons.js";
import type { DesktopState } from "../state.js";
import type { ViewActions } from "../views/types.js";

export function InquiryPreviewCard({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element | null {
  const preview = state.inquiryPreview;
  if (preview === null) {
    return null;
  }
  const known = state.peers[preview.peerId];
  return (
    <div className="gy-preview-card">
      <div className="gy-row-between">
        <strong className="gy-preview-title">{preview.deviceName}</strong>
        <button
          type="button"
          className="gy-btn gy-btn-ghost gy-btn-sm"
          aria-label="关闭预览"
          onClick={() => actions.dispatch({ type: "SET_INQUIRY_PREVIEW", preview: null })}
        >
          <Icon name="x" size={14} />
        </button>
      </div>
      <div className="gy-mono gy-tabular gy-muted-text">
        {preview.addresses.join(", ")}:{preview.tcpPort}
      </div>
      <FingerprintDisclosure
        hex={preview.peerId}
        title="对方完整 64 位设备指纹"
        defaultExpanded={false}
        onCopy={(val) => void actions.copyText(val, "已复制完整设备指纹")}
      />
      <div className="gy-row">
        <button
          type="button"
          className="gy-btn gy-btn-sm"
          disabled={
            state.trustStoreState === "corrupt_or_unreadable" ||
            known?.trustState === "MismatchLocked"
          }
          onClick={() => {
            void actions.runCommand(
              {
                type: "start_pairing",
                target: {
                  peer_id: preview.peerId,
                  addresses: [...preview.addresses],
                  tcp_port: preview.tcpPort,
                },
              },
              "已发起配对请求",
            );
          }}
        >
          发起配对
        </button>
        {known !== undefined && (
          <button
            type="button"
            className="gy-btn gy-btn-ghost gy-btn-sm"
            onClick={() => {
              actions.dispatch({ type: "SELECT_CHAT_PEER", peerId: preview.peerId });
              actions.dispatch({ type: "SET_INQUIRY_PREVIEW", preview: null });
            }}
          >
            打开会话
          </button>
        )}
      </div>
    </div>
  );
}
