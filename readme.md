# FeishuTauri — 飞书客户端（Rust + Tauri）

用 Rust 后端 + Tauri 2 前端实现的飞书群消息客户端。数据全部来自本机 `lark-cli`，不经过任何中间服务器。

采用**双身份**方案：

- **读**用你自己的用户令牌（`--as user`）：能看全部群、全部历史消息
- **发**默认也用用户令牌（本人身份）；失败自动回退机器人身份，消息署名变成「段超's Feishu CLI」，且机器人必须在群里
- **@ 提醒**用机器人的长连接事件（`im.message.receive_v1`）：被 @ 时亚秒级送达，其余消息仍靠用户身份轮询

## 架构

```
前端  WebView2 · dist/index.html（单文件，编译期嵌入二进制）
      ├ 顶栏：会话选择 / 筛选 / @我 / 设置
      ├ 消息列表：日期分组、系统消息折叠、图片叠放缩略图
      ├ 输入栏：开启时窗口向下增高 65px，列表可视高度保持不变
      ├ 媒体：IntersectionObserver 懒加载（视口上下 400px），已加载的内联 src
      └ 滚动条：mousemove/scroll 合并为每帧一次，头部/输入栏几何缓存
                 ↑ emit 事件              ↓ invoke 命令
后端  Rust 主进程 · src/main.rs
      ├ AppState：send_enabled / send_identity / poll{group,interval,dirty}
      │            / pending_geom / event_child
      ├ ①轮询线程  每 1/2/5/10 秒 → lark-cli im +chat-messages-list --start <游标>
      │            用户身份，游标精确到分钟 → UPSERT 进 SQLite
      │            仅当确有新增/变更时，才读 200 条并 emit feishu-messages
      ├ ②事件线程  常驻 lark-cli event consume im.message.receive_v1 --as bot
      │            → emit feishu-at；命中当前会话则置 dirty 立即刷新
      ├ ③几何线程  窗口移动/缩放静止 800ms 后写 config.json
      └ ④本地库    %APPDATA%\feishu-tauri\messages.db（WAL，连接复用）
外部  lark-cli.exe（本机已授权，无中间服务器）—— 每个动作 spawn 一个子进程
```

**关键设计约束**

1. **一切数据都来自 lark-cli 子进程**：没有 HTTP 客户端、没有中间服务；每轮轮询就是一次进程创建（实测单次约 0.35s），所以轮询间隔不要太激进。
2. **增量靠游标**：`kv` 表存 `cur:<chat_id>`（ISO 时间，秒截到 `00`），下轮用 `--start` 只取增量；首次进入某会话无游标时拉最近 50 条。
3. **有变化才推送**：UPSERT 带 `WHERE` 差异判断并返回变更行数，无变化时跳过读库、拼签名、序列化和重绘，避免「每 2 秒全量重绘 200 条」。
4. **事件监听必须持有 stdin**：`lark-cli event consume` 是无限消费模式，stdin 一到 EOF 就以 exit 0 退出。用 `Stdio::null()` 等于立即 EOF，会导致子进程每秒重启、@ 事件长期失联；现在是 `piped()` 并全程持有写端不关闭。
5. **媒体懒加载**：图片经 `image_data` 落盘缓存后返回 base64 data URI；前端只对视口上下 400px 内的图片/头像发起请求，已加载的写回内联 `src`，避免每次重绘重新解码大图。

**实测资源占用**（5 秒刷新间隔、空闲状态）

| 指标 | 数值 |
|---|---|
| 主进程 CPU | ≈0.1% 单核 |
| 主进程内存 | ≈35 MB |
| 常驻子进程 | 2 个 lark-cli（`event consume` 监听 + 其拉起的 `event _bus` 守护） |
| 轮询子进程 | 每次刷新 1 个，存活约 0.4s |
| 头像请求 | 未授权时为 0（命中 24h 熔断缓存） |

## 功能

