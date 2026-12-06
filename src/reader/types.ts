import type { Anchor, Annotation, Book } from "../lib/api";
import type { Quote } from "../lib/locate";

export interface SelectionInfo {
  anchor: Anchor;
  quote: string;
  prefix: string;
  suffix: string;
  /** Where to place the toolbar, in viewport coordinates. */
  rect: DOMRect;
}

export interface TocEntry {
  label: string;
  target: string | number;
  subitems?: TocEntry[];
}

export interface Relocation {
  location: string;
  progress: number; // 0..1
  label: string;
}

/** Open the comment threads of one paragraph (EPUB) or line cluster (PDF). */
export interface ThreadsRequest {
  ids: string[];
  focusId?: string;
  /** EPUB only: the whole paragraph, so a new paragraph comment can be added. */
  paragraph?: Omit<SelectionInfo, "rect">;
}

export interface ViewProps {
  book: Book;
  data: ArrayBuffer;
  annotations: Annotation[];
  meId: string;
  /** Comments (note + replies) per annotation id; drives the bubbles. */
  commentCounts: Record<string, number>;
  onSelect(sel: SelectionInfo | null): void;
  onOpenThreads(req: ThreadsRequest): void;
  onRelocate(loc: Relocation): void;
  onToc(toc: TocEntry[]): void;
  onError(message: string): void;
}

export interface ViewHandle {
  goTo(target: string | number): void;
  goToAnnotation(a: Annotation): void;
  prev(): void;
  next(): void;
  clearSelection(): void;
  /** Find each quote in this file; null where it cannot be found. */
  locate(quotes: Quote[]): Promise<(Anchor | null)[]>;
}
