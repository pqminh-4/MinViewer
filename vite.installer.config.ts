import { resolve } from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  base: "./",
  clearScreen: false,
  build: {
    outDir: "dist-installer",
    emptyOutDir: true,
    cssCodeSplit: false,
    assetsInlineLimit: 65536,
    rollupOptions: {
      input: {
        installer: resolve(__dirname, "installer.html"),
      },
    },
  },
});