- 会话列表动态拉取（`im +chat-list`，用户身份），不再硬编码群表；失败时回退内置群表
- **后台同步线程**：Rust 侧常驻，按间隔增量拉取当前会话（`--start` 游标），写入本地 SQLite，通过事件 `feishu-messages` 推前端
- **本地消息库**：`%APPDATA%\feishu-tauri\messages.db`，重启不丢历史，游标持久化
- **@ 实时提醒**：机器人长连接事件；非当前会话记未读角标（下拉框显示 `·N`，顶栏 `@N` 可点击跳转），当前会话直接滚动并闪烁定位
- **应用内自助授权**：用户身份失效时自动弹出二维码面板（启动时检查 + 同步报身份错误时触发），扫码授权后立即恢复，不需要碰命令行
- 刷新间隔可在「设置」里选 1 / 2 / 5 / 10 秒（默认 2 秒，只刷当前会话，切群立即刷新）
- 发送：默认开启；身份可在设置里选「本人」或「机器人」，选本人时失败自动回退机器人
- 深色 / 浅色主题切换（保存在 localStorage）
- 时间 / 人名 / 头像 / 消息 四列严格对齐，列间距 10px；消息正文垂直居中
- 消息按天分组：跨天插日期分隔线，同日只显示 `HH:MM`
- 系统消息按连续段合并成一条摘要行，点击展开整组；设置里可完全隐藏
- 顶栏「筛选消息」输入框按人名/正文过滤，「@我」只看提到自己的消息
- 消息里的 `http(s)://` 链接和 `\\服务器\共享` 路径可点击
- 人名为每人独立颜色，头像为同色系圆角方形；机器人消息用「我」的颜色标识
- 统计行：`消息（N 条）` + 每个被 @ 的人可点击标签，连续点击循环跳转
- 图片消息：右侧叠放缩略图，点击全屏查看，只在本条消息的图片间翻页
- 悬浮滚动条：不占布局宽度，鼠标移到窗口右侧才显形，thumb 固定 64px
- 窗口尺寸与位置持久化：关闭时记住，下次启动还原

## 权限现状（重要）

下表是**本机当前授权状态实测**结果，不是理论能力。飞书应用缺哪个 scope，对应用户身份或机器人身份就会报错。

| 能力 | 使用身份 | 状态 | 说明 |
|---|---|---|---|
| 读群列表（`im +chat-list`） | 用户令牌 | ✅ 可用 | 动态会话列表来源 |
| 读群历史（`im +chat-messages-list`） | 用户令牌 | ✅ 可用 | 轮询与首屏都走这里 |
| 读群历史 | 机器人 | ❌ 不可用 | 应用缺 `im:message.group_msg`，实测报 230027 |
| 发消息（本人署名） | 用户令牌 | ✅ 可用 | 已授权 `im:message.send_as_user`，默认首选 |
| 发消息（机器人署名） | 机器人 | ✅ 可用 | 已有 `im:message.send_as_bot`，但机器人必须在群里 |
| 接收「@机器人」事件 | 机器人 | ✅ 可用 | 长连接 `im.message.receive_v1`，亚秒级 |
| 接收全群所有消息 | 机器人 | ❌ 不可用 | 缺 `im:message.group_msg`，非 @ 消息只能靠用户身份轮询补 |
| 下载图片资源（`+messages-resources-download`） | 用户令牌 | ✅ 可用 | 落盘缓存后转 base64 给前端 |
| 读取用户头像 | 用户令牌 | ❌ 当前命令不返回 avatar | 不需要机器人权限（`--as bot` 反而报 41050）；真实原因见下方「头像字段核实记录」。界面仍用首字色块 |
| 搜索消息 | 机器人 | ❌ 不可用 | 应用缺 `search:message` |

**头像字段核实记录**（2026-12-30 实测，结论已定，不必再尝试开通应用权限）

四点事实，按重要性排序：

1. **`+get-user` 实际走的是裁剪后的基础接口，输出里没有头像**
   ```bash
   lark-cli contact +get-user --user-id ou_xxx --as user --dry-run
   # => POST /open-apis/contact/v3/users/basic_batch
   ```
   实测该命令输出只有 `name` / `user_id` / `i18n_name`，不含 `avatar`（user 与 bot 身份都试过）。

2. **已授权的 scope 也不是头像所需的那个**
   本次补授的是 `contact:user.basic_profile:readonly`（用户个人资料：个性签名、个人状态）。而 lark-cli 文档明确指出，请求用户的 `name` / `avatar` 需要 **`contact:user.base:readonly`**（获取用户基本信息）。两者不是同义 scope。

3. **即便补对 scope 也大概率无效**
   返回完整用户对象的是 `GET /open-apis/contact/v3/users/:user_id` 与 `POST /open-apis/contact/v3/users/batch`，CLI 都没有封装（只封了裁剪版 `basic_batch`）。而 `lark-cli api` 直通在本环境固定 404（对照组 `GET /open-apis/im/v1/chats` 同样 404，属于该版本直通不可用，不是路径问题）。

