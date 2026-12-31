#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, State};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const NO_WINDOW: u32 = 0x0800_0000;
/// 输入栏占用的高度：开启发送时窗口向下增高这么多
const COMPOSER_H: u32 = 65;
const LARK: &str = r"C:\Users\duanchao\.trae-cn\plugins\trae-remote-official\lark\1.0.10\bin\lark-cli.exe";

/// 动态会话列表拉取失败时的兜底
const GROUPS: &[(&str, &str, &str)] = &[
    ("g26", "oc_073735923223647df707b77cac34f41d", "内部 GX Super 项目群"),
    ("d760", "oc_cad1f2e5463deb5c22dc1bf01e9c3525", "D760 智能座舱（MT2715）"),
    ("sq", "oc_367581b70d3a1ec9ca74bb48a98f82c1", "陕汽HD20内部讨论群"),
    ("base", "oc_ee0e9f2a0fbdf51be328e0cf15bee4eb", "基础平台研发中心"),
    ("detc", "oc_6a2d317740bdb0f3baea559e6bd274c8", "东风电子科技股份有限公司"),
    ("znyk", "oc_87e948026f0ce917ac0ca4048f2b5540", "智能域控平台开发室"),
    ("yjy", "oc_d8c1895de0e0286dd3fbd8173b4e0a59", "东风科技研究院(科技创新部)"),
];

struct PollCfg {
    group: String,
    interval_ms: u64,
    dirty: bool,
}

struct AppState {
    send_enabled: Mutex<bool>,
    send_identity: Mutex<String>,
    poll: Mutex<PollCfg>,
    /// 待落盘的窗口几何：值 + 最后一次变动时间（防抖，静止 800ms 后写盘）
    pending_geom: Mutex<Option<(Geom, Instant)>>,
    /// @ 事件监听子进程，退出时终止
    event_child: Mutex<Option<Child>>,
}

/// 最近一次拉到的会话（key=chat_id，name=群名），供 resolve 用
static CHATS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

#[derive(Serialize)]
struct GroupInfo {
    key: String,
    name: String,
}

#[derive(Serialize, Clone)]
struct Msg {
    id: String,
    time: String,
    sender: String,
    uid: String,
    kind: String,
    content: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Config {
    #[serde(default = "default_true")]
    send_enabled: bool,
    /// 发送身份：user（本人，失败回退机器人）/ bot（固定机器人）
    #[serde(default = "default_identity")]
    send_identity: String,
    #[serde(default)]
    window: Option<Geom>,
}

fn default_true() -> bool {
    true
}

fn default_identity() -> String {
    "user".to_string()
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, Default)]
struct Geom {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
}

fn resolve(group: &str) -> Option<(String, String)> {
    let hit = {
        let chats = lock(&CHATS);
        chats.iter().find(|(k, _)| k == group).cloned()
    };
    if let Some((k, n)) = hit {
        return Some((k, n));
    }
    if group.starts_with("oc_") {
        return Some((
            group.to_string(),
            format!("会话 {}", &group[group.len().saturating_sub(6)..]),
        ));
    }
    GROUPS
        .iter()
        .find(|(k, _, _)| *k == group)
        .map(|(_, cid, name)| (cid.to_string(), name.to_string()))
}

fn run_lark_in(dir: Option<&Path>, args: &[&str]) -> Result<Value, String> {
    let mut cmd = Command::new(LARK);
    cmd.args(args);
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    let out = cmd.output().map_err(|e| format!("启动 lark-cli 失败: {e}"))?;
    let text = if !out.stdout.is_empty() {
        String::from_utf8_lossy(&out.stdout).to_string()
    } else {
        String::from_utf8_lossy(&out.stderr).to_string()
    };
    let v: Value = serde_json::from_str(text.trim())
        .map_err(|e| format!("解析输出失败: {e}; 原始: {}", text.chars().take(200).collect::<String>()))?;
    if v["ok"] != json!(true) {
        let msg = v["error"]["message"].as_str().unwrap_or("lark-cli 调用失败").to_string();
        return Err(msg);
    }
    Ok(v)
}

fn run_lark(args: &[&str]) -> Result<Value, String> {
    run_lark_in(None, args)
}

fn sanitize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
        .take(140)
        .collect()
}

