import datetime
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import urllib.request
import webbrowser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

PORT = 8766
DEFAULT_KEY = "g26"
# 发送开关：im:message.send_as_user 已于 2026-12-22 授权，本人身份可直接发送，默认开启
# 发送时优先本人身份（--as user），失败自动回退机器人身份（--as bot）
SEND_ENABLED = True

GROUPS = {
    "g26":   ("oc_073735923223647df707b77cac34f41d", "内部 GX Super 项目群"),
    "d760":  ("oc_cad1f2e5463deb5c22dc1bf01e9c3525", "D760 智能座舱（MT2715）"),
    "sq":    ("oc_367581b70d3a1ec9ca74bb48a98f82c1", "陕汽HD20内部讨论群"),
    "base":  ("oc_ee0e9f2a0fbdf51be328e0cf15bee4eb", "基础平台研发中心"),
    "detc":  ("oc_6a2d317740bdb0f3baea559e6bd274c8", "东风电子科技股份有限公司"),
    "znyk":  ("oc_87e948026f0ce917ac0ca4048f2b5540", "智能域控平台开发室"),
    "yjy":   ("oc_d8c1895de0e0286dd3fbd8173b4e0a59", "东风科技研究院(科技创新部)"),
}

LARK = shutil.which("lark-cli") or r"C:\Users\duanchao\.trae-cn\plugins\trae-remote-official\lark\1.0.10\bin\lark-cli.exe"

# Windows 下隐藏 lark-cli 的控制台窗口，避免每次刷新/切群弹出黑框
NO_WINDOW = 0x08000000 if sys.platform == "win32" else 0


def resolve(key):
    key = (key or DEFAULT_KEY).strip()
    if key in GROUPS:
        cid, name = GROUPS[key]
        return key, cid, name
    if key.startswith("oc_"):
        return key, key, f"会话 {key[-6:]}"
    return key, None, None


def fetch_messages(cid, limit=50):
    cmd = [
        LARK, "im", "+chat-messages-list",
        "--chat-id", cid,
        "--order", "desc",
        "--page-size", str(min(limit, 50)),
        "--no-reactions",
        "--as", "user",
        "--json",
    ]
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8",
                           timeout=60, creationflags=NO_WINDOW)
        out = (p.stdout or "").strip()
        if not out:
            out = (p.stderr or "").strip()
        obj = json.loads(out)
        if not obj.get("ok"):
            err = obj.get("error") or {}
            return None, err.get("message") or out[:300] or "lark-cli 调用失败"
        msgs = []
        for m in (obj.get("data", {}).get("messages") or []):
            if m.get("deleted"):
                continue
            msgs.append({
                "id": m.get("message_id"),
                "time": m.get("create_time"),
                "sender": (m.get("sender") or {}).get("name") or "",
                "uid": (m.get("sender") or {}).get("id") or "",
                "type": m.get("msg_type"),
                "content": (m.get("content") or "").replace("\r", ""),
                "link": m.get("message_app_link") or "",
            })
        return msgs, None
    except Exception as e:
        return None, f"{type(e).__name__}: {e}"


def _send_as(cid, text, identity):
    cmd = [
        LARK, "im", "+messages-send",
        "--chat-id", cid,
        "--text", text,
        "--as", identity,
        "--json",
    ]
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8",
                           timeout=60, creationflags=NO_WINDOW)
        out = (p.stdout or "").strip()
        if not out:
            out = (p.stderr or "").strip()
        obj = json.loads(out)
        if not obj.get("ok"):
            err = obj.get("error") or {}
            return False, err.get("message") or out[:300] or "发送失败"
        return True, None
    except Exception as e:
        return False, f"{type(e).__name__}: {e}"


def send_message(cid, text):
    ok, err = _send_as(cid, text, "user")
    if ok:
        return True, None, "user"
    user_err = err or ""
    ok2, err2 = _send_as(cid, text, "bot")
    if ok2:
        return True, None, "bot"
    return False, f"本人身份：{user_err}；机器人身份：{err2}", None


CACHE_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "cache")
os.makedirs(CACHE_DIR, exist_ok=True)
_dl_lock = threading.Lock()


