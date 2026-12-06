import { forwardRef, useEffect, useImperativeHandle, useRef } from "react";
import "foliate-js/view.js";
import type { FoliateView, TocItem } from "foliate-js/view.js";
import { Overlayer } from "foliate-js/overlayer.js";
import type { Anchor, Annotation, EpubAnchor } from "../lib/api";
import { COLORS, INK_COLORS, quoteFromRange, rangeRectInViewport } from "../lib/anchor";
import { TextIndex, findQuote, type Quote } from "../lib/locate";
import type { TocEntry, ViewHandle, ViewProps } from "./types";

const BOOK_CSS = `
  html { color-scheme: light; }
  body { color: #2b2620; }
  p, li, blockquote, dd { line-height: 1.75; }
  ::selection { background: rgba(124, 196, 245, 0.45); }
`;

const BLOCK = "p, li, blockquote, h1, h2, h3, h4, h5, h6, dd, dt, figcaption, pre, td";
const BUBBLE_W = 30; // px, generous hit area right of the paragraph's last character

const toToc = (items?: TocItem[] | null): TocEntry[] =>
  (items ?? []).map((i) => ({ label: i.label?.trim() ?? "", target: i.href, subitems: toToc(i.subitems) }));

const cfiOf = (a: Annotation) => (a.anchor as EpubAnchor).cfi;
const isEpub = (a: Annotation) => a.anchor.kind === "epub";

const blockOf = (node: Node): Element | null => {
  const el = node.nodeType === Node.ELEMENT_NODE ? (node as Element) : node.parentElement;
  return el?.closest(BLOCK) ?? el;
};

/** Range over the last visible character of an element (where the bubble goes). */
function lastCharRange(el: Element): Range | null {
  const doc = el.ownerDocument;
  const walker = doc.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  let last: Text | null = null;
  for (let n = walker.nextNode(); n; n = walker.nextNode()) if ((n as Text).data.trim()) last = n as Text;
  if (!last) return null;
  const end = last.data.trimEnd().length;
  const r = doc.createRange();
  r.setStart(last, Math.max(0, end - 1));
  r.setEnd(last, end);
  return r;
}

const SVG = "http://www.w3.org/2000/svg";
function drawBubble(rects: { right: number; top: number; height: number }[], { count }: { count: number }) {
  const g = document.createElementNS(SVG, "g");
  const r = rects[rects.length - 1];
  if (!r) return g;
  const label = count > 99 ? "99+" : String(count);
  const w = 10 + label.length * 6.5;
  const h = 15;
  const x = r.right + 4;
  const y = r.top + (r.height - h) / 2;
  const box = document.createElementNS(SVG, "rect");
  Object.entries({ x, y, width: w, height: h, rx: h / 2, fill: "#b5562f", opacity: "0.9" }).forEach(([k, v]) =>
    box.setAttribute(k, String(v)),
  );
  const text = document.createElementNS(SVG, "text");
  Object.entries({
    x: x + w / 2, y: y + h / 2 + 0.5, fill: "#fff", "font-size": "10", "font-family": "system-ui, sans-serif",
    "text-anchor": "middle", "dominant-baseline": "central",
  }).forEach(([k, v]) => text.setAttribute(k, String(v)));
  text.textContent = label;
  g.append(box, text);
  return g;
}

interface Bubble {
  key: string;
  block: Element;
  range: Range;
}

