import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import type { PDFDocumentProxy, RenderTask } from "pdfjs-dist";
import "pdfjs-dist/web/pdf_viewer.css";
import type { Anchor, Annotation, PdfAnchor, PdfRect } from "../lib/api";
import { COLORS, INK_COLORS, quoteFromRange } from "../lib/anchor";
import { TextIndex, findQuote, type Quote } from "../lib/locate";
import { getDocument, pdfjs } from "../lib/pdf";
import type { TocEntry, ViewHandle, ViewProps } from "./types";

interface Slot {
  num: number; // 1-based
  baseW: number;
  baseH: number;
  el: HTMLDivElement;
  canvas: HTMLCanvasElement;
  text: HTMLDivElement;
  hl: HTMLDivElement;
  bubbles: HTMLDivElement;
  renderedAt: number; // scale it was rendered at, 0 = not rendered
  task?: RenderTask;
  textLayer?: InstanceType<typeof pdfjs.TextLayer>;
}

interface TextItemLike {
  str: string;
  transform: number[];
  width: number;
  height: number;
}

/** Annotations whose first lines are close together share one bubble. */
interface PdfGroup {
  page: number;
  y: number;
  h: number;
  ids: string[];
}

function groupPdf(annotations: Annotation[]): PdfGroup[] {
  const items = annotations
    .filter((a) => a.anchor.kind === "pdf" && a.anchor.rects.length)
    .map((a) => ({ a, r: (a.anchor as PdfAnchor).rects[0] }))
    .sort((p, q) => p.r.page - q.r.page || p.r.y - q.r.y);
  const groups: PdfGroup[] = [];
  for (const { a, r } of items) {
    const last = groups[groups.length - 1];
    if (last && last.page === r.page && r.y - last.y < 0.03) last.ids.push(a.id);
    else groups.push({ page: r.page, y: r.y, h: r.h, ids: [a.id] });
  }
  return groups;
}

const PAGE_GAP = 16;
const MAX_FIT_WIDTH = 920;

/** Merge the many per-span client rects of a selection into one rect per line. */
function mergeRects(rects: PdfRect[]): PdfRect[] {
  const sorted = [...rects].sort((a, b) => a.page - b.page || a.y - b.y || a.x - b.x);
  const out: PdfRect[] = [];
  for (const r of sorted) {
    const last = out[out.length - 1];
    const sameLine =
      last && last.page === r.page && Math.abs(last.y + last.h / 2 - (r.y + r.h / 2)) < Math.min(last.h, r.h) / 2;
    if (sameLine && r.x <= last.x + last.w + 0.01) {
      const x = Math.min(last.x, r.x);
      const y = Math.min(last.y, r.y);
      last.w = Math.max(last.x + last.w, r.x + r.w) - x;
      last.h = Math.max(last.y + last.h, r.y + r.h) - y;
      last.x = x;
      last.y = y;
    } else out.push({ ...r });
  }
  return out;
}

async function buildToc(pdf: PDFDocumentProxy): Promise<TocEntry[]> {
  const outline = await pdf.getOutline().catch(() => null);
  if (!outline) return [];
  const resolve = async (dest: unknown): Promise<number | null> => {
    try {
      const d = typeof dest === "string" ? await pdf.getDestination(dest) : dest;
      if (!Array.isArray(d)) return null;
      const ref = d[0];
      return typeof ref === "number" ? ref + 1 : (await pdf.getPageIndex(ref)) + 1;
    } catch {
      return null;
    }
  };
  type Node = { title: string; dest: unknown; items: Node[] };
  const walk = async (nodes: Node[]): Promise<TocEntry[]> =>
    Promise.all(
      nodes.map(async (n) => ({
        label: n.title,
        target: (await resolve(n.dest)) ?? 1,
        subitems: await walk(n.items ?? []),
      })),
    );
  return walk(outline as unknown as Node[]);
}

