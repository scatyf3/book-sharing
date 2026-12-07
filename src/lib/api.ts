// Thin typed wrappers over the Rust commands in src-tauri/src/lib.rs.
import { invoke } from "@tauri-apps/api/core";

export type BookFormat = "epub" | "pdf";

export interface Book {
  id: string; // sha256 of the file
  format: BookFormat;
  title: string;
  author: string;
  fileName: string;
  addedAt: number;
  openedAt: number | null;
  location: string | null;
  progress: number;
  hasCover: boolean;
}

/** EPUB: a CFI range. */
export interface EpubAnchor {
  kind: "epub";
  cfi: string;
}

/** A rect on a PDF page, normalised to 0..1 of the page size. */
export interface PdfRect {
  page: number; // 1-based
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface PdfAnchor {
  kind: "pdf";
  rects: PdfRect[];
}

/** An imported annotation whose passage could not be found in this file. */
export interface NoAnchor {
  kind: "none";
}

export type Anchor = EpubAnchor | PdfAnchor | NoAnchor;

export type HighlightColor = "yellow" | "green" | "blue" | "pink";
/** "none" = a paragraph comment: no highlight, only the comment bubble. */
export type AnnotationColor = HighlightColor | "none";

export interface Annotation {
  id: string;
  bookId: string;
  authorId: string;
  anchor: Anchor;
  /** sha256 of the file `anchor` points into. */
  anchorBook: string;
  /** W3C TextQuoteSelector: lets us re-find the passage in another copy of the book. */
  quote: string;
  prefix: string;
  suffix: string;
  color: AnnotationColor;
  note: string;
  createdAt: number;
  updatedAt: number;
  deleted?: boolean;
}

export interface Person {
  id: string;
  name: string;
  updatedAt: number;
}

export interface Reply {
  id: string;
  annotationId: string;
  bookId: string;
  authorId: string;
  text: string;
  createdAt: number;
  updatedAt: number;
  deleted?: boolean;
}

export interface Like {
  targetId: string;
  authorId: string;
  bookId: string;
  updatedAt: number;
  deleted?: boolean;
}

export interface NotesBundle {
  format: string;
  version: number;
  exportedAt: number;
  exportedBy: Person;
  book: { id: string; format: BookFormat; title: string; author: string };
  people: Person[];
  annotations: Annotation[];
  replies: Reply[];
  likes: Like[];
}

export interface Friend {
  id: string; // their device key (hex)
  name: string;
  /** "demo" = a built-in example friend; never contacted. */
  status: "friend" | "pending" | "blocked" | "demo";
  addedAt: number;
  lastSyncAt: number | null;
  lastError: string | null;
}

export interface SyncInfo {
  online: boolean;
  shareCode: string;
  relayUrl: string | null;
  syncing: boolean;
}

export interface MergeStats {
  annotations: number;
  replies: number;
  likes: number;
  people: number;
}

export const api = {
  importBook: (path: string) => invoke<Book>("import_book", { path }),
  listBooks: () => invoke<Book[]>("list_books"),
  getBook: (id: string) => invoke<Book>("get_book", { id }),
  readBookFile: (id: string) => invoke<ArrayBuffer>("read_book_file", { id }),
  updateBookMeta: (id: string, title: string, author: string) =>
    invoke<void>("update_book_meta", { id, title, author }),
  saveCover: async (id: string, blob: Blob) =>
    invoke<void>("save_cover", new Uint8Array(await blob.arrayBuffer()), {
      headers: { "x-book-id": id },
    }),
  readCover: (id: string) => invoke<ArrayBuffer>("read_cover", { id }),
  saveProgress: (id: string, location: string, progress: number) =>
    invoke<void>("save_progress", { id, location, progress }),
  deleteBook: (id: string) => invoke<void>("delete_book", { id }),
  listAnnotations: (bookId: string) => invoke<Annotation[]>("list_annotations", { bookId }),
  upsertAnnotation: (annotation: Annotation) => invoke<void>("upsert_annotation", { annotation }),
  deleteAnnotation: (bookId: string, id: string) => invoke<void>("delete_annotation", { bookId, id }),

  getMe: () => invoke<Person>("get_me"),
  setMyName: (name: string) => invoke<Person>("set_my_name", { name }),
  listPeople: () => invoke<Person[]>("list_people"),

  listReplies: (bookId: string) => invoke<Reply[]>("list_replies", { bookId }),
  upsertReply: (reply: Reply) => invoke<void>("upsert_reply", { reply }),
  deleteReply: (bookId: string, id: string) => invoke<void>("delete_reply", { bookId, id }),
  listLikes: (bookId: string) => invoke<Like[]>("list_likes", { bookId }),
  setLike: (targetId: string, bookId: string, liked: boolean) =>
    invoke<void>("set_like", { targetId, bookId, liked }),

  exportNotes: (bookId: string, path: string) => invoke<number>("export_notes", { bookId, path }),
  readNotesBundle: (path: string) => invoke<NotesBundle>("read_notes_bundle", { path }),
  mergeNotes: (bookId: string, bundle: NotesBundle) => invoke<MergeStats>("merge_notes", { bookId, bundle }),
  loadDemo: (friends: Person[]) => invoke<{ book: Book; created: boolean }>("load_demo", { friends }),
  setLocalAnchor: (bookId: string, id: string, anchor: Anchor) =>
    invoke<void>("set_local_anchor", { bookId, id, anchor }),

  syncInfo: () => invoke<SyncInfo>("sync_info"),
  listFriends: () => invoke<Friend[]>("list_friends"),
  addFriend: (code: string, name?: string) => invoke<Friend>("add_friend", { code, name: name || null }),
  acceptFriend: (id: string) => invoke<void>("accept_friend", { id }),
  removeFriend: (id: string) => invoke<void>("remove_friend", { id }),
  syncNow: () => invoke<void>("sync_now"),
  setRelayUrl: (url: string) => invoke<void>("set_relay_url", { url }),

  apiInfo: () => invoke<ApiInfo>("api_info"),
  setApi: (enabled: boolean, port: number) => invoke<ApiInfo>("set_api", { enabled, port }),
  listApiTokens: () => invoke<ApiToken[]>("list_api_tokens"),
  /** The token is shown once; only its hash is kept. */
  createApiToken: (name: string) => invoke<string>("create_api_token", { name }),
  revokeApiToken: (id: string) => invoke<void>("revoke_api_token", { id }),
};

/** The local plugin API (src-tauri/src/api.rs). */
export interface ApiInfo {
  enabled: boolean;
  port: number;
  listening: boolean;
  error: string | null;
}

export interface ApiToken {
  id: string;
  name: string;
  createdAt: number;
  lastUsedAt: number | null;
}
