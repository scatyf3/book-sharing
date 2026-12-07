import { useCallback, useEffect, useRef, useState } from "react";
import { open, ask } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, type Book, type Person } from "./lib/api";
import { extractMeta } from "./lib/metadata";
import { useFriends } from "./Friends";
import { DEMO_PEOPLE, demoBundle } from "./lib/demo";

function Cover({ book }: { book: Book }) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    if (!book.hasCover) return;
    let u: string | null = null;
    api
      .readCover(book.id)
      .then((buf) => setUrl((u = URL.createObjectURL(new Blob([buf])))))
      .catch(() => {});
    return () => {
      if (u) URL.revokeObjectURL(u);
    };
  }, [book.id, book.hasCover]);
  if (url) return <img className="cover" src={url} alt="" draggable={false} />;
  return (
    <div className="cover placeholder">
      <span>{book.title}</span>
    </div>
  );
}

/** Fill in title / author / cover from the file itself, right after import. */
async function enrich(book: Book) {
  const data = await api.readBookFile(book.id);
  const meta = await extractMeta(data, book.format, book.fileName);
  await api.updateBookMeta(book.id, meta.title || book.title, meta.author || book.author);
  if (meta.cover) await api.saveCover(book.id, meta.cover);
}

const isBookPath = (p: string) => /\.(epub|pdf)$/i.test(p);

/** The local reader's nickname, shown to friends on shared notes. */
function Profile({ me, onChange }: { me: Person; onChange(p: Person): void }) {
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const done = useRef(false); // Enter/Escape already handled; ignore the blur that follows

  const finish = async (save: boolean) => {
    if (done.current) return;
    done.current = true;
    // Read the DOM value, not React state: an IME may not have reported it yet.
    const name = inputRef.current?.value.trim() ?? "";
    if (!save || !name || name === me.name) {
      setEditing(false);
      setError(null);
      return;
    }
    setSaving(true);
    try {
      onChange(await api.setMyName(name));
      setEditing(false);
      setError(null);
    } catch (e) {
      setError(String(e));
      done.current = false;
    } finally {
      setSaving(false);
    }
  };

  if (!editing)
    return (
      <button
        className="profile"
        onClick={() => {
          done.current = false;
          setEditing(true);
        }}
        title="朋友看到的你的昵称，点击修改"
      >
        <span className="muted">我是</span> {me.name} <span className="muted">✎</span>
      </button>
    );
  return (
    <span className="profile editing">
      <input
        ref={inputRef}
        autoFocus
        defaultValue={me.name}
        maxLength={32}
        disabled={saving}
        onFocus={(e) => e.target.select()}
        onKeyDown={(e) => {
          // Enter that confirms an IME candidate is not a submit.
          if (e.nativeEvent.isComposing || e.keyCode === 229) return;
          if (e.key === "Enter") finish(true);
          if (e.key === "Escape") finish(false);
        }}
        onBlur={() => finish(true)}
      />
      <button className="text-btn primary small" onMouseDown={(e) => e.preventDefault()} onClick={() => finish(true)}>
        保存
      </button>
      {error && <span className="profile-error">{error}</span>}
    </span>
  );
}

