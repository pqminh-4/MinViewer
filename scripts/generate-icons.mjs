import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");

// --- Pure CRC32 & PNG/ICO Encoder (Zero External Dependencies) ---
const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const typeBuf = Buffer.from(type, "ascii");
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(data.length, 0);
  const crcInput = Buffer.concat([typeBuf, data]);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(crcInput), 0);
  return Buffer.concat([lenBuf, typeBuf, data, crcBuf]);
}

function encodePngRgba(width, height, rgba) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // 8-bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const stride = width * 4;
  const raw = Buffer.alloc((stride + 1) * height);
  for (let y = 0; y < height; y++) {
    const rowStart = y * (stride + 1);
    raw[rowStart] = 0; // Filter None
    rgba.copy(raw, rowStart + 1, y * stride, (y + 1) * stride);
  }
  const idat = zlib.deflateSync(raw, { level: 9 });
  return Buffer.concat([
    sig,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", idat),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

function encodeIcoFromPngs(entries) {
  const count = entries.length;
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2); // Icon type = 1
  header.writeUInt16LE(count, 4);

  const dirEntries = [];
  let offset = 6 + count * 16;

  for (const { size, png } of entries) {
    const entry = Buffer.alloc(16);
    entry[0] = size >= 256 ? 0 : size;
    entry[1] = size >= 256 ? 0 : size;
    entry[2] = 0;
    entry[3] = 0;
    entry.writeUInt16LE(1, 4); // Color planes
    entry.writeUInt16LE(32, 6); // Bits per pixel
    entry.writeUInt32LE(png.length, 8);
    entry.writeUInt32LE(offset, 12);
    dirEntries.push(entry);
    offset += png.length;
  }

  return Buffer.concat([
    header,
    ...dirEntries,
    ...entries.map((e) => e.png),
  ]);
}

// --- SDF Math Helpers ---
function clamp(v, lo, hi) {
  return v < lo ? lo : v > hi ? hi : v;
}

function smoothstep(edge0, edge1, x) {
  const t = clamp((x - edge0) / (edge1 - edge0), 0, 1);
  return t * t * (3 - 2 * t);
}

function mix(a, b, t) {
  return a + (b - a) * t;
}

function mixColor(c1, c2, t) {
  return [
    mix(c1[0], c2[0], t),
    mix(c1[1], c2[1], t),
    mix(c1[2], c2[2], t),
  ];
}

function sdRoundedBox(px, py, bx, by, r) {
  const qx = Math.abs(px) - bx + r;
  const qy = Math.abs(py) - by + r;
  const outDist = Math.hypot(Math.max(qx, 0), Math.max(qy, 0));
  const inDist = Math.min(Math.max(qx, qy), 0);
  return outDist + inDist - r;
}

function sdSegment(px, py, ax, ay, bx, by) {
  const pax = px - ax;
  const pay = py - ay;
  const bax = bx - ax;
  const bay = by - ay;
  const h = clamp((pax * bax + pay * bay) / (bax * bax + bay * bay), 0, 1);
  return Math.hypot(pax - bax * h, pay - bay * h);
}

function blendOver(dstR, dstG, dstB, dstA, srcR, srcG, srcB, srcA) {
  if (srcA <= 0) return [dstR, dstG, dstB, dstA];
  const outA = srcA + dstA * (1 - srcA);
  if (outA <= 1e-6) return [0, 0, 0, 0];
  const outR = (srcR * srcA + dstR * dstA * (1 - srcA)) / outA;
  const outG = (srcG * srcA + dstG * dstA * (1 - srcA)) / outA;
  const outB = (srcB * srcA + dstB * dstA * (1 - srcA)) / outA;
  return [outR, outG, outB, outA];
}

/**
 * Sample normalized [0..1] coordinate for variant: "app" | "setup" | "uninstall"
 */
function sampleIcon(u, v, aa, variant) {
  let r = 0,
    g = 0,
    b = 0,
    a = 0;

  const cx = u - 0.5;
  const cy = v - 0.5;

  // 1. Soft Ambient Drop Shadow
  const shadowDist = sdRoundedBox(cx, cy - 0.02, 0.425, 0.425, 0.195);
  const shadowAlpha = (1 - smoothstep(-0.01, 0.055, shadowDist)) * 0.28;
  [r, g, b, a] = blendOver(r, g, b, a, 15, 23, 42, shadowAlpha);

  // 2. Main Squircle Body (Precision Cobalt Architectural Surface)
  const bodyDist = sdRoundedBox(cx, cy, 0.435, 0.435, 0.2);
  const bodyMask = 1 - smoothstep(-aa, aa, bodyDist);

  if (bodyMask > 0) {
    const diag = clamp((u * 0.65 + v * 0.75 - 0.08) / 1.25, 0, 1);
    const cTopLeft = variant === "uninstall" ? [30, 41, 59] : [59, 130, 246]; // Slate-800 or Cobalt-500
    const cMid = variant === "uninstall" ? [15, 23, 42] : [37, 99, 235]; // Slate-900 or Cobalt-600 (#2563EB)
    const cBotRight = variant === "uninstall" ? [37, 99, 235] : [29, 78, 216]; // Cobalt-600 or Cobalt-700 (#1D4ED8)

    let baseCol =
      diag < 0.52
        ? mixColor(cTopLeft, cMid, diag / 0.52)
        : mixColor(cMid, cBotRight, (diag - 0.52) / 0.48);

    // Subtle architectural top-edge highlight
    const glowDist = Math.hypot(u - 0.26, v - 0.22);
    const glow = Math.max(0, 1 - glowDist / 0.58);
    baseCol = mixColor(baseCol, [191, 219, 254], glow * glow * 0.26);

    // Subtle dark vignette at bottom edge for crisp Win11 depth
    const bottomShade = clamp((v - 0.62) / 0.38, 0, 1);
    baseCol = mixColor(baseCol, [9, 12, 16], bottomShade * 0.22);

    [r, g, b, a] = blendOver(
      r,
      g,
      b,
      a,
      baseCol[0],
      baseCol[1],
      baseCol[2],
      bodyMask
    );

    // Glass inner rim highlight (1.5% thickness)
    const rimDist = Math.abs(bodyDist + 0.01) - 0.006;
    const rimMask =
      (1 - smoothstep(-aa, aa, rimDist)) *
      bodyMask *
      clamp(1.15 - v * 1.1, 0.12, 0.55);
    [r, g, b, a] = blendOver(r, g, b, a, 255, 255, 255, rimMask);

    // 3. Inner Remote Screen Frame + P2P Radio Waves Motif
    const screenCy = cy + 0.038;
    const screenOuter = sdRoundedBox(cx, screenCy, 0.285, 0.205, 0.066);
    const screenPanelMask = 1 - smoothstep(-aa, aa, screenOuter);
    // Frosted dark glass screen interior
    if (screenPanelMask > 0) {
      [r, g, b, a] = blendOver(
        r,
        g,
        b,
        a,
        15,
        23,
        42,
        screenPanelMask * 0.32 * bodyMask
      );
    }

    // Screen white frame stroke
    const frameStroke = Math.abs(screenOuter + 0.016) - 0.016;
    const frameMask = (1 - smoothstep(-aa, aa, frameStroke)) * bodyMask;
    [r, g, b, a] = blendOver(r, g, b, a, 255, 255, 255, frameMask * 0.96);

    // Subtle sleek monitor stand pill below screen (positive v = cy - offset)
    const standPill = sdRoundedBox(cx, cy - 0.255, 0.11, 0.015, 0.015);
    const standNeck = sdRoundedBox(cx, cy - 0.215, 0.022, 0.032, 0.01);
    const standMask =
      Math.max(
        1 - smoothstep(-aa, aa, standPill),
        1 - smoothstep(-aa, aa, standNeck)
      ) * bodyMask;
    [r, g, b, a] = blendOver(r, g, b, a, 224, 242, 254, standMask * 0.9);

    // Center P2P Core Dot + Symmetric Radio Signal Arcs (matching Titlebar <Radio />)
    const rCenter = Math.hypot(cx, screenCy);
    const coreDot = rCenter - 0.04;
    const coreGlow = (1 - smoothstep(0.02, 0.13, rCenter)) * 0.42 * bodyMask;
    [r, g, b, a] = blendOver(r, g, b, a, 125, 211, 252, coreGlow);

    const coreMask = (1 - smoothstep(-aa, aa, coreDot)) * bodyMask;
    [r, g, b, a] = blendOver(r, g, b, a, 255, 255, 255, coreMask);

    // Radio arcs on Left & Right
    const absAngleX = Math.atan2(Math.abs(screenCy), Math.abs(cx)); // 0 = horizontal, PI/2 = vertical
    const maxArcAngle = 0.72; // ~41 degrees each side -> crisp open radio brackets

    for (const [radius, halfThick, alpha] of [
      [0.098, 0.0145, 0.96],
      [0.162, 0.014, 0.82],
    ]) {
      const ringDist = Math.abs(rCenter - radius) - halfThick;
      // Smooth angular cap using endpoint circles
      const endX = radius * Math.cos(maxArcAngle);
      const endY = radius * Math.sin(maxArcAngle);
      const capDist =
        Math.hypot(Math.abs(cx) - endX, Math.abs(screenCy) - endY) - halfThick;

      const arcDist = absAngleX <= maxArcAngle ? ringDist : capDist;
      const arcMask = (1 - smoothstep(-aa, aa, arcDist)) * bodyMask * alpha;
      if (arcMask > 0) {
        [r, g, b, a] = blendOver(r, g, b, a, 240, 249, 255, arcMask);
      }
    }
  }

  // 4. Variant Badge (Bottom-Right Corner for Setup & Uninstall)
  if (variant === "setup" || variant === "uninstall") {
    const bx = u - 0.755;
    const by = v - 0.755;
    const bDist = Math.hypot(bx, by);

    // Dark slate outer ring cutout so badge pops cleanly at 16px-256px
    const ringMask = 1 - smoothstep(0.225 - aa, 0.225 + aa, bDist);
    if (ringMask > 0) {
      [r, g, b, a] = blendOver(r, g, b, a, 15, 23, 42, ringMask * 0.96);
    }

    const innerBadgeMask = 1 - smoothstep(0.19 - aa, 0.19 + aa, bDist);
    if (innerBadgeMask > 0) {
      const bt = clamp((bx + by + 0.25) / 0.5, 0, 1);
      const badgeCol =
        variant === "setup"
          ? mixColor([16, 185, 129], [6, 182, 212], bt) // Emerald-500 -> Cyan-500
          : mixColor([244, 63, 94], [225, 29, 72], bt); // Rose-500 -> Rose-600

      [r, g, b, a] = blendOver(
        r,
        g,
        b,
        a,
        badgeCol[0],
        badgeCol[1],
        badgeCol[2],
        innerBadgeMask
      );

      if (variant === "setup") {
        // Crisp white Download/Install Arrow + Base Tray
        const shaft = sdSegment(bx, by, 0, -0.095, 0, 0.042) - 0.021;
        const leftWing = sdSegment(bx, by, -0.062, -0.012, 0, 0.05) - 0.021;
        const rightWing = sdSegment(bx, by, 0.062, -0.012, 0, 0.05) - 0.021;
        const tray = sdSegment(bx, by, -0.072, 0.095, 0.072, 0.095) - 0.018;
        const glyphDist = Math.min(shaft, leftWing, rightWing, tray);
        const glyphMask =
          (1 - smoothstep(-aa, aa, glyphDist)) * innerBadgeMask;
        [r, g, b, a] = blendOver(r, g, b, a, 255, 255, 255, glyphMask);
      } else {
        // Crisp white X / Remove symbol
        const d1 = sdSegment(bx, by, -0.062, -0.062, 0.062, 0.062) - 0.022;
        const d2 = sdSegment(bx, by, 0.062, -0.062, -0.062, 0.062) - 0.022;
        const glyphDist = Math.min(d1, d2);
        const glyphMask =
          (1 - smoothstep(-aa, aa, glyphDist)) * innerBadgeMask;
        [r, g, b, a] = blendOver(r, g, b, a, 255, 255, 255, glyphMask);
      }
    }
  }

  return [
    Math.round(clamp(r, 0, 255)),
    Math.round(clamp(g, 0, 255)),
    Math.round(clamp(b, 0, 255)),
    Math.round(clamp(a * 255, 0, 255)),
  ];
}

/**
 * Render with 2x2 Rotated Grid Supersampling + analytical SDF AA for razor-sharp edges
 */
function renderVariantPng(size, variant) {
  const buf = Buffer.alloc(size * size * 4);
  const aa = 0.85 / size;
  const offsets = [
    [-0.25, -0.25],
    [0.25, -0.25],
    [-0.25, 0.25],
    [0.25, 0.25],
  ];

  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      let accR = 0,
        accG = 0,
        accB = 0,
        accA = 0;
      for (const [ox, oy] of offsets) {
        const u = (x + 0.5 + ox) / size;
        const v = (y + 0.5 + oy) / size;
        const [sr, sg, sb, sa] = sampleIcon(u, v, aa, variant);
        // Premultiplied accumulation for clean alpha edges
        const fa = sa / 255;
        accR += sr * fa;
        accG += sg * fa;
        accB += sb * fa;
        accA += fa;
      }
      accA /= 4;
      const idx = (y * size + x) * 4;
      if (accA <= 1e-5) {
        buf[idx] = 0;
        buf[idx + 1] = 0;
        buf[idx + 2] = 0;
        buf[idx + 3] = 0;
      } else {
        buf[idx] = Math.round(clamp(accR / 4 / accA, 0, 255));
        buf[idx + 1] = Math.round(clamp(accG / 4 / accA, 0, 255));
        buf[idx + 2] = Math.round(clamp(accB / 4 / accA, 0, 255));
        buf[idx + 3] = Math.round(clamp(accA * 255, 0, 255));
      }
    }
  }
  return encodePngRgba(size, size, buf);
}

