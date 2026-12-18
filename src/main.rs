#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, State};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const NO_WINDOW: u32 = 0x0800_0000;
const LARK: &str = r"C:\Users\duanchao\.trae-cn\plugins\trae-remote-official\lark\1.0.10\bin\lark-cli.exe";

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
    poll: Mutex<PollCfg>,
    /// 待落盘的窗口几何：值 + 最后一次变动时间（防抖，静止 800ms 后写盘）
    pending_geom: Mutex<Option<(Geom, Instant)>>,
}

#[derive(Serialize)]
struct GroupInfo {
    key: String,
    name: String,
}

#[derive(Serialize)]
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
    #[serde(default)]
    send_enabled: bool,
    #[serde(default)]
    window: Option<Geom>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, Default)]
struct Geom {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
}

fn resolve(group: &str) -> Option<(String, String)> {
    if group.starts_with("oc_") {
        return Some((group.to_string(), format!("会话 {}", &group[group.len().saturating_sub(6)..])));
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
        .unwrap_or_default()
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

#[tauri::command]
fn list_groups() -> Vec<GroupInfo> {
    GROUPS
        .iter()
        .map(|(k, _, n)| GroupInfo { key: k.to_string(), name: n.to_string() })
        .collect()
}

fn fetch_messages(group: &str) -> Result<(String, Vec<Msg>), String> {
    let (cid, name) = resolve(group).ok_or_else(|| format!("未知分组：{group}"))?;
    let v = run_lark(&[
        "im",
        "+chat-messages-list",
        "--chat-id",
        &cid,
        "--order",
        "desc",
        "--page-size",
        "50",
        "--no-reactions",
        "--json",
    ])?;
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
    Ok((name, msgs))
}

#[tauri::command]
fn get_messages(group: String) -> Result<Value, String> {
    let (name, msgs) = fetch_messages(&group)?;
    Ok(json!({ "chat_name": name, "messages": msgs }))
}

/* ---------------- 后台同步线程 ---------------- */

fn signature(msgs: &[Msg]) -> String {
    let mut s = String::new();
    for m in msgs {
        s.push_str(&m.id);
        s.push(':');
        s.push_str(&m.content);
        s.push('|');
    }
    s
}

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
            cfg.window = Some(g);
            let _ = save_config(&cfg);
        }
    });
}

fn spawn_poller(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let mut last_group = String::new();
        let mut last_sig = String::new();
        let mut last_err = String::new();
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
            match fetch_messages(&group) {
                Ok((name, msgs)) => {
                    last_err.clear();
                    let sig = signature(&msgs);
                    // 拉取期间又切了群，则丢弃
                    if poll_snapshot(&app).0 != group {
                        continue;
                    }
                    if group != last_group || sig != last_sig {
                        last_group = group.clone();
                        last_sig = sig;
                        let _ = app.emit(
                            "feishu-messages",
                            json!({ "group": group, "chat_name": name, "messages": msgs }),
                        );
                    }
                }
                Err(e) => {
                    if poll_snapshot(&app).0 != group {
                        continue;
                    }
                    if e != last_err {
                        last_err = e.clone();
                        let _ = app.emit("feishu-error", json!({ "group": group, "error": e }));
                    }
                }
            }
            // 补足节奏，避免 fetch 耗时叠加到间隔上
            let spent = started.elapsed().as_millis() as u64;
            if spent < interval {
                wait_tick(&app, interval - spent);
            }
        }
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
    let v = match run_lark(&["contact", "+get-user", "--user-id", &uid, "--json"]) {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };
    let av = &v["data"]["user"]["avatar"];
    for k in ["avatar_240", "avatar_72", "avatar_origin"] {
        if let Some(u) = av[k].as_str() {
            if !u.is_empty() {
                return Ok(Some(u.to_string()));
            }
        }
    }
    Ok(None)
}

#[tauri::command]
fn get_config() -> Config {
    load_config()
}

#[tauri::command]
fn set_send_enabled(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    let mut cfg = load_config();
    cfg.send_enabled = enabled;
    save_config(&cfg)?;
    *lock(&state.send_enabled) = enabled;
    Ok(())
}

fn send_as(cid: &str, text: &str, identity: &str) -> Result<(), String> {
    run_lark(&[
        "im",
        "+messages-send",
        "--chat-id",
        cid,
        "--text",
        text,
        "--as",
        identity,
        "--json",
    ])
    .map(|_| ())
}

#[tauri::command]
fn send_message(state: State<'_, AppState>, group: String, text: String) -> Result<String, String> {
    if !*lock(&state.send_enabled) {
        return Err("发送功能未启用（需在设置里开启，且企业已批准 im:message.send_as_user）".into());
    }
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("消息内容为空".into());
    }
    let (cid, _) = resolve(&group).ok_or_else(|| format!("未知分组：{group}"))?;
    if send_as(&cid, &text, "user").is_ok() {
        return Ok("user".into());
    }
    send_as(&cid, &text, "bot").map(|_| "bot".into())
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

fn main() {
    let cfg = load_config();
    let init_geom = cfg.window;
    tauri::Builder::default()
        .setup(move |app| {
            app.manage(AppState {
                send_enabled: Mutex::new(cfg.send_enabled),
                poll: Mutex::new(PollCfg {
                    group: String::new(),
                    interval_ms: 0,
                    dirty: false,
                }),
                pending_geom: Mutex::new(None),
            });

            // 恢复上次关闭时的窗口尺寸与位置，再显示，避免先大后小的跳变
            if let Some(w) = app.get_webview_window("main") {
                if let Some(g) = init_geom {
                    let _ = w.set_size(tauri::PhysicalSize::new(g.w.max(320), g.h.max(240)));
                    if geom_visible(app.handle(), g) {
                        let _ = w.set_position(tauri::PhysicalPosition::new(g.x, g.y));
                    }
                }
                let _ = w.show();
            }

            spawn_geom_saver(app.handle().clone());

            spawn_poller(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // 关闭时保存最终几何，避免节流跳过最后一次移动/缩放
            if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                if let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) {
                    let mut cfg = load_config();
                    cfg.window = Some(Geom { x: pos.x, y: pos.y, w: size.width, h: size.height });
                    let _ = save_config(&cfg);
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
            send_message,
            watch_group,
            open_link
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
