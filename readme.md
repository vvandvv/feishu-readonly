# FeishuWeb — 飞书群消息本地看板

一个跑在本机的极简飞书群消息收发工具：浏览器打开页面，点「刷新」或等 60 秒自动刷新，实时显示指定群的最新消息，也可以直接以本人身份发送消息。

不安装客户端、不依赖第三方库，数据通过 `lark-cli` 以你本人的飞书身份拉取与发送。

---

## 1. 快速开始

| 方式 | 操作 |
| :--- | :--- |
| 桌面快捷方式 | 双击 `GX-Super-Feishu.lnk` |
| 脚本 | 双击 `D:\MyApps\FeishuWeb\start.bat` |
| 手动 | 先启动服务，再打开 `http://127.0.0.1:8766/?g=g26` |

启动后浏览器会自动打开默认群（内部 GX Super 项目群）。

---

## 2. 目录结构

```
D:\MyApps\FeishuWeb\
├── server.py          # 本地 HTTP 服务（Python 标准库，无第三方依赖）
├── start.bat          # 启动服务 + 打开默认群页面
├── make_shortcut.ps1  # 重新生成桌面快捷方式
├── cache/             # 图片缓存（可随时清空）
├── README.md          # 本文件
├── out.log            # 服务标准输出（排障用，自动生成）
└── err.log            # 服务错误输出（排障用，自动生成）
```

服务通过 Windows 计划任务 `FeishuWeb` 启动，这样进程不依赖终端窗口，关掉命令行也不会退出。

---

## 3. URL 参数 → 群映射

访问格式：

```
http://127.0.0.1:8766/?g=<参数>
```

| 参数 | 群名 | chat_id |
| :--- | :--- | :--- |
| `g26`（默认） | 内部 GX Super 项目群 | `oc_073735923223647df707b77cac34f41d` |
| `d760` | D760 智能座舱（MT2715） | `oc_cad1f2e5463deb5c22dc1bf01e9c3525` |
| `sq` | 陕汽HD20内部讨论群 | `oc_367581b70d3a1ec9ca74bb48a98f82c1` |
| `base` | 基础平台研发中心 | `oc_ee0e9f2a0fbdf51be328e0cf15bee4eb` |
| `detc` | 东风电子科技股份有限公司 | `oc_6a2d317740bdb0f3baea559e6bd274c8` |
| `znyk` | 智能域控平台开发室 | `oc_87e948026f0ce917ac0ca4048f2b5540` |
| `yjy` | 东风科技研究院(科技创新部) | `oc_d8c1895de0e0286dd3fbd8173b4e0a59` |
| `oc_xxx` | 任意群，直接传 chat_id | 以实际 `oc_` 开头 ID 为准 |

补充说明：

- 不传 `?g=` 时默认打开 `g26`。
- 参数写错页面会提示「未知分组参数：xxx」，不会白屏。
- 页面顶部的下拉框可以随时切群，切换后 URL 会同步更新，方便收藏。
- 别名不是固定的，想加新群只需修改 `server.py` 里的 `GROUPS` 字典（见第 7 节）。

---

## 4. 页面功能

- **自动刷新**：每 60 秒拉取一次最新消息（后台调用 CLI 时不会弹出命令行窗口）。
- **手动刷新**：右上角「刷新」按钮。
- **群切换**：顶部下拉框，切换后立即加载。
- **消息列表**：时间 / 发送人 / 内容，最多显示最近 50 条。
- **@ 高亮**：
  - `@其他人` 蓝色加粗
  - `@我` 绯红色加粗
  - 自己发送的消息内容标黄
  - 系统消息（入群提示等）灰色斜体
- **汇总统计**：标题下方显示
  - `消息（N 条）`
  - 每个被 @ 的人一个可点击标签，如 `@马文涛（2 条）`，括号内是提到他的消息条数
- **点击 @人名 跳转**
  - 点击标签会平滑滚动到对应消息并闪烁高亮
  - 同一个人有多条时，连续点击依次跳到下一条，到底后循环
  - 状态栏显示 `定位 @马文涛 1/2`
- **发送消息（默认开启）**：`im:message.send_as_user` 已于 2026-12-22 授权，输入框默认显示
  - `Enter` 发送、`Shift+Enter` 换行；优先以**本人身份**发出，失败自动回退机器人身份（页面提示「已发送（机器人身份）」）
  - 临时关闭：把 `server.py` 中 `SEND_ENABLED` 改为 `False` 后重启计划任务
- **头像**：发送人名称右侧显示圆形头像；无头像权限时显示姓名首字彩色圆标
- **图片叠放与查看**
  - 消息带图片时，右侧显示最多 3 张叠放的缩略图，右下角蓝色数字表示该消息图片数
  - 点击叠放图标弹出全屏查看器，**只在当前这条消息的图片之间左右翻页**，不会跳到其他消息的图片
  - 支持键盘 `←` / `→` 翻页，`Esc` 或点击空白处关闭
  - 关闭后回到列表，叠放图标保持原状
  - 图片首次加载时通过 `lark-cli` 下载并缓存到 `cache/`，之后直接读本地
- 顶部会显示消息条数和最后更新时间。

---

## 5. 脚本说明

### 5.1 `server.py`

作用：本地 HTTP 服务，提供页面和消息接口。

- 监听：`127.0.0.1:8766`（仅本机可访问，不对外暴露）
- 页面：`GET /?g=<参数>`
- 数据：`GET /api/messages?g=<参数>`
- 每次请求都会调用一次 `lark-cli im +chat-messages-list`，不使用缓存