fn cache_dir() -> Result<PathBuf, String> {
    let d = dirs::cache_dir()
        .ok_or("无法定位缓存目录")?
        .join("feishu-tauri");
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

fn config_path() -> Result<PathBuf, String> {
    let d = dirs::config_dir()
        .ok_or("无法定位配置目录")?
        .join("feishu-tauri");
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d.join("config.json"))
}

fn load_config() -> Config {
    config_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| Config {
            send_enabled: true,
            send_identity: default_identity(),
            window: None,
        })
}

fn save_config(cfg: &Config) -> Result<(), String> {
    let p = config_path()?;
    fs::write(&p, serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

/// 上次保存的位置是否仍在某个显示器可见区域内
fn geom_visible(app: &tauri::AppHandle, g: Geom) -> bool {
    if let Ok(ms) = app.available_monitors() {
        for m in ms.iter() {
            let p = m.position();
            let s = m.size();
            let ix = g.x.max(p.x) < (p.x + s.width as i32).min(g.x + g.w as i32);
            let iy = g.y.max(p.y) < (p.y + s.height as i32).min(g.y + g.h as i32);
            if ix && iy {
                return true;
            }
        }
    }
    false
}

fn sniff_mime(b: &[u8]) -> &'static str {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if b.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if b.starts_with(b"GIF8") {
        "image/gif"
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

/* ---------------- 本地消息库 ---------------- */

fn db_path() -> Result<PathBuf, String> {
    let d = dirs::data_dir()
        .ok_or("无法定位数据目录")?
        .join("feishu-tauri");
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d.join("messages.db"))
}

fn open_db() -> Result<rusqlite::Connection, String> {
    let c = rusqlite::Connection::open(db_path()?).map_err(|e| e.to_string())?;
    c.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         PRAGMA busy_timeout=3000;
         CREATE TABLE IF NOT EXISTS msg(
             chat_id TEXT NOT NULL,
             id      TEXT NOT NULL,
             ts      TEXT,
             sender  TEXT,
             uid     TEXT,
             kind    TEXT,
             content TEXT,
             PRIMARY KEY(chat_id, id)
         );
         CREATE INDEX IF NOT EXISTS idx_msg_ts ON msg(chat_id, ts);
         CREATE TABLE IF NOT EXISTS kv(k TEXT PRIMARY KEY, v TEXT);",
    )
    .map_err(|e| e.to_string())?;
    Ok(c)
}

