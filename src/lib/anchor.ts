import type { Anchor, HighlightColor } from "./api";

export const COLORS: Record<HighlightColor, string> = {
  yellow: "#f7d154",
  green: "#8fd694",
  blue: "#7cc4f5",
  pink: "#f59ac0",
};

/** Darker shades for friends' underlines, which are thin and need contrast. */
export const INK_COLORS: Record<HighlightColor, string> = {
  yellow: "#d4a106",
  green: "#3f9d4a",
  blue: "#2f7fc4",
  pink: "#d0457f",
};

export const COLOR_ORDER: HighlightColor[] = ["yellow", "green", "blue", "pink"];

const CONTEXT = 32;
const squash = (s: string) => s.replace(/\s+/g, " ");

/**
 * Build a W3C TextQuoteSelector (exact + prefix/suffix) for a range, so a
 * highlight can be re-anchored in a different file of the same book.
 */
export function quoteFromRange(range: Range, root: Node, endRoot: Node = root) {
  const doc = root.ownerDocument ?? (root as Document);
  const before = doc.createRange();
  before.setStart(root, 0);
  before.setEnd(range.startContainer, range.startOffset);
  const after = doc.createRange();
  after.setStart(range.endContainer, range.endOffset);
  after.setEnd(endRoot, endRoot.childNodes.length);
  return {
    quote: squash(range.toString()).trim(),
    prefix: squash(before.toString()).slice(-CONTEXT),
    suffix: squash(after.toString()).slice(0, CONTEXT),
  };
}

/** Viewport-space rect of a range that lives inside an iframe. */
export function rangeRectInViewport(range: Range): DOMRect {
  const rect = range.getBoundingClientRect();
  const frame = range.startContainer.ownerDocument?.defaultView?.frameElement;
  if (!frame) return rect;
  const f = frame.getBoundingClientRect();
  return new DOMRect(rect.x + f.x, rect.y + f.y, rect.width, rect.height);
}

/** Stable identity for an anchor, independent of JSON key order. */
export function anchorKey(a: Anchor): string {
  if (a.kind === "epub") return `epub:${a.cfi}`;
  if (a.kind === "none") return "none";
  return "pdf:" + a.rects.map((r) => [r.page, r.x, r.y, r.w, r.h].map((v) => v.toFixed(4)).join(",")).join(";");
}