4. **官方文档与本地 CLI 的能力差异（2026-12-30 网上调研）**
   - 飞书开放平台确实有「批量获取用户信息」`POST /contact/v3/users/batch`，字段含 `avatar`（[文档](https://open.feishu.cn/document/contact-v3/user/batch?lang=zh-CN)），所需 scope 为 `contact:user.base:readonly`（[API 权限列表](https://open.feishu.cn/document/ukTMukTMukTM/uYTM5UjL2ETO14iNxkTN/scope-list?lang=zh-CN)）。
   - 飞书官方 **MCP** 工具的 `search-user` 文档声称返回 "user ID, name, and avatar"（[Lark CLI MCP 文档](https://open.larkoffice.com/document/mcp_open_tools/developers-call-remote-mcp-server)），但这是远程 MCP 实现，**本地 lark-cli 1.0.100 并不返回**。
   - 结论：能力在服务端存在，卡在本地 CLI 的封装裁剪。

各数据源逐一排除结果：

| 尝试 | 是否含 `avatar` |
|---|---|
| `contact +get-user`（user，走 `basic_batch`） | ❌ 仅 `name` / `user_id` / `i18n_name` |
| `contact +get-user`（bot） | ❌ 41050 no user authority |
| `contact +search-user --query 关键词` | ❌ 仅 email / department / p2p_chat_id 等 |
| `contact +search-user --user-ids` | ❌ 同上 |
| `contact +search-user --user-ids me`（取自己） | ❌ 同样无 avatar |
| `contact user_profiles batch_query` | ❌ 仅个人状态 / 签名 |
| `im +chat-members-list` | ❌ 仅 `member_id` / `name` / `tenant_key` |
| `api GET /open-apis/contact/v3/users/<id>` | ❌ 404（直通不可用） |

**结论（2026-12-30 调研完毕）**：头像问题卡在 lark-cli 1.0.100 的工具链，不在权限、不在接口能力。已确认放弃继续尝试，不再开通任何应用/机器人权限。若将来 CLI 版本封装了 `users/batch` 或 `api` 直通恢复，再清一次 `kv` 里的 `ava:*` 即可生效。

**发送身份的行为差异**

| 设置项 | 实际调用顺序 | 结果 |
|---|---|---|
| 发送身份 = 本人（默认） | `--as user` → 失败再 `--as bot` | 正常显示你的名字；令牌失效时才落到机器人署名 |
| 发送身份 = 机器人 | 只调 `--as bot` | 一律机器人署名；机器人被移出群则直接失败 |

**已知的权限副作用**

- 头像接口每次注定拿不到结果时都要 spawn 一次 lark-cli 并等它返回，所以客户端在 `kv` 表 `ava:scope` 里记熔断状态：`missing`（缺 scope）24 小时、`unsupported`（调通但接口不含 avatar 字段）30 天，期间直接回退首字头像，不再发起进程调用。
- 缺 `im:message.group_msg` 意味着 @ 提醒依赖机器人被拉进群；群设置若禁止 @ 机器人，事件同样收不到。

## 环境要求

| 组件 | 说明 |
|---|---|
| Rust | 已安装，`C:\Users\duanchao\.cargo\bin` |
| 工具链 | `stable-x86_64-pc-windows-gnu` |
| MinGW gcc | 已在 PATH（rusqlite bundled 需要） |
| WebView2 | Windows 已自带 |
| lark-cli | `C:\Users\duanchao\.trae-cn\plugins\trae-remote-official\lark\1.0.10\bin\lark-cli.exe`，已完成 `lark-cli auth login` |
| 机器人 | 「段超's Feishu CLI」已被拉进目标群 |

## 构建

源码与可执行程序是**分开**的：

| 用途 | 目录 |
|---|---|
| 源码（仓库） | `D:\MyApps\FeishuTauri` |
| 可运行程序（发布产物） | `C:\Toolx\FeishuTauriApp`（仓库外，不进 git） |

### 命令行（推荐，脚本化）

最省事的方式是用仓库根目录的 [publish.ps1](publish.ps1)，它会先关掉正在运行的实例，编译后把产物发布到 `C:\Toolx\FeishuTauriApp`：

```powershell
cd D:\MyApps\FeishuTauri
.\publish.ps1                    # 编译 + 发布
.\publish.ps1 -SkipBuild         # 只发布已有二进制，不重新编译
.\publish.ps1 -OutDir D:\FeishuApp   # 换输出目录
```

手动执行等价命令：

```powershell
cd D:\MyApps\FeishuTauri
cargo build --release --offline
```

编译产物：

```
target\x86_64-pc-windows-gnu\release\feishu-tauri.exe
```

发布产物（`C:\Toolx\FeishuTauriApp\`）：

```
FeishuTauri.exe       # 由 feishu-tauri.exe 改名而来，前端已嵌入
WebView2Loader.dll    # tauri 的 WebView2 加载器，必须和 exe 放在一起
readme.md             # 随仓库同步一份，方便在发布目录直接查用法
```

> 前端 `dist/index.html` 在编译期嵌入二进制，运行时不需要 `dist`、`icons`、`target` 等任何仓库文件；
> 但**不能只拷 exe**——`WebView2Loader.dll` 必须跟着一起发，缺了启动时直接报
> `error while loading shared libraries: WebView2Loader.dll`。
> 另外它**依赖本机的 lark-cli**（路径编译期硬编码）和已完成的 `lark-cli auth login`，换机器时需要重新准备这两项。

## 目录结构

```
D:\MyApps\FeishuTauri\
├── Cargo.toml               # 依赖：tauri 2 / rusqlite(bundled) / serde / base64 / dirs
├── publish.ps1              # 一键编译 + 发布到 C:\Toolx\FeishuTauriApp
├── build.rs                 # tauri_build::build()，负责把 dist 嵌进二进制
├── tauri.conf.json          # 窗口初始尺寸、frontendDist=dist、图标
├── capabilities\default.json# 前端可调用的命令白名单
├── src\main.rs              # 后端全部逻辑（约 1000 行）
│   ├── 命令区               list_groups / watch_group / get_messages / image_data ...
│   ├── 轮询线程             spawn_poller（增量拉取 + 落库 + 条件推送）
│   ├── 事件线程             spawn_event_listener（@ 长连接，stdin 常驻持有）
│   ├── 几何线程             spawn_geom_saver（防抖写窗口位置）
│   └── 本地库               open_db / store_msgs / load_msgs / kv_get / kv_set
├── dist\index.html          # 全部前端（HTML + CSS + JS，单文件）
└── icons\
```

`dist/index.html` 会被 `build.rs` 在编译期嵌入二进制，**改完前端必须重新 `cargo build --release`**，不存在热更新。

## Rust 命令（invoke）

| 命令 | 参数 | 说明 |
|---|---|---|
| `list_groups` | — | 用户身份拉会话列表（最多 100 个）；失败时回退到内置群表 |
| `watch_group` | `{group, intervalMs}` | 告诉后台线程当前会话与刷新间隔，置 dirty 立即触发一次同步 |
| `get_messages` | `{group}` | 一次性拉最近 50 条并落库，备用/兜底路径 |
| `image_data` | `{mid, key}` | 下载图片返回 base64 data URI；落到 `%LOCALAPPDATA%\feishu-tauri\cache`，命中则不重复下载 |
| `get_avatar` | `{uid}` | 返回真实头像 URL；当前 CLI 接口不含 avatar，恒为 null（`missing` 熔断 24h、`unsupported` 熔断 30 天、成功 URL 缓存 7 天） |
| `get_config` | — | 读 `config.json`（发送开关、发送身份、窗口几何） |
| `set_send_enabled` | `{enabled}` | 发送开关；切换时窗口向下增高/缩回 `COMPOSER_H=65px` 并落盘 |
| `set_send_identity` | `{identity}` | `"user"` 或 `"bot"`，落盘到 `config.json` |
| `send_message` | `{group, text}` | 按身份偏好发送，返回实际生效的身份（`user` / `bot`） |
| `open_link` | `{href}` | 仅允许 `http(s)://` 与 `\\` 开头，交给系统默认程序 |
| `auth_status` | — | 查 `lark-cli auth status`，返回 `{user_ready, user_name, identity}` |
| `auth_start` | — | 发起设备码授权，返回 `{url, device_code, expires_in, qr}`；`qr` 是 data URI，界面直接显示 |
| `auth_finish` | `{deviceCode}` | 后台线程完成登录，结果通过 `feishu-auth` 事件回传，成功后立刻触发一次同步 |

**事件（后端 → 前端）**

| 事件 | 载荷 | 触发时机 |
|---|---|---|
| `feishu-messages` | `{group, chat_id, chat_name, messages[]}` | 库中确有新增/变更，或刚切换到该会话 |
| `feishu-at` | `{chat_id, message_id, uid, content, ts_ms, mentioned[], self}` | 机器人长连接收到 `im.message.receive_v1` |
| `feishu-error` | `{group, error}` | 轮询/落库失败（相同错误文本不重复推送） |
| `feishu-auth` | `{ok, user_name}` 或 `{ok:false, error}` | `auth_finish` 的登录结果 |

`messages[]` 元素：`{id, time, sender, uid, kind, content}`，最多 200 条，按时间升序。

## 数据与配置位置

| 内容 | 路径 |
|---|---|
| 消息库 | `%APPDATA%\feishu-tauri\messages.db`（表 `msg`，主键 `(chat_id, id)`） |
| 游标与小型缓存 | 同库 `kv` 表：`cur:<chat_id>` 增量游标、`ava:<uid>` 头像、`ava:scope` 头像能力熔断状态 |
| 配置 | `%APPDATA%\feishu-tauri\config.json`（`send_enabled` / `send_identity` / `window`） |
| 图片缓存 | `%LOCALAPPDATA%\feishu-tauri\cache`（文件名 `<message_id>_<file_key>.bin`） |

> `messages.db` 使用 WAL 模式，运行期间会同时存在 `-wal` / `-shm` 文件，属正常现象。

## 常见问题

**1. 同步报 `access denied for this bot operation`**

这是**用户身份令牌失效**的标志：`lark-cli auth status` 里 `identities.user.status` 变成 `missing`，客户端只能退回机器人身份，而机器人没有 `im:message.group_msg`，读群历史一律被拒。

不用去命令行处理——应用会自动弹出授权面板：启动时先查一次身份，失效就直接把二维码推到界面上；同步过程中遇到身份类错误也会自动弹。用飞书扫码（或复制链接在浏览器打开），授权后点「我已扫码授权」，令牌写入钥匙串并立即恢复同步，不用重启。面板里「重新生成」可以换一张新码，设置里也有「重新扫码授权」入口。

**2. 发送报「机器人不在该会话」**

把「段超's Feishu CLI」重新拉进群；机器人被移出群后所有发送都会失败。若发送身份设为「本人」，走到回退机器人这一步通常说明用户令牌也失效了，按上一条扫码重新授权即可。

**3. 收不到 @ 提醒**

先确认事件监听本身在跑：

```bash
lark-cli event consume im.message.receive_v1 --as bot --dry-run
```

- 不是 `ready` → 授权或机器人订阅有问题
- `ready` 但进程秒退 → stdin 被关闭（EOF 会让无限消费模式正常退出），客户端已用 `piped()` 并常驻持有写端规避
- 都正常仍收不到 → 群设置可能限制 @ 机器人

**4. 头像只有首字**

这是 lark-cli 工具链的限制，不是权限问题，**不要再去开通应用 / 机器人权限**。`+get-user` 实际请求的是 `POST /open-apis/contact/v3/users/basic_batch`，但输出里只有 `name` / `user_id` / `i18n_name`，没有 `avatar`。完整核实过程与各数据源排除结果见上方 [权限现状 → 头像字段核实记录](#权限现状重要)。

等 lark-cli 后续版本提供会返回 `avatar` 的命令后，清掉熔断缓存即可自动恢复：

```bash
# 打开 %APPDATA%\feishu-tauri\messages.db 执行
DELETE FROM kv WHERE k='ava:scope' OR k LIKE 'ava:%';
```

只删 `%LOCALAPPDATA%\feishu-tauri\cache` 目录不够，那是图片缓存。

**5. 编译报 `link.exe`**

Git 自带的 `link.exe` 会抢在 MSVC 前面，本项目用 GNU 工具链规避：

```bash
rustup default stable-x86_64-pc-windows-gnu
```

**6. 编译时报文件被占用**

客户端或其派生的 `lark-cli` 进程仍在运行，先结束再编译：

```bash
taskkill /F /IM feishu-tauri.exe & taskkill /F /IM lark-cli.exe
```

## 与 Python 版的关系

`D:\MyApps\FeishuWeb`（Python + 浏览器）仍可独立运行；本工程是原生窗口版本，两者共用同一个 `lark-cli` 授权。
