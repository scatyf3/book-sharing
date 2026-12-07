import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { ask } from "@tauri-apps/plugin-dialog";
import { api, type Friend, type SyncInfo } from "./lib/api";
import { Avatar, timeAgo } from "./reader/ThreadPanel";

/** Friends, pending requests and P2P sync status. */
export function useFriends() {
  const [friends, setFriends] = useState<Friend[]>([]);
  const [info, setInfo] = useState<SyncInfo | null>(null);
  const refresh = useCallback(() => {
    api.listFriends().then(setFriends).catch(console.error);
    api.syncInfo().then(setInfo).catch(console.error);
  }, []);
  useEffect(() => {
    refresh();
    const un = listen("friends-changed", refresh);
    // The endpoint may come online a few seconds after start.
    const t = window.setInterval(refresh, 15000);
    return () => {
      un.then((f) => f());
      window.clearInterval(t);
    };
  }, [refresh]);
  return { friends, info, refresh };
}

export function Friends(props: { onBack(): void }) {
  const { friends, info, refresh } = useFriends();
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [relay, setRelay] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const pending = friends.filter((f) => f.status === "pending");
  const accepted = friends.filter((f) => f.status === "friend");
  const listed = friends.filter((f) => f.status === "friend" || f.status === "demo");

  const run = async (fn: () => Promise<unknown>) => {
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    }
    refresh();
  };

  const add = () =>
    run(async () => {
      if (!code.trim()) return;
      await api.addFriend(code, name);
      setCode("");
      setName("");
    });

  const copy = async () => {
    if (!info) return;
    await navigator.clipboard.writeText(info.shareCode);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1500);
  };

  const remove = async (f: Friend) => {
    const ok = await ask(`删除好友「${f.name}」？\n已经同步过来的批注会保留。`, {
      title: "删除好友",
      kind: "warning",
      okLabel: "删除",
      cancelLabel: "取消",
    });
    if (ok) run(() => api.removeFriend(f.id));
  };

  const saveRelay = () =>
    run(async () => {
      await api.setRelayUrl(relay ?? "");
      setRelay(null);
      setNotice("中继设置已保存，重启应用后生效");
    });

  return (
    <div className="friends-page">
      <header className="library-bar">
        <button className="text-btn" onClick={props.onBack}>
          ← 书库
        </button>
        <h1>好友</h1>
        <span className="grow" />
        <span className={`sync-dot ${info?.online ? "on" : ""}`} />
        <span className="muted">
          {!info?.online ? "正在连接网络…" : info.syncing ? "同步中…" : "在线"}
        </span>
        <button className="primary-btn" disabled={!info?.online || !accepted.length} onClick={() => run(api.syncNow)}>
          立即同步
        </button>
      </header>

      {error && (
        <pre className="error-bar" onClick={() => setError(null)}>
          {error}
        </pre>
      )}

      <div className="friends-body">
        <section className="card">
          <h2>我的分享码</h2>
          <p className="muted">把它发给朋友。对方添加你之后，你会在下面看到好友请求。</p>
          <div className="share-code">
            <code>{info?.shareCode ?? "…"}</code>
            <button className="text-btn primary" onClick={copy} disabled={!info}>
              {copied ? "已复制" : "复制"}
            </button>
          </div>
        </section>

        <section className="card">
          <h2>添加好友</h2>
          <div className="add-friend">
            <input
              placeholder="粘贴朋友的分享码"
              value={code}
              onChange={(e) => setCode(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && add()}
            />
            <input
              className="short"
              placeholder="备注（可选）"
              maxLength={32}
              value={name}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && add()}
            />
            <button className="primary-btn" onClick={add} disabled={!code.trim()}>
              添加
            </button>
          </div>
          <p className="muted small">
            同步时双方交换同一本书的批注、回复和点赞（按文件或书名匹配），书本身不会发送。
          </p>
        </section>

        {pending.length > 0 && (
          <section className="card">
            <h2>好友请求</h2>
            <ul className="friend-list">
              {pending.map((f) => (
                <li key={f.id}>
                  <Avatar person={f} id={f.id} />
                  <div className="grow">
                    <div>{f.name}</div>
                    <div className="muted small">
                      {timeAgo(f.addedAt)}想加你为好友 · {f.id.slice(0, 12)}…
                    </div>
                  </div>
                  <button className="primary-btn" onClick={() => run(() => api.acceptFriend(f.id))}>
                    通过
                  </button>
                  <button className="text-btn" onClick={() => run(() => api.removeFriend(f.id))}>
                    忽略
                  </button>
                </li>
              ))}
            </ul>
          </section>
        )}

        <section className="card">
          <h2>好友 {listed.length ? <span className="muted">{listed.length}</span> : null}</h2>
          {listed.length === 0 ? (
            <p className="muted">还没有好友</p>
          ) : (
            <ul className="friend-list">
              {listed.map((f) => (
                <li key={f.id}>
                  <Avatar person={f} id={f.id} />
                  <div className="grow">
                    <div>
                      {f.name} {f.status === "demo" && <span className="me-tag">示例</span>}
                    </div>
                    <div className={`small ${f.lastError ? "warn" : "muted"}`}>
                      {f.status === "demo"
                        ? "使用说明里的示例好友，不会联网同步，可以随时删除"
                        : f.lastError
                        ? f.lastError
                        : f.lastSyncAt
                          ? `${timeAgo(f.lastSyncAt)}同步过`
                          : "还没有同步过"}
                    </div>
                  </div>
                  <button className="text-btn danger small" onClick={() => remove(f)}>
                    删除
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="card">
          <h2>中继服务器</h2>
          <p className="muted small">
            两台电脑无法直连时，经中继转发（内容端到端加密）。默认用 iroh 的公共中继，也可以填自己部署的。
          </p>
          <div className="add-friend">
            <input
              placeholder="默认（n0 公共中继）"
              value={relay ?? info?.relayUrl ?? ""}
              onChange={(e) => setRelay(e.target.value)}
            />
            <button className="text-btn primary" onClick={saveRelay} disabled={relay === null}>
              保存
            </button>
          </div>
          {notice && <p className="muted small">{notice}</p>}
        </section>
      </div>
    </div>
  );
}
