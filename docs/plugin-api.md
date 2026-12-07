# 插件接口

book-sharing 可以在本机开一个只读的 HTTP 接口，让你自己运行的程序（插件）读取你写的批注。第一个插件是 [Discord bot](../plugins/discord-bot/)。

在应用里打开：书库右上角 **插件** → 勾选 **开启**，然后为每个插件新建一个令牌。

## 约定

- 地址：`http://127.0.0.1:47130`，端口可以在插件页改。只监听本机，局域网里的其他设备连不上。
- 鉴权：每个请求都要带 `Authorization: Bearer <令牌>`。令牌只在新建时显示一次，应用里只保存它的哈希；在插件页可以随时撤销。
- 只接受本机程序：`Host` 必须是 `127.0.0.1`、`localhost`、`[::1]` 或 `host.docker.internal`，并且请求里不能带 `Origin` 头。所以浏览器里打开的网页读不到这个接口。
- 范围：**只有你自己写的批注和回复**。好友的批注、评论、昵称和点赞都不开放。
- 只读：接口不能修改任何数据。
- 出错时返回 `{"error": "原因"}`，状态码 401 表示令牌不对，403 表示请求不是来自本机程序，404 表示书不存在。
- 时间都是毫秒时间戳。

## 数据

**批注**（`kind: "annotation"`）

| 字段 | 说明 |
|---|---|
| `id`、`bookId` | 批注 id 和所在书的 id（书文件的 sha256） |
| `quote` | 划线的原文 |
| `note` | 你写的评论，可以为空 |
| `color` | `yellow` / `green` / `blue` / `pink`；`none` 表示段评（整段评论，没有划线颜色） |
| `createdAt`、`updatedAt` | |
| `deleted` | 只在 `/v1/changes` 里可能为 `true` |

**回复**（`kind: "reply"`）

| 字段 | 说明 |
|---|---|
| `id`、`annotationId`、`bookId` | |
| `text` | 回复内容 |
| `quote` | 被回复的那条批注划的原文。不包含那条批注的评论，因为它可能是好友写的 |
| `createdAt`、`updatedAt`、`deleted` | |

## 接口

### `GET /v1/me`

```json
{ "id": "2c43…", "name": "小A" }
```

### `GET /v1/books`

书库里所有的书，以及你在每本书里写了多少条批注和回复。

```json
[{ "id": "60f2…", "title": "book-sharing 使用说明", "author": "book-sharing", "format": "epub",
   "annotations": 3, "replies": 1 }]
```

### `GET /v1/books/{id}/notes`

你在这本书里的批注和回复（不含已删除的），按创建时间排序。

```json
{ "book": { "id": "60f2…", "title": "…", "author": "…", "format": "epub", "annotations": 1, "replies": 0 },
  "annotations": [{ "id": "…", "bookId": "60f2…", "quote": "书本身不会发送", "note": "…", "color": "none",
                    "createdAt": 1796667940185, "updatedAt": 1796667940185, "deleted": false }],
  "replies": [] }
```

### `GET /v1/changes?since=<游标>&wait=<秒>&limit=<条数>`

变更流，用来实现"有新批注就做点什么"。

- 不带 `since`：只返回当前游标 `{"next": 123, "changes": []}`。插件第一次运行时用它，从"现在"开始，而不是把历史全部读一遍。
- 带 `since`：返回游标之后有变化的批注和回复，每一条只出现一次，内容是**当前状态**（已删除的带 `deleted: true`，方便插件撤回自己发过的东西）。
- `wait`：没有新变化时最多等多少秒再返回（长轮询），最大 60，默认 0（立即返回）。有新变化会立刻返回。
- `limit`：一次最多返回多少条，默认 100，最大 500。
- 下次请求把返回的 `next` 作为 `since`。插件应该把游标存下来，重启后就不会漏掉或重复。

```json
{ "next": 42,
  "changes": [{ "seq": 42, "bookTitle": "book-sharing 使用说明",
                "item": { "kind": "annotation", "id": "…", "bookId": "…", "quote": "…", "note": "…",
                          "color": "none", "createdAt": 1796667940185, "updatedAt": 1796667940185,
                          "deleted": false } }] }
```

什么算变化：新建，以及评论、颜色、原文、回复内容或删除状态的改变。打开书时重新定位划线不算。

## 例子

```sh
T=bs_你的令牌
curl -H "Authorization: Bearer $T" http://127.0.0.1:47130/v1/books

# 等新批注：先拿游标，再长轮询
NEXT=$(curl -s -H "Authorization: Bearer $T" http://127.0.0.1:47130/v1/changes | jq .next)
curl -H "Authorization: Bearer $T" "http://127.0.0.1:47130/v1/changes?since=$NEXT&wait=30"
```

Docker 容器里把地址换成 `http://host.docker.internal:47130`。

## 实现

- 接口：[src-tauri/src/api.rs](../src-tauri/src/api.rs)（axum）
- 变更记录：SQLite 触发器把批注和回复的每次变化写进 `changes` 表（数据库版本 v5），所以不管改动来自应用本身、导入批注包还是好友同步，都会被记下来；只保留最近 1 万条。见 [src-tauri/src/db.rs](../src-tauri/src/db.rs)。
- 插件不要直接读 `library.db`：数据库是 WAL 模式，跨进程读写不安全，跨 Docker 虚拟机更不行。
