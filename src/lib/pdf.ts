// The legacy build carries polyfills: the modern one throws at load time in
// WebKit before Safari 18.4 (it touches the `Iterator` global), which blanked
// the whole app on older macOS.
import * as pdfjs from "pdfjs-dist/legacy/build/pdf.mjs";
import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";

pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;

// Runtime assets copied next to the app by the pdfjs-assets Vite plugin.
const asset = (dir: string) => new URL(`/pdfjs/${dir}/`, window.location.href).href;

/** pdf.js takes ownership of (detaches) the buffer it is given, so pass a copy. */
export function getDocument(data: ArrayBuffer) {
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
