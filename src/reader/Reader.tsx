import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import {
  api,
  type Annotation,
  type Book,
  type HighlightColor,
  type Like,
  type NotesBundle,
  type Person,
  type Reply,
} from "../lib/api";
import { COLORS, anchorKey } from "../lib/anchor";
import { sanitizeAnchor } from "../lib/locate";
import { byPosition } from "../lib/sort";
import { EpubView } from "./EpubView";
import { PdfView } from "./PdfView";
import { AnnotationEditor, SelectionToolbar } from "./Popovers";
import { ThreadPanel, type LikeInfo } from "./ThreadPanel";
import type { Relocation, SelectionInfo, ThreadsRequest, TocEntry, ViewHandle } from "./types";

type Panel = "toc" | "notes" | null;
type NotesFilter = "all" | "mine" | "others";

function TocList({ items, onPick }: { items: TocEntry[]; onPick(t: string | number): void }) {
  return (
    <ul className="toc">
      {items.map((it, i) => (
        <li key={i}>
          <button onClick={() => onPick(it.target)}>{it.label || "（无标题）"}</button>
          {it.subitems?.length ? <TocList items={it.subitems} onPick={onPick} /> : null}
        </li>
      ))}
    </ul>
  );
}

const sameTitle = (a: string, b: string) => a.replace(/\s+/g, "").toLowerCase() === b.replace(/\s+/g, "").toLowerCase();