def fetch_image(mid, key):
    safe = re.sub(r"[^A-Za-z0-9_.-]", "", f"{mid}_{key}")[:140]
    path = os.path.join(CACHE_DIR, safe + ".png")
    if os.path.exists(path) and os.path.getsize(path) > 0:
        return path, None
    with _dl_lock:
        if os.path.exists(path) and os.path.getsize(path) > 0:
            return path, None
        cmd = [
            LARK, "im", "+messages-resources-download",
            "--message-id", mid,
            "--file-key", key,
            "--type", "image",
            "--output", os.path.basename(path),
            "--as", "user",
            "--json",
        ]
        try:
            p = subprocess.run(cmd, cwd=CACHE_DIR, capture_output=True, text=True,
                               encoding="utf-8", timeout=90, creationflags=NO_WINDOW)
        except Exception as e:
            return None, f"{type(e).__name__}: {e}"
        if not (os.path.exists(path) and os.path.getsize(path) > 0):
            for f in os.listdir(CACHE_DIR):
                if f.startswith(safe + ".") and os.path.getsize(os.path.join(CACHE_DIR, f)) > 0:
                    path = os.path.join(CACHE_DIR, f)
                    break
        if os.path.exists(path) and os.path.getsize(path) > 0:
            return path, None
        out = (p.stdout or "").strip() or (p.stderr or "").strip()
        return None, out[:300] or "图片下载失败"


def image_content_type(data):
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        return "image/png"
    if data[:3] == b"\xff\xd8\xff":
        return "image/jpeg"
    if data[:4] == b"GIF8":
        return "image/gif"
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "image/webp"
    return "application/octet-stream"


AVA_CACHE = os.path.join(CACHE_DIR, "avatars.json")
_ava_lock = threading.Lock()


def _read_ava():
    try:
        with open(AVA_CACHE, encoding="utf-8") as f:
            return json.load(f)
    except Exception:
        return {}


def _write_ava(d):
    tmp = AVA_CACHE + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(d, f, ensure_ascii=False)
    os.replace(tmp, AVA_CACHE)


def fetch_avatar(uid):
    safe = re.sub(r"[^A-Za-z0-9_.-]", "", uid)
    path = os.path.join(CACHE_DIR, safe + ".png")
    if os.path.exists(path) and os.path.getsize(path) > 0:
        return path, None
    with _ava_lock:
        if os.path.exists(path) and os.path.getsize(path) > 0:
            return path, None
        cmd = [LARK, "contact", "+get-user", "--user-id", uid, "--json"]
        try:
            p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8",
                               timeout=60, creationflags=NO_WINDOW)
        except Exception as e:
            return None, f"{type(e).__name__}: {e}"
        out = (p.stdout or "").strip() or (p.stderr or "").strip()
        try:
            obj = json.loads(out)
        except Exception:
            return None, out[:200] or "头像获取失败"
        if not obj.get("ok"):
            return None, ((obj.get("error") or {}).get("message") or "")[:200]
        user = (obj.get("data") or {}).get("user") or {}
        av = user.get("avatar") or {}
        url = av.get("avatar_240") or av.get("avatar_72") or av.get("avatar_origin") or ""
        if not url:
            return None, "该用户无头像"
        cache = _read_ava()
        cache[uid] = url
        try:
            _write_ava(cache)
        except Exception:
            pass
        try:
            data = urllib.request.urlopen(url, timeout=15).read()
        except Exception as e:
            return None, f"{type(e).__name__}: {e}"
        with open(path, "wb") as f:
            f.write(data)
        return path, None


