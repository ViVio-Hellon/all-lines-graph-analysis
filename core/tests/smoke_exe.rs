//! 作った exe を本当に起動して確かめる(GitHub Actions の Windows と、開発機の Linux + Xvfb)。
//!
//! ```text
//! ALG_SMOKE_EXE=src-tauri/target/release/AllLinesGraph.exe cargo test --test smoke_exe -- --nocapture
//! ```
//!
//! ALG_SMOKE_EXE が無いときは何もしない(ふだんの `cargo test` では exe を起こさない)。
//!
//! 1. デスクトップ版が起動して、画面がグラフの数を取りに来る(記録に「グラフのデータ」が出る)
//! 2. デスクトップ版は**ポートで待ち受けない**
//! 3. 2つ目の exe は窓を開かずに終わる
//! 4. デスクトップ版が動いている間、ブラウザ版(--browser)は止まる(終了コード 2)
//! 5. ブラウザ版だけを起こすと 127.0.0.1 で画面と API を返す
//! 6. ブラウザ版が動いている間、デスクトップ版は開かない・2つ目のブラウザ版も始めない
//! 7. --check と --version は設定のたどり方・版を出して終わる
//!
//! 見本データ(作り物の数)を一時フォルダに作って使う。本物の設定・ログには触らない。
mod common;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use chrono::{Duration as Days, Local};
use common::*;

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn exe() -> Option<PathBuf> {
    let p = std::env::var("ALG_SMOKE_EXE").ok().filter(|s| !s.trim().is_empty())?;
    let p = PathBuf::from(p);
    let p = if p.is_absolute() { p } else { Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(p) };
    Some(p.canonicalize().unwrap_or(p))
}

fn command(exe: &Path, e: &Env, args: &[&str]) -> Command {
    let mut c = Command::new(exe);
    c.args(args)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(".."))
        .env("ALG_LOCAL_DIR", e.path().join("local"))
        .env("ALG_DIST_DIR", e.path().join("配布設定"))
        .env("ALG_LOCK_DIR", e.path().join("lock"))
        .env("ALG_ROOT", Path::new(env!("CARGO_MANIFEST_DIR")).join(".."))
        .env("LOCALAPPDATA", e.path().join("appdata"))
        .env("ALG_QUIET", "1");
    c
}