/// 返回实际新增/变更的行数：0 表示库里已经是这份数据，调用方据此跳过重绘
fn store_msgs(conn: &rusqlite::Connection, chat_id: &str, msgs: &[Msg]) -> Result<usize, String> {
    if msgs.is_empty() {
        return Ok(0);
    }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let mut changed = 0usize;
    {
        let mut st = tx
            .prepare(
                "INSERT INTO msg(chat_id,id,ts,sender,uid,kind,content)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(chat_id,id) DO UPDATE SET
                   ts=excluded.ts, sender=excluded.sender, uid=excluded.uid,
                   kind=excluded.kind, content=excluded.content
                 WHERE msg.ts IS NOT excluded.ts
                    OR msg.sender IS NOT excluded.sender
                    OR msg.uid IS NOT excluded.uid
                    OR msg.kind IS NOT excluded.kind
                    OR msg.content IS NOT excluded.content",
            )
            .map_err(|e| e.to_string())?;
        for m in msgs {
            changed += st
                .execute(rusqlite::params![
                    chat_id, m.id, m.time, m.sender, m.uid, m.kind, m.content
                ])
                .map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(changed)
}

fn load_msgs(conn: &rusqlite::Connection, chat_id: &str, limit: i64) -> Vec<Msg> {
    let mut out = Vec::new();
    let mut st = match conn.prepare(
        "SELECT id,ts,sender,uid,kind,content FROM msg
         WHERE chat_id=?1 ORDER BY ts DESC, rowid DESC LIMIT ?2",
    ) {
        Ok(s) => s,
        Err(_) => return out,
    };
    let rows = st.query_map(rusqlite::params![chat_id, limit], |r| {
        Ok(Msg {
            id: r.get(0)?,
            time: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            sender: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            uid: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            kind: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
            content: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
        })
    });
    if let Ok(rows) = rows {
        for m in rows.flatten() {
            out.push(m);
        }
    }
    out.reverse();
    out
}

fn kv_get(conn: &rusqlite::Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT v FROM kv WHERE k=?1",
        rusqlite::params![key],
        |r| r.get::<_, String>(0),
    )
    .ok()
}

fn kv_set(conn: &rusqlite::Connection, key: &str, val: &str) {
    let _ = conn.execute(
        "INSERT INTO kv(k,v) VALUES(?1,?2) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
        rusqlite::params![key, val],
    );
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn cursor_get(conn: &rusqlite::Connection, chat_id: &str) -> Option<String> {
    kv_get(conn, &format!("cur:{chat_id}"))
}

fn cursor_set(conn: &rusqlite::Connection, chat_id: &str, iso: &str) {
    kv_set(conn, &format!("cur:{chat_id}"), iso);
}

/// "2026-12-22 14:43" -> "2026-12-22T14:43:00+08:00"
/// 本机与飞书服务端同为东八区，直接固定偏移；秒截到 00 保证同分钟内消息不丢
fn to_iso(t: &str) -> Option<String> {
    let (d, hm) = t.split_once(' ')?;
    if d.len() != 10 || hm.len() < 5 {
        return None;
    }
    Some(format!("{d}T{}:00+08:00", &hm[..5]))
}

/* ---------------- 命令 ---------------- */

fn fallback_groups() -> Vec<GroupInfo> {
    GROUPS
        .iter()
        .map(|(k, _, n)| GroupInfo { key: k.to_string(), name: n.to_string() })
        .collect()
}

#[tauri::command]
fn list_groups() -> Vec<GroupInfo> {
    let mut out = Vec::new();
    if let Ok(v) = run_lark(&["im", "+chat-list", "--as", "user", "--page-size", "100", "--json"]) {
        if let Some(arr) = v["data"]["chats"].as_array() {
            for c in arr {
                let id = c["chat_id"].as_str().unwrap_or("");
                let name = c["name"].as_str().unwrap_or("");
                if id.starts_with("oc_") && !name.is_empty() {
                    out.push(GroupInfo { key: id.to_string(), name: name.to_string() });
                }
            }
        }
    }
    if out.is_empty() {
        return fallback_groups();
    }
    *lock(&CHATS) = out.iter().map(|g| (g.key.clone(), g.name.clone())).collect();
    out
}

fn fetch_messages(group: &str, cursor: Option<&str>) -> Result<(String, String, Vec<Msg>), String> {
    let (cid, name) = resolve(group).ok_or_else(|| format!("未知会话：{group}"))?;
    let mut args: Vec<String> = vec![
        "im".into(),
        "+chat-messages-list".into(),
        "--chat-id".into(),
        cid.clone(),
        "--order".into(),
        "desc".into(),
        "--page-size".into(),
        "50".into(),
        "--no-reactions".into(),
    ];
    if let Some(c) = cursor {
        args.push("--start".into());
        args.push(c.to_string());
    }
    args.push("--json".into());
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let v = run_lark(&refs)?;

    let mut msgs = Vec::new();
    if let Some(arr) = v["data"]["messages"].as_array() {
        for m in arr {
            if m["deleted"].as_bool().unwrap_or(false) {
                continue;
            }
            msgs.push(Msg {
                id: m["message_id"].as_str().unwrap_or("").to_string(),
                time: m["create_time"].as_str().unwrap_or("").to_string(),
                sender: m["sender"]["name"].as_str().unwrap_or("").to_string(),
                uid: m["sender"]["id"].as_str().unwrap_or("").to_string(),
                kind: m["msg_type"].as_str().unwrap_or("").to_string(),
                content: m["content"].as_str().unwrap_or("").replace('\r', ""),
            });
        }
    }
    Ok((cid, name, msgs))
}

#[tauri::command]
fn get_messages(group: String) -> Result<Value, String> {
    let (cid, name, msgs) = fetch_messages(&group, None)?;
    let _ = open_db().and_then(|c| store_msgs(&c, &cid, &msgs).map(|_| ()));
    Ok(json!({ "chat_name": name, "messages": msgs }))
}

/* ---------------- 后台同步线程 ---------------- */

/// 取锁：任一线程 panic 导致锁中毒时也能恢复，避免整个程序连锁崩溃
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn poll_snapshot(app: &tauri::AppHandle) -> (String, u64) {
    let st = app.state::<AppState>();
    let p = lock(&st.poll);
    (p.group.clone(), p.interval_ms)
}

fn clear_dirty(app: &tauri::AppHandle) {
    let st = app.state::<AppState>();
    lock(&st.poll).dirty = false;
}

/// 分段等待，期间若有「立即刷新」请求则提前返回 true
fn wait_tick(app: &tauri::AppHandle, ms: u64) -> bool {
    let mut waited = 0u64;
    while waited < ms {
        std::thread::sleep(Duration::from_millis(100));
        waited += 100;
        let st = app.state::<AppState>();
        let p = lock(&st.poll);
        if p.dirty {
            return true;
        }
    }
    false
}

/// 窗口几何落盘线程：移动/缩放停止 800ms 后写一次，避免拖动过程中反复写盘
fn spawn_geom_saver(app: tauri::AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(600));
        let pending = {
            let st = app.state::<AppState>();
            let p = lock(&st.pending_geom);
            match *p {
                Some((g, at)) if at.elapsed() >= Duration::from_millis(800) => Some(g),
                _ => None,
            }
        };
        if let Some(g) = pending {
            {
                let st = app.state::<AppState>();
                *lock(&st.pending_geom) = None;
            }
            let mut cfg = load_config();
            cfg.window = Some(content_geom(&app, g));
            let _ = save_config(&cfg);
        }
    });
}