PAGE = """<!DOCTYPE html>
<html lang="zh-CN"><head><meta charset="utf-8">
<title>__NAME__</title>
<style>
 :root { color-scheme: dark; }
 body { margin:0; background:#11111B; color:#CDD6F4; __BODY_PAD__
        font-family:"Microsoft YaHei UI","Noto Sans SC",sans-serif; }
 header { position:sticky; top:0; display:flex; align-items:center; gap:10px;
          padding:12px 20px; background:#181825; border-bottom:1px solid #313244; z-index:9; }
 .info { min-width:0; }
 h1 { font-size:16px; margin:0 0 2px; font-weight:700; }
 .sub { color:#6C7086; font-size:12px; }
 #stats { color:#A6ADC8; font-size:12px; margin-top:2px; display:flex; flex-wrap:wrap;
          align-items:center; gap:4px 10px; }
 .stat { color:#6C7086; }
 .chip { color:#89B4FA; cursor:pointer; }
 .chip:hover { text-decoration:underline; }
 .actions { margin-left:auto; display:flex; align-items:center; gap:8px; }
 button { background:#313244; color:#CDD6F4; border:1px solid #45475A; border-radius:8px;
          padding:7px 12px; font-size:13px; cursor:pointer; white-space:nowrap; }
 button:hover:not(:disabled) { background:#45475A; }
 button:disabled { opacity:.4; cursor:default; }
 #btn { background:#89B4FA; color:#11111B; border:0; font-weight:700; padding:8px 16px; }
 select { background:#313244; color:#CDD6F4; border:1px solid #45475A; border-radius:8px;
          padding:7px 10px; font-size:13px; }
 main { padding:12px 20px 40px; }
 .msg { display:grid; grid-template-columns:104px 58px 26px 1fr; gap:10px; padding:9px 0;
        align-items:center;
        border-bottom:1px solid #1E1E2E; font-size:13px; line-height:1.5; }
 .t { color:#6C7086; font-size:12px; white-space:nowrap; }
 .s { color:#A6E3A1; font-weight:600; overflow:hidden; text-overflow:ellipsis;
      white-space:nowrap; max-width:58px; text-align:right; }
 .c { align-self:start; }
 .c { white-space:pre-wrap; word-break:break-word; }
 .sys .c { color:#6C7086; font-style:italic; }
 .me .c { color:#F9E2AF; }
 .at { color:#89B4FA; font-weight:700; }
 .at-me { color:#DC143C; font-weight:700; }
 .msg.has-img { grid-template-columns:104px 58px 26px 1fr 86px; }
 .ava { position:relative; width:26px; height:26px; border-radius:9px; overflow:hidden;
   background:#313244 no-repeat center/26px 26px; cursor:default; user-select:none; }
 .ava img { position:absolute; inset:0; width:100%; height:100%; object-fit:cover;
   cursor:default; }
 .stack { position:relative; width:78px; height:54px; cursor:zoom-in; }
 .stack img.thumb { position:absolute; top:0; width:50px; height:50px; object-fit:cover;
   border-radius:6px; border:1px solid #45475A; background:#1E1E2E;
   box-shadow:0 2px 8px #0009; }
 .stack img.thumb:nth-child(1){ left:0; z-index:3; }
 .stack img.thumb:nth-child(2){ left:12px; top:3px; z-index:2; }
 .stack img.thumb:nth-child(3){ left:24px; top:6px; z-index:1; }
 .stack:hover img.thumb { border-color:#89B4FA; }
 .stack .cnt { position:absolute; right:0; bottom:-2px; background:#89B4FA; color:#11111B;
   font-size:10px; font-weight:700; border-radius:8px; padding:0 5px; z-index:4; }
 #viewer { position:fixed; inset:0; background:#000000E8; display:none; z-index:99;
   align-items:center; justify-content:center; }
 #viewer.open { display:flex; }
 #viewer img#vimg { max-width:88vw; max-height:82vh; border-radius:8px;
   box-shadow:0 10px 50px #000; }
 #viewer .vbtn { position:absolute; top:50%; transform:translateY(-50%); width:48px; height:48px;
   background:#313244CC; color:#CDD6F4; border:1px solid #45475A; border-radius:50%;
   font-size:24px; cursor:pointer; }
 #viewer .vbtn:hover { background:#45475A; }
 #vprev { left:26px; }
 #vnext { right:26px; }
 #vclose { position:absolute; top:18px; right:26px; background:#313244CC; color:#CDD6F4;
   border:1px solid #45475A; border-radius:8px; padding:8px 14px; font-size:13px; cursor:pointer; }
 #vinfo { position:absolute; bottom:20px; left:50%; transform:translateX(-50%);
   background:#181825CC; color:#A6ADC8; font-size:13px; padding:6px 14px; border-radius:8px;
   white-space:nowrap; }
 .flash { animation:flash 1.2s ease-out; }
 @keyframes flash { from { background:#DC143C33; } to { background:transparent; } }
 #err { color:#F38BA8; padding:12px 0; }
 footer#composer { position:fixed; left:0; right:0; bottom:0; display:flex; gap:10px;
                   padding:10px 20px; background:#181825; border-top:1px solid #313244; }
 #input { flex:1; resize:none; height:44px; background:#11111B; color:#CDD6F4;
          border:1px solid #45475A; border-radius:8px; padding:10px 12px; font-size:13px;
          font-family:inherit; outline:none; }
 #input:focus { border-color:#89B4FA; }
 #send { background:#A6E3A1; color:#11111B; border:0; font-weight:700; padding:0 18px;
         border-radius:8px; cursor:pointer; }
 #send:disabled { opacity:.5; cursor:default; }
 #toast { position:fixed; right:20px; bottom:76px; background:#313244; color:#A6E3A1;
          padding:8px 14px; border-radius:8px; font-size:12px; opacity:0;
          transition:opacity .2s; pointer-events:none; }
 #toast.show { opacity:1; }
 #toast.bad { color:#F38BA8; }
</style></head>
<body>
<header>
  <div class="info">
    <h1 id="title">__NAME__</h1>
    <div class="sub" id="meta">加载中…</div>
    <div id="stats"></div>
  </div>
  <div class="actions">
    <select id="sel" onchange="switchGroup(this.value)">
__OPTIONS__
    </select>
    <button id="btn" onclick="load()">刷新</button>
  </div>
</header>
<main id="list"></main>
<script>
const ME = "段超";
const AUTO_MS = 60000;
let current = new URLSearchParams(location.search).get('g') || '__DEFAULT__';
let MENTION_POS = {}, MENTION_IDX = {};

function esc(s){return (s||"").replace(/[&<>]/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;'}[c]));}
function fmtAt(text){
  return text.replace(/@([\\u4e00-\\u9fa5A-Za-z0-9_.\\-]+)/g, (all, name) =>
    '<span class="' + (name === ME ? 'at-me' : 'at') + '">@' + name + '</span>');
}
function switchGroup(g){
  current = g;
  history.replaceState(null,'', '?g='+encodeURIComponent(g));
  load();
}
function jumpMention(el){
  const name = el.dataset.name;
  const arr = MENTION_POS[name] || [];
  if(!arr.length) return;
  const k = MENTION_IDX[name] || 0;
  const row = document.querySelectorAll('#list .msg')[arr[k]];
  if(!row) return;
  row.scrollIntoView({behavior:'smooth', block:'center'});
  row.classList.remove('flash');
  void row.offsetWidth;
  row.classList.add('flash');
  document.getElementById('meta').textContent =
    (document.getElementById('meta').dataset.base || '') +
    ' · 定位 @' + name + ' ' + (k+1) + '/' + arr.length;
  MENTION_IDX[name] = (k + 1) % arr.length;
}
async function load(){
  const btn=document.getElementById('btn'); btn.disabled=true; btn.textContent='刷新中…';
  try{
    const r=await fetch('/api/messages?g='+encodeURIComponent(current)+'&ts='+Date.now());
    const j=await r.json();
    const list=document.getElementById('list');
    if(!j.ok){ list.innerHTML='<div id="err">'+esc(j.error)+'</div>'; return; }
    document.getElementById('title').textContent=j.chat_name;
    document.title=j.chat_name;

    const mentionPos = {};
    ALL_IMGS.length = 0;
    const rows = j.messages.map((m,i)=>{
      let text = esc(m.content.replace(/!\\[[^\\]]*\\]\\(img_[^)]+\\)/g, '').trim());
      if(m.type === 'image') text = '<span class="sub">[图片]</span>';
      const names = [...m.content.matchAll(/@([\\u4e00-\\u9fa5A-Za-z0-9_.\\-]+)/g)].map(x=>x[1]);
      names.forEach(n=>{
        if(!mentionPos[n]) mentionPos[n] = [];
        if(mentionPos[n][mentionPos[n].length-1] !== i) mentionPos[n].push(i);
      });
      const isMe = m.content.includes('@'+ME);

      const keys = [...m.content.matchAll(/!\\[[^\\]]*\\]\\((img_[A-Za-z0-9_\\-]+)\\)/g)].map(x=>x[1]);
      if(m.type==='image'){
        const km = m.content.match(/"image_key"\\s*:\\s*"([^"]+)"/);
        if(km) keys.push(km[1]);
      }
      const start = ALL_IMGS.length;
      keys.forEach(k => ALL_IMGS.push({
        mid: m.id,
        src: '/api/image?mid=' + encodeURIComponent(m.id) + '&key=' + encodeURIComponent(k),
        sender: m.sender || '系统', time: m.time
      }));
      let stack = '';
      if(keys.length){
        const thumbs = keys.slice(0,3).map((k,j) =>
          '<img class="thumb" loading="lazy" src="/api/image?mid=' +
          encodeURIComponent(m.id) + '&key=' + encodeURIComponent(k) + '" alt="">').join('');
        stack = '<div class="stack" onclick="openViewer(' + start + ')" title="点击查看大图">' +
                thumbs + (keys.length>1 ? '<span class="cnt">'+keys.length+'</span>' : '') +
                '</div>';
      }

      const nm = m.sender || '系统';
      const initial = nm.slice(0, 1);
      const hue = [...nm].reduce((a,c) => a + c.charCodeAt(0), 0) % 360;
      const avaBg = 'hsl('+hue+',35%,32%)';
      const nameStyle = ' style="color:hsl('+hue+',65%,72%)"';
      const xesc = s => (s||'').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&apos;'}[c]));
      const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="26" height="26">'+
                  '<rect width="26" height="26" rx="9" ry="9" fill="'+avaBg+'"/>'+
                  '<text x="13" y="13" text-anchor="middle" dominant-baseline="central" '+
                  'font-size="11" font-weight="700" '+
                  'fill="#CDD6F4" font-family="Microsoft YaHei UI,sans-serif">'+xesc(initial)+'</text></svg>';
      const avaUri = encodeURIComponent(svg);
      const ava = '<div class="ava" style="background-image:url(&quot;data:image/svg+xml;charset=utf-8,'+avaUri+'&quot;)">'+
                  (m.uid ? '<img loading="lazy" src="/api/avatar?uid='+encodeURIComponent(m.uid)+
                           '" onerror="this.remove()" alt="">' : '')+
                  '</div>';

      const cls=(m.type==='system'?'sys ':'')+(m.sender===ME?'me ':'')+(isMe?'has-me':'')+(keys.length?' has-img':'');
      return '<div class="msg '+cls+'" data-me="'+(isMe?1:0)+'">'+
             '<div class="t">'+esc(m.time)+'</div>'+
             '<div class="s"'+nameStyle+'>'+esc(nm)+'</div>'+
             ava+
             '<div class="c">'+fmtAt(text)+'</div>'+stack+'</div>';
    }).join('');
    list.innerHTML = rows;

    MENTION_POS = mentionPos;
    MENTION_IDX = {};
    const chips = Object.entries(mentionPos)
      .sort((a,b) => b[1].length - a[1].length)
      .map(([n,arr]) =>
        '<span class="chip" data-name="'+n+'" onclick="jumpMention(this)">@'+esc(n)+
        '（'+arr.length+' 条）</span>').join('');
    document.getElementById('stats').innerHTML =
      '<span class="stat">消息（' + j.messages.length + ' 条）</span>' + chips;

    const base = j.messages.length + ' 条 · 更新于 ' + j.updated + ' · 每 60 秒自动刷新';
    const meta = document.getElementById('meta');
    meta.dataset.base = base;
    meta.textContent = base;
  }catch(e){ document.getElementById('list').innerHTML='<div id="err">'+esc(String(e))+'</div>'; }
  finally{ btn.disabled=false; btn.textContent='刷新'; }
}
document.getElementById('sel').value = current;
load();
setInterval(load, AUTO_MS);

const ALL_IMGS = window.ALL_IMGS = [];
let vList = [];
let vIdx = -1;
function openViewer(i){
  if(!ALL_IMGS.length) return;
  const mid = ALL_IMGS[i].mid;
  vList = ALL_IMGS.filter(x => x.mid === mid);
  vIdx = vList.indexOf(ALL_IMGS[i]);
  if(vIdx < 0) vIdx = 0;
  renderViewer();
  document.getElementById('viewer').classList.add('open');
}
function closeViewer(){
  document.getElementById('viewer').classList.remove('open');
  vList = [];
  vIdx = -1;
}
function stepViewer(d){
  if(!vList.length) return;
  vIdx = (vIdx + d + vList.length) % vList.length;
  renderViewer();
}
function renderViewer(){
  const it = vList[vIdx];
  if(!it) return;
  document.getElementById('vimg').src = it.src;
  document.getElementById('vinfo').textContent =
    (vIdx+1) + ' / ' + vList.length + ' · ' + it.sender + ' · ' + it.time;
}
document.addEventListener('keydown', e => {
  if(!document.getElementById('viewer').classList.contains('open')) return;
  if(e.key === 'Escape') closeViewer();
  if(e.key === 'ArrowLeft') stepViewer(-1);
  if(e.key === 'ArrowRight') stepViewer(1);
});
document.getElementById('viewer').addEventListener('click', e => {
  if(e.target.id === 'viewer') closeViewer();
});
__SEND_JS__
</script>
<div id="viewer">
  <img id="vimg" alt="">
  <button class="vbtn" id="vprev" onclick="stepViewer(-1)" title="上一张">‹</button>
  <button class="vbtn" id="vnext" onclick="stepViewer(1)" title="下一张">›</button>
  <button id="vclose" onclick="closeViewer()">✕ 关闭</button>
  <div id="vinfo"></div>
</div>
__SEND_FOOTER__
</body></html>
"""


