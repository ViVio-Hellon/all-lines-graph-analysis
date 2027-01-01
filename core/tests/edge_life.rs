//! 本物の Edge で「裏に回して休ませる・閉じる・読み直す・戻る」と、窓の版の「起動直後・最小化から戻した直後の停止」を確かめる
//! (連携契約 v1 §6・§10)。GitHub Actions の Windows で動かす。Linux の開発機では Chromium でも動く。
//!
//! ```text
//! ALG_EDGE_LIFE=1 ALG_SMOKE_EXE=…/AllLinesGraph.exe cargo test --test edge_life -- --nocapture
//!   ALG_EDGE          ブラウザの exe(省けば Edge を探す)
//!   ALG_LIFE_MINUTES  裏で休ませる分(既定 5)
//! ```
//!
//! ALG_EDGE_LIFE が無いときは何もしない(ふだんの `cargo test` ではブラウザを起こさない)。
//! 止めるのは、この試験が起こしたプロセスだけ。設定・ログは一時フォルダ。
mod common;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use serde_json::{json, Value};

/// 画面が無くなってから終わるまでの決めた秒(control.rs の EMPTY_GRACE)
const CLOSE_EXIT: f64 = 15.0;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

// ---------------------------------------------------------------- 窓(Windows)
#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    type Hwnd = *mut c_void;
    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(f: extern "system" fn(Hwnd, isize) -> i32, p: isize) -> i32;
        fn GetWindowThreadProcessId(h: Hwnd, pid: *mut u32) -> u32;
        fn IsWindowVisible(h: Hwnd) -> i32;
        fn GetWindow(h: Hwnd, cmd: u32) -> Hwnd;
        fn GetWindowTextLengthW(h: Hwnd) -> i32;
        fn PostMessageW(h: Hwnd, msg: u32, w: usize, l: isize) -> i32;
        fn ShowWindow(h: Hwnd, cmd: i32) -> i32;
        fn IsIconic(h: Hwnd) -> i32;
    }
    extern "system" fn each(h: Hwnd, p: isize) -> i32 {
        let found = unsafe { &mut *(p as *mut (u32, Vec<isize>)) };
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(h, &mut pid);
            if pid == found.0 && IsWindowVisible(h) != 0 && GetWindow(h, 4).is_null() && GetWindowTextLengthW(h) > 0 {
                found.1.push(h as isize);
            }
        }
        1
    }
    #[link(name = "user32")]
    extern "system" { fn GetWindowTextW(h: Hwnd, b: *mut u16, n: i32) -> i32; fn GetClassNameW(h: Hwnd, b: *mut u16, n: i32) -> i32; }
    pub fn titles(pid: u32) -> Vec<(String, String)> {
        windows(pid).into_iter().map(|h| unsafe { let (mut a, mut c) = ([0u16; 200], [0u16; 200]);
            let n = GetWindowTextW(h as Hwnd, a.as_mut_ptr(), 200); let m = GetClassNameW(h as Hwnd, c.as_mut_ptr(), 200);
            (String::from_utf16_lossy(&a[..n as usize]), String::from_utf16_lossy(&c[..m as usize])) }).collect()
    }
    fn windows(pid: u32) -> Vec<isize> {
        let mut found = (pid, Vec::new());
        unsafe { EnumWindows(each, &mut found as *mut _ as isize) };
        found.1
    }
    /// 窓の × と同じ(WM_CLOSE)
    pub fn close(pid: u32) -> usize {
        let w = windows(pid);
        for h in &w {
            unsafe { PostMessageW(*h as Hwnd, 0x0010, 0, 0) };
        }
        w.len()
    }
    pub fn minimize(pid: u32) -> bool {
        let w = windows(pid);
        for h in &w {
            unsafe { ShowWindow(*h as Hwnd, 6) };
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
        !w.is_empty() && w.iter().all(|h| unsafe { IsIconic(*h as Hwnd) } != 0)
    }
    pub fn restore(pid: u32) {
        for h in windows(pid) {
            unsafe { ShowWindow(h as Hwnd, 9) };
        }
    }
}

// ---------------------------------------------------------------- DevTools の口
struct Browser {
    child: Child,
    port: u16,
    _dir: tempfile::TempDir,
}

