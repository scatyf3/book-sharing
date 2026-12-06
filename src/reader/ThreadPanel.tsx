import { useEffect, useRef, useState } from "react";
import type { Annotation, Person, Reply } from "../lib/api";
import { COLORS, COLOR_ORDER } from "../lib/anchor";

export interface LikeInfo {
  count: number;
  mine: boolean;
}

export interface ThreadPanelProps {
  threads: Annotation[];
  focusId?: string;
  /** Present when the panel was opened on an EPUB paragraph. */
  canComment: boolean;
  me: Person;
  people: Map<string, Person>;
  replies: Map<string, Reply[]>;
  likes: Map<string, LikeInfo>;
  onComment(text: string): Promise<void>;
  onReply(annotationId: string, text: string): Promise<void>;
  onDeleteReply(id: string): void;
  onToggleLike(targetId: string): void;
  onEdit(annotationId: string, patch: Partial<Annotation>): void;
  onDelete(annotationId: string): void;
  onJump(a: Annotation): void;
  onClose(): void;
}

export function timeAgo(t: number, now = Date.now()) {
  const s = Math.max(0, (now - t) / 1000);
  if (s < 60) return "刚刚";
  if (s < 3600) return `${Math.floor(s / 60)} 分钟前`;
  if (s < 86400) return `${Math.floor(s / 3600)} 小时前`;
  if (s < 86400 * 30) return `${Math.floor(s / 86400)} 天前`;
  return new Date(t).toLocaleDateString();
}

const AVATAR_COLORS = ["#c2703d", "#5b8c5a", "#4f7cac", "#a05c9c", "#b5873a", "#4e8f8f"];
export function Avatar({ person, id }: { person?: Pick<Person, "name">; id: string }) {
  let h = 0;
  for (const c of id) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  const name = person?.name ?? "?";
  return (
    <span className="avatar" style={{ background: AVATAR_COLORS[h % AVATAR_COLORS.length] }}>
      {[...name][0]}
    </span>
  );
}

function Author({ id, me, people }: { id: string; me: Person; people: Map<string, Person> }) {
  const p = people.get(id);
  return (
    <span className="author">
      <Avatar person={p} id={id} />
      <span className="author-name">{p?.name ?? "未知读者"}</span>
      {id === me.id && <span className="me-tag">我</span>}
    </span>
  );
}

function LikeButton({ info, onClick }: { info?: LikeInfo; onClick(): void }) {
  return (
    <button className={`text-btn small like${info?.mine ? " on" : ""}`} onClick={onClick} title="赞">
      {info?.mine ? "♥" : "♡"} {info?.count || ""}
    </button>
  );
}

function Composer(props: { placeholder: string; autoFocus?: boolean; submitLabel: string; onSubmit(text: string): Promise<void>; onCancel?(): void }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    const t = text.trim();
    if (!t || busy) return;
    setBusy(true);
    try {
      await props.onSubmit(t);
      setText("");
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="composer">
      <textarea
        value={text}
        rows={2}
        autoFocus={props.autoFocus}
        placeholder={props.placeholder}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) submit();
          if (e.key === "Escape") props.onCancel?.();
        }}
      />
      <div className="composer-actions">
        {props.onCancel && <button className="text-btn small" onClick={props.onCancel}>取消</button>}
        <button className="text-btn primary small" disabled={!text.trim() || busy} onClick={submit}>
          {props.submitLabel}
        </button>
      </div>
    </div>
  );
}