/// 配置里只存「不含输入栏」的内容高度，避免每次启动都多长一截
fn content_geom(app: &tauri::AppHandle, g: Geom) -> Geom {
    let st = app.state::<AppState>();
    let off = if *lock(&st.send_enabled) { COMPOSER_H } else { 0 };
    Geom { h: g.h.saturating_sub(off).max(240), ..g }
}

fn error_text(e: &str) -> String {
    if e.contains("out of the chat") || e.contains("230002") {
        "机器人不在该会话，先把「段超's Feishu CLI」拉进群".to_string()
    } else if e.contains("230027") {
        "机器人无权读取该会话历史（应用侧权限限制）".to_string()
    } else if e.contains("access denied") || e.contains("no user authority") || e.contains("41050")
    {
        "飞书账号授权失效或权限不足，重新扫码授权后自动恢复".to_string()
    } else {
        e.to_string()
    }
}

fn spawn_poller(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let mut last_group = String::new();
        let mut last_err = String::new();
        let mut conn: Option<rusqlite::Connection> = None;
        loop {
            let (group, interval) = poll_snapshot(&app);
            if group.is_empty() || interval == 0 {
                clear_dirty(&app);
                std::thread::sleep(Duration::from_millis(300));
                continue;
            }
            wait_tick(&app, interval);
            clear_dirty(&app);

            // 等待期间可能切换了群或改了间隔，取最新目标
            let (group, _) = poll_snapshot(&app);
            if group.is_empty() {
                continue;
            }
            let started = Instant::now();
            // 连接复用：每轮重开连接会重复执行建表/PRAGMA，只有出错才重开
            if conn.is_none() {
                match open_db() {
                    Ok(c) => conn = Some(c),
                    Err(e) => {
                        let _ = app.emit("feishu-error", json!({ "group": group, "error": e }));
                        std::thread::sleep(Duration::from_secs(3));
                        continue;
                    }
                }
            }
            let mut drop_conn = false;
            {
                let db = conn.as_ref().expect("conn 刚刚初始化");
                match resolve(&group) {
                    None => {
                        last_err = format!("未知会话：{group}");
                    }
                    Some((cid, _)) => {
                        // 首轮无游标时拉最近 50 条，之后按游标只取增量
                        let cursor = cursor_get(db, &cid);
                        match fetch_messages(&group, cursor.as_deref()) {
                            Ok((cid, name, fetched)) => {
                                last_err.clear();
                                match store_msgs(db, &cid, &fetched) {
                                    Ok(changed) => {
                                        if let Some(newest) = fetched.iter().map(|m| m.time.as_str()).max() {
                                            if let Some(iso) = to_iso(newest) {
                                                cursor_set(db, &cid, &iso);
                                            }
                                        }
                                        // 拉取期间又切了群，则丢弃
                                        if poll_snapshot(&app).0 != group {
                                            continue;
                                        }
                                        // 库里没有实际变化就不读库、不序列化、不重绘
                                        if changed > 0 || group != last_group {
                                            last_group = group.clone();
                                            let all = load_msgs(db, &cid, 200);
                                            let _ = app.emit(
                                                "feishu-messages",
                                                json!({ "group": group, "chat_id": cid, "chat_name": name, "messages": all }),
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        drop_conn = true;
                                        let _ = app.emit("feishu-error", json!({ "group": group, "error": e }));
                                    }
                                }
                            }
                            Err(e) => {
                                if poll_snapshot(&app).0 != group {
                                    continue;
                                }
                                let e = error_text(&e);
                                if e != last_err {
                                    last_err = e.clone();
                                    let _ = app.emit("feishu-error", json!({ "group": group, "error": e }));
                                }
                            }
                        }
                    }
                }
            }
            if drop_conn {
                conn = None;
            }
            // 补足节奏，避免 fetch 耗时叠加到间隔上
            let spent = started.elapsed().as_millis() as u64;
            if spent < interval {
                wait_tick(&app, interval - spent);
            }
        }
    });
}