function generateSuite() {
  const tauriIconsDir = path.join(ROOT, "src-tauri", "icons");
  const installerAssetsDir = path.join(ROOT, "crates", "mv-installer", "assets");
  fs.mkdirSync(tauriIconsDir, { recursive: true });
  fs.mkdirSync(installerAssetsDir, { recursive: true });

  const icoSizes = [16, 24, 32, 48, 64, 128, 256];

  // 1. Main Application Icons
  const appEntries = icoSizes.map((size) => ({
    size,
    png: renderVariantPng(size, "app"),
  }));
  fs.writeFileSync(
    path.join(tauriIconsDir, "icon.ico"),
    encodeIcoFromPngs(appEntries)
  );
  fs.writeFileSync(
    path.join(tauriIconsDir, "32x32.png"),
    appEntries.find((e) => e.size === 32).png
  );
  fs.writeFileSync(
    path.join(tauriIconsDir, "128x128.png"),
    appEntries.find((e) => e.size === 128).png
  );
  fs.writeFileSync(
    path.join(tauriIconsDir, "128x128@2x.png"),
    appEntries.find((e) => e.size === 256).png
  );

  // 2. Setup Icon Suite
  const setupEntries = icoSizes.map((size) => ({
    size,
    png: renderVariantPng(size, "setup"),
  }));
  fs.writeFileSync(
    path.join(installerAssetsDir, "setup-icon.ico"),
    encodeIcoFromPngs(setupEntries)
  );
  fs.writeFileSync(
    path.join(installerAssetsDir, "setup-preview.png"),
    setupEntries.find((e) => e.size === 256).png
  );

  // 3. Uninstall Icon Suite
  const uninstallEntries = icoSizes.map((size) => ({
    size,
    png: renderVariantPng(size, "uninstall"),
  }));
  fs.writeFileSync(
    path.join(installerAssetsDir, "uninstall-icon.ico"),
    encodeIcoFromPngs(uninstallEntries)
  );
  fs.writeFileSync(
    path.join(installerAssetsDir, "uninstall-preview.png"),
    uninstallEntries.find((e) => e.size === 256).png
  );

  console.log("Generated cohesive MinViewer icon suite (App, Setup, Uninstall).");
}

generateSuite();
