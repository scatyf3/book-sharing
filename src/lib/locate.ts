// Re-anchoring: find a W3C TextQuoteSelector (quote + prefix/suffix) in the
// text of *this* file, so notes made in another edition, another file or even
// another format of the same book land on the right passage.
//
// All whitespace is ignored when matching: different files of the same book
// rarely agree on line breaks and spacing, and CJK text has no word spaces.

import type { Anchor, PdfRect } from "./api";

export interface Quote {
  quote: string;
  prefix: string;
  suffix: string;
}

const WS = /\s/;
export const strip = (s: string) => s.replace(/\s+/g, "");

/**
 * Whitespace-free text of a sequence of chunks (text nodes, PDF text items),
 * with a map from each character back to (chunk, offset in chunk).
 */
export class TextIndex {
  readonly text: string;
  readonly chunk: Int32Array;
  readonly offset: Int32Array;

  constructor(chunks: string[]) {
    let total = 0;
    for (const c of chunks) total += c.length;
    const chunk = new Int32Array(total);
    const offset = new Int32Array(total);
    const out: string[] = [];
    let n = 0;
    chunks.forEach((c, ci) => {
      for (let i = 0; i < c.length; i++) {
        if (WS.test(c[i])) continue;
        out.push(c[i]);
        chunk[n] = ci;
        offset[n] = i;
        n++;
      }
    });
    this.text = out.join("");
    this.chunk = chunk.subarray(0, n);
    this.offset = offset.subarray(0, n);
  }
}

export interface Match {
  start: number; // index into TextIndex.text
  end: number; // exclusive
  score: number; // matching context characters; higher is better
}

function commonSuffix(a: string, b: string) {
  let n = 0;
  while (n < a.length && n < b.length && a[a.length - 1 - n] === b[b.length - 1 - n]) n++;
  return n;
}

function commonPrefix(a: string, b: string) {
  let n = 0;
  while (n < a.length && n < b.length && a[n] === b[n]) n++;
  return n;
}

/** Best occurrence of the quote in `text`, ranked by how much context matches. */
export function findQuote(text: string, q: Quote): Match | null {
  const exact = strip(q.quote);
  if (!exact) return null;
  const prefix = strip(q.prefix);
  const suffix = strip(q.suffix);
  let best: Match | null = null;
  for (let at = text.indexOf(exact); at !== -1; at = text.indexOf(exact, at + 1)) {
    const end = at + exact.length;
    const score =
      commonSuffix(text.slice(Math.max(0, at - prefix.length), at), prefix) +
      commonPrefix(text.slice(end, end + suffix.length), suffix);
    if (!best || score > best.score) best = { start: at, end, score };
  }
  return best;
}

// ---- untrusted anchors ------------------------------------------------------

const num = (v: unknown, lo: number, hi: number) =>
  typeof v === "number" && Number.isFinite(v) && v >= lo && v <= hi ? v : null;

/** Validate an anchor that came from outside (a friend's notes bundle). */
export function sanitizeAnchor(a: unknown): Anchor {
  const o = a as Record<string, unknown> | null;
  if (o?.kind === "epub" && typeof o.cfi === "string" && /^epubcfi\(.*\)$/.test(o.cfi) && o.cfi.length < 4000)
    return { kind: "epub", cfi: o.cfi };
  if (o?.kind === "pdf" && Array.isArray(o.rects) && o.rects.length > 0 && o.rects.length <= 500) {
    const rects: PdfRect[] = [];
    for (const r of o.rects as Record<string, unknown>[]) {
      const page = num(r?.page, 1, 1e6);
      const x = num(r?.x, -1, 2), y = num(r?.y, -1, 2), w = num(r?.w, 0, 2), h = num(r?.h, 0, 2);
      if (page === null || x === null || y === null || w === null || h === null) return { kind: "none" };
      rects.push({ page: Math.floor(page), x, y, w, h });
    }
    return { kind: "pdf", rects };
  }
  return { kind: "none" };
}
