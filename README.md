# book-sharing

本地优先的 EPUB / PDF 阅读器，可以划线、写批注，并通过 P2P 和朋友同步段评。

当前进度：
- **M1 本地阅读器**：书库、EPUB/PDF 阅读、高亮、批注、阅读进度
- **M2 段评**：段末评论气泡、回复、点赞、整段评论；导出/导入批注包（`.json`），朋友的文件和你的不一样（甚至一个 EPUB 一个 PDF）也会按原文重新定位
- **M3 P2P 同步**：用分享码加好友，对方通过后自动同步同一本书的批注、回复、点赞和删除；朋友的文件不同也会在打开书时按原文重新定位
- **插件**：本机只读接口，让你自己运行的程序读取你写的批注；第一个插件是 [Discord bot](plugins/discord-bot/)（`/notes` 查批注、新段评自动转发到频道）

使用说明见 [docs/guide.md](docs/guide.md)。应用里点书库右上角的「使用说明」会打开同一份内容：它是一本内置的 EPUB，带两位示例好友（小明、阿青）的划线、段评、回复和点赞。

## 开发

需要 Node 20+、Rust（rustup）和 Windows 上的 MSVC C++ 生成工具。

```sh
npm install
npm run tauri dev       # 启动桌面应用
npm test                # 前端单元测试（重新定位算法、示例批注）
npm run guide           # 改了 docs/guide.md 之后重新生成内置的使用说明 EPUB
cd src-tauri && cargo test   # 数据库、迁移、合并、同步和插件接口的单元测试
cd plugins/discord-bot && cargo test   # Discord bot
```

## 结构

| 位置 | 作用 |
|---|---|
| `src-tauri/src/lib.rs` | Tauri 命令：导入（以文件 sha256 作为书的 id）、读文件、封面、进度、批注 |
| `src-tauri/src/db.rs` | SQLite 表结构。批注只做软删除（保留墓碑），为以后同步做准备 |
| `src/Library.tsx` | 书库：导入（按钮或拖拽）、从文件读取书名、作者和封面 |
| `src/reader/EpubView.tsx` | 基于 [foliate-js](https://github.com/johnfactotum/foliate-js)，用 CFI 定位划线 |
| `src/reader/PdfView.tsx` | 基于 pdf.js，按需渲染页面；划线存为页面比例坐标，缩放后不会错位 |
| `src/lib/anchor.ts` | 引文选择器（原文 + 前后文），用于在不同来源的同一本书里重新找到划线位置 |
| `src/lib/locate.ts` | 重新定位：忽略空白搜索原文，用前后文挑选最匹配的那一处；校验外来的锚点 |
| `src/reader/ThreadPanel.tsx` | 段评面板：评论、回复、点赞 |
| `src-tauri/src/sync.rs` | 同步协议：握手、好友校验、按书交换各自写的记录 |
| `src-tauri/src/net.rs` | iroh 网络端点、分享码、后台定时同步 |
| `docs/guide.md`、`scripts/build-guide.mjs` | 使用说明正文，以及把它打包成 `src-tauri/demo/guide.epub` 的脚本（输出固定，书的 id 不会无故变化） |
| `src/lib/demo.ts` | 示例好友和示例批注。批注只存原文，打开书时自动定位；测试会检查每段原文都能在说明里找到 |
| `src/Friends.tsx` | 好友页：分享码、加好友、好友请求、同步状态、中继设置 |
| `src-tauri/src/api.rs` | 插件接口（本机 HTTP，只读，需要令牌），见 [docs/plugin-api.md](docs/plugin-api.md) |
| `src/Plugins.tsx` | 插件页：开关和端口、令牌、开机启动 |
| `plugins/discord-bot/` | Discord bot 插件（独立的 Rust 程序，不随安装包发布） |

### 批注包与合并规则

批注包包含这本书的全部批注、回复、点赞和作者昵称，已删除的记录也会带上。合并时每条记录按 `updated_at` 处理，较新的覆盖较旧的；别人的记录不能覆盖你写的那条；同一个包重复导入不会产生改动。M3 的 P2P 同步会沿用同一套规则。

注意：批注包（文件）没有签名，里面的作者身份可以伪造；P2P 同步不受影响，见下。

### P2P 同步（M3）

- **身份**：每台设备第一次启动时生成一把 Ed25519 密钥（存在 `library.db` 的 settings 表里），公钥就是读者 id。**分享码**是公钥的 z-base32 编码。
- **连接**：基于 [iroh](https://iroh.computer)，优先直连（打洞），连不上时经中继转发，全程 QUIC + TLS 端到端加密。默认使用 n0 的公共中继和地址发现服务（DNS），好友页可以改成自己部署的 `iroh-relay`（重启后生效）。
- **好友**：A 加 B 的分享码后，B 第一次收到 A 的连接时会出现"好友请求"；B 通过之前，B 不会发给 A 任何东西。
- **交换内容**：双方只交换都有的书（按文件 sha256，否则按书名 + 作者唯一匹配）的批注、回复、点赞和昵称，书本身不会发送。每一方只发送自己写的记录，也只接收对方本人写的记录（作者 = 连接对方的公钥），所以转发或伪造第三方的批注会被丢弃。合并规则和批注包相同。
- **时机**：启动时、每 2 分钟一次，以及本地有改动或点击"立即同步"后几秒。两人需要同时在线；M4 的自建常驻节点会解决这个问题。

### 插件接口

在插件页开启后，应用在 `127.0.0.1:47130` 提供只读接口，只开放你自己写的批注和回复，每个插件用自己的令牌（只保存哈希，可随时撤销），并拒绝来自浏览器网页的请求。`/v1/changes` 支持长轮询，插件可以在你写下新批注时立刻收到。变更由 SQLite 触发器记录，所以不管改动来自哪里都不会漏。详见 [docs/plugin-api.md](docs/plugin-api.md)。

接口开着时，关闭窗口会把应用留在托盘里；插件页还可以设置开机启动（启动时只在托盘里，不打开窗口）。

开发时可以用环境变量 `BOOK_SHARING_DATA_DIR` 让第二个实例使用独立的数据目录（再配一个独立的 `WEBVIEW2_USER_DATA_FOLDER`），在一台电脑上测试两端同步。

数据存放位置：`%APPDATA%\com.booksharing.app\`（`library.db`，以及 `books/`、`covers/` 两个目录）。

## 待办

- [ ] **好友书架**：在好友页显示对方的书单（书名、作者），标出哪些书你也有、能看到对方的批注。书单在同步握手时已经交换（`Hello` / `Welcome` 里的 `books`），只需要存下来并在界面上展示，不用改同步协议。只共享书目，书的文件仍然不发送。
- [x] **插件接口**：应用在本机开一个只监听 `127.0.0.1`、需要令牌的接口，插件是独立程序（任何语言都行，也可以跑在 Docker 里），通过它读书单和批注、订阅"新批注 / 新回复"事件。插件不直接读 `library.db`（数据库是 WAL 模式，跨进程尤其是跨 Docker 虚拟机读写不安全）。以后 M4 节点提供同一套接口，插件不用改。
- [x] **Discord bot 插件**：第一个插件。斜杠命令 `/批注 书名` 查询，自动把新段评转发到频道。令牌由用户自己在 Discord 开发者后台创建，只存在插件的配置里，不进安装包。只分享自己写的批注。见 [plugins/discord-bot](plugins/discord-bot/)。还没在真实的 Discord 服务器上跑过，也还没验证 Docker 里能不能连上接口。
- [ ] **M4 自建常驻节点**：一个一直在线的节点，解决两人必须同时在线才能同步的问题。
