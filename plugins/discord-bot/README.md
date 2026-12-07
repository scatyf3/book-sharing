# book-sharing Discord bot

把你在 book-sharing 里写的批注分享到 Discord：

- `/notes`（中文客户端显示为 `/批注`）：选一本书，看你在这本书里最新的批注，可以按关键词筛选
- `/shelf`（`/书架`）：列出你写过批注的书
- `/recent`（`/最近`）：你最近写的批注
- 自动转发：你写了新的段评，或者带评论的划线，bot 会发到指定频道。之后改了评论，帖子会跟着改；删了批注，帖子也会删掉

bot 只能读到**你自己写的**批注和回复，读不到好友的。原文最多引用 200 字。

bot 通过 book-sharing 的插件接口读数据，所以 **book-sharing 必须开着**（关掉窗口它会留在托盘里，也可以在插件页打开"开机时启动"）。应用没开的时候，命令会回复"book-sharing 没在运行"，转发会在应用重新打开后补上。

## 一、创建 Discord 应用

1. 打开 <https://discord.com/developers/applications>，点 **New Application**，起个名字。
2. 左侧 **Bot** → **Reset Token**，复制令牌（只显示一次）。不需要打开任何 Privileged Gateway Intents。
3. 左侧 **OAuth2** → **URL Generator**：
   - Scopes 勾选 `bot` 和 `applications.commands`
   - Bot Permissions 勾选 `View Channels`、`Send Messages`、`Embed Links`
   - 打开最下面生成的链接，把 bot 拉进你的服务器
4. 在 Discord 客户端的 用户设置 → 高级 里打开 **开发者模式**。右键服务器图标选 **复制服务器 ID**；右键要转发到的频道选 **复制频道 ID**。

## 二、在 book-sharing 里开启插件接口

书库右上角 **插件** → 勾选 **开启** → 新建令牌，名称填 "Discord bot"，复制令牌（只显示一次）。

## 三、编译和配置

需要 Rust（和编译 book-sharing 本身一样）：

```sh
cd plugins/discord-bot
cargo build --release
```

把 `target/release/discord-bot.exe`（macOS / Linux 上没有 `.exe`）复制到一个固定的文件夹，比如 `C:\Users\你\book-sharing-bot\`。在同一个文件夹里，把 [.env.example](.env.example) 复制成 `.env` 并填好：

| 变量 | 说明 |
|---|---|
| `DISCORD_TOKEN` | 第一步的 bot 令牌 |
| `BOOK_SHARING_TOKEN` | 第二步的插件令牌 |
| `DISCORD_GUILD_ID` | 服务器 ID。填了以后命令立即出现，而且只在这个服务器里能用；不填就是全局命令，可能要等一段时间才出现 |
| `DISCORD_CHANNEL_ID` | 转发到哪个频道。不填就只回答命令，不转发 |
| `FORWARD_HIGHLIGHTS` | `true`：没写评论的纯划线也转发。默认不转发 |
| `FORWARD_REPLIES` | `true`：你的回复也转发。默认不转发 |
| `BOOK_SHARING_URL` | 插件接口地址，默认 `http://127.0.0.1:47130`；改过端口的话在这里改 |

`.env` 里有两个令牌，不要发给别人，也不要提交到 git（已经在 `.gitignore` 里）。

## 四、运行

先检查能不能连上 book-sharing（不需要 Discord）：

```sh
discord-bot check
```

看到"已连接 book-sharing"就没问题。然后正式运行：

```sh
discord-bot
```

看到 `logged in as …` 后，在服务器里输入 `/notes` 试试。

转发进度存在同一个文件夹的 `state.json` 里：第一次运行从"现在"开始，不会把以前的批注一次全发出去；重启 bot 也不会重复发帖。

### 开机自动运行（Windows）

在 PowerShell 里执行（路径换成你放 bot 的文件夹）：

```powershell
schtasks /Create /TN "book-sharing Discord bot" /SC ONLOGON /RL LIMITED /TR "powershell -WindowStyle Hidden -Command `"& 'C:\Users\你\book-sharing-bot\discord-bot.exe'`""
```

取消：`schtasks /Delete /TN "book-sharing Discord bot" /F`。

### 用 Docker 运行

```sh
docker build -t book-sharing-discord-bot .
docker run -d --name book-sharing-bot --restart unless-stopped \
  --env-file .env -e BOOK_SHARING_URL=http://host.docker.internal:47130 \
  -e STATE_FILE=/data/state.json -v book-sharing-bot:/data book-sharing-discord-bot
```

容器通过 `host.docker.internal` 访问宿主机上的插件接口。这一步还没有在真机上验证过；如果容器连不上，就直接在宿主机上运行 bot。

## 常见问题

- **命令没出现**：检查有没有填 `DISCORD_GUILD_ID`，以及邀请 bot 时有没有勾 `applications.commands`。全局命令可能要等一会儿才出现。
- **"令牌无效"**：插件令牌被撤销了，或者复制时少了字符。在插件页重新建一个。
- **转发没反应**：检查 `DISCORD_CHANNEL_ID`，以及 bot 在那个频道有没有"发送消息"和"嵌入链接"权限；bot 的输出里会写原因。只有段评和带评论的划线才会转发，见上面的开关。

## 实现

- 读取的是 [插件接口](../../docs/plugin-api.md)：`/v1/books`、`/v1/books/{id}/notes`，以及长轮询的 `/v1/changes`。
- 斜杠命令用 [poise](https://github.com/serenity-rs/poise)（基于 serenity）。只需要 `GUILDS` 这一个 intent，不读频道里的普通消息。