export function Reader({ bookId, me, onBack }: { bookId: string; me: Person; onBack(): void }) {
  const [book, setBook] = useState<Book | null>(null);
  const [data, setData] = useState<ArrayBuffer | null>(null);
  const [storedPeople, setPeople] = useState<Map<string, Person>>(new Map());
  // My current name always wins over whatever was loaded.
  const people = useMemo(() => new Map(storedPeople).set(me.id, me), [storedPeople, me]);
  const [annotations, setAnnotations] = useState<Annotation[]>([]);
  // Synced from a friend whose file differs: hidden until re-found in this file.
  const [unplaced, setUnplaced] = useState<Annotation[]>([]);
  const [viewReady, setViewReady] = useState(false);
  const [replies, setReplies] = useState<Reply[]>([]);
  const [likes, setLikes] = useState<Like[]>([]);
  const [toc, setToc] = useState<TocEntry[]>([]);
  const [loc, setLoc] = useState<Relocation | null>(null);
  const [selection, setSelection] = useState<SelectionInfo | null>(null);
  const [editing, setEditing] = useState<{ id: string; rect: DOMRect } | null>(null);
  const [threads, setThreads] = useState<ThreadsRequest | null>(null);
  const [panel, setPanel] = useState<Panel>(null);
  const [filter, setFilter] = useState<NotesFilter>("all");
  const [error, setError] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const viewRef = useRef<ViewHandle>(null);
  const saveTimer = useRef<number | undefined>(undefined);

  const fail = useCallback((e: unknown) => setError(String(e)), []);
  const notify = useCallback((msg: string) => {
    setToast(msg);
    window.setTimeout(() => setToast((t) => (t === msg ? null : t)), 4000);
  }, []);

  /** (Re)load everything that can change through a bundle import. */
  const loadNotes = useCallback(async () => {
    const [anns, reps, lks, ppl] = await Promise.all([
      api.listAnnotations(bookId),
      api.listReplies(bookId),
      api.listLikes(bookId),
      api.listPeople(),
    ]);
    const all = anns.map((a) => ({ ...a, anchor: sanitizeAnchor(a.anchor) }));
    setAnnotations(all.filter((a) => a.anchorBook === bookId));
    setUnplaced(all.filter((a) => a.anchorBook !== bookId));
    setReplies(reps);
    setLikes(lks);
    setPeople(new Map(ppl.map((p) => [p.id, p])));
  }, [bookId]);

  useEffect(() => {
    let cancelled = false;
    Promise.all([api.getBook(bookId), api.readBookFile(bookId), loadNotes()])
      .then(([b, d]) => {
        if (cancelled) return;
        setBook(b);
        setData(d);
      })
      .catch(fail);
    return () => {
      cancelled = true;
    };
  }, [bookId, loadNotes, fail]);

  // Notes arriving over P2P sync while this book is open.
  useEffect(() => {
    const un = listen<string[]>("notes-changed", (e) => {
      if (e.payload.includes(bookId)) loadNotes().catch(console.error);
    });
    return () => {
      un.then((f) => f());
    };
  }, [bookId, loadNotes]);

  // Re-find friends' notes made in another file, once, and remember where.
  const placing = useRef(false);
  useEffect(() => {
    if (!viewReady || !unplaced.length || placing.current || !viewRef.current) return;
    placing.current = true;
    const batch = unplaced;
    (async () => {
      const found = await viewRef.current!.locate(batch.map((a) => ({ quote: a.quote, prefix: a.prefix, suffix: a.suffix })));
      await Promise.all(batch.map((a, i) => api.setLocalAnchor(bookId, a.id, found[i] ?? { kind: "none" })));
      placing.current = false;
      await loadNotes();
    })().catch((e) => {
      placing.current = false;
      fail(e);
    });
  }, [viewReady, unplaced, bookId, loadNotes, fail]);

  // ---- derived ------------------------------------------------------------
  const repliesByAnnotation = useMemo(() => {
    const m = new Map<string, Reply[]>();
    for (const r of replies) m.set(r.annotationId, [...(m.get(r.annotationId) ?? []), r]);
    return m;
  }, [replies]);

  const likeInfo = useMemo(() => {
    const m = new Map<string, LikeInfo>();
    for (const l of likes) {
      const cur = m.get(l.targetId) ?? { count: 0, mine: false };
      m.set(l.targetId, { count: cur.count + 1, mine: cur.mine || l.authorId === me?.id });
    }
    return m;
  }, [likes, me]);

  const commentCounts = useMemo(() => {
    const c: Record<string, number> = {};
    for (const a of annotations) c[a.id] = (a.note.trim() ? 1 : 0) + (repliesByAnnotation.get(a.id)?.length ?? 0);
    return c;
  }, [annotations, repliesByAnnotation]);

  // ---- reading position ---------------------------------------------------
  const pending = useRef<Relocation | null>(null);
  const flush = useCallback(() => {
    clearTimeout(saveTimer.current);
    const p = pending.current;
    pending.current = null;
    if (p) api.saveProgress(bookId, p.location, p.progress).catch(console.error);
  }, [bookId]);
  useEffect(() => flush, [flush]);

  const onRelocate = useCallback(
    (l: Relocation) => {
      setLoc(l);
      setViewReady(true);
      pending.current = l;
      clearTimeout(saveTimer.current);
      saveTimer.current = window.setTimeout(flush, 800);
    },
    [flush],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement)?.closest?.("textarea, input")) return;
      if (e.key === "ArrowLeft" && book?.format === "epub") viewRef.current?.prev();
      else if (e.key === "ArrowRight" && book?.format === "epub") viewRef.current?.next();
      else if (e.key === "Escape") {
        setSelection(null);
        viewRef.current?.clearSelection();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [book?.format]);

  // ---- my annotations -----------------------------------------------------
  const newAnnotation = (sel: Omit<SelectionInfo, "rect">, color: Annotation["color"], note = ""): Annotation => {
    const now = Date.now();
    return {
      id: crypto.randomUUID(),
      bookId,
      authorId: me!.id,
      anchor: sel.anchor,
      anchorBook: bookId,
      quote: sel.quote,
      prefix: sel.prefix,
      suffix: sel.suffix,
      color,
      note,
      createdAt: now,
      updatedAt: now,
    };
  };

  const createAnnotation = async (color: HighlightColor, withNote: boolean) => {
    if (!selection || !me) return;
    const clear = () => {
      setSelection(null);
      viewRef.current?.clearSelection();
    };
    // Same passage highlighted again by me: reuse that annotation.
    const key = anchorKey(selection.anchor);
    const existing = annotations.find((a) => a.authorId === me.id && anchorKey(a.anchor) === key);
    if (existing) {
      if (withNote) setEditing({ id: existing.id, rect: selection.rect });
      else if (existing.color !== color) updateAnnotation(existing.id, { color });
      return clear();
    }
    const a = newAnnotation(selection, color);
    try {
      await api.upsertAnnotation(a);
      setAnnotations((list) => [...list, a]);
      if (withNote) setEditing({ id: a.id, rect: selection.rect });
    } catch (e) {
      fail(e);
    }
    clear();
  };

  const updateAnnotation = async (id: string, patch: Partial<Annotation>) => {
    const old = annotations.find((a) => a.id === id);
    if (!old) return;
    const next = { ...old, ...patch, updatedAt: Date.now() };
    setAnnotations((list) => list.map((a) => (a.id === id ? next : a)));
    await api.upsertAnnotation(next).catch(fail);
  };

  const deleteAnnotation = async (id: string) => {
    setEditing(null);
    setAnnotations((list) => list.filter((a) => a.id !== id));
    await api.deleteAnnotation(bookId, id).catch(fail);
  };

  // ---- comments, replies, likes ------------------------------------------
  const commentOnParagraph = async (text: string) => {
    const p = threads?.paragraph;
    if (!p || !me) return;
    const a = newAnnotation(p, "none", text);
    await api.upsertAnnotation(a);
    setAnnotations((list) => [...list, a]);
    setThreads((t) => t && { ...t, ids: [...t.ids, a.id], focusId: a.id });
  };

  const addReply = async (annotationId: string, text: string) => {
    if (!me) return;
    const now = Date.now();
    const r: Reply = { id: crypto.randomUUID(), annotationId, bookId, authorId: me.id, text, createdAt: now, updatedAt: now };
    await api.upsertReply(r);
    setReplies((list) => [...list, r]);
  };

  const deleteReply = async (id: string) => {
    setReplies((list) => list.filter((r) => r.id !== id));
    await api.deleteReply(bookId, id).catch(fail);
  };

  const toggleLike = async (targetId: string) => {
    if (!me) return;
    const liked = !likeInfo.get(targetId)?.mine;
    setLikes((list) =>
      liked
        ? [...list, { targetId, authorId: me.id, bookId, updatedAt: Date.now() }]
        : list.filter((l) => !(l.targetId === targetId && l.authorId === me.id)),
    );
    await api.setLike(targetId, bookId, liked).catch(fail);
  };

  // ---- notes bundle -------------------------------------------------------
  const exportNotes = async (given?: string) => {
    if (!book) return;
    const path = given ?? await save({
      defaultPath: `${book.title}-批注.json`,
      filters: [{ name: "批注包", extensions: ["json"] }],
    });
    if (!path) return;
    try {
      const n = await api.exportNotes(bookId, path);
      notify(`已导出 ${n} 条批注，把这个文件发给朋友，对方在同一本书里点"导入"即可`);
    } catch (e) {
      fail(e);
    }
  };

  const importNotes = async (given?: string) => {
    if (!book) return;
    const path = given ?? (await open({ filters: [{ name: "批注包", extensions: ["json"] }] }));
    if (!path || Array.isArray(path)) return;
    setBusy(true);
    try {
      const bundle: NotesBundle = await api.readNotesBundle(path);
      if (bundle.book.id !== book.id && !sameTitle(bundle.book.title, book.title)) {
        const ok = await ask(
          `这个批注包来自《${bundle.book.title}》，当前打开的是《${book.title}》。\n仍要导入吗？批注会按原文在这本书里重新定位。`,
          { title: "书名不一致", kind: "warning", okLabel: "导入", cancelLabel: "取消" },
        );
        if (!ok) return;
      }
      // Anchors made in another file are re-found from their quotes.
      const foreign = bundle.annotations.filter((a) => a.anchorBook !== book.id);
      const live = foreign.filter((a) => !a.deleted);
      const found = await viewRef.current!.locate(live.map((a) => ({ quote: a.quote, prefix: a.prefix, suffix: a.suffix })));
      const located = new Map(live.map((a, i) => [a.id, found[i]]));
      let missing = 0;
      for (const a of bundle.annotations) {
        if (a.anchorBook === book.id) {
          a.anchor = sanitizeAnchor(a.anchor);
          continue;
        }
        const anchor = located.get(a.id);
        if (!anchor && !a.deleted) missing++;
        a.anchor = anchor ?? { kind: "none" };
        a.anchorBook = book.id;
      }
      const stats = await api.mergeNotes(bookId, bundle);
      await loadNotes();
      const from = bundle.exportedBy?.name ? `来自 ${bundle.exportedBy.name}：` : "";
      const changed = stats.annotations + stats.replies + stats.likes;
      if (!changed) notify(`${from}没有新内容，这个批注包之前已经导入过了`);
      else
        notify(
          `${from}新增或更新了 ${stats.annotations} 条批注、${stats.replies} 条回复、${stats.likes} 个赞` +
            (stats.annotations && foreign.length ? `；其中 ${live.length - missing} 条按原文重新定位` : "") +
            (stats.annotations && missing ? `，${missing} 条在这个文件里没找到原文` : ""),
        );
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };

  // Dev-only hooks so end-to-end scripts can skip the native file dialogs.
  useEffect(() => {
    if (!import.meta.env.DEV) return;
    Object.assign(window, { __importNotesFrom: importNotes, __exportNotesTo: exportNotes });
  });

  // ---- render -------------------------------------------------------------
  const sorted = useMemo(() => {
    const list = annotations.filter((a) =>
      filter === "all" ? true : filter === "mine" ? a.authorId === me?.id : a.authorId !== me?.id,
    );
    return list.sort(byPosition);
  }, [annotations, filter, me]);
  const editingAnnotation = editing && annotations.find((a) => a.id === editing.id);
  const threadList = useMemo(
    () => (threads ? annotations.filter((a) => threads.ids.includes(a.id)).sort(byPosition) : []),
    [threads, annotations],
  );
  const hasOthers = annotations.some((a) => a.authorId !== me?.id);

  const viewProps = book &&
    data &&
    me && {
      book,
      data,
      annotations,
      meId: me.id,
      commentCounts,
      onSelect: setSelection,
      onOpenThreads: (req: ThreadsRequest) => {
        setSelection(null);
        setThreads(req);
      },
      onRelocate,
      onToc: setToc,
      onError: setError,
    };

  return (
    <div className="reader">
      <header className="reader-bar">
        <button className="icon-btn" onClick={onBack} title="返回书库">←</button>
        <button className={`icon-btn${panel === "toc" ? " on" : ""}`} onClick={() => setPanel(panel === "toc" ? null : "toc")}>
          目录
        </button>
        <button className={`icon-btn${panel === "notes" ? " on" : ""}`} onClick={() => setPanel(panel === "notes" ? null : "notes")}>
          批注 {annotations.length ? <span className="badge">{annotations.length}</span> : null}
        </button>
        <div className="reader-title">
          <strong>{book?.title ?? "加载中…"}</strong>
          {loc?.label ? <span className="muted"> · {loc.label}</span> : null}
        </div>
        <button className="icon-btn" onClick={() => importNotes()} disabled={busy} title="导入朋友发来的批注包">
          {busy ? "导入中…" : "导入批注"}
        </button>
        <button className="icon-btn" onClick={() => exportNotes()} title="导出这本书的批注，发给朋友">导出批注</button>
        <span className="muted progress-text">{loc ? `${Math.round(loc.progress * 100)}%` : ""}</span>
      </header>

      <div className="reader-body">
        {panel && (
          <aside className="side-panel">
            {panel === "toc" ? (
              toc.length ? (
                <TocList items={toc} onPick={(t) => viewRef.current?.goTo(t)} />
              ) : (
                <p className="empty">这本书没有目录</p>
              )
            ) : (
              <>
                {hasOthers && (
                  <div className="filter-tabs">
                    {(["all", "mine", "others"] as const).map((f) => (
                      <button key={f} className={filter === f ? "on" : ""} onClick={() => setFilter(f)}>
                        {{ all: "全部", mine: "我的", others: "朋友的" }[f]}
                      </button>
                    ))}
                  </div>
                )}
                {sorted.length ? (
                  <ul className="note-list">
                    {sorted.map((a) => {
                      const mine = a.authorId === me?.id;
                      const nReplies = repliesByAnnotation.get(a.id)?.length ?? 0;
                      return (
                        <li key={a.id} style={{ borderColor: a.color === "none" ? "var(--line)" : COLORS[a.color] }}>
                          {!mine && <div className="note-author">{people.get(a.authorId)?.name ?? "未知读者"}</div>}
                          {a.color !== "none" && (
                            <button className="note-quote" onClick={() => viewRef.current?.goToAnnotation(a)}>
                              {a.quote}
                            </button>
                          )}
                          {a.note && <p className="note-text">{a.note}</p>}
                          {a.anchor.kind === "none" && <div className="unanchored">原文没找到</div>}
                          <div className="note-meta">
                            <span className="muted">
                              {new Date(a.createdAt).toLocaleDateString()}
                              {nReplies ? ` · ${nReplies} 条回复` : ""}
                            </span>
                            <button
                              className="text-btn"
                              onClick={() => {
                                viewRef.current?.goToAnnotation(a);
                                setThreads({ ids: [a.id], focusId: a.id });
                              }}
                            >
                              评论
                            </button>
                            {mine && (
                              <button className="text-btn danger" onClick={() => deleteAnnotation(a.id)}>删除</button>
                            )}
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                ) : (
                  <p className="empty">选中文字即可划线或写批注</p>
                )}
              </>
            )}
          </aside>
        )}

        <main className="reader-main">
          {error && (
            <div className="error-bar" onClick={() => setError(null)}>
              {error}（点击关闭）
            </div>
          )}
          {viewProps &&
            (book!.format === "epub" ? (
              <>
                <button className="page-turn left" onClick={() => viewRef.current?.prev()} aria-label="上一页">‹</button>
                <EpubView ref={viewRef} {...viewProps} />
                <button className="page-turn right" onClick={() => viewRef.current?.next()} aria-label="下一页">›</button>
              </>
            ) : (
              <PdfView ref={viewRef} {...viewProps} />
            ))}
          {toast && <div className="toast" onClick={() => setToast(null)}>{toast}</div>}
        </main>

        {threads && me && (
          <ThreadPanel
            key={threads.ids.join(",") + (threads.paragraph ? "p" : "")}
            threads={threadList}
            focusId={threads.focusId}
            canComment={!!threads.paragraph}
            me={me}
            people={people}
            replies={repliesByAnnotation}
            likes={likeInfo}
            onComment={commentOnParagraph}
            onReply={addReply}
            onDeleteReply={deleteReply}
            onToggleLike={toggleLike}
            onEdit={updateAnnotation}
            onDelete={deleteAnnotation}
            onJump={(a) => viewRef.current?.goToAnnotation(a)}
            onClose={() => setThreads(null)}
          />
        )}
      </div>

      {selection && !editing && (
        <SelectionToolbar
          rect={selection.rect}
          onHighlight={(c) => createAnnotation(c, false)}
          onNote={() => createAnnotation("yellow", true)}
          onCopy={() => {
            navigator.clipboard.writeText(selection.quote).catch(() => {});
            setSelection(null);
            viewRef.current?.clearSelection();
          }}
        />
      )}

      {editing && editingAnnotation && (
        <AnnotationEditor
          key={editing.id}
          annotation={editingAnnotation}
          rect={editing.rect}
          autoFocus
          onChange={(patch) => updateAnnotation(editing.id, patch)}
          onDelete={() => deleteAnnotation(editing.id)}
          onClose={() => setEditing(null)}
        />
      )}
    </div>
  );
}
