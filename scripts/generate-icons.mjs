import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { Resvg } from "@resvg/resvg-js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");
const BRAND_DIR = path.join(ROOT, "assets", "brand");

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

function rasterizeSvg(svgText, size) {
  const resvg = new Resvg(svgText, {
    fitTo: {
      mode: "width",
      value: size,
    },
    shapeRendering: 2, // geometricPrecision
  });
  const rendered = resvg.render();
  return Buffer.from(rendered.asPng());
}

function readBrandSvg(fileName) {
  const fullPath = path.join(BRAND_DIR, fileName);
  if (!fs.existsSync(fullPath)) {
    throw new Error(`Missing master brand SVG: ${fullPath}`);
  }
  return fs.readFileSync(fullPath, "utf8");
}

function generateSuite() {
  const tauriIconsDir = path.join(ROOT, "src-tauri", "icons");
  const installerAssetsDir = path.join(ROOT, "crates", "mv-installer", "assets");
  const publicDir = path.join(ROOT, "public");
  fs.mkdirSync(tauriIconsDir, { recursive: true });
  fs.mkdirSync(installerAssetsDir, { recursive: true });
  fs.mkdirSync(publicDir, { recursive: true });

  const appMasterSvg = readBrandSvg("icon-app.svg");
  const appSmallSvg = readBrandSvg("icon-app-small.svg");
  const setupSvg = readBrandSvg("icon-setup.svg");
  const uninstallSvg = readBrandSvg("icon-uninstall.svg");

  const icoSizes = [16, 24, 32, 48, 64, 128, 256];

  // 1. Main Application Icon Suite (Optical-hinted for 16-32px, full detail for 48-512px)
  const appEntries = icoSizes.map((size) => ({
    size,
    png: rasterizeSvg(size <= 32 ? appSmallSvg : appMasterSvg, size),
  }));
  const app512 = rasterizeSvg(appMasterSvg, 512);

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
  fs.writeFileSync(path.join(tauriIconsDir, "512x512.png"), app512);

  // 2. Setup Icon Suite
  const setupEntries = icoSizes.map((size) => ({
    size,
    png: rasterizeSvg(setupSvg, size),
  }));
  fs.writeFileSync(
    path.join(installerAssetsDir, "setup-icon.ico"),
    encodeIcoFromPngs(setupEntries)
  );
  fs.writeFileSync(
    path.join(installerAssetsDir, "setup-preview.png"),
    setupEntries.find((e) => e.size === 256).png
  );

  // 3. Uninstall / Maintenance Icon Suite
  const uninstallEntries = icoSizes.map((size) => ({
    size,
    png: rasterizeSvg(uninstallSvg, size),
  }));
  fs.writeFileSync(
    path.join(installerAssetsDir, "uninstall-icon.ico"),
    encodeIcoFromPngs(uninstallEntries)
  );
  fs.writeFileSync(
    path.join(installerAssetsDir, "uninstall-preview.png"),
    uninstallEntries.find((e) => e.size === 256).png
  );

  // 4. Sync crisp SVG favicon into public/ for index.html & installer.html
  fs.writeFileSync(path.join(publicDir, "favicon.svg"), appSmallSvg, "utf8");

  console.log(
    "Generated cohesive MinViewer Concept A icon suite (App, Setup, Uninstall, 512px & favicon.svg)."
  );
}

generateSuite();