export function Library(props: {
  me: Person | null;
  onMeChange(p: Person): void;
  onOpen(id: string): void;
  onFriends(): void;
  onPlugins(): void;
}) {
  const { onOpen } = props;
  const { friends } = useFriends();
  const pending = friends.filter((f) => f.status === "pending").length;
  const [books, setBooks] = useState<Book[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [dragging, setDragging] = useState(false);

  const refresh = useCallback(() => api.listBooks().then(setBooks).catch((e) => setError(String(e))), []);
  useEffect(() => {
    refresh();
  }, [refresh]);

  const importPaths = useCallback(
    async (paths: string[]) => {
      const failed: string[] = [];
      for (const [i, path] of paths.entries()) {
        setBusy(`正在导入 ${i + 1}/${paths.length}…`);
        try {
          const book = await api.importBook(path);
          // A fresh import has no author/cover yet: read them from the file.
          if (!book.hasCover && !book.author && book.openedAt === null)
            await enrich(book).catch((e) => console.warn("metadata", e));
        } catch (e) {
          failed.push(`${path.split(/[\\/]/).pop()}：${e}`);
        }
      }
      setBusy(null);
      if (failed.length) setError(`导入失败\n${failed.join("\n")}`);
      refresh();
    },
    [refresh],
  );

  // Dev-only hook so end-to-end scripts can import without the file dialog.
  useEffect(() => {
    if (import.meta.env.DEV) (window as unknown as Record<string, unknown>).__importPaths = importPaths;
  }, [importPaths]);

  const pickFiles = async () => {
    const picked = await open({
      multiple: true,
      filters: [{ name: "电子书", extensions: ["epub", "pdf"] }],
    });
    if (picked) importPaths(Array.isArray(picked) ? picked : [picked]);
  };

  // Drag & drop files onto the window.
  useEffect(() => {
    const unlisten = getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") setDragging(true);
      else if (p.type === "leave") setDragging(false);
      else if (p.type === "drop") {
        setDragging(false);
        const paths = p.paths.filter(isBookPath);
        if (paths.length) importPaths(paths);
      }
    });
    return () => {
      unlisten.then((f) => f());
    };
  }, [importPaths]);

  /** The guide is a book with demo notes from two example friends. */
  const openGuide = async () => {
    setBusy("正在打开使用说明…");
    try {
      const { book, created } = await api.loadDemo(DEMO_PEOPLE);
      if (created) await api.mergeNotes(book.id, demoBundle(book));
      onOpen(book.id);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  const remove = async (book: Book) => {
    const ok = await ask(`从书库删除《${book.title}》？\n这本书的划线和批注也会一起删除。`, {
      title: "删除书籍",
      kind: "warning",
      okLabel: "删除",
      cancelLabel: "取消",
    });
    if (!ok) return;
    await api.deleteBook(book.id).catch((e) => setError(String(e)));
    refresh();
  };

  return (
    <div className={`library${dragging ? " dragging" : ""}`}>
      <header className="library-bar">
        <h1>我的书库</h1>
        <span className="muted">{books.length ? `${books.length} 本` : ""}</span>
        <span className="grow" />
        {props.me && <Profile me={props.me} onChange={props.onMeChange} />}
        <button className="text-btn" onClick={openGuide} disabled={!!busy}>
          使用说明
        </button>
        <button className="text-btn friends-btn" onClick={props.onFriends}>
          好友{pending > 0 && <span className="badge">{pending}</span>}
        </button>
        <button className="text-btn" onClick={props.onPlugins}>
          插件
        </button>
        {busy && <span className="muted">{busy}</span>}
        <button className="primary-btn" onClick={pickFiles} disabled={!!busy}>
          导入 EPUB / PDF
        </button>
      </header>

      {error && (
        <pre className="error-bar" onClick={() => setError(null)}>
          {error}
        </pre>
      )}

      {books.length === 0 ? (
        <div className="library-empty">
          <p>书库还是空的</p>
          <p className="muted">点击右上角导入，或把 .epub / .pdf 文件拖进窗口</p>
          <button className="primary-btn" onClick={openGuide} disabled={!!busy}>
            先看看使用说明（带示例批注）
          </button>
        </div>
      ) : (
        <ul className="book-grid">
          {books.map((b) => (
            <li key={b.id} className="book-card">
              <button className="book-open" onClick={() => onOpen(b.id)} title={b.fileName}>
                <Cover book={b} />
                <span className="fmt">{b.format.toUpperCase()}</span>
              </button>
              <div className="book-info">
                <div className="book-title" title={b.title}>{b.title}</div>
                <div className="book-author muted">{b.author || "未知作者"}</div>
                <div className="book-foot">
                  <div className="progress">
                    <div style={{ width: `${Math.round(b.progress * 100)}%` }} />
                  </div>
                  <button className="text-btn danger small" onClick={() => remove(b)}>删除</button>
                </div>
              </div>
            </li>
          ))}
        </ul>
      )}

      {dragging && <div className="drop-hint">松开以导入</div>}
    </div>
  );
}
