import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import process from "node:process";
import fs from "node:fs";
import path from "node:path";
const host = process.env.TAURI_DEV_HOST;

/**
 * pdf.js loads extra files at runtime: CJK character maps (cmaps), the 14
 * standard fonts, WebAssembly image decoders (JPEG2000 / JBIG2, common in
 * scanned books) and a colour profile. Without them such PDFs render blank.
 * Serve them at /pdfjs/* in dev and copy them into the build.
 */
function pdfjsAssets(): Plugin {
  const root = path.resolve("node_modules/pdfjs-dist");
  const dirs = ["cmaps", "standard_fonts", "wasm", "iccs"];
  let outDir = "dist";
  let isBuild = false;
  return {
    name: "pdfjs-assets",
    configResolved(c) {
      outDir = path.resolve(c.root, c.build.outDir);
      // Vitest also loads this config (as "serve") and closes the bundle.
      isBuild = c.command === "build";
    },
    configureServer(server) {
      server.middlewares.use("/pdfjs", (req, res, next) => {
        const rel = decodeURIComponent((req.url ?? "").split("?")[0]).replace(/^\/+/, "");
        const file = path.resolve(root, rel);
        if (!dirs.some((d) => file.startsWith(path.join(root, d) + path.sep)) || !fs.existsSync(file)) return next();
        if (file.endsWith(".wasm")) res.setHeader("Content-Type", "application/wasm");
        fs.createReadStream(file).pipe(res);
      });
    },
    closeBundle() {
      if (!isBuild) return;
      for (const d of dirs) fs.cpSync(path.join(root, d), path.join(outDir, "pdfjs", d), { recursive: true });
    },
  };
}

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [react(), pdfjsAssets()],

  // macOS runs the app in the WebKit of the installed OS, which may be old:
  // compile newer syntax down (polyfills for new built-ins are in src/polyfills.ts).
  build: { target: ["es2020", "safari14", "chrome105"] },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