export const PdfView = forwardRef<ViewHandle, ViewProps>(function PdfView(props, ref) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const pagesRef = useRef<HTMLDivElement>(null);
  const pdfRef = useRef<PDFDocumentProxy | null>(null);
  const slotsRef = useRef<Slot[]>([]);
  const visibleRef = useRef(new Set<Slot>());
  const scaleRef = useRef(1);
  const propsRef = useRef(props);
  propsRef.current = props;
  const [zoom, setZoom] = useState(1);
  const zoomRef = useRef(zoom);
  const [loaded, setLoaded] = useState(false);
  const groupsRef = useRef<PdfGroup[]>([]);
  const pageTextCache = useRef(new Map<number, { index: TextIndex; items: TextItemLike[] }>());

  // ---- locate (re-anchoring) ----------------------------------------------
  const pageText = async (num: number) => {
    const cached = pageTextCache.current.get(num);
    if (cached) return cached;
    const page = await pdfRef.current!.getPage(num);
    const tc = await page.getTextContent();
    const items = tc.items.filter((i) => "str" in i) as unknown as TextItemLike[];
    const entry = { index: new TextIndex(items.map((i) => i.str)), items };
    pageTextCache.current.set(num, entry);
    return entry;
  };

  const locate = async (quotes: Quote[]): Promise<(Anchor | null)[]> => {
    const pdf = pdfRef.current;
    if (!pdf) return quotes.map(() => null);
    const out: (Anchor | null)[] = [];
    for (const q of quotes) {
      let best: { num: number; start: number; end: number; score: number } | null = null;
      for (let num = 1; num <= pdf.numPages; num++) {
        const m = findQuote((await pageText(num)).index.text, q);
        if (m && (!best || m.score > best.score)) best = { num, ...m };
      }
      if (!best) {
        out.push(null);
        continue;
      }
      const { index, items } = pageTextCache.current.get(best.num)!;
      const vp = (await pdf.getPage(best.num)).getViewport({ scale: 1 });
      // character span per text item
      const spans = new Map<number, [number, number]>();
      for (let k = best.start; k < best.end; k++) {
        const it = index.chunk[k];
        const off = index.offset[k];
        const s = spans.get(it);
        spans.set(it, s ? [Math.min(s[0], off), Math.max(s[1], off)] : [off, off]);
      }
      const rects: PdfRect[] = [];
      for (const [it, [c0, c1]] of spans) {
        const item = items[it];
        const len = item.str.length || 1;
        const [, , c, d, e, f] = item.transform;
        const h = item.height || Math.hypot(c, d);
        const x0 = e + (item.width * c0) / len;
        const x1 = e + (item.width * (c1 + 1)) / len;
        const [ax, ay] = vp.convertToViewportPoint(x0, f - h * 0.2);
        const [bx, by] = vp.convertToViewportPoint(x1, f + h * 0.9);
        rects.push({
          page: best.num,
          x: Math.min(ax, bx) / vp.width,
          y: Math.min(ay, by) / vp.height,
          w: Math.abs(bx - ax) / vp.width,
          h: Math.abs(by - ay) / vp.height,
        });
      }
      out.push({ kind: "pdf", rects: mergeRects(rects) });
    }
    return out;
  };

  // ---- positions ----------------------------------------------------------
  const currentPosition = (): { page: number; frac: number } => {
    const sc = scrollRef.current!;
    const probe = sc.scrollTop + sc.clientHeight * 0.25;
    for (const s of slotsRef.current) {
      const top = s.el.offsetTop;
      const h = s.el.offsetHeight;
      if (probe < top + h + PAGE_GAP) return { page: s.num, frac: Math.max(0, (sc.scrollTop - top) / h) };
    }
    return { page: 1, frac: 0 };
  };

  const scrollToPage = (page: number, frac = 0) => {
    const s = slotsRef.current[Math.min(Math.max(page, 1), slotsRef.current.length) - 1];
    if (s) scrollRef.current!.scrollTop = s.el.offsetTop + frac * s.el.offsetHeight - 8;
  };

  useImperativeHandle(ref, () => ({
    goTo: (t) => scrollToPage(typeof t === "number" ? t : parseInt(t, 10) || 1),
    goToAnnotation: (a) => {
      if (a.anchor.kind !== "pdf") return;
      const r = a.anchor.rects[0];
      if (r) scrollToPage(r.page, Math.max(0, r.y - 0.15));
    },
    prev: () => scrollRef.current!.scrollBy({ top: -scrollRef.current!.clientHeight * 0.9, behavior: "smooth" }),
    next: () => scrollRef.current!.scrollBy({ top: scrollRef.current!.clientHeight * 0.9, behavior: "smooth" }),
    clearSelection: () => getSelection()?.removeAllRanges(),
    locate,
  }));

  // ---- rendering ----------------------------------------------------------
  const unrender = (s: Slot) => {
    s.task?.cancel();
    s.textLayer?.cancel();
    s.task = undefined;
    s.textLayer = undefined;
    s.canvas.width = 0;
    s.canvas.height = 0;
    s.text.replaceChildren();
    s.renderedAt = 0;
  };

  const render = async (s: Slot) => {
    const pdf = pdfRef.current;
    const scale = scaleRef.current;
    if (!pdf || s.renderedAt === scale) return;
    unrender(s);
    s.renderedAt = scale;
    try {
      const page = await pdf.getPage(s.num);
      if (s.renderedAt !== scale) return;
      const viewport = page.getViewport({ scale });
      const dpr = window.devicePixelRatio || 1;
      s.canvas.width = Math.floor(viewport.width * dpr);
      s.canvas.height = Math.floor(viewport.height * dpr);
      s.task = page.render({
        canvas: s.canvas,
        viewport,
        transform: dpr !== 1 ? [dpr, 0, 0, dpr, 0, 0] : undefined,
      });
      await s.task.promise;
      if (s.renderedAt !== scale) return;
      s.textLayer = new pdfjs.TextLayer({
        textContentSource: page.streamTextContent(),
        container: s.text,
        viewport,
      });
      await s.textLayer.render();
      const end = document.createElement("div");
      end.className = "endOfContent";
      s.text.append(end);
    } catch (err) {
      if ((err as Error)?.name !== "RenderingCancelledException") console.error(err);
    }
  };

  const layout = () => {
    const sc = scrollRef.current;
    const slots = slotsRef.current;
    if (!sc || !slots.length) return;
    const maxW = Math.max(...slots.map((s) => s.baseW));
    // 44px side padding each way leaves room for the comment bubbles in the right margin.
    const fit = Math.min(sc.clientWidth - 88, MAX_FIT_WIDTH) / maxW;
    const scale = Math.max(0.2, fit * zoomRef.current);
    const pos = loaded ? currentPosition() : null;
    scaleRef.current = scale;
    for (const s of slots) {
      s.el.style.width = `${Math.floor(s.baseW * scale)}px`;
      s.el.style.height = `${Math.floor(s.baseH * scale)}px`;
      s.el.style.setProperty("--total-scale-factor", String(scale));
      if (s.renderedAt && s.renderedAt !== scale) unrender(s);
    }
    if (pos) scrollToPage(pos.page, pos.frac);
    visibleRef.current.forEach(render);
  };

  const drawHighlights = () => {
    const { annotations, meId, commentCounts } = propsRef.current;
    const byPage = new Map<number, { a: Annotation; r: PdfRect }[]>();
    for (const a of annotations) {
      if (a.anchor.kind !== "pdf" || a.color === "none") continue;
      for (const r of a.anchor.rects) {
        const list = byPage.get(r.page) ?? [];
        list.push({ a, r });
        byPage.set(r.page, list);
      }
    }
    const groups = groupPdf(annotations);
    groupsRef.current = groups;
    for (const s of slotsRef.current) {
      s.hl.replaceChildren(
        ...(byPage.get(s.num) ?? []).map(({ a, r }) => {
          const d = document.createElement("div");
          d.dataset.id = a.id;
          const key = (a.color in COLORS ? a.color : "yellow") as keyof typeof COLORS;
          const mine = a.authorId === meId;
          const color = mine ? COLORS[key] : INK_COLORS[key];
          // Mine: filled. Friends': underline.
          d.className = mine ? "mine" : "theirs";
          d.style.cssText = `left:${r.x * 100}%;top:${r.y * 100}%;width:${r.w * 100}%;height:${r.h * 100}%;--c:${color}`;
          return d;
        }),
      );
      s.bubbles.replaceChildren(
        ...groups
          .filter((g) => g.page === s.num)
          .flatMap((g) => {
            const count = g.ids.reduce((n, id) => n + (commentCounts[id] ?? 0), 0);
            if (!count) return [];
            const b = document.createElement("button");
            b.className = "pdf-bubble";
            b.textContent = count > 99 ? "99+" : String(count);
            b.style.top = `${(g.y + g.h / 2) * 100}%`;
            b.title = "查看段评";
            b.onclick = (e) => {
              e.stopPropagation();
              propsRef.current.onOpenThreads({ ids: g.ids });
            };
            return [b];
          }),
      );
    }
  };

  // ---- open document ------------------------------------------------------
  useEffect(() => {
    let disposed = false;
    const sc = scrollRef.current!;
    const host = pagesRef.current!;
    const observer = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          const s = slotsRef.current.find((x) => x.el === e.target);
          if (!s) continue;
          if (e.isIntersecting) {
            visibleRef.current.add(s);
            render(s);
          } else {
            visibleRef.current.delete(s);
            unrender(s);
          }
        }
      },
      { root: sc, rootMargin: "150% 0px" },
    );

    pageTextCache.current.clear();
    (async () => {
      try {
        const pdf = await getDocument(props.data);
        if (disposed) return void pdf.loadingTask.destroy();
        pdfRef.current = pdf;
        const slots: Slot[] = [];
        for (let num = 1; num <= pdf.numPages; num++) {
          const page = await pdf.getPage(num);
          const vp = page.getViewport({ scale: 1 });
          const el = document.createElement("div");
          el.className = "pdf-page";
          el.dataset.page = String(num);
          el.style.setProperty("--scale-round-x", "1px");
          el.style.setProperty("--scale-round-y", "1px");
          const canvas = document.createElement("canvas");
          const hl = document.createElement("div");
          hl.className = "pdf-hl";
          const text = document.createElement("div");
          text.className = "textLayer";
          const bubbles = document.createElement("div");
          bubbles.className = "pdf-bubbles";
          el.append(canvas, hl, text, bubbles);
          slots.push({ num, baseW: vp.width, baseH: vp.height, el, canvas, text, hl, bubbles, renderedAt: 0 });
        }
        if (disposed) return;
        slotsRef.current = slots;
        host.replaceChildren(...slots.map((s) => s.el));
        layout();
        slots.forEach((s) => observer.observe(s.el));
        drawHighlights();
        const [p, f] = (props.book.location ?? "1").split(":");
        scrollToPage(parseInt(p, 10) || 1, parseFloat(f) || 0);
        setLoaded(true);
        propsRef.current.onToc(await buildToc(pdf));
      } catch (err) {
        console.error(err);
        propsRef.current.onError(`无法打开这个 PDF：${err}`);
      }
    })();

    return () => {
      disposed = true;
      observer.disconnect();
      slotsRef.current.forEach(unrender);
      slotsRef.current = [];
      visibleRef.current.clear();
      pdfRef.current?.loadingTask.destroy();
      pdfRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.data]);

  // ---- zoom / resize ------------------------------------------------------
  useEffect(() => {
    zoomRef.current = zoom;
    layout();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [zoom]);

  useEffect(() => {
    const sc = scrollRef.current!;
    let lastW = sc.clientWidth;
    let t: number | undefined;
    const ro = new ResizeObserver(() => {
      if (sc.clientWidth === lastW) return;
      lastW = sc.clientWidth;
      clearTimeout(t);
      t = window.setTimeout(layout, 150);
    });
    ro.observe(sc);
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      setZoom((z) => Math.min(4, Math.max(0.4, +(z * (e.deltaY < 0 ? 1.1 : 1 / 1.1)).toFixed(2))));
    };
    sc.addEventListener("wheel", onWheel, { passive: false });
    return () => {
      ro.disconnect();
      sc.removeEventListener("wheel", onWheel);
      clearTimeout(t);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded]);

  useEffect(drawHighlights, [props.annotations, props.commentCounts, props.meId]);

  // ---- scroll => relocate -------------------------------------------------
  useEffect(() => {
    if (!loaded) return;
    const sc = scrollRef.current!;
    let raf = 0;
    const report = () => {
      raf = 0;
      const { page, frac } = currentPosition();
      const n = slotsRef.current.length;
      propsRef.current.onRelocate({
        location: `${page}:${frac.toFixed(3)}`,
        progress: n > 1 ? (page - 1 + Math.min(frac, 1)) / n : 1,
        label: `第 ${page} / ${n} 页`,
      });
    };
    const onScroll = () => {
      propsRef.current.onSelect(null);
      if (!raf) raf = requestAnimationFrame(report);
    };
    sc.addEventListener("scroll", onScroll);
    report();
    return () => {
      sc.removeEventListener("scroll", onScroll);
      cancelAnimationFrame(raf);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded]);

  // ---- selection & clicks -------------------------------------------------
  const slotAt = (x: number, y: number) =>
    slotsRef.current.find((s) => {
      const r = s.el.getBoundingClientRect();
      return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
    });

  const onPointerDown = (e: React.PointerEvent) => {
    (e.target as HTMLElement).closest(".textLayer")?.classList.add("selecting");
  };

  const onPointerUp = () => {
    document.querySelectorAll(".textLayer.selecting").forEach((el) => el.classList.remove("selecting"));
    setTimeout(() => {
      const sel = getSelection();
      if (!sel || sel.isCollapsed || !sel.rangeCount) return propsRef.current.onSelect(null);
      const range = sel.getRangeAt(0);
      if (!pagesRef.current?.contains(range.commonAncestorContainer)) return;
      const rects: PdfRect[] = [];
      for (const r of range.getClientRects()) {
        if (r.width < 1 || r.height < 1) continue;
        const s = slotAt(r.left + r.width / 2, r.top + r.height / 2);
        if (!s) continue;
        const pr = s.el.getBoundingClientRect();
        const n = { page: s.num, x: (r.left - pr.left) / pr.width, y: (r.top - pr.top) / pr.height, w: r.width / pr.width, h: r.height / pr.height };
        if (n.h > 0.15) continue; // the end-of-content filler, not text
        rects.push(n);
      }
      const startRoot = range.startContainer.parentElement?.closest(".textLayer");
      const endRoot = range.endContainer.parentElement?.closest(".textLayer") ?? startRoot;
      if (!rects.length || !startRoot || !endRoot) return propsRef.current.onSelect(null);
      const q = quoteFromRange(range, startRoot, endRoot);
      if (!q.quote) return propsRef.current.onSelect(null);
      propsRef.current.onSelect({
        anchor: { kind: "pdf", rects: mergeRects(rects) },
        ...q,
        rect: range.getBoundingClientRect(),
      });
    });
  };

  const onClick = (e: React.MouseEvent) => {
    const sel = getSelection();
    if (sel && !sel.isCollapsed) return;
    const s = slotAt(e.clientX, e.clientY);
    if (!s) return;
    for (const d of s.hl.children as HTMLCollectionOf<HTMLElement>) {
      const r = d.getBoundingClientRect();
      const tol = 3; // px, so the gap between two lines of one highlight still counts
      if (e.clientX >= r.left - tol && e.clientX <= r.right + tol && e.clientY >= r.top - tol && e.clientY <= r.bottom + tol) {
        const id = d.dataset.id!;
        const group = groupsRef.current.find((g) => g.ids.includes(id));
        propsRef.current.onOpenThreads({ ids: group?.ids ?? [id], focusId: id });
        return;
      }
    }
  };

  return (
    <div className="pdf-wrap">
      <div
        ref={scrollRef}
        className="pdf-scroll"
        onPointerDown={onPointerDown}
        onPointerUp={onPointerUp}
        onClick={onClick}
      >
        <div ref={pagesRef} className="pdf-pages" />
      </div>
      <div className="pdf-zoom">
        <button onClick={() => setZoom((z) => Math.max(0.4, +(z / 1.2).toFixed(2)))} title="缩小">−</button>
        <button onClick={() => setZoom(1)} title="适合宽度">{Math.round(zoom * 100)}%</button>
        <button onClick={() => setZoom((z) => Math.min(4, +(z * 1.2).toFixed(2)))} title="放大">+</button>
      </div>
    </div>
  );
});
