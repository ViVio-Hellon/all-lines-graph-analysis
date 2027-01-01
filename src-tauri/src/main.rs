//! 全ライン グラフ分析(exe は1つ。Python は使わない)
//!
//! ```text
//! AllLinesGraph.exe              デスクトップ版: 窓(WebView) ──app://localhost/…──▶ alg-core の振り分け
//!                                ポートを開かない。2つ目の exe は開かず、開いている窓を前に出す
//! AllLinesGraph.exe --browser    ブラウザ版(予備): 127.0.0.1 で待ち受けてブラウザで開く
//!                                (Start.vbs / start.bat がこれで起こす)
//! AllLinesGraph.exe --check      設定と集計データの大本のたどり方を表示して終わる(診断)
//! AllLinesGraph.exe --status [--text]   状態(連携契約 v1 §5)。0 = 使える / 2 = 準備中 / 1 = 動いていない
//! AllLinesGraph.exe --stop [--force]    停止(§6)。0 = 止めた / 3 = 処理中・未保存なので止めなかった / 1 = 失敗
//! … --launcher-protocol 1         ランチャー管理下(§2・§3)。標準出力に通知(JSON Lines)を書き、窓・ブラウザを自分で出さない
//! ```
//!
//! - **同時に動かさない**: どちらを後から開いても止まる(`alg_core::instance`)
//! - 画面(HTML/CSS/JS)は `web/` を exe に埋め込んだもの。業務の処理は `core/`(alg-core)
//! - **閉じるとき**: 保存していない変更があれば画面に訊く
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use alg_core::instance::{self, Outcome, BROWSER, DESKTOP};
use alg_core::{app_config, control, launch, router, web};
use tauri::http::{Response, StatusCode};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const TITLE: &str = app_config::DISPLAY_NAME;

#[cfg(windows)]
const START_URL: &str = "http://app.localhost/dashboard";
#[cfg(not(windows))]
const START_URL: &str = "app://localhost/dashboard";

struct Shared {
    /// 窓の × を画面が受け取ったか
    close_acked: AtomicBool,
}

/// 標準出力がどこにもつながっていないか(GUI の exe をコンソールから素で起こしたとき)。
/// パイプ・ファイルにつながっているとき(ランチャー・bat の取り込み)は、それをそのまま使う
#[cfg(windows)]
fn stdout_missing() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(n: u32) -> *mut std::ffi::c_void;
    }
    let h = unsafe { GetStdHandle(-11i32 as u32) }; // STD_OUTPUT_HANDLE
    h.is_null() || h as isize == -1
}

/// コンソールから起こされたとき(start.bat・--check)は、そのコンソールへ書けるようにする。
/// 標準出力がパイプのとき(ランチャーが読むとき)は付け替えない
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(pid: u32) -> i32;
        }
        if stdout_missing() {
            AttachConsole(u32::MAX); // ATTACH_PARENT_PROCESS
        }
    }
}

/// 窓がまだ無いときの知らせ(OS の窓で)。ランチャー管理下では出さない(通知の error で伝える)
fn notice(text: &str) {
    eprintln!("{text}");
    // ALG_QUIET=1 は窓を出さない(押す人のいない自動の確認で止まらないように)
    if control::launcher() || std::env::var("ALG_QUIET").map(|v| !v.trim().is_empty()).unwrap_or(false) {
        return;
    }
    #[cfg(windows)]
    unsafe {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
        }
        let t: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let c: Vec<u16> = TITLE.encode_utf16().chain(std::iter::once(0)).collect();
        MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), 0x40);
    }
}

/// 同じモードでもう動いている(連携契約 v1 §3): 動いている方の ready(reused)を出して 0 で終わる
fn reused(mode: &str) -> i32 {
    let s = control::wait_ready(Duration::from_secs(30));
    match s.pid {
        Some(pid) if s.state != "starting" && s.state != "stopped" => {
            let mut extra = serde_json::json!({"reused": true});
            if mode == "browser" {
                extra["url"] = serde_json::json!(s.url);
            }
            control::emit("ready", mode, pid, extra);
            0
        }
        _ => {
            control::emit_error(mode, "internal", "もう動いている方の準備が終わりません。");
            1
        }
    }
}