/// @ 事件监听：机器人长连接，只推「@机器人」的消息，用来做秒级提醒
fn spawn_event_listener(app: tauri::AppHandle) {
    std::thread::spawn(move || loop {
        let mut cmd = Command::new(LARK);
        cmd.args(["event", "consume", "im.message.receive_v1", "--as", "bot", "--quiet"])
            // 不能用 Stdio::null()：lark-cli 的无限消费模式在 stdin 到达 EOF 时会主动退出，
            // null 设备等于立刻 EOF，会导致子进程每秒退出、外层每 5 秒重连一次（实测每分钟 ~10 次进程创建，
            // 且 @ 事件大部分时间收不到）。用管道并在整个消费周期内持有写端。
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(NO_WINDOW);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(_) => {
                std::thread::sleep(Duration::from_secs(10));
                continue;
            }
        };
        // 持有 stdin 写端不写入也不关闭，防止子进程读到 EOF
        let _stdin_guard = child.stdin.take();
        let stdout = match child.stdout.take() {
            Some(s) => s,
            None => {
                let _ = child.kill();
                std::thread::sleep(Duration::from_secs(10));
                continue;
            }
        };
        {
            let st = app.state::<AppState>();
            *lock(&st.event_child) = Some(child);
        }

        for line in BufReader::new(stdout).lines() {
            let line = match line {
                Ok(l) => l,
                Err(_) => break,
            };
            let v: Value = match serde_json::from_str(line.trim()) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if v["type"].as_str() != Some("im.message.receive_v1") {
                continue;
            }
            let chat_id = v["chat_id"].as_str().unwrap_or("").to_string();
            let uid = v["sender_id"].as_str().unwrap_or("").to_string();
            let mentioned: Vec<String> = v["mentions"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|m| m["name"].as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let payload = json!({
                "chat_id": chat_id,
                "message_id": v["message_id"].as_str().unwrap_or(""),
                "uid": uid,
                "content": v["content"].as_str().unwrap_or(""),
                "ts_ms": v["create_time"].as_str().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0),
                "mentioned": mentioned,
                "self": v["sender_type"].as_str() == Some("app"),
            });
            let _ = app.emit("feishu-at", payload);
            // 正好是当前会话，立刻触发一次刷新
            let st = app.state::<AppState>();
            let mut p = lock(&st.poll);
            if !chat_id.is_empty() && (p.group == chat_id || resolve(&p.group).map(|(c, _)| c == chat_id).unwrap_or(false)) {
                p.dirty = true;
            }
        }
        // 进程退出：清理句柄，退避后重连
        let leftover = {
            let st = app.state::<AppState>();
            let mut g = lock(&st.event_child);
            g.take()
        };
        if let Some(mut c) = leftover {
            let _ = c.kill();
            let _ = c.wait();
        }
        std::thread::sleep(Duration::from_secs(5));
    });
}

#[tauri::command]
fn watch_group(state: State<'_, AppState>, group: String, interval_ms: u64) {
    let mut p = lock(&state.poll);
    p.group = group;
    p.interval_ms = interval_ms;
    p.dirty = true;
}