impl Drop for Browser {
    fn drop(&mut self) {
        if cfg!(windows) {
            let _ = Command::new("taskkill").args(["/pid", &self.child.id().to_string(), "/t", "/f"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn browser_exe() -> PathBuf {
    if let Ok(p) = std::env::var("ALG_EDGE") {
        return p.into();
    }
    for base in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(b) = std::env::var(base) {
            let p = Path::new(&b).join("Microsoft/Edge/Application/msedge.exe");
            if p.is_file() {
                return p;
            }
        }
    }
    panic!("Edge がありません(ALG_EDGE で指定できます)");
}

impl Browser {
    /// app = true はランチャーが開くのと同じ窓。false はふつうの Edge(タブを休ませる動きを止めない)
    fn open(url: &str, app: bool) -> Browser {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let dir = tempfile::tempdir().unwrap();
        let mut c = Command::new(browser_exe());
        c.arg(format!("--remote-debugging-port={port}")).arg(format!("--user-data-dir={}", dir.path().display()))
            .args(["--remote-allow-origins=*", "--no-first-run", "--no-default-browser-check"]);
        if !cfg!(windows) {
            c.arg("--no-sandbox");
        }
        c.arg(if app { format!("--app={url}") } else { url.to_string() });
        let child = c.stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("ブラウザを起こせません");
        let b = Browser { child, port, _dir: dir };
        assert!(wait_until(60, || b.pages().iter().any(|p| p["url"].as_str().unwrap_or("").starts_with(url))), "画面が開きません");
        b
    }
    fn http(&self, method: &str, path: &str) -> Option<String> {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", self.port)).ok()?;
        s.set_read_timeout(Some(secs(10))).ok()?;
        s.write_all(format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", self.port).as_bytes()).ok()?;
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut byte).ok()?;
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head).to_lowercase();
        let n: usize = head.lines().find_map(|l| l.strip_prefix("content-length:"))?.trim().parse().ok()?;
        let mut body = vec![0u8; n];
        s.read_exact(&mut body).ok()?;
        String::from_utf8(body).ok()
    }
    fn pages(&self) -> Vec<Value> {
        let all: Vec<Value> = self.http("GET", "/json/list").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        all.into_iter().filter(|p| p["type"] == "page").collect()
    }
    fn page(&self, url: &str) -> Value {
        let mut got = None;
        wait_until(20, || { got = self.pages().into_iter().find(|p| p["url"].as_str().unwrap_or("").starts_with(url)); got.is_some() });
        got.unwrap_or_else(|| panic!("画面が見つかりません: {url}"))
    }
    fn new_tab(&self, url: &str) -> Value {
        serde_json::from_str(&self.http("PUT", &format!("/json/new?{url}")).unwrap()).unwrap()
    }
    fn activate(&self, page: &Value) {
        let _ = self.http("GET", &format!("/json/activate/{}", page["id"].as_str().unwrap()));
    }
    fn close_tab(&self, page: &Value) {
        let _ = self.http("GET", &format!("/json/close/{}", page["id"].as_str().unwrap()));
    }
    /// 窓の × で閉じる(Windows)。ほかの OS ではタブを閉じる
    fn close_window(&self) {
        #[cfg(windows)]
        {
            assert!(win::close(self.child.id()) > 0, "閉じる窓がありません");
        }
        #[cfg(not(windows))]
        for p in self.pages() {
            self.close_tab(&p);
        }
    }
}

struct Session(tungstenite::WebSocket<std::net::TcpStream>, i64);
impl Session {
    fn on(page: &Value) -> Session {
        let url = page["webSocketDebuggerUrl"].as_str().unwrap();
        let host = url.trim_start_matches("ws://").split('/').next().unwrap();
        let s = std::net::TcpStream::connect(host).unwrap();
        s.set_read_timeout(Some(secs(30))).unwrap();
        Session(tungstenite::client(url, s).unwrap().0, 0)
    }
    fn call(&mut self, method: &str, params: Value) -> Value {
        self.1 += 1;
        self.0.send(tungstenite::Message::Text(json!({"id": self.1, "method": method, "params": params}).to_string())).unwrap();
        loop {
            let m = self.0.read().unwrap();
            let Ok(t) = m.to_text() else { continue };
            let v: Value = serde_json::from_str(t).unwrap_or(Value::Null);
            if v["id"] == self.1 {
                assert!(v["error"].is_null(), "{method}: {}", v["error"]);
                return v["result"].clone();
            }
        }
    }
    fn js(&mut self, code: &str) -> Value {
        self.call("Runtime.evaluate", json!({"expression": code, "awaitPromise": true, "returnByValue": true}))["result"]["value"].clone()
    }
}

// ---------------------------------------------------------------- ツール
struct Tool {
    child: Child,
    exe: PathBuf,
    env: Vec<(String, String)>,
}

impl Drop for Tool {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Tool {
    fn start(exe: &Path, e: &Env, browser: bool) -> Tool {
        let p = |n: &str| e.path().join(n).display().to_string();
        let env: Vec<(String, String)> = [("ALG_LOCAL_DIR", p("local")), ("ALG_DIST_DIR", p("配布設定")), ("ALG_LOCK_DIR", p("lock")),
            ("ALG_ROOT", Path::new(env!("CARGO_MANIFEST_DIR")).join("..").display().to_string()), ("LOCALAPPDATA", p("appdata")), ("ALG_QUIET", "1".into())]
            .into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let mut c = Command::new(exe);
        if browser {
            c.arg("--browser");
        }
        let child = c.args(["--launcher-protocol", "1"]).envs(env.clone()).env("ALG_SIGNAL_TRACE", "1").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().expect("exe を起こせません");
        Tool { child, exe: exe.into(), env }
    }
    fn once(&self, args: &[&str]) -> (i32, String) {
        let o = Command::new(&self.exe).args(args).envs(self.env.clone()).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).trim().to_string())
    }
    fn status(&self) -> Value {
        serde_json::from_str(&self.once(&["--status"]).1).unwrap_or(Value::Null)
    }
    fn url(&self) -> String {
        let mut url = String::new();
        assert!(wait_until(60, || { url = self.status()["url"].as_str().unwrap_or("").to_string(); !url.is_empty() }), "ブラウザ版の準備ができません");
        url
    }
    fn alive(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }
    /// 終わるまでの秒
    fn gone(&mut self, limit: u64) -> Option<f64> {
        let t = Instant::now();
        while t.elapsed() < secs(limit) {
            if !self.alive() {
                return Some(t.elapsed().as_secs_f64());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        None
    }
}

fn wait_until(seconds: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + secs(seconds);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}

struct Report(Vec<String>);
impl Report {
    fn ok(&mut self, name: &str, ok: bool, detail: String) {
        println!("{} {name} — {detail}", if ok { "OK" } else { "NG" });
        if !ok {
            self.0.push(format!("{name}: {detail}"));
        }
    }
    fn ends_on_time(&mut self, name: &str, t: &mut Tool) {
        let sec = t.gone(CLOSE_EXIT as u64 + 15);
        self.ok(name, sec.map(|s| s > CLOSE_EXIT * 0.5).unwrap_or(false), format!("閉じてから {sec:?} 秒(決めた値 {CLOSE_EXIT})"));
    }
}

const LOOK: &str = "(async () => { const t = performance.now(); await new Promise(r => setTimeout(r, 300)); \
    const http = (await fetch('/api/dash/meta', {cache: 'no-store'})).status; \
    return {visible: document.visibilityState, http, timer: performance.now() - t, title: document.title, add: document.body.innerText.includes('グラフ追加')}; })()";

fn usable(v: &Value) -> bool {
    v["visible"] == "visible" && v["http"] == 200 && v["timer"].as_f64().unwrap_or(1e9) < 3000.0 && v["add"] == true
}

#[test]
fn edge_life() {
    if std::env::var("ALG_EDGE_LIFE").is_err() {
        eprintln!("ALG_EDGE_LIFE が無いので、本物の Edge の確かめは飛ばします");
        return;
    }
    let exe = PathBuf::from(std::env::var("ALG_SMOKE_EXE").expect("ALG_SMOKE_EXE"));
    let exe = if exe.is_absolute() { exe } else { Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(exe) };
    let minutes: f64 = std::env::var("ALG_LIFE_MINUTES").ok().and_then(|v| v.parse().ok()).unwrap_or(5.0);
    let e = env();
    let mut r = Report(Vec::new());

    for n in 0..8 {
        let mut t = Tool::start(&exe, &e, true);
        let b = Browser::open(&t.url(), true);
        std::thread::sleep(secs(8));
        println!("TRACE round {n} pages before {:?}", b.pages().iter().map(|p| (p["url"].to_string(), p["title"].to_string())).collect::<Vec<_>>());
        #[cfg(windows)]
        println!("TRACE windows {:?}", win::titles(b.child.id()));
        println!("TRACE close at {:?}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
        b.close_window();
        std::thread::sleep(secs(3));
        println!("TRACE pages after {:?}", b.pages().iter().map(|p| (p["url"].to_string(), p["title"].to_string())).collect::<Vec<_>>());
        #[cfg(windows)]
        println!("TRACE windows {:?}", win::titles(b.child.id()));
        r.ends_on_time("1) 窓を × で閉じたら、決めた秒で終わる", &mut t);
        println!("TRACE status {} alive {}", t.status(), t.alive());
        if t.alive() { println!("TRACE browser exit {:?} windows/pages {:?}; later gone {:?}", b.http("GET", "/json/version").is_some(), b.pages(), t.gone(200)); }
    }
    if std::env::var("ALG_LIFE_ONLY").is_ok() { assert!(r.0.is_empty(), "{:#?}", r.0); return; }
    assert!(r.0.is_empty(), "{:#?}", r.0);

    // 2) 同じ画面を2つ・読み直し・戻る → 続く。3) 裏で休ませる → 続き、戻したら使える。閉じる → 終わる
    {
        let mut t = Tool::start(&exe, &e, true);
        let url = t.url();
        let b = Browser::open(&url, false);
        let first = b.page(&url);
        let second = b.new_tab(&url);
        std::thread::sleep(secs(8));
        b.close_tab(&second);
        let sec = t.gone(40);
        r.ok("2) 同じ画面を2つ開いて1つだけ閉じても終わらない", sec.is_none(), format!("40秒待つ: {sec:?}"));
        b.activate(&first);
        Session::on(&first).call("Page.reload", json!({}));
        let sec = t.gone(40);
        r.ok("2) 読み直しても終わらない", sec.is_none(), format!("40秒待つ: {sec:?}"));
        Session::on(&first).js("window.__life = 1");
        let settings = format!("{url}settings");
        Session::on(&first).call("Page.navigate", json!({"url": settings}));
        std::thread::sleep(secs(3));
        Session::on(&first).js("history.back()");
        std::thread::sleep(secs(2));
        let kept = Session::on(&first).js("window.__life || 0");
        let sec = t.gone(40);
        r.ok("2) 「戻る」で戻った画面は開いていると数える", sec.is_none(), format!("40秒待つ: {sec:?} / 元の画面のまま戻った: {}", kept == 1));

        // 画面が残ったまま戻る形(ブラウザの bfcache)は試験の間は起きないことがあるので、同じ出来事を起こして確かめる
        Session::on(&first).js("dispatchEvent(new PageTransitionEvent('pagehide', {persisted: true})); setTimeout(() => dispatchEvent(new PageTransitionEvent('pageshow', {persisted: true})), 2000); 1");
        let sec = t.gone(40);
        r.ok("2) 残っていた画面に戻ったときも、開いていると数える", sec.is_none(), format!("40秒待つ: {sec:?}"));

        let other = b.new_tab("about:blank");
        b.activate(&other);
        std::thread::sleep(secs(3));
        let hidden = Session::on(&first).js("document.visibilityState");
        r.ok("3) 裏のタブになっている(前提)", hidden == "hidden", hidden.to_string());
        let sec = {
            let mut s = Session::on(&first);
            s.call("Page.setWebLifecycleState", json!({"state": "frozen"})); // 休ませる: 合図がまったく来ない
            let sec = t.gone((minutes * 60.0) as u64 + 10);
            s.call("Page.setWebLifecycleState", json!({"state": "active"}));
            sec
        };
        r.ok(&format!("3) 裏のタブを休ませて {minutes} 分たっても終わらない"), sec.is_none(), format!("{sec:?}"));
        if sec.is_none() {
            b.activate(&first);
            std::thread::sleep(secs(3));
            let v = Session::on(&first).js(LOOK);
            r.ok("3) 戻したら、そのまま使える", usable(&v), v.to_string());
            b.close_tab(&other);
            std::thread::sleep(secs(2));
            b.close_window();
            r.ends_on_time("3) そのあと × で閉じたら、決めた秒で終わる", &mut t);
        }
    }

    // 4) 窓の版: 起動した直後に止める
    {
        let mut t = Tool::start(&exe, &e, false);
        assert!(wait_until(60, || !t.status()["pid"].is_null()), "窓の版が起動しません");
        let began = Instant::now();
        let (code, why) = t.once(&["--stop"]);
        let took = began.elapsed().as_secs_f64();
        let gone = t.gone(10).is_some();
        r.ok("4) 窓の版を起動した直後に止められる", code == 0 && gone, format!("{code} {why}({took:.1} 秒)"));
        if !gone {
            t.once(&["--stop", "--force"]);
        }
    }
    // 5) 窓の版: 最小化して(合図の見切りの3分より長く)置き、戻した直後に止める
    #[cfg(windows)]
    {
        let mut t = Tool::start(&exe, &e, false);
        assert!(wait_until(60, || t.status()["state"] == "ready"), "窓の版の準備ができません");
        std::thread::sleep(secs(5));
        let pid = t.child.id();
        r.ok("5) 最小化した(前提)", win::minimize(pid), String::new());
        let sec = t.gone((minutes.min(3.5) * 60.0) as u64);
        r.ok("5) 最小化したままでも終わらない", sec.is_none(), format!("{sec:?}"));
        win::restore(pid);
        let (code, why) = t.once(&["--stop"]);
        r.ok("5) 最小化から戻した直後に止められる", code == 0 && t.gone(10).is_some(), format!("{code} {why}"));
    }
    assert!(r.0.is_empty(), "{:#?}", r.0);
}