直接运行：

```bash
python D:\MyApps\FeishuWeb\server.py            # 启动并自动打开浏览器
python D:\MyApps\FeishuWeb\server.py --no-open  # 只启动服务，不开浏览器
```

### 5.2 `start.bat`

作用：一键启动 + 打开页面。

行为：

1. 通过计划任务 `FeishuWeb` 启动服务（失败则直接 `python server.py --no-open`）
2. 等待 1 秒
3. 打开 `http://127.0.0.1:8766/?g=g26`

端口已被占用时，新实例会静默退出，但页面仍能正常访问已有服务。

### 5.3 `make_shortcut.ps1`

作用：在桌面重新生成快捷方式 `GX-Super-Feishu.lnk`。

使用：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "D:\MyApps\FeishuWeb\make_shortcut.ps1"
```

快捷方式指向 `start.bat`，工作目录为 `D:\MyApps\FeishuWeb`，图标取 `shell32.dll`。

### 5.4 计划任务 `FeishuWeb`

查看：

```bat
schtasks /Query /TN FeishuWeb
```

手动启动 / 结束：

```bat
schtasks /Run   /TN FeishuWeb
schtasks /End   /TN FeishuWeb
```

删除：

```bat
schtasks /Delete /TN FeishuWeb /F
```

---

## 6. 依赖与前置条件

| 依赖 | 说明 |
| :--- | :--- |
| Python 3.12 | `C:\Toolx\Python\Python312\python.exe`（已在 PATH） |
| lark-cli | `C:\Users\duanchao\.trae-cn\plugins\trae-remote-official\lark\1.0.10\bin\lark-cli.exe` |
| 飞书授权 | 已用 `lark-cli auth login --domain im` 完成用户授权 |

发送消息使用 `im:message.send_as_user` 权限，已于 2026-12-22 完成授权，本人身份可直接发送（授权有效期见 `lark-cli auth status`，过期后执行 `lark-cli auth login --domain im` 重新授权即可，无需改代码）。若本人身份发送失败，会自动回退到机器人身份（要求机器人已在目标群里，页面提示「已发送（机器人身份）」）。

头像为真实头像需要 `contact:user.basic_profile:readonly` 权限；未授权时自动降级为「姓名首字 + 彩色圆底」，不影响使用。授权后无需改代码，清空 `cache/` 下的 `avatars.json` 与 `ou_*.png` 即可刷新。


检查授权状态：

```bash
lark-cli auth status
```

正常应显示：

```
identity: user
identities.user.status: ready
```

授权失效时页面会直接显示错误原因，重新执行：

```bash
lark-cli auth login --domain im --no-wait --json
```

按输出的链接完成授权即可。

---

## 7. 修改与扩展

### 新增群

编辑 `server.py` 的 `GROUPS`：

```python
GROUPS = {
    "g26": ("oc_073735923223647df707b77cac34f41d", "内部 GX Super 项目群"),
    # 新增一行：别名 -> (chat_id, 群名)
    "new": ("oc_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", "我的新群"),
}
```

保存后重启服务：

```bat
schtasks /End /TN FeishuWeb
schtasks /Run /TN FeishuWeb
```

然后访问 `http://127.0.0.1:8766/?g=new`。

### 查 chat_id

```bash
lark-cli im +chat-search --query "群名关键词"
```

### 修改自动刷新间隔

`server.py` 页面脚本中：

```javascript
const AUTO_MS = 60000;   // 单位毫秒，60000 = 60 秒
```

### 修改端口

`server.py` 顶部：

```python
PORT = 8766
```

同时需要同步修改 `start.bat` 里的 URL。

---

## 8. 常见问题

| 现象 | 原因 | 处理 |
| :--- | :--- | :--- |
| 页面打不开 | 服务没启动 | 运行 `schtasks /Run /TN FeishuWeb`，或直接双击 `start.bat` |
| 「未知分组参数」 | `?g=` 写错 | 参考第 3 节参数表，或直接用 `oc_xxx` |
| 页面显示授权错误 | 飞书登录态过期 | `lark-cli auth login --domain im --no-wait --json` 重新授权 |
| 刷新很慢 | 每次都要调用 CLI 拉取 | 正常现象，单次约 1~3 秒 |
| 端口被占用 | 已有一个实例在跑 | 直接访问 8766 即可，无需再启动 |
| 想彻底退出 | 计划任务仍在 | `schtasks /End /TN FeishuWeb` |
| 消息不全 | 默认只显示最近 50 条 | 修改 `server.py` 中 `fetch_messages` 的 `limit` |

---

## 9. 安全说明

- 服务只监听 `127.0.0.1`，局域网内其它机器无法访问。
- 不存储任何消息，页面每次刷新都重新拉取。
- 授权凭证由 `lark-cli` 本地管理，`server.py` 不接触 token。
- 只能看到你本人账号本来就有权限查看的群和消息。

## 10. 版本管理

代码与原生客户端 FeishuTauri 共用同一个 GitHub 仓库 `vvandvv/feishu-readonly`，本目录是分支 `product_web` 的本地工作副本：

```bash
git remote -v          # origin → github.com/vvandvv/feishu-readonly.git
git branch -vv         # 当前分支应为 product_web
git push               # 提交后推送
```

`cache/`（图片与头像缓存）和 `*.log` 已在 `.gitignore` 中排除，不会入库。
