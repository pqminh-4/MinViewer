import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const pkg = JSON.parse(
  readFileSync(resolve(__dirname, "package.json"), "utf8")
) as { version: string };

export default defineConfig({
  plugins: [react(), tailwindcss()],
  define: {
    __APP_VERSION__: JSON.stringify(pkg.version),
  },
  base: "./",
  clearScreen: false,
  build: {
    outDir: "dist-installer",
    emptyOutDir: true,
    cssCodeSplit: false,
    // Không inline Base64 659 KiB font vào CSS vì giao thức mvsetup.localhost đã phục vụ asset .woff2 trực tiếp từ binary (P3-01)
    assetsInlineLimit: 4096,
    rollupOptions: {
      input: {
        installer: resolve(__dirname, "installer.html"),
      },
    },
  },
});
