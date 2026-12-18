# FeishuTauri — 飞书只读客户端（Rust + Tauri）

用 Rust 后端 + Tauri 2 前端实现的飞书群消息只读客户端。数据全部来自本机 `lark-cli`，不经过任何中间服务器。

## 功能

- 群切换（7 个预置群，见 `src/main.rs` 的 `GROUPS`）
- **后台同步线程**：Rust 侧常驻线程按间隔拉取当前群消息，通过事件 `feishu-messages` 推送前端；界面不再自己发请求，拖动窗口不受影响
- 刷新间隔可在「设置」里选 1 / 2 / 5 / 10 秒（默认 1 秒，只刷当前群，切群立即刷新）
- 顶栏只有群下拉 + 设置按钮；窗口标题栏显示当前群名
- 深色 / 浅色主题切换（保存在 localStorage）
- 时间 / 人名 / 头像 / 消息 四列严格对齐，列间距 10px；消息正文垂直居中
- 消息按天分组：跨天插日期分隔线，同日只显示 `HH:MM`
- 系统消息按连续段合并成一条摘要行（`系统消息 N 条 16:21 – 16:28`），点击展开整组；设置里可完全隐藏
- 顶栏「筛选消息」输入框按人名/正文过滤，「@我」只看提到自己的消息
- 消息里的 `http(s)://` 链接和 `\\服务器\共享` 路径可点击，用系统浏览器/资源管理器打开
- 人名为每人独立颜色，头像为同色系圆角方形（SVG data URI，无文字节点）
- `@某人` 蓝色，`@我` 绯红
- 统计行：`消息（N 条）` + 每个被 @ 的人可点击标签，连续点击循环跳转
- 图片消息：右侧叠放缩略图，点击全屏查看，**只在本条消息的图片间翻页**
- 键盘：`←` / `→` 翻页，`Esc` 关闭
- 悬浮滚动条：不占布局宽度，鼠标移到窗口右侧才显形，thumb 固定长度 64px
- 发送能力默认关闭，可在「设置」里打开；开启后仍需企业批准 `im:message.send_as_user`
- 窗口尺寸与位置持久化：关闭时记住，下次启动还原（`%APPDATA%\feishu-tauri\config.json`）

## 环境要求

| 组件 | 说明 |
|---|---|
| Rust | 已安装，`C:\Users\duanchao\.cargo\bin` |
| 工具链 | `stable-x86_64-pc-windows-gnu`（默认已切换） |
| MinGW gcc | 已在 PATH（`gcc 14.2.0`） |
| WebView2 | Windows 已自带 |
| lark-cli | `C:\Users\duanchao\.trae-cn\plugins\trae-remote-official\lark\1.0.10\bin\lark-cli.exe`，且已完成 `lark-cli auth login` |

## 构建

```bash
cd C:\toolx\FeishuTauri
cargo build --release
```

产物：

```
target\x86_64-pc-windows-gnu\release\feishu-tauri.exe
```

调试构建：

```bash
cargo build
target\x86_64-pc-windows-gnu\debug\feishu-tauri.exe
```

## 运行

双击 `feishu-tauri.exe` 即可。首次打开会读取上次选择的群（保存在 localStorage）。

## 目录结构

```
C:\toolx\FeishuTauri\
├── Cargo.toml
├── build.rs
├── tauri.conf.json          # 窗口尺寸、frontendDist、图标
├── capabilities\default.json
├── src\main.rs              # Rust 命令：消息/图片/头像/配置/发送
├── dist\index.html          # 全部前端
├── icons\                   # 32/128 PNG + icon.ico
├── .cargo\config.toml       # 目标平台与链接器
└── gen_icons.ps1 / shot.ps1 # 图标生成、窗口截图辅助脚本
```

## Rust 命令（invoke）

| 命令 | 说明 |
|---|---|
| `list_groups` | 群 key 与名称 |
| `get_messages {group}` | 一次性拉取最近 50 条消息（主流程用事件推送，此命令保留备用） |
| `watch_group {group, intervalMs}` | 告诉后台线程当前群与刷新间隔，并立即触发一次同步 |
| `image_data {mid,key}` | 下载图片并返回 base64 data URI，缓存在 `%LOCALAPPDATA%\feishu-tauri\cache` |
| `get_avatar {uid}` | 返回真实头像 URL；无权限时返回 null，前端用首字 SVG |
| `get_config` / `set_send_enabled {enabled}` | 发送开关，持久化到 `%APPDATA%\feishu-tauri\config.json` |
| `send_message {group,text}` | 默认禁用；开启后先本人身份，失败回退机器人 |
| `open_link {href}` | 用系统默认程序打开 http(s) 链接或 `\\` 网络路径 |

事件：`feishu-messages`（`{group, chat_name, messages}`，仅在内容变化时推送）、`feishu-error`（`{group, error}`）。

## 修改

- **加群**：改 `src/main.rs` 顶部 `GROUPS`，重新 `cargo build --release`
- **改刷新间隔**：「设置」里选；默认值改 `dist/index.html` 的 `pollMs` 初值
- **改窗口大小**：`tauri.conf.json` 的 `app.windows`（首次启动用，之后按用户上次关闭的尺寸恢复）
- **改「我」的名字**：`dist/index.html` 里 `ME`

## 常见问题

**1. 编译报 `link.exe` / `extra operand`**

Git 自带的 `C:\Toolx\Git\usr\bin\link.exe` 会抢在 MSVC 前面。本项目已切到 GNU 工具链规避：

```bash
rustup default stable-x86_64-pc-windows-gnu
```

**2. 窗口一闪就退**

用命令行前台运行看输出：

```bash
target\x86_64-pc-windows-gnu\release\feishu-tauri.exe
```

常见原因是 `lark-cli` 路径不对或授权过期。

**3. 发送提示未启用**

在「设置」里打开「允许发送消息」，并确认企业已批准 `im:message.send_as_user`；否则会回退机器人身份，机器人需在群里。

**4. 头像只有首字**

真实头像需要 `contact:user.basic_profile:readonly` 权限。授权后无需改代码，删除 `%LOCALAPPDATA%\feishu-tauri\cache` 中缓存重启即可。

## 与 Python 版的关系

`C:\toolx\FeishuCli`（Python + 浏览器）仍可独立运行；本工程是 Rust + Tauri 的原生窗口版本，两者共用同一个 `lark-cli` 授权和群映射，互不影响。