export const EpubView = forwardRef<ViewHandle, ViewProps>(function EpubView(props, ref) {
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<FoliateView | null>(null);
  const docsRef = useRef(new Set<Document>());
  // Latest props, readable from long-lived DOM listeners.
  const propsRef = useRef(props);
  propsRef.current = props;
  // cfi -> annotation currently drawn as a highlight / underline
  const drawnRef = useRef(new Map<string, Annotation>());
  // section index -> bubbles drawn in it
  const bubblesRef = useRef(new Map<number, Bubble[]>());
  const lastBubbleClick = useRef(0);
  // section index -> searchable text, for locate()
  const textCache = useRef(new Map<number, { doc: Document; index: TextIndex; nodes: Text[] }>());

  // ---- paragraph grouping & bubbles ---------------------------------------

  /** Annotations of one rendered section, grouped by the block they start in. */
  const groupsIn = (index: number, doc: Document) => {
    const view = viewRef.current!;
    const groups = new Map<Element, string[]>();
    for (const a of propsRef.current.annotations) {
      if (!isEpub(a)) continue;
      try {
        const r = view.resolveNavigation(cfiOf(a));
        if (r.index !== index || !r.anchor) continue;
        const block = blockOf(r.anchor(doc).startContainer);
        if (!block) continue;
        groups.set(block, [...(groups.get(block) ?? []), a.id]);
      } catch {
        /* unresolvable CFI */
      }
    }
    return groups;
  };

  const paragraphInfo = (index: number, block: Element) => {
    const doc = block.ownerDocument;
    const range = doc.createRange();
    range.selectNodeContents(block);
    return {
      anchor: { kind: "epub", cfi: viewRef.current!.getCFI(index, range) } as Anchor,
      ...quoteFromRange(range, doc.body),
    };
  };

  const refreshBubbles = () => {
    const view = viewRef.current;
    if (!view?.book) return;
    const counts = propsRef.current.commentCounts;
    for (const { index, doc, overlayer } of view.renderer.getContents()) {
      if (!overlayer) continue;
      for (const b of bubblesRef.current.get(index) ?? []) overlayer.remove(b.key);
      const bubbles: Bubble[] = [];
      let n = 0;
      for (const [block, ids] of groupsIn(index, doc)) {
        const count = ids.reduce((s, id) => s + (counts[id] ?? 0), 0);
        const range = count > 0 ? lastCharRange(block) : null;
        if (!range) continue;
        const key = `bubble:${index}:${n++}`;
        overlayer.add(key, range, drawBubble, { count });
        bubbles.push({ key, block, range });
      }
      bubblesRef.current.set(index, bubbles);
    }
  };

  const openBlock = (index: number, block: Element, focusId?: string) => {
    const doc = block.ownerDocument;
    const ids = groupsIn(index, doc).get(block) ?? (focusId ? [focusId] : []);
    propsRef.current.onOpenThreads({ ids, focusId, paragraph: paragraphInfo(index, block) });
  };

  // ---- locate (re-anchoring) ----------------------------------------------

  const sectionText = async (i: number) => {
    const cached = textCache.current.get(i);
    if (cached) return cached;
    const doc = await viewRef.current!.book.sections[i].createDocument?.();
    if (!doc?.body) return null;
    const nodes: Text[] = [];
    const walker = doc.createTreeWalker(doc.body, NodeFilter.SHOW_TEXT, {
      acceptNode: (n) =>
        n.parentElement?.closest("script, style") ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT,
    });
    for (let n = walker.nextNode(); n; n = walker.nextNode()) nodes.push(n as Text);
    const entry = { doc, index: new TextIndex(nodes.map((n) => n.data)), nodes };
    textCache.current.set(i, entry);
    return entry;
  };

  const locate = async (quotes: Quote[]): Promise<(Anchor | null)[]> => {
    const view = viewRef.current;
    if (!view?.book) return quotes.map(() => null);
    const sections = view.book.sections.length;
    const out: (Anchor | null)[] = [];
    for (const q of quotes) {
      let best: { i: number; start: number; end: number; score: number } | null = null;
      for (let i = 0; i < sections; i++) {
        const t = await sectionText(i).catch(() => null);
        const m = t && findQuote(t.index.text, q);
        if (m && (!best || m.score > best.score)) best = { i, ...m };
      }
      if (!best) {
        out.push(null);
        continue;
      }
      const t = textCache.current.get(best.i)!;
      const range = t.doc.createRange();
      range.setStart(t.nodes[t.index.chunk[best.start]], t.index.offset[best.start]);
      range.setEnd(t.nodes[t.index.chunk[best.end - 1]], t.index.offset[best.end - 1] + 1);
      out.push({ kind: "epub", cfi: view.getCFI(best.i, range) });
    }
    return out;
  };

  useImperativeHandle(ref, () => ({
    goTo: (target) => void viewRef.current?.goTo(target),
    goToAnnotation: (a) => {
      if (isEpub(a)) void viewRef.current?.goTo(cfiOf(a));
    },
    prev: () => void viewRef.current?.goLeft(),
    next: () => void viewRef.current?.goRight(),
    clearSelection: () => docsRef.current.forEach((d) => d.getSelection()?.removeAllRanges()),
    locate,
  }));

  // ---- open the book once per file ----------------------------------------
  useEffect(() => {
    const host = hostRef.current!;
    const view = document.createElement("foliate-view") as FoliateView;
    view.style.cssText =
      "display:block;width:100%;height:100%;--overlayer-highlight-opacity:.45;--overlayer-highlight-blend-mode:multiply";
    host.append(view);
    viewRef.current = view;
    textCache.current.clear();
    let disposed = false;

    const reportSelection = (doc: Document, index: number) => {
      const sel = doc.getSelection();
      if (!sel || sel.isCollapsed || !sel.rangeCount) return propsRef.current.onSelect(null);
      const range = sel.getRangeAt(0);
      const q = quoteFromRange(range, doc.body);
      if (!q.quote) return propsRef.current.onSelect(null);
      propsRef.current.onSelect({
        anchor: { kind: "epub", cfi: view.getCFI(index, range) },
        ...q,
        rect: rangeRectInViewport(range),
      });
    };

    view.addEventListener("load", ((e: CustomEvent) => {
      const { doc, index } = e.detail as { doc: Document; index: number };
      docsRef.current.add(doc);
      doc.addEventListener("pointerup", () => setTimeout(() => reportSelection(doc, index)));
      doc.addEventListener("keydown", (ev) => {
        if (ev.key === "ArrowLeft") view.goLeft();
        else if (ev.key === "ArrowRight") view.goRight();
      });
      // Bubble clicks: the bubble sits just right of the paragraph's last character.
      doc.addEventListener("click", (ev) => {
        if (doc.getSelection()?.isCollapsed === false) return;
        for (const b of bubblesRef.current.get(index) ?? []) {
          const rects = b.range.getClientRects();
          const r = rects[rects.length - 1];
          if (!r) continue;
          if (ev.clientX >= r.left && ev.clientX <= r.right + BUBBLE_W && ev.clientY >= r.top - 4 && ev.clientY <= r.bottom + 4) {
            lastBubbleClick.current = Date.now();
            openBlock(index, b.block);
            return;
          }
        }
      });
    }) as EventListener);

    view.addEventListener("relocate", ((e: CustomEvent) => {
      const d = e.detail as { cfi: string; fraction: number; tocItem?: { label?: string } };
      propsRef.current.onSelect(null);
      propsRef.current.onRelocate({
        location: d.cfi,
        progress: d.fraction ?? 0,
        label: d.tocItem?.label?.trim() ?? "",
      });
    }) as EventListener);

    // A section was rendered: draw its highlights and bubbles.
    view.addEventListener("create-overlay", ((e: CustomEvent) => {
      const { index } = e.detail as { index: number };
      for (const a of drawnRef.current.values()) {
        try {
          if (view.resolveNavigation(cfiOf(a)).index === index)
            view.addAnnotation({ value: cfiOf(a), color: a.color, mine: a.authorId === propsRef.current.meId });
        } catch {
          /* unresolvable CFI: skip */
        }
      }
      bubblesRef.current.delete(index);
      setTimeout(refreshBubbles);
    }) as EventListener);

    view.addEventListener("draw-annotation", ((e: CustomEvent) => {
      const { draw, annotation } = e.detail;
      const key = (annotation.color in COLORS ? annotation.color : "yellow") as keyof typeof COLORS;
      // Mine: filled highlight. Friends': underline, so the page stays readable.
      if (annotation.mine) draw(Overlayer.highlight, { color: COLORS[key] });
      else draw(Overlayer.underline, { color: INK_COLORS[key], width: 3 });
    }) as EventListener);

    view.addEventListener("show-annotation", ((e: CustomEvent) => {
      const { value, index, range } = e.detail as { value: string; index: number; range: Range };
      // Let a bubble click on the same pointer event win.
      setTimeout(() => {
        if (Date.now() - lastBubbleClick.current < 300) return;
        const block = blockOf(range.startContainer);
        if (!block) return;
        if (value.startsWith("bubble:")) return openBlock(index, block);
        const a = drawnRef.current.get(value);
        if (a) openBlock(index, block, a.id);
      });
    }) as EventListener);

    (async () => {
      try {
        await view.open(new File([props.data], props.book.fileName));
        if (disposed) return;
        view.renderer.setAttribute("max-inline-size", "720px");
        view.renderer.setAttribute("margin", "56px");
        view.renderer.setStyles?.(BOOK_CSS);
        propsRef.current.onToc(toToc(view.book.toc));
        await view.init({ lastLocation: props.book.location, showTextStart: true });
      } catch (err) {
        console.error(err);
        propsRef.current.onError(`无法打开这本 EPUB：${err}`);
      }
    })();

    return () => {
      disposed = true;
      view.close();
      view.remove();
      viewRef.current = null;
      docsRef.current.clear();
      bubblesRef.current.clear();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.data]);

  // ---- keep highlights in sync with the annotation list -------------------
  useEffect(() => {
    // Before the book is open, just record them: "create-overlay" draws them later.
    const view = viewRef.current?.book ? viewRef.current : null;
    const drawn = drawnRef.current;
    const me = props.meId;
    const draw = (a: Annotation) =>
      view?.addAnnotation({ value: cfiOf(a), color: a.color, mine: a.authorId === me }).catch(() => {});
    // Paragraph comments (color "none") have no highlight, only a bubble.
    const next = new Map(
      props.annotations.filter((a) => isEpub(a) && a.color !== "none").map((a) => [cfiOf(a), a]),
    );
    for (const [cfi, old] of drawn) {
      const a = next.get(cfi);
      if (!a) {
        drawn.delete(cfi);
        view?.deleteAnnotation({ value: cfi }).catch(() => {});
      } else if (a.color !== old.color || a.authorId !== old.authorId) {
        drawn.set(cfi, a);
        draw(a);
      }
    }
    for (const [cfi, a] of next) {
      if (!drawn.has(cfi)) {
        drawn.set(cfi, a);
        draw(a);
      } else drawn.set(cfi, a);
    }
    refreshBubbles();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.annotations, props.commentCounts, props.meId]);

  return <div ref={hostRef} className="epub-host" />;
});