function Thread(props: ThreadPanelProps & { a: Annotation; focused: boolean }) {
  const { a, me, people } = props;
  const mine = a.authorId === me.id;
  const replies = props.replies.get(a.id) ?? [];
  const [replying, setReplying] = useState(false);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(a.note);
  const ref = useRef<HTMLLIElement>(null);

  useEffect(() => {
    if (props.focused) ref.current?.scrollIntoView({ block: "nearest" });
  }, [props.focused]);

  return (
    <li ref={ref} className={`thread${props.focused ? " focused" : ""}`}>
      <div className="thread-head">
        <Author id={a.authorId} me={me} people={people} />
        <span className="muted small">{timeAgo(a.createdAt)}</span>
      </div>
      {a.color !== "none" && (
        <button className="thread-quote" style={{ borderColor: COLORS[a.color] }} onClick={() => props.onJump(a)} title="跳到原文">
          {a.quote}
        </button>
      )}
      {a.anchor.kind === "none" && <div className="unanchored">这段原文在你的文件里没找到</div>}
      {editing ? (
        <div className="composer">
          <textarea value={draft} rows={3} autoFocus onChange={(e) => setDraft(e.target.value)} />
          <div className="composer-actions">
            {a.color !== "none" && (
              <div className="color-dots">
                {COLOR_ORDER.map((c) => (
                  <button key={c} className={`dot${a.color === c ? " active" : ""}`} style={{ background: COLORS[c] }} onClick={() => props.onEdit(a.id, { color: c })} />
                ))}
              </div>
            )}
            <span className="grow" />
            <button className="text-btn small" onClick={() => { setDraft(a.note); setEditing(false); }}>取消</button>
            <button className="text-btn primary small" onClick={() => { props.onEdit(a.id, { note: draft.trim() }); setEditing(false); }}>保存</button>
          </div>
        </div>
      ) : a.note ? (
        <p className="thread-note">{a.note}</p>
      ) : (
        <p className="thread-note muted">（只划了线）</p>
      )}
      <div className="thread-actions">
        <LikeButton info={props.likes.get(a.id)} onClick={() => props.onToggleLike(a.id)} />
        <button className="text-btn small" onClick={() => setReplying((r) => !r)}>
          回复{replies.length ? ` ${replies.length}` : ""}
        </button>
        <span className="grow" />
        {mine && !editing && <button className="text-btn small" onClick={() => setEditing(true)}>编辑</button>}
        {mine && <button className="text-btn small danger" onClick={() => props.onDelete(a.id)}>删除</button>}
      </div>
      {replies.length > 0 && (
        <ul className="replies">
          {replies.map((r) => (
            <li key={r.id}>
              <div className="thread-head">
                <Author id={r.authorId} me={me} people={people} />
                <span className="muted small">{timeAgo(r.createdAt)}</span>
              </div>
              <p className="reply-text">{r.text}</p>
              <div className="thread-actions">
                <LikeButton info={props.likes.get(r.id)} onClick={() => props.onToggleLike(r.id)} />
                <span className="grow" />
                {r.authorId === me.id && (
                  <button className="text-btn small danger" onClick={() => props.onDeleteReply(r.id)}>删除</button>
                )}
              </div>
            </li>
          ))}
        </ul>
      )}
      {replying && (
        <Composer
          autoFocus
          placeholder={`回复 ${people.get(a.authorId)?.name ?? ""}…`}
          submitLabel="回复"
          onSubmit={async (t) => {
            await props.onReply(a.id, t);
            setReplying(false);
          }}
          onCancel={() => setReplying(false)}
        />
      )}
    </li>
  );
}

export function ThreadPanel(props: ThreadPanelProps) {
  const total = props.threads.reduce(
    (n, a) => n + (a.note ? 1 : 0) + (props.replies.get(a.id)?.length ?? 0),
    0,
  );
  return (
    <aside className="thread-panel">
      <header className="thread-panel-head">
        <strong>段评</strong>
        <span className="muted">{total ? `${total} 条` : ""}</span>
        <span className="grow" />
        <button className="icon-btn" onClick={props.onClose} title="关闭">✕</button>
      </header>
      {props.threads.length ? (
        <ul className="threads">
          {props.threads.map((a) => (
            <Thread key={a.id} {...props} a={a} focused={a.id === props.focusId} />
          ))}
        </ul>
      ) : (
        <p className="empty">这一段还没有评论</p>
      )}
      {props.canComment && (
        <div className="thread-panel-foot">
          <Composer placeholder="说说你对这一段的想法…" submitLabel="发布" onSubmit={props.onComment} />
        </div>
      )}
    </aside>
  );
}
