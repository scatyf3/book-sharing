import { useCallback, useEffect, useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { api, type ApiInfo, type ApiToken } from "./lib/api";
import { timeAgo } from "./reader/ThreadPanel";

const BOT_DOCS = "https://github.com/scatyf3/book-sharing/tree/main/plugins/discord-bot";

/** The local plugin API: on/off, port, tokens; plus start at login. */
export function Plugins(props: { onBack(): void }) {
  const [info, setInfo] = useState<ApiInfo | null>(null);
  const [port, setPort] = useState<string | null>(null);
  const [tokens, setTokens] = useState<ApiToken[]>([]);
  const [name, setName] = useState("");
  const [fresh, setFresh] = useState<{ name: string; token: string } | null>(null);
  const [copied, setCopied] = useState(false);
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(() => {
    api.apiInfo().then(setInfo).catch(console.error);
    api.listApiTokens().then(setTokens).catch(console.error);
    isEnabled().then(setAutostart).catch(() => setAutostart(null));
  }, []);
  useEffect(refresh, [refresh]);

  const run = async (fn: () => Promise<unknown>) => {
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    }
    refresh();
  };

  const portNumber = Number(port ?? info?.port);
  const portValid = Number.isInteger(portNumber) && portNumber >= 1024 && portNumber <= 65535;

  const apply = (enabled: boolean) =>
    run(async () => {
      if (!portValid) throw "端口需要在 1024 到 65535 之间";
      await api.setApi(enabled, portNumber);
      setPort(null);
    });

  const create = () =>
    run(async () => {
      const n = name.trim();
      if (!n) return;
      const token = await api.createApiToken(n);
      setFresh({ name: n, token });
      setCopied(false);
      setName("");
    });

  const revoke = async (t: ApiToken) => {
    const ok = await ask(`撤销令牌「${t.name}」？用它的插件会立刻无法访问。`, {
      title: "撤销令牌",
      kind: "warning",
      okLabel: "撤销",
      cancelLabel: "取消",
    });
    if (ok) run(() => api.revokeApiToken(t.id));
  };

  const copy = async () => {
    if (!fresh) return;
    await navigator.clipboard.writeText(fresh.token);
    setCopied(true);
  };

  const toggleAutostart = () => run(() => (autostart ? disable() : enable()));

  const status = !info
    ? "…"
    : !info.enabled
      ? "已关闭"
      : info.listening
        ? `运行中：http://127.0.0.1:${info.port}`
        : `没有启动：${info.error ?? "未知错误"}`;

  return (
    <div className="friends-page">
      <header className="library-bar">
        <button className="text-btn" onClick={props.onBack}>
          ← 书库
        </button>
        <h1>插件</h1>
        <span className="grow" />
        <span className={`sync-dot ${info?.listening ? "on" : ""}`} />
        <span className="muted">{info?.listening ? "接口运行中" : "接口已关闭"}</span>
      </header>

      {error && (
        <pre className="error-bar" onClick={() => setError(null)}>
          {error}
        </pre>
      )}

      <div className="friends-body">
        <section className="card">
          <h2>插件接口</h2>
          <p className="muted">
            让你自己运行的程序（比如 Discord bot）读取你写的批注和回复。只开放给本机，每个插件需要一个令牌；好友的批注不会开放。
          </p>
          <div className="add-friend">
            <label className="check">
              <input type="checkbox" checked={!!info?.enabled} disabled={!info} onChange={(e) => apply(e.target.checked)} />
              开启
            </label>
            <span className="muted">端口</span>
            <input
              className="short"
              inputMode="numeric"
              value={port ?? info?.port ?? ""}
              onChange={(e) => setPort(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && apply(!!info?.enabled)}
            />
            <button className="text-btn primary" disabled={port === null || !portValid} onClick={() => apply(!!info?.enabled)}>
              保存
            </button>
          </div>
          <p className={`small ${info?.enabled && !info.listening ? "warn" : "muted"}`}>{status}</p>
          {info?.enabled && <p className="muted small">接口开着时，关闭窗口不会退出，应用会留在托盘里；要退出请在托盘图标的菜单里选“退出”。</p>}
        </section>

        <section className="card">
          <h2>令牌</h2>
          <div className="add-friend">
            <input
              placeholder="插件名称，例如 Discord bot"
              maxLength={32}
              value={name}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && create()}
            />
            <button className="primary-btn" onClick={create} disabled={!name.trim()}>
              新建令牌
            </button>
          </div>
          {fresh && (
            <div className="fresh-token">
              <p className="small">
                「{fresh.name}」的令牌只显示这一次，请现在复制到插件的配置里：
              </p>
              <div className="share-code">
                <code>{fresh.token}</code>
                <button className="text-btn primary" onClick={copy}>
                  {copied ? "已复制" : "复制"}
                </button>
              </div>
            </div>
          )}
          {tokens.length === 0 ? (
            <p className="muted small">还没有令牌</p>
          ) : (
            <ul className="friend-list">
              {tokens.map((t) => (
                <li key={t.id}>
                  <div className="grow">
                    <div>{t.name}</div>
                    <div className="muted small">
                      {timeAgo(t.createdAt)}创建 · {t.lastUsedAt ? `${timeAgo(t.lastUsedAt)}用过` : "还没用过"}
                    </div>
                  </div>
                  <button className="text-btn danger small" onClick={() => revoke(t)}>
                    撤销
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="card">
          <h2>开机启动</h2>
          <p className="muted small">登录电脑时在托盘里启动 book-sharing（不打开窗口），插件随时都能连上。</p>
          <label className="check">
            <input type="checkbox" checked={!!autostart} disabled={autostart === null} onChange={toggleAutostart} />
            开机时启动
          </label>
        </section>

        <section className="card">
          <h2>Discord bot</h2>
          <p className="muted small">
            在 Discord 里用 /notes 查你的批注，并把新写的段评自动发到频道。需要你自己创建 Discord 应用并运行 bot。
          </p>
          <button className="text-btn primary" onClick={() => openUrl(BOT_DOCS)}>
            查看设置步骤 →
          </button>
        </section>
      </div>
    </div>
  );
}
