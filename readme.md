# FeishuTauri — 飞书客户端（Rust + Tauri）

用 Rust 后端 + Tauri 2 前端实现的飞书群消息客户端。数据全部来自本机 `lark-cli`，不经过任何中间服务器。

采用**双身份**方案：

- **读**用你自己的用户令牌（`--as user`）：能看全部群、全部历史消息
- **发**用机器人身份（`--as bot`）：不需要企业审批 `im:message.send_as_user`，但消息署名是「段超's Feishu CLI」，且机器人必须在群里
- **@ 提醒**用机器人的长连接事件（`im.message.receive_v1`）：被 @ 时亚秒级送达，其余消息仍靠用户身份轮询

## 功能

- 会话列表动态拉取（`im +chat-list`，用户身份），不再硬编码群表
- **后台同步线程**：Rust 侧常驻，按间隔增量拉取当前会话（`--start` 游标），写入本地 SQLite，通过事件 `feishu-messages` 推前端
- **本地消息库**：`%APPDATA%\feishu-tauri\messages.db`，重启不丢历史，游标持久化
- **@ 实时提醒**：机器人长连接事件；非当前会话记未读角标（下拉框显示 `·N`，顶栏 `@N` 可点击跳转），当前会话直接滚动并闪烁定位
- 刷新间隔可在「设置」里选 1 / 2 / 5 / 10 秒（默认 2 秒，只刷当前会话，切群立即刷新）
- 发送：默认开启，以机器人身份发出；机器人不在群里时给出明确提示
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

| 能力 | 身份 | 状态 |
|---|---|---|
| 读群列表 / 群历史 | 用户令牌 | 可用 |
| 发消息（本人身份） | 用户令牌 | **可用**（已授权 `im:message.send_as_user`） |
| 发消息（机器人身份） | 机器人 | 可用（`im:message.send_as_bot`） |
| 收 @机器人 的消息 | 机器人 | 可用（长连接事件） |
| 收全群所有消息 | 机器人 | **不可用**（应用缺 `im:message.group_msg`），靠轮询补 |
| 搜索消息 | 机器人 | 不可用（应用缺 `search:message`） |

客户端里「设置 → 发送身份」可选**本人**或**机器人**：选本人时先以你的名义发，失败自动回退机器人；机器人回退要求机器人已在群里。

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

```bash
cd D:\MyApps\FeishuTauri
cargo build --release
```

产物：

```
target\x86_64-pc-windows-gnu\release\feishu-tauri.exe
```

## 目录结构

```
D:\MyApps\FeishuTauri\
├── Cargo.toml
├── tauri.conf.json          # 窗口尺寸、frontendDist、图标
├── capabilities\default.json
├── src\main.rs              # 同步线程 / 事件监听 / 本地库 / 命令
├── dist\index.html          # 全部前端
└── icons\
```

## Rust 命令（invoke）

| 命令 | 说明 |
|---|---|
| `list_groups` | 用户身份拉会话列表；失败时回退到内置群表 |
| `watch_group {group, intervalMs}` | 告诉后台线程当前会话与刷新间隔，立即触发一次同步 |
| `get_messages {group}` | 一次性拉最近 50 条（备用） |
| `image_data {mid,key}` | 下载图片返回 base64 data URI，缓存在 `%LOCALAPPDATA%\feishu-tauri\cache` |
| `get_avatar {uid}` | 返回真实头像 URL；无权限时返回 null |
| `get_config` / `set_send_enabled {enabled}` | 发送开关，持久化到 `%APPDATA%\feishu-tauri\config.json` |
| `send_message {group,text}` | 以机器人身份发送 |
| `open_link {href}` | 用系统默认程序打开链接或网络路径 |

事件：`feishu-messages`（`{group, chat_id, chat_name, messages}`）、`feishu-error`、`feishu-at`（`{chat_id, message_id, uid, content, ts_ms, mentioned}`）。

## 数据与配置位置

| 内容 | 路径 |
|---|---|
| 消息库 | `%APPDATA%\feishu-tauri\messages.db` |
| 配置（发送开关、窗口几何） | `%APPDATA%\feishu-tauri\config.json` |
| 图片缓存 | `%LOCALAPPDATA%\feishu-tauri\cache` |

## 常见问题

**1. 发送报「机器人不在该会话」**

把「段超's Feishu CLI」重新拉进群；机器人被移出群后所有发送都会失败。

**2. 收不到 @ 提醒**

检查 `lark-cli event consume im.message.receive_v1 --as bot --dry-run` 是否 `ready`；群设置若限制 @ 机器人，事件也不会到。

**3. 头像只有首字**

真实头像需要 `contact:user.basic_profile:readonly`。授权后删除 `%LOCALAPPDATA%\feishu-tauri\cache` 重启即可。

**4. 编译报 `link.exe`**

Git 自带的 `link.exe` 会抢在 MSVC 前面，本项目用 GNU 工具链规避：

```bash
rustup default stable-x86_64-pc-windows-gnu
```

## 与 Python 版的关系

`D:\MyApps\FeishuCli`（Python + 浏览器）仍可独立运行；本工程是原生窗口版本，两者共用同一个 `lark-cli` 授权。
