import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { Resvg } from "@resvg/resvg-js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");
const BRAND_DIR = path.join(ROOT, "assets", "brand");
const MASTER_LOGO_PNG = path.join(BRAND_DIR, "minviewer.png");

/**
 * Pack an array of `{ size, png }` buffers into a Windows multi-resolution
 * PNG-in-ICO binary (32-bit RGBA, Vista / Win10 / Win11 native support).
 */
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

/**
 * Render the master MinLogo v2.0 PNG at the target square pixel size via Resvg.
 * When `maintenance` is true, applies a desaturated monochrome treatment to match
 * `BrandMark variant="maintenance"` for the Uninstaller icon.
 */
function renderLogoPng(masterBase64, size, { maintenance = false } = {}) {
  const filterDef = maintenance
    ? `<defs><filter id="maint"><feColorMatrix type="saturate" values="0.15"/><feComponentTransfer><feFuncA type="linear" slope="0.92"/></feComponentTransfer></filter></defs>`
    : "";
  const filterAttr = maintenance ? ` filter="url(#maint)"` : "";
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 ${size} ${size}">${filterDef}<image width="${size}" height="${size}" href="data:image/png;base64,${masterBase64}"${filterAttr}/></svg>`;
  const resvg = new Resvg(svg, {
    fitTo: {
      mode: "width",
      value: size,
    },
    imageRendering: 0, // optimizeQuality
  });
  return Buffer.from(resvg.render().asPng());
}

function generateSuite() {
  if (!fs.existsSync(MASTER_LOGO_PNG)) {
    throw new Error(
      `Missing MinLogo v2.0 master PNG: ${MASTER_LOGO_PNG}`
    );
  }

  const masterBase64 = fs.readFileSync(MASTER_LOGO_PNG).toString("base64");

  const tauriIconsDir = path.join(ROOT, "src-tauri", "icons");
  const installerAssetsDir = path.join(ROOT, "crates", "mv-installer", "assets");
  const publicDir = path.join(ROOT, "public");
  fs.mkdirSync(tauriIconsDir, { recursive: true });
  fs.mkdirSync(installerAssetsDir, { recursive: true });
  fs.mkdirSync(publicDir, { recursive: true });

  const icoSizes = [16, 24, 32, 48, 64, 128, 256];

  // 1. Main Application Icon Suite (MinLogo v2.0)
  const appEntries = icoSizes.map((size) => ({
    size,
    png: renderLogoPng(masterBase64, size),
  }));
  const app512 = renderLogoPng(masterBase64, 512);
  const appIcoBuf = encodeIcoFromPngs(appEntries);

  fs.writeFileSync(path.join(tauriIconsDir, "icon.ico"), appIcoBuf);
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
  fs.writeFileSync(path.join(tauriIconsDir, "512x512.png"), app512);

  // 2. Web / Installer Frontend Public Brand Assets
  fs.writeFileSync(
    path.join(publicDir, "minviewer-logo.png"),
    appEntries.find((e) => e.size === 256).png
  );
  fs.writeFileSync(
    path.join(publicDir, "favicon-32x32.png"),
    appEntries.find((e) => e.size === 32).png
  );

  // 3. Setup Icon Suite (MinLogo v2.0)
  fs.writeFileSync(path.join(installerAssetsDir, "setup-icon.ico"), appIcoBuf);

  // 4. Uninstall / Maintenance Icon Suite (Desaturated MinLogo v2.0)
  const uninstallEntries = icoSizes.map((size) => ({
    size,
    png: renderLogoPng(masterBase64, size, { maintenance: true }),
  }));
  fs.writeFileSync(
    path.join(installerAssetsDir, "uninstall-icon.ico"),
    encodeIcoFromPngs(uninstallEntries)
  );

  console.log(
    "Generated MinLogo v2.0 icon suite directly from assets/brand/minviewer.png (App, Setup, Uninstall, Tauri PNGs & public brand assets)."
  );
}

generateSuite();