#[tauri::command]
fn close_ack(shared: State<'_, Arc<Shared>>) {
    shared.close_acked.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

/// ブラウザ版(Start.vbs / start.bat から)
fn run_browser(args: &[String]) -> i32 {
    let no_browser = args.iter().any(|a| a == "--no-browser");
    let (outcome, held) = instance::acquire(BROWSER, app_config::APP_ID);
    if outcome != Outcome::Go {
        let text = instance::message(BROWSER, outcome);
        alg_core::logging::launch(alg_core::logging::Level::Warning, &format!("起動しません: {text}"));
        if outcome == Outcome::DesktopRunning {
            if control::launcher() {
                control::emit_error("browser", "already_running_other_mode", text);
                return 2;
            }
            notice(text);
            // exe をもう一度起こすと、single-instance が開いている窓を前に出して終わる
            if let Ok(me) = std::env::current_exe() {
                let _ = std::process::Command::new(me).spawn();
            }
            return 2;
        }
        if control::launcher() {
            return reused("browser");
        }
        let url = web::running_url();
        if !url.is_empty() && !no_browser {
            let _ = webbrowser::open(&url); // 動いている画面を開くだけ
        } else {
            notice(text);
        }
        return 0;
    }
    let _held = held;
    control::begin("browser");
    launch::startup("ブラウザ版");
    let port = args.iter().position(|a| a == "--port").and_then(|i| args.get(i + 1)).and_then(|p| p.parse().ok());
    match web::run(port, !no_browser) {
        Ok(()) => 0,
        Err(e) => {
            control::emit_error("browser", "bind_failed", &format!("ブラウザ版を始められませんでした: {e}"));
            control::finish();
            notice(&format!("ブラウザ版を始められませんでした: {e}"));
            1
        }
    }
}

fn run_desktop() {
    let (outcome, held) = instance::acquire(DESKTOP, app_config::APP_ID);
    if outcome == Outcome::BrowserRunning {
        let text = instance::message(DESKTOP, outcome);
        control::emit_error("desktop", "already_running_other_mode", text);
        notice(text);
        std::process::exit(2);
    }
    if outcome == Outcome::DesktopRunning && control::launcher() {
        std::process::exit(reused("desktop"));
    }
    let _held = held; // 終わるまで握る(DesktopRunning のときは single-instance が前に出して終わる)
    if outcome == Outcome::Go {
        control::begin("desktop");
        launch::startup("デスクトップ版");
    }
    let shared = Arc::new(Shared { close_acked: AtomicBool::new(false) });

    let app = tauri::Builder::default()
        // 2つ目の exe: 開かずに、開いている窓を前に出す
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .manage(shared.clone())
        .invoke_handler(tauri::generate_handler![close_ack, quit])
        // 画面の要求を alg-core の振り分けへ(ポートを使わない)
        .register_asynchronous_uri_scheme_protocol("app", move |_ctx, request, responder| {
            thread::spawn(move || {
                let target = request.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| "/".into());
                let headers: Vec<(String, String)> = request
                    .headers()
                    .iter()
                    .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
                    .collect();
                let method = request.method().as_str().to_string();
                let reply = router::handle(&router::Request {
                    method: &method,
                    target: &target,
                    headers: &headers,
                    body: request.body(),
                    transport: router::Transport::Bridge,
                });
                let mut b = Response::builder().status(StatusCode::from_u16(reply.status).unwrap_or(StatusCode::OK));
                for (k, v) in reply.headers(router::Transport::Bridge) {
                    b = b.header(k, v);
                }
                responder.respond(b.body(reply.body).unwrap());
            });
        })
        .setup(move |app| {
            if outcome == Outcome::DesktopRunning {
                // single-instance が前に出せなかった環境でも、2つ目の窓は開かない
                notice("全ライン グラフ分析はもう開いています。開いている窓を使ってください。");
                std::process::exit(0);
            }
            // --stop で止まるとき(未保存・処理中が無いと確かめたあと): 窓を閉じて終わる
            let handle = app.handle().clone();
            control::set_exit_hook(move || handle.exit(0));
            let handle = app.handle().clone();
            control::set_ask_hook(move || {
                if let Some(w) = handle.get_webview_window("main") {
                    let _ = w.eval("window.ALGDesktop && window.ALGDesktop.report && window.ALGDesktop.report()");
                }
            });
            let url = START_URL.parse().expect("URL");
            WebviewWindowBuilder::new(app, "main", WebviewUrl::CustomProtocol(url))
                .title(TITLE)
                .inner_size(1400.0, 900.0)
                .min_inner_size(900.0, 600.0)
                .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // 画面に訊く(保存していない変更があれば確かめる)。画面が受けなければ、そのまま閉じる
                api.prevent_close();
                let app = window.app_handle().clone();
                let shared = app.state::<Arc<Shared>>().inner().clone();
                shared.close_acked.store(false, Ordering::SeqCst);
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.eval("window.ALGDesktop ? window.ALGDesktop.closeRequested() : window.__TAURI__.core.invoke('quit')");
                }
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(2500));
                    if !shared.close_acked.load(Ordering::SeqCst) {
                        app.exit(0);
                    }
                });
            }
        })
        .build(tauri::generate_context!())
        .expect("窓を作れませんでした");

    app.run(|_app, event| {
        if let tauri::RunEvent::Exit = event {
            control::finish();
            alg_core::logging::info("", "終了しました");
        }
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let launcher = args.iter().position(|a| a == "--launcher-protocol").and_then(|i| args.get(i + 1)).map(|v| v == "1").unwrap_or(false);
    control::set_launcher(launcher);
    if has("--check") || has("--console") || has("--version") || has("--status") || has("--stop") {
        attach_console();
    }
    if has("--version") {
        control::out_line(&format!("{} {}", app_config::DISPLAY_NAME, app_config::VERSION));
        return;
    }
    if has("--status") {
        let (line, code) = control::status(has("--text"));
        control::out_line(&line);
        std::process::exit(code);
    }
    if has("--stop") {
        let (line, code) = control::stop(has("--force"));
        control::out_line(&line);
        std::process::exit(code);
    }
    if has("--check") {
        launch::startup("診断");
        control::out_line(launch::check_report().trim_end());
        return;
    }
    if has("--browser") {
        std::process::exit(run_browser(&args));
    }
    run_desktop();
}
