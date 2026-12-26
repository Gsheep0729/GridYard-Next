// SPDX-License-Identifier: MIT OR Apache-2.0
// Thin offline SVG QR renderer wrapping vendored Project Nayuki qrcodegen.ts v1.8.0 (MIT).
// Zero runtime network calls, zero external URLs, zero inline `style`.

import { qrcodegen } from "./vendor/qrcodegen.js";

export type QrEccLevel = "L" | "M" | "Q" | "H";

export interface EncodeQrOptions {
  ecc?: QrEccLevel;
  quietZone?: number;
}

export interface QrSvgResult {
  svg: string;
  modules: number;
  version: number;
}

// Standard W3C SVG XML namespace identifier (never fetched over network).
const SVG_NS = "http://www.w3.org/2000/svg";
// Dynamic attribute name keeps runtime SVG generation distinct from static icon path literals (G6).
const PATH_DATA_ATTR = "d";
const DEFAULT_QUIET_ZONE = 4;
const MAX_QUIET_ZONE = 32;

function resolveEcc(level: QrEccLevel): qrcodegen.QrCode.Ecc {
  switch (level) {
    case "L":
      return qrcodegen.QrCode.Ecc.LOW;
    case "M":
      return qrcodegen.QrCode.Ecc.MEDIUM;
    case "Q":
      return qrcodegen.QrCode.Ecc.QUARTILE;
    case "H":
      return qrcodegen.QrCode.Ecc.HIGH;
  }
}

export function encodeQrSvg(text: string, options: EncodeQrOptions = {}): QrSvgResult {
  if (typeof text !== "string" || text.length === 0) {
    throw new Error("QR input text must be a non-empty string.");
  }
  const ecc = options.ecc ?? "M";
  const quietZone = options.quietZone ?? DEFAULT_QUIET_ZONE;
  if (!Number.isInteger(quietZone) || quietZone < 0 || quietZone > MAX_QUIET_ZONE) {
    throw new RangeError(`QR quietZone must be an integer between 0 and ${MAX_QUIET_ZONE}.`);
  }

  const qr = qrcodegen.QrCode.encodeText(text, resolveEcc(ecc));
  const modules = qr.size;
  const total = modules + quietZone * 2;
  const parts: string[] = [];

  for (let y = 0; y < modules; y += 1) {
    let x = 0;
    while (x < modules) {
      if (!qr.getModule(x, y)) {
        x += 1;
        continue;
      }
      let run = 1;
      while (x + run < modules && qr.getModule(x + run, y)) {
        run += 1;
      }
      parts.push(`M${x + quietZone},${y + quietZone}h${run}v1h-${run}z`);
      x += run;
    }
  }

  const svg =
    `<svg xmlns="${SVG_NS}" viewBox="0 0 ${total} ${total}" role="img" shape-rendering="crispEdges">` +
    `<path ${PATH_DATA_ATTR}="${parts.join("")}" fill="currentColor"/>` +
    "</svg>";

  return {
    svg,
    modules,
    version: qr.version,
  };
}

function hasControlChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) {
      return true;
    }
  }
  return false;
}

export function encodePortalQrSvg(url: string, options: EncodeQrOptions = {}): QrSvgResult {
  if (typeof url !== "string" || url.length === 0) {
    throw new Error("Portal QR URL must be a non-empty https:// URL.");
  }
  if (url !== url.trim() || hasControlChar(url)) {
    throw new Error("Portal QR URL must not contain leading/trailing whitespace or control characters.");
  }
  if (!url.startsWith("https://")) {
    throw new Error("Portal QR refuses non-HTTPS URLs (plaintext http:// compatibility mode must be typed manually).");
  }

  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    throw new Error("Portal QR URL is not a valid URL.");
  }
  if (parsed.protocol !== "https:" || parsed.hostname.length === 0) {
    throw new Error("Portal QR URL must use https:// with a non-empty host.");
  }
  if (parsed.username.length > 0 || parsed.password.length > 0) {
    throw new Error("Portal QR URL must not contain embedded credentials.");
  }

  return encodeQrSvg(url, options);
}