SEND_FOOTER = """<footer id="composer">
  <textarea id="input" placeholder="输入消息，Enter 发送，Shift+Enter 换行"></textarea>
  <button id="send" onclick="send()">发送</button>
</footer>
<div id="toast"></div>"""

SEND_JS = """const input = document.getElementById('input');
input.addEventListener('keydown', e => {
  if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); }
});
function toast(msg, ok=true){
  const t = document.getElementById('toast');
  t.textContent = msg;
  t.className = 'show' + (ok ? '' : ' bad');
  clearTimeout(t._timer);
  t._timer = setTimeout(() => { t.className = ''; }, 2500);
}
async function send(){
  const text = input.value.trim();
  if(!text) return;
  const b = document.getElementById('send');
  b.disabled = true; b.textContent = '发送中…';
  try{
    const r = await fetch('/api/send', {
      method:'POST', headers:{'Content-Type':'application/json'},
      body: JSON.stringify({g: current, text})
    });
    const j = await r.json();
    if(!j.ok){ toast(j.error || '发送失败', false); return; }
    input.value = '';
    toast(j.identity === 'bot' ? '已发送（机器人身份）' : '已发送（本人身份）');
    setTimeout(load, 800);
  }catch(e){ toast(String(e), false); }
  finally{ b.disabled = false; b.textContent = '发送'; }
}"""


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def _send(self, code, body, ctype="application/json; charset=utf-8"):
        data = body.encode("utf-8") if isinstance(body, str) else body
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        u = urlparse(self.path)
        if u.path != "/api/send":
            self._send(404, json.dumps({"ok": False, "error": "not found"}, ensure_ascii=False))
            return
        try:
            length = int(self.headers.get("Content-Length") or 0)
            body = self.rfile.read(length).decode("utf-8") if length else "{}"
            data = json.loads(body)
        except Exception as e:
            self._send(200, json.dumps({"ok": False, "error": f"请求解析失败: {e}"}, ensure_ascii=False))
            return
        if not SEND_ENABLED:
            self._send(200, json.dumps(
                {"ok": False, "error": "发送功能已被服务端关闭（SEND_ENABLED=False）"},
                ensure_ascii=False))
            return
        key, cid, cname = resolve(data.get("g"))
        text = (data.get("text") or "").strip()
        if not cid:
            self._send(200, json.dumps({"ok": False, "error": f"未知分组参数：{key}"}, ensure_ascii=False))
            return
        if not text:
            self._send(200, json.dumps({"ok": False, "error": "消息内容为空"}, ensure_ascii=False))
            return
        ok, err, identity = send_message(cid, text)
        self._send(200, json.dumps({"ok": ok, "error": err, "identity": identity},
                                   ensure_ascii=False))

    def do_GET(self):
        u = urlparse(self.path)
        qs = parse_qs(u.query)
        if u.path.startswith("/api/avatar"):
            uid = (qs.get("uid") or [""])[0]
            if not uid.startswith("ou_"):
                self._send(400, json.dumps({"ok": False, "error": "参数不合法"}, ensure_ascii=False))
                return
            path, err = fetch_avatar(uid)
            if not path:
                self._send(404, json.dumps({"ok": False, "error": err}, ensure_ascii=False))
                return
            with open(path, "rb") as f:
                data = f.read()
            self.send_response(200)
            self.send_header("Content-Type", image_content_type(data))
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "public, max-age=86400")
            self.end_headers()
            self.wfile.write(data)
            return
        if u.path.startswith("/api/image"):
            mid = (qs.get("mid") or [""])[0]
            key = (qs.get("key") or [""])[0]
            if not (mid.startswith("om_") and key.startswith("img_")):
                self._send(400, json.dumps({"ok": False, "error": "参数不合法"}, ensure_ascii=False))
                return
            path, err = fetch_image(mid, key)
            if not path:
                self._send(404, json.dumps({"ok": False, "error": err}, ensure_ascii=False))
                return
            with open(path, "rb") as f:
                data = f.read()
            self.send_response(200)
            self.send_header("Content-Type", image_content_type(data))
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "public, max-age=86400")
            self.end_headers()
            self.wfile.write(data)
            return
        if u.path.startswith("/api/messages"):
            key, cid, cname = resolve((qs.get("g") or [DEFAULT_KEY])[0])
            if not cid:
                self._send(200, json.dumps({"ok": False, "error": f"未知分组参数：{key}"}, ensure_ascii=False))
                return
            msgs, err = fetch_messages(cid)
            if err:
                self._send(200, json.dumps({"ok": False, "error": err}, ensure_ascii=False))
                return
            now = datetime.datetime.now().strftime("%H:%M:%S")
            self._send(200, json.dumps({"ok": True, "chat_name": cname, "updated": now,
                                        "messages": msgs}, ensure_ascii=False))
            return
        key, cid, cname = resolve((qs.get("g") or [DEFAULT_KEY])[0])
        opts = "\n".join(
            f'<option value="{k}">{v[1]}</option>' for k, v in GROUPS.items())
        html = PAGE.replace("__NAME__", cname or "飞书群").replace("__OPTIONS__", opts) \
                   .replace("__DEFAULT__", DEFAULT_KEY)
        if SEND_ENABLED:
            html = html.replace("__SEND_JS__", SEND_JS).replace("__SEND_FOOTER__", SEND_FOOTER) \
                       .replace("__BODY_PAD__", "padding-bottom:78px;")
        else:
            html = html.replace("__SEND_JS__", "").replace("__SEND_FOOTER__", "") \
                       .replace("__BODY_PAD__", "")
        self._send(200, html, "text/html; charset=utf-8")


if __name__ == "__main__":
    server = ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    if "--no-open" not in sys.argv:
        threading.Timer(1.0, lambda: webbrowser.open(f"http://127.0.0.1:{PORT}/?g={DEFAULT_KEY}")).start()
    print(f"serving http://127.0.0.1:{PORT}/")
    server.serve_forever()
