import { compare } from "foliate-js/epubcfi.js";
import type { Annotation } from "./api";

/** Order annotations by their position in the book. */
export function byPosition(a: Annotation, b: Annotation): number {
  if (a.anchor.kind === "epub" && b.anchor.kind === "epub") {
    try {
      return compare(a.anchor.cfi, b.anchor.cfi);
    } catch {
      return a.createdAt - b.createdAt;
    }
  }
  if (a.anchor.kind === "pdf" && b.anchor.kind === "pdf") {
    const ra = a.anchor.rects[0];
    const rb = b.anchor.rects[0];
    if (ra && rb) return ra.page - rb.page || ra.y - rb.y || ra.x - rb.x;
  }
  return a.createdAt - b.createdAt;
}
