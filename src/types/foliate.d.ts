// Minimal typings for the parts of foliate-js (https://github.com/johnfactotum/foliate-js) we use.
declare module "foliate-js/view.js" {
  export interface TocItem {
    label: string;
    href: string;
    subitems?: TocItem[] | null;
  }
  export interface FoliateBook {
    metadata?: { title?: unknown; author?: unknown; language?: unknown };
    toc?: TocItem[];
    sections: { cfi?: string; createDocument?: () => Promise<Document> }[];
    getCover?: () => Promise<Blob | null>;
  }
  export function makeBook(file: File | string): Promise<FoliateBook>;
  export interface FoliateOverlayer {
    add(
      key: string,
      range: Range,
      draw: (rects: { left: number; top: number; right: number; bottom: number; width: number; height: number }[], opts?: any) => SVGElement,
      options?: unknown,
    ): void;
    remove(key: string): void;
  }
  export interface FoliateRenderer extends HTMLElement {
    setStyles?: (css: string) => void;
    getContents(): { index: number; doc: Document; overlayer?: FoliateOverlayer }[];
    next(): Promise<void>;
    prev(): Promise<void>;
  }
  export interface FoliateView extends HTMLElement {
    book: FoliateBook;
    renderer: FoliateRenderer;
    lastLocation?: { cfi: string; fraction: number };
    open(book: File | FoliateBook): Promise<void>;
    close(): void;
    init(opts: { lastLocation?: string | null; showTextStart?: boolean }): Promise<void>;
    goTo(target: string | number): Promise<{ index: number } | undefined>;
    goLeft(): Promise<void>;
    goRight(): Promise<void>;
    prev(): Promise<void>;
    next(): Promise<void>;
    getCFI(index: number, range?: Range): string;
    resolveNavigation(target: string | number): { index: number; anchor?: (doc: Document) => Range };
    addAnnotation(a: { value: string; [k: string]: unknown }): Promise<unknown>;
    deleteAnnotation(a: { value: string }): Promise<unknown>;
  }
}

declare module "foliate-js/overlayer.js" {
  type Draw = (rects: DOMRectList | DOMRect[], options?: Record<string, unknown>) => SVGElement;
  export class Overlayer {
    static highlight: Draw;
    static underline: Draw;
    static outline: Draw;
  }
}

declare module "foliate-js/epubcfi.js" {
  export function compare(a: string, b: string): number;
}