/// 終わるまで待つ(長くかかれば失敗)
fn finish(mut c: Command, seconds: u64) -> (Option<i32>, String) {
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("exe を起こせません");
    let end = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            let mut out = String::new();
            let _ = child.stdout.take().unwrap().read_to_string(&mut out);
            let mut err = String::new();
            let _ = child.stderr.take().unwrap().read_to_string(&mut err);
            return (status.code(), out + &err);
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return (None, "終わりませんでした".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn wait_until(seconds: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    false
}

fn log_has(e: &Env, text: &str) -> bool {
    let dir = e.path().join("local").join("logs").join(alg_core::app_config::TOOL_ID);
    std::fs::read_dir(&dir).into_iter().flatten().flatten().any(|f| {
        let name = f.file_name().to_string_lossy().into_owned();
        name.contains("_動作記録_") && std::fs::read_to_string(f.path()).map(|t| t.contains(text)).unwrap_or(false)
    })
}

/// pid が待ち受けているか(Windows は netstat、Linux は /proc)
fn listening(pid: u32) -> Vec<String> {
    if cfg!(windows) {
        let out = Command::new("netstat").args(["-ano", "-p", "TCP"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        return out.lines().filter(|l| {
            let p: Vec<&str> = l.split_whitespace().collect();
            p.len() >= 5 && p[3] == "LISTENING" && p[4] == pid.to_string()
        }).map(str::to_string).collect();
    }
    let mut inodes = Vec::new();
    for name in ["/proc/net/tcp", "/proc/net/tcp6"] {
        for row in std::fs::read_to_string(name).unwrap_or_default().lines().skip(1) {
            let c: Vec<&str> = row.split_whitespace().collect();
            if c.len() > 9 && c[3] == "0A" {
                inodes.push(format!("socket:[{}]", c[9]));
            }
        }
    }
    std::fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten()
        .filter_map(|fd| std::fs::read_link(fd.path()).ok())
        .map(|l| l.to_string_lossy().into_owned())
        .filter(|l| inodes.contains(l))
        .collect()
}

fn http_get(url: &str, path: &str) -> String {
    let hostport = url.trim_start_matches("http://").split('/').next().unwrap().to_string();
    let mut s = std::net::TcpStream::connect(&hostport).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: {hostport}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn exe_smoke() {
    let Some(exe) = exe() else {
        eprintln!("ALG_SMOKE_EXE が無いので exe の確かめは飛ばします");
        return;
    };
    assert!(exe.is_file(), "exe がありません: {}", exe.display());
    let e = env();
    // 見本データ: 3ライン × 40日
    let root = e.path().join("集計出力");
    generate(&root, &["L-1", "L-2", "L-3"], Local::now().date_naive() - Days::days(39), 40, 7);
    set(alg_core::config::KEY_AGG_ROOT, &root.display().to_string());
    let mut failures: Vec<String> = Vec::new();

    // 7) 診断
    let (code, out) = finish(command(&exe, &e, &["--version"]), 60);
    println!("7) --version: {code:?} {}", out.trim());
    if code != Some(0) { failures.push(format!("7) --version が終了コード {code:?}")); }
    let (code, out) = finish(command(&exe, &e, &["--check"]), 60);
    println!("7) --check: {code:?}\n{out}");
    if code != Some(0) { failures.push(format!("7) --check が終了コード {code:?}")); }
    if !out.is_empty() && !out.contains("L-1") { failures.push("7) --check に L-1 が出ません".into()); }

    // 1)〜4) デスクトップ版
    {
        let desk = Kill(command(&exe, &e, &[]).spawn().expect("exe を起こせません"));
        let pid = desk.0.id();
        if wait_until(120, || log_has(&e, "グラフのデータ")) {
            println!("1) 画面がグラフの数を取りに来ました");
        } else {
            failures.push("1) 画面からの要求が記録に出ませんでした".into());
        }
        let busy = listening(pid);
        println!("2) デスクトップ版の待ち受け: {}", if busy.is_empty() { "なし".into() } else { busy.join(" / ") });
        if !busy.is_empty() { failures.push(format!("2) ポートで待ち受けています: {busy:?}")); }
        let (code, _) = finish(command(&exe, &e, &[]), 60);
        println!("3) 2つ目の exe: 終了コード {code:?}");
        if code.is_none() { failures.push("3) 2つ目の exe が終わりませんでした".into()); }
        let (code, out) = finish(command(&exe, &e, &["--browser", "--no-browser"]), 60);
        println!("4) デスクトップ版が動いている間のブラウザ版: 終了コード {code:?} {}", out.trim());
        if code != Some(2) { failures.push(format!("4) ブラウザ版が止まりませんでした({code:?})")); }
        if !out.contains("デスクトップ版") { failures.push("4) 理由(デスクトップ版が動いています)が出ません".into()); }
    }
    // 4) で起こし直した exe(前に出す役)も終わるのを待つ
    std::thread::sleep(Duration::from_secs(3));

    // 5)〜6) ブラウザ版
    {
        let _ = std::fs::remove_file(alg_core::web::runtime_file());
        let browser = Kill(command(&exe, &e, &["--browser", "--no-browser", "--port", "0"]).spawn().expect("exe を起こせません"));
        let pid = browser.0.id();
        let mut url = String::new();
        wait_until(60, || { url = alg_core::web::running_url(); !url.is_empty() });
        println!("5) ブラウザ版の URL: {url}");
        if url.is_empty() {
            failures.push("5) ブラウザ版が待ち受けを始めませんでした".into());
        } else {
            if !url.starts_with("http://127.0.0.1:") { failures.push(format!("5) 127.0.0.1 以外で待ち受けています: {url}")); }
            if listening(pid).is_empty() { failures.push("5) ブラウザ版の待ち受けが見えません".into()); }
            let page = http_get(&url, "/dashboard");
            if !(page.starts_with("HTTP/1.1 200") && page.contains("グラフ追加")) { failures.push("5) /dashboard が返りません".into()); }
            let meta = http_get(&url, "/api/dash/meta");
            if !meta.contains("\"lines\": [\"L-1\", \"L-2\", \"L-3\"]") { failures.push(format!("5) /api/dash/meta が違います: {}", &meta[..meta.len().min(300)])); }
            let (code, out) = finish(command(&exe, &e, &[]), 60);
            println!("6) ブラウザ版が動いている間のデスクトップ版: 終了コード {code:?} {}", out.trim());
            if code.is_none() { failures.push("6) デスクトップ版が開いてしまいました".into()); }
            if !out.contains("ブラウザ版") { failures.push("6) 理由(ブラウザ版が動いています)が出ません".into()); }
            let (code, _) = finish(command(&exe, &e, &["--browser", "--no-browser"]), 60);
            println!("6) 2つ目のブラウザ版: 終了コード {code:?}");
            if code != Some(0) { failures.push(format!("6) 2つ目のブラウザ版が終わりませんでした({code:?})")); }
        }
    }
    for f in &failures {
        println!("NG {f}");
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