#[tauri::command]
fn image_data(mid: String, key: String) -> Result<String, String> {
    if !mid.starts_with("om_") || !key.starts_with("img_") {
        return Err("参数不合法".into());
    }
    let dir = cache_dir()?;
    let fname = format!("{}_{}.bin", sanitize(&mid), sanitize(&key));
    let path = dir.join(&fname);
    if !path.exists() || fs::metadata(&path).map(|m| m.len()).unwrap_or(0) == 0 {
        run_lark_in(
            Some(&dir),
            &[
                "im",
                "+messages-resources-download",
                "--message-id",
                &mid,
                "--file-key",
                &key,
                "--type",
                "image",
                "--output",
                &fname,
                "--as",
                "user",
                "--json",
            ],
        )?;
    }
    let bytes = fs::read(&path).map_err(|e| format!("读取图片失败: {e}"))?;
    Ok(format!(
        "data:{};base64,{}",
        sniff_mime(&bytes),
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

#[tauri::command]
fn get_avatar(uid: String) -> Result<Option<String>, String> {
    if !uid.starts_with("ou_") {
        return Ok(None);
    }
    // 头像 URL 长期有效，落库缓存：避免每次启动都为每个发言人 spawn 一次 lark-cli
    let conn = open_db().ok();

    // 两种「注定拿不到头像」的状态都要熔断，否则每个发言人每天都会白跑一次进程：
    //   missing     —— 未授权 contact:user.basic_profile:readonly，缓存 24h（授权后自然会重试）
    //   unsupported —— 已授权但当前 lark-cli 的封装不返回 avatar 字段，缓存 30 天
    if let Some(c) = &conn {
        if let Some(v) = kv_get(c, "ava:scope") {
            if let Some((st, ts)) = v.split_once('|') {
                let age = ts.parse::<i64>().map(|t| now_secs() - t).unwrap_or(i64::MAX);
                let blocked = (st == "missing" && age < 86400)
                    || (st == "unsupported" && age < 30 * 86400);
                if blocked {
                    return Ok(None);
                }
            }
        }
    }

    let key = format!("ava:{uid}");
    if let Some(c) = &conn {
        if let Some(v) = kv_get(c, &key) {
            if let Some((ts, url)) = v.split_once('|') {
                // 真实 URL 缓存 7 天；确认无头像只缓存 1 天（用户可能更换头像）
                let ttl = if url == "none" { 86400 } else { 7 * 86400 };
                let fresh = ts.parse::<i64>().map(|t| now_secs() - t < ttl).unwrap_or(false);
                if fresh {
                    return Ok(if url.is_empty() || url == "none" { None } else { Some(url.to_string()) });
                }
            }
        }
    }
    let v = match run_lark(&["contact", "+get-user", "--user-id", &uid, "--json"]) {
        Ok(v) => v,
        Err(e) => {
            if e.contains("missing_scope") || e.contains("missing required scope") {
                if let Some(c) = &conn {
                    kv_set(c, "ava:scope", &format!("missing|{}", now_secs()));
                    kv_set(c, &key, &format!("{}|none", now_secs()));
                }
            }
            return Ok(None);
        }
    };
    let av = &v["data"]["user"]["avatar"];
    let mut found: Option<String> = None;
    for k in ["avatar_240", "avatar_72", "avatar_origin"] {
        if let Some(u) = av[k].as_str() {
            if !u.is_empty() {
                found = Some(u.to_string());
                break;
            }
        }
    }
    if let Some(c) = &conn {
        // 整个 avatar 对象缺失 = 当前 lark-cli 封装没请求头像字段，不是「这个人没头像」，
        // 记为 unsupported 长缓存；只有确实返回了 avatar 结构但没有 URL 才按「无头像」缓存 1 天
        let state = if found.is_none() && av.is_null() { "unsupported" } else { "ok" };
        kv_set(c, "ava:scope", &format!("{state}|{}", now_secs()));
        let stored = found.clone().unwrap_or_else(|| "none".to_string());
        kv_set(c, &key, &format!("{}|{}", now_secs(), stored));
    }
    Ok(found)
}

#[tauri::command]
fn get_config() -> Config {
    load_config()
}

/// 开启/关闭输入栏时，让窗口向下增高或缩回，使列表可视高度保持不变
fn resize_for_composer(window: &tauri::WebviewWindow, grow: bool) {
    let (Ok(size), Ok(pos)) = (window.inner_size(), window.outer_position()) else {
        return;
    };
    let mut h = if grow {
        size.height + COMPOSER_H
    } else {
        size.height.saturating_sub(COMPOSER_H)
    };
    // 不允许长出屏幕（底部留 56px 给任务栏）
    if let Ok(Some(m)) = window.current_monitor() {
        let limit = m.position().y + m.size().height as i32 - 56;
        if pos.y + h as i32 > limit {
            h = (limit - pos.y).max(300) as u32;
        }
    }
    let _ = window.set_size(tauri::PhysicalSize::new(size.width, h.max(300)));
}

#[tauri::command]
fn set_send_enabled(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    let was = *lock(&state.send_enabled);
    let mut cfg = load_config();
    cfg.send_enabled = enabled;
    save_config(&cfg)?;
    *lock(&state.send_enabled) = enabled;
    if was != enabled {
        resize_for_composer(&window, enabled);
    }
    Ok(())
}

/// 发送：默认先以本人身份发，失败（无权限/受限）再回退机器人
#[tauri::command]
fn send_message(state: State<'_, AppState>, group: String, text: String) -> Result<String, String> {
    if !*lock(&state.send_enabled) {
        return Err("发送已在设置里关闭".into());
    }
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("消息内容为空".into());
    }
    let (cid, _) = resolve(&group).ok_or_else(|| format!("未知会话：{group}"))?;
    let prefer = lock(&state.send_identity).clone();
    let order: Vec<&str> = if prefer == "bot" { vec!["bot"] } else { vec!["user", "bot"] };
    let mut last_err = String::new();
    for ident in order {
        match run_lark(&[
            "im", "+messages-send", "--chat-id", &cid, "--text", &text, "--as", ident, "--json",
        ]) {
            Ok(_) => {
                lock(&state.poll).dirty = true;
                return Ok(ident.to_string());
            }
            Err(e) => last_err = error_text(&e),
        }
    }
    Err(if last_err.is_empty() { "发送失败".into() } else { last_err })
}

#[tauri::command]
fn set_send_identity(state: State<'_, AppState>, identity: String) -> Result<(), String> {
    let identity = if identity == "bot" { "bot" } else { "user" }.to_string();
    let mut cfg = load_config();
    cfg.send_identity = identity.clone();
    save_config(&cfg)?;
    *lock(&state.send_identity) = identity;
    Ok(())
}

#[tauri::command]
fn open_link(href: String) -> Result<(), String> {
    let h = href.trim().to_string();
    if !(h.starts_with("http://") || h.starts_with("https://") || h.starts_with("\\\\")) {
        return Err("不支持的链接".into());
    }
    let mut cmd = Command::new("cmd");
    cmd.args(["/C", "start", "", &h]);
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    cmd.spawn().map_err(|e| format!("打开失败: {e}"))?;
    Ok(())
}

/* ---------------- 飞书账号授权 ---------------- */

/// auth 系列子命令的输出没有统一的 ok 信封，这里只解析 JSON，不判 ok
fn run_lark_raw(dir: Option<&Path>, args: &[&str]) -> Result<Value, String> {
    let mut cmd = Command::new(LARK);
    cmd.args(args);
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    let out = cmd.output().map_err(|e| format!("启动 lark-cli 失败: {e}"))?;
    let text = if !out.stdout.is_empty() {
        String::from_utf8_lossy(&out.stdout).to_string()
    } else {
        String::from_utf8_lossy(&out.stderr).to_string()
    };
    serde_json::from_str(text.trim())
        .map_err(|e| format!("解析输出失败: {e}; 原始: {}", text.chars().take(200).collect::<String>()))
}

#[tauri::command]
fn auth_status() -> Result<Value, String> {
    let v = run_lark_raw(None, &["auth", "status", "--json"])?;
    let user = &v["identities"]["user"];
    Ok(json!({
        "user_ready": user["status"].as_str() == Some("ready"),
        "user_name": user["userName"].as_str().unwrap_or(""),
        "identity": v["identity"].as_str().unwrap_or(""),
    }))
}

/// 发起设备码授权，返回二维码（data URI）与链接，供界面直接显示
#[tauri::command]
fn auth_start() -> Result<Value, String> {
    let v = run_lark_raw(
        None,
        &["auth", "login", "--no-wait", "--json", "--domain", "im,contact"],
    )?;
    let url = v["verification_url"].as_str().ok_or("没有拿到授权链接")?.to_string();
    let device_code = v["device_code"].as_str().unwrap_or("").to_string();
    let expires_in = v["expires_in"].as_i64().unwrap_or(600);

    // lark-cli 只允许把二维码写到 cwd 内的相对路径，所以切到缓存目录
    let dir = cache_dir()?;
    let name = "auth_qr.png";
    let _ = fs::remove_file(dir.join(name));
    run_lark_raw(Some(&dir), &["auth", "qrcode", &url, "--output", name, "--size", "360"])?;
    let bytes = fs::read(dir.join(name)).map_err(|e| format!("读取二维码失败: {e}"))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);

    Ok(json!({
        "url": url,
        "device_code": device_code,
        "expires_in": expires_in,
        "qr": format!("data:image/png;base64,{b64}"),
    }))
}

/// 完成登录：CLI 会阻塞轮询到用户授权或超时，所以放后台线程，结果用事件回传
#[tauri::command]
fn auth_finish(app: tauri::AppHandle, device_code: String) {
    std::thread::spawn(move || {
        let res = run_lark_raw(None, &["auth", "login", "--device-code", &device_code, "--json"]);
        let payload = match res {
            Ok(v) if v["event"].as_str() == Some("authorization_complete") => {
                // 令牌已进钥匙串，立刻重同步，不用等下一轮
                {
                    let st = app.state::<AppState>();
                    lock(&st.poll).dirty = true;
                }
                json!({ "ok": true, "user_name": v["user_name"].as_str().unwrap_or("") })
            }
            Ok(_) => json!({ "ok": false, "error": "授权未完成或设备码已过期" }),
            Err(e) => json!({ "ok": false, "error": e }),
        };
        let _ = app.emit("feishu-auth", payload);
    });
}

fn main() {
    let cfg = load_config();
    let init_geom = cfg.window;
    tauri::Builder::default()
        .setup(move |app| {
            app.manage(AppState {
                send_enabled: Mutex::new(cfg.send_enabled),
                send_identity: Mutex::new(cfg.send_identity.clone()),
                poll: Mutex::new(PollCfg {
                    group: String::new(),
                    interval_ms: 0,
                    dirty: false,
                }),
                pending_geom: Mutex::new(None),
                event_child: Mutex::new(None),
            });

            // 恢复上次关闭时的窗口尺寸与位置，再显示，避免先大后小的跳变
            if let Some(w) = app.get_webview_window("main") {
                if let Some(g) = init_geom.filter(|g| g.w >= 200 && g.h >= 200 && g.x > -30000 && g.y > -30000) {
                    // 上次的尺寸可能来自更大分辨率的屏幕，按当前显示器可用高度收敛
                    let max_h = app
                        .available_monitors()
                        .ok()
                        .and_then(|ms| ms.iter().map(|m| m.size().height).max())
                        .unwrap_or(1080);
                    let width = g.w.max(360);
                    let extra = if cfg.send_enabled { COMPOSER_H } else { 0 };
                    let height = (g.h + extra).max(300).min(max_h.saturating_sub(48));
                    let _ = w.set_size(tauri::PhysicalSize::new(width, height));
                    if geom_visible(app.handle(), g) {
                        let _ = w.set_position(tauri::PhysicalPosition::new(g.x, g.y));
                    }
                }
                let _ = w.show();
            }

            spawn_geom_saver(app.handle().clone());
            spawn_poller(app.handle().clone());
            spawn_event_listener(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // 关闭时保存最终几何，避免节流跳过最后一次移动/缩放
            if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                if let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) {
                    // 最小化时系统会报 -32000 / 0x0，不能存
                    if size.width >= 200 && size.height >= 200 && pos.x > -30000 && pos.y > -30000 {
                        let off = {
                            let st = window.state::<AppState>();
                            if *lock(&st.send_enabled) { COMPOSER_H } else { 0 }
                        };
                        let mut cfg = load_config();
                        cfg.window = Some(Geom {
                            x: pos.x,
                            y: pos.y,
                            w: size.width,
                            h: size.height.saturating_sub(off).max(240),
                        });
                        let _ = save_config(&cfg);
                    }
                }
                let st = window.state::<AppState>();
                if let Some(mut c) = lock(&st.event_child).take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                return;
            }
            if !matches!(
                event,
                tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_)
            ) {
                return;
            }
            let st = window.state::<AppState>();
            if let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) {
                if size.width < 200 || size.height < 200 || pos.x <= -30000 || pos.y <= -30000 {
                    return;
                }
                *lock(&st.pending_geom) = Some((
                    Geom { x: pos.x, y: pos.y, w: size.width, h: size.height },
                    Instant::now(),
                ));
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_groups,
            get_messages,
            image_data,
            get_avatar,
            get_config,
            set_send_enabled,
            set_send_identity,
            send_message,
            watch_group,
            open_link,
            auth_status,
            auth_start,
            auth_finish
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
