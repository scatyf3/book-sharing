import type { BookFormat } from "./api";
import { makeBook } from "foliate-js/view.js";
import { getDocument } from "./pdf";

export interface BookMeta {
  title: string;
  author: string;
  cover: Blob | null;
}

type LangMap = string | Record<string, string> | null | undefined;

export function formatLanguageMap(x: LangMap): string {
  if (!x) return "";
  if (typeof x === "string") return x;
  const keys = Object.keys(x);
  return x[keys[0]] ?? "";
}

export function formatContributor(x: unknown): string {
  if (!x) return "";
  if (typeof x === "string") return x;
  if (Array.isArray(x)) return x.map(formatContributor).filter(Boolean).join("、");
  if (typeof x === "object" && "name" in (x as object))
    return formatLanguageMap((x as { name: LangMap }).name);
  return "";
}

async function epubMeta(data: ArrayBuffer, fileName: string): Promise<BookMeta> {
  const book = await makeBook(new File([data], fileName));
  const cover = (await book.getCover?.().catch(() => null)) ?? null;
  return {
    title: formatLanguageMap(book.metadata?.title as LangMap),
    author: formatContributor(book.metadata?.author),
    cover,
  };
}

async function pdfMeta(data: ArrayBuffer): Promise<BookMeta> {
  const pdf = await getDocument(data);
  try {
    const { info } = (await pdf.getMetadata().catch(() => ({ info: {} }))) as {
      info: { Title?: string; Author?: string };
    };
    const page = await pdf.getPage(1);
    const base = page.getViewport({ scale: 1 });
    const viewport = page.getViewport({ scale: 360 / base.width });
    const canvas = document.createElement("canvas");
    canvas.width = Math.ceil(viewport.width);
    canvas.height = Math.ceil(viewport.height);
    await page.render({ canvas, viewport }).promise;
    const cover = await new Promise<Blob | null>((r) => canvas.toBlob(r, "image/jpeg", 0.85));
    return { title: info.Title?.trim() ?? "", author: info.Author?.trim() ?? "", cover };
  } finally {
    pdf.loadingTask.destroy();
  }
}

export function extractMeta(data: ArrayBuffer, format: BookFormat, fileName: string) {
  return format === "epub" ? epubMeta(data, fileName) : pdfMeta(data);
}
