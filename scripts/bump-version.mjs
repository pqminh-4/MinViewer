import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");

const rawVer = (process.argv[2] || "").trim().replace(/^[vV]/, "");
if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(rawVer)) {
  console.error(
    "Cách dùng: pnpm run bump:version <x.y.z> (ví dụ: pnpm run bump:version 0.3.0)"
  );
  process.exit(1);
}

// 1. package.json
const pkgPath = path.join(rootDir, "package.json");
const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
pkg.version = rawVer;
fs.writeFileSync(pkgPath, JSON.stringify(pkg, null, 2) + "\n", "utf8");

// 2. Cargo.toml ([workspace.package] version)
const cargoPath = path.join(rootDir, "Cargo.toml");
let cargoToml = fs.readFileSync(cargoPath, "utf8");
cargoToml = cargoToml.replace(
  /^(\[workspace\.package\][\s\S]*?^version\s*=\s*)"[^"]+"/m,
  `$1"${rawVer}"`
);
fs.writeFileSync(cargoPath, cargoToml, "utf8");

// 3. src-tauri/tauri.conf.json
const tauriConfPath = path.join(rootDir, "src-tauri", "tauri.conf.json");
const tauriConf = JSON.parse(fs.readFileSync(tauriConfPath, "utf8"));
tauriConf.version = rawVer;
fs.writeFileSync(
  tauriConfPath,
  JSON.stringify(tauriConf, null, 2) + "\n",
  "utf8"
);

console.log(
  `✓ Đã đồng bộ phiên bản v${rawVer} trên package.json, Cargo.toml và src-tauri/tauri.conf.json`
);
