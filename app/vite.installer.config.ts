import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// DXMod-Setup.exe window (docs\notes\installer-design.md): its own entry, built into dist-installer\ and embedded
// by the installer\ crate. Dev: `npx vite --config vite.installer.config.ts` → http://127.0.0.1:1422/installer.html
export default defineConfig(() => ({
  plugins: [react()],
  build: {
    outDir: "dist-installer",
    emptyOutDir: true,
    rolldownOptions: { input: { installer: "installer.html" } },
  },
  clearScreen: false,
  server: { port: 1422, strictPort: true, host: "127.0.0.1" },
}));
