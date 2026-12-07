// Use the legacy build, which carries polyfills, plus ./polyfills for what it
// leaves out. The modern build calls APIs at load time (e.g. `Iterator`) that
// older system WebViews lack, such as WebKit 17 on macOS 14: there the whole
// app bundle failed to load and the window stayed white.
import "./polyfills";
import * as pdfjs from "pdfjs-dist/legacy/build/pdf.mjs";

/** One worker, started on first use and shared by every document. */
function ensureWorker() {
  if (!pdfjs.GlobalWorkerOptions.workerPort) {
    pdfjs.GlobalWorkerOptions.workerPort = new Worker(new URL("./pdf.worker.ts", import.meta.url), { type: "module" });
  }
}

// Runtime assets copied next to the app by the pdfjs-assets Vite plugin.
const asset = (dir: string) => new URL(`/pdfjs/${dir}/`, window.location.href).href;

/** pdf.js takes ownership of (detaches) the buffer it is given, so pass a copy. */
export function getDocument(data: ArrayBuffer) {
  ensureWorker();
  return pdfjs.getDocument({
    data: new Uint8Array(data.slice(0)),
    cMapUrl: asset("cmaps"),
    cMapPacked: true,
    standardFontDataUrl: asset("standard_fonts"),
    wasmUrl: asset("wasm"),
    iccUrl: asset("iccs"),
  }).promise;
}

export { pdfjs };
