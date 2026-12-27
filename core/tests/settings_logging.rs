//! ログの置き場所・名前、参照設定の保存、ライン速報、待ち受けの API(Python 版 test_logging_and_settings / test_flash_report と同じ確かめ)
mod common;
use std::io::{Read, Write};
use std::path::Path;

use alg_core::router::Transport;
use alg_core::{app_config, config, flash_report, log_names, logging, settings_view, user_settings};
use chrono::{Local, NaiveDate};
use common::*;
use serde_json::{json, Map, Value};

fn today() -> NaiveDate {
    Local::now().date_naive()
}

fn values(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

#[test]
fn log_default_is_local_tool_folder_with_terminal_name() {
    let e = env();
    logging::init(None);
    let path = std::path::PathBuf::from(logging::status()["path"].as_str().unwrap());
    assert_eq!(path.parent().unwrap().file_name().unwrap(), app_config::TOOL_ID);
    assert!(path.file_name().unwrap().to_string_lossy().starts_with("all_lines_graph_動作記録_"));
    assert!(path.starts_with(e.path().join("local").join("logs")));
}

#[test]
fn log_configured_dir_and_redirect() {
    let e = env();
    logging::init(None);
    let share = e.path().join("共有ログ");
    set(config::KEY_LOG_DIR, &share.display().to_string());
    let st = logging::redirect();
    assert!(Path::new(st["path"].as_str().unwrap()).starts_with(share.join(app_config::TOOL_ID)));
    logging::error("t", "こわれた");
    let ev = logging::events(today(), today(), "", "", "", 500);
    let messages: Vec<&str> = ev["rows"].as_array().unwrap().iter().map(|r| r["message"].as_str().unwrap()).collect();
    assert!(messages.contains(&"こわれた"));
    assert!(messages.iter().any(|m| m.contains("ログの書き先を移しました")));
    let files: Vec<_> = std::fs::read_dir(share.join(app_config::TOOL_ID)).unwrap().filter_map(|x| x.ok())
        .map(|x| x.file_name().to_string_lossy().into_owned()).filter(|n| n.contains("_出来事_") && n.ends_with(".jsonl")).collect();
    assert_eq!(files.len(), 1);
    assert!(log_names::event_parts(&files[0]).is_some());
}

#[test]
fn log_unwritable_dir_falls_back_to_terminal() {
    let e = env();
    let blocker = e.path().join("ファイル");
    std::fs::write(&blocker, "x").unwrap();
    set(config::KEY_LOG_DIR, &blocker.display().to_string()); // フォルダにできない
    logging::init(None);
    let st = logging::status();
    assert!(!st["problem"].as_str().unwrap().is_empty());
    assert!(Path::new(st["path"].as_str().unwrap()).starts_with(e.path().join("local").join("logs")));
}

#[test]
fn info_is_not_an_event_but_note_is_and_timed_writes_conditions() {
    let _e = env();
    logging::init(None);
    logging::info("", "ふつう");
    logging::note("設定を変えた", "参照設定を変えた");
    let rows = logging::events(today(), today(), "", "", "", 500)["rows"].clone();
    assert_eq!(rows.as_array().unwrap().iter().map(|r| (r["level"].as_str().unwrap(), r["message"].as_str().unwrap())).collect::<Vec<_>>(),
               vec![("操作", "設定を変えた")]);
    let mut t = logging::Timed::new("集計CSVを読む", &["L-1".to_string()], Some(d(2026, 11, 1)), Some(d(2026, 11, 30)));
    t.info.push(("rows".into(), "3".into()));
    t.done();
    let text = std::fs::read_to_string(logging::status()["path"].as_str().unwrap()).unwrap();
    assert!(text.contains("集計CSVを読む") && text.contains("ライン=L-1") && text.contains("rows=3"));
    let tail = logging::tail(2);
    assert_eq!(tail["lines"].as_array().unwrap().len(), 2);
    assert!(!tail["lines"][1].as_str().unwrap().ends_with('\r'));
    assert!(logging::prune_events(Some(today() + chrono::Duration::days(400))) >= 1); // 半年より古い出来事は消す
}

#[test]
fn protected_needs_admin_and_log_dir_does_not() {
    let e = env();
    let r = settings_view::save_paths(&values(json!({config::KEY_AGG_ROOT: r"\\srv\集計"})), false);
    assert!(!r.ok);
    assert_eq!(r.reason, "need_password");
    logging::init(None);
    let r = settings_view::save_paths(&values(json!({config::KEY_LOG_DIR: e.path().join("ログ").display().to_string()})), false);
    assert!(r.ok, "{}", r.message);
}

#[test]
fn only_sent_keys_are_written_and_empty_resets() {
    let _e = env();
    assert!(user_settings::save_many(&[(config::KEY_AGG_ROOT, json!("A")), (config::KEY_ACCESS_DIR, json!("B"))]));
    assert!(settings_view::save_paths(&values(json!({config::KEY_AGG_ROOT: ""})), true).ok);
    let current = user_settings::load();
    assert!(!current.contains_key(config::KEY_AGG_ROOT));
    assert_eq!(current[config::KEY_ACCESS_DIR], "B");
    assert!(!settings_view::save_paths(&values(json!({config::KEY_ACCESS_DB_FILE: r"C:\x\日報.sqlite3"})), true).ok);
}

#[test]
fn paths_state_shows_scan_for_root() {
    let e = env();
    let root = e.path().join("集計出力");
    make_agg(&root, "L-1", &[d(2026, 11, 2)]);
    set(config::KEY_AGG_ROOT, &root.display().to_string());
    let state = settings_view::paths_state();
    let rows: Vec<&Value> = state["groups"].as_array().unwrap().iter().flat_map(|g| g["rows"].as_array().unwrap()).collect();
    let row = |k: &str| rows.iter().find(|r| r["key"] == k).map(|r| (*r).clone()).unwrap();
    let agg = row(config::KEY_AGG_ROOT);
    assert_eq!(agg["exists"], true);
    assert_eq!(agg["extra"]["scan"]["lines"][0]["line"], "L-1");
    assert!(agg["extra"]["example"].as_str().unwrap().ends_with("集計_<yyyy-mm-dd>_L-1.csv"));
    assert_eq!(row(config::KEY_AGG_ROOT2)["off"], true);
}

#[test]
fn default_and_relative_paths() {
    let e = env();
    assert_eq!(config::agg_root(), e.path().join("appdata").join("NippouTool").join("work"));
    set(config::KEY_AGG_ROOT, "共有/集計");
    assert_eq!(config::agg_root(), app_config::app_root().join("共有").join("集計"));
    assert!(config::is_relative_setting("共有/集計"));
}

// ----------------------------------------------------------------------
// ライン速報
// ----------------------------------------------------------------------
fn flash_body(line: &str, day: &str, at: &str, extra: Value) -> String {
    let mut b = json!({"line": line, "date": day, "date_label": "2026年11月26日", "shift": "2直", "shift_count": 120.0,
                       "shifts": {"1直": 140.0, "2直": 120.0}, "day_total": 260.0, "target": 140.0, "diff": 120.0, "updated_at": at});
    for (k, v) in extra.as_object().unwrap() {
        b[k] = v.clone();
    }
    b.to_string()
}

#[test]
fn flash_reads_all_tools_format_and_marks_old_and_quiet() {
    let e = env();
    let dir = e.path().join("ライン速報");
    std::fs::create_dir_all(&dir).unwrap();
    let now = d(2026, 11, 26).and_hms_opt(16, 30, 0).unwrap();
    std::fs::write(dir.join("L-1.json"), flash_body("L-1", "2026-11-26", "2026-11-26T16:05:12", json!({}))).unwrap();
    std::fs::write(dir.join("LVC.json"), flash_body("LVC", "2026-11-25", "2026-11-25T23:50:00", json!({}))).unwrap();
    std::fs::write(dir.join("HVC.json"), flash_body("HVC", "2026-11-26", "2026-11-26T13:00:00", json!({}))).unwrap();
    std::fs::write(dir.join("機側.json"), flash_body("機側", "2026-11-26", "2026-11-26T16:00:00", json!({"target": null, "diff": null}))).unwrap();
    std::fs::write(dir.join("L-2.json"), "{壊れ").unwrap();
    std::fs::write(dir.join("L-3.json.tmp"), flash_body("L-3", "2026-11-26", "2026-11-26T16:00:00", json!({}))).unwrap();
    let got = flash_report::read_all(Some(&dir), None, Some(now));
    let items: std::collections::HashMap<String, Value> = got["items"].as_array().unwrap().iter().map(|i| (i["line"].as_str().unwrap().to_string(), i.clone())).collect();
    assert_eq!(items.len(), 5); // .tmp は読まない
    let l1 = &items["L-1"];
    assert_eq!((l1["shift"].as_str(), l1["day_total"].as_f64(), l1["diff"].as_f64()), (Some("2直"), Some(260.0), Some(120.0)));
    assert_eq!(l1["shifts"], json!({"1直": 140.0, "2直": 120.0}));
    assert_eq!((l1["is_today"].as_bool(), l1["minutes_ago"].as_i64(), l1["quiet"].as_bool()), (Some(true), Some(24), Some(false)));
    assert_eq!(items["LVC"]["is_today"], false); // 前の日の数を今日の数に見せない
    assert_eq!(items["HVC"]["quiet"], true);
    assert!(items["機側"]["target"].is_null() && items["機側"]["diff"].is_null());
    assert!(items["L-2"]["error"].as_str().unwrap().contains("読めません"));
    assert!(flash_report::read_all(None, None, None)["error"].as_str().unwrap().contains("決めていません"));
    assert!(flash_report::read_all(Some(&e.path().join("無い")), None, None)["error"].as_str().unwrap().contains("ありません"));
    set(config::KEY_FLASH_DIR, &dir.display().to_string());
    let state = settings_view::paths_state();
    let row = state["groups"].as_array().unwrap().iter().flat_map(|g| g["rows"].as_array().unwrap()).find(|r| r["key"] == config::KEY_FLASH_DIR).unwrap().clone();
    assert_eq!(row["extra"]["flash"]["count"], 5);
    assert_eq!(row["label"], "ライン速報の置き場所");
}

// ----------------------------------------------------------------------
// 待ち受けの API(振り分け)
// ----------------------------------------------------------------------
fn server_setup(e: &Env) -> std::path::PathBuf {
    logging::init(None);
    let root = e.path().join("集計出力");
    make_agg(&root, "L-1", &[d(2026, 11, 2), d(2026, 11, 3)]);
    set(config::KEY_AGG_ROOT, &root.display().to_string());
    root
}

#[test]
fn page_state_days_unlock_and_guards() {
    let e = env();
    let root = server_setup(&e);
    let (status, _, page) = call("GET", "/settings", None, Transport::Http(8741), None);
    assert_eq!(status, 200);
    assert!(String::from_utf8(page).unwrap().contains("参照設定"));
    let st = get("/api/settings/state");
    assert_eq!(st["admin"], false);
    assert_eq!(st["paths"]["groups"].as_array().unwrap().len(), 2);
    let r = get("/api/agg/days?line=L-1&start=2026-11-01&end=2026-11-30");
    assert_eq!(r["days"].as_array().unwrap().iter().map(|x| x["day"].as_str().unwrap()).collect::<Vec<_>>(), vec!["2026-11-02", "2026-11-03"]);
    assert_eq!(r["lines"], json!(["L-1"]));
    assert_eq!(post("/api/settings/paths", json!({"values": {config::KEY_AGG_ROOT: "x"}}))["ok"], false);
    assert_eq!(post("/api/admin/unlock", json!({"password": "違う"}))["ok"], false);
    assert_eq!(post("/api/admin/unlock", json!({"password": config::DEFAULT_ADMIN_PASSWORD}))["ok"], true);
    let r = post("/api/settings/paths", json!({"values": {config::KEY_AGG_ROOT2: root.display().to_string()}}));
    assert_eq!(r["ok"], true, "{}", r["message"]);
    assert_eq!(get("/api/settings/state")["admin"], true);
    post("/api/admin/lock", json!({}));
    assert_eq!(get("/api/settings/state")["admin"], false);
    // 別のオリジンからの書き込み・別の Host・外への道は断る
    assert_eq!(call("POST", "/api/admin/lock", Some(json!({})), Transport::Http(8741), Some("http://evil.example")).0, 403);
    assert_eq!(call("POST", "/api/admin/lock", Some(json!({})), Transport::Http(8741), Some("http://127.0.0.1:9999")).0, 403);
    let evil = vec![("Host".to_string(), "evil.example".to_string())];
    assert_eq!(alg_core::router::handle(&alg_core::router::Request { method: "GET", target: "/api/dash/meta", headers: &evil, body: b"", transport: Transport::Http(8741) }).status, 403);
    assert_eq!(call("GET", "/static/../Cargo.toml", None, Transport::Http(8741), None).0, 404);
    assert_eq!(call("GET", "/nothing", None, Transport::Http(8741), None).0, 404);
    let ev = get("/api/log/events?level=操作");
    let labels: Vec<&str> = ev["rows"].as_array().unwrap().iter().map(|r| r["label"].as_str().unwrap_or("")).collect();
    assert!(labels.contains(&"参照設定を変えた") && labels.contains(&"鍵を開けた"), "{labels:?}");
}

#[test]
fn desktop_transport_serves_screen_and_api_without_socket() {
    let e = env();
    server_setup(&e);
    let (s, ctype, body) = call("GET", "/dashboard", None, Transport::Bridge, None);
    assert_eq!((s, ctype.as_str()), (200, "text/html; charset=utf-8"));
    assert!(!body.is_empty());
    let (s, _, body) = call("GET", "/api/dash/meta", None, Transport::Bridge, None);
    assert_eq!(s, 200);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["lines"], json!(["L-1"]));
    let (s, _, _) = call("POST", "/api/dash/create", Some(json!({"name": "窓", "config": {}})), Transport::Bridge, Some("http://app.localhost"));
    assert_eq!(s, 200);
    // ブラウザの宛先はデスクトップ版では断る(と、その逆)
    assert_eq!(call("POST", "/api/admin/lock", Some(json!({})), Transport::Bridge, Some("http://127.0.0.1:8741")).0, 403);
    assert_eq!(call("POST", "/api/admin/lock", Some(json!({})), Transport::Http(8741), Some("http://app.localhost")).0, 403);
}

/// 本当に 127.0.0.1 で待ち受けて、HTTP で話す
#[test]
fn browser_version_over_real_http() {
    let e = env();
    server_setup(&e);
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let listener = rt.block_on(alg_core::web::bind(Some(0))).unwrap();
    let port = listener.local_addr().unwrap().port();
    rt.spawn(async move {
        axum::serve(listener, alg_core::web::app(port).into_make_service_with_connect_info::<std::net::SocketAddr>()).await.unwrap();
    });
    let send = |raw: String| -> String {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        String::from_utf8_lossy(&out).into_owned()
    };
    let r = send(format!("GET /api/dash/meta HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"));
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    assert!(r.to_lowercase().contains("cache-control: no-store") && r.to_lowercase().contains("x-content-type-options: nosniff"));
    assert!(r.contains("\"lines\": [\"L-1\"]"));
    let body = r#"{"name": "HTTP", "config": {}}"#;
    let r = send(format!("POST /api/dash/create HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()));
    assert!(r.starts_with("HTTP/1.1 200") && r.contains("\"ok\": true"), "{r}");
    let r = send(format!("PUT /x HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"));
    assert!(r.starts_with("HTTP/1.1 501"), "{r}");
    // 大きな画像(数MB)も受け取れる(axum の既定の上限 2MB に引っかからない)
    let png = format!("data:image/png;base64,{}", "A".repeat(4 * 1024 * 1024));
    let body = json!({"name": "大", "png": png}).to_string();
    let r = send(format!("POST /api/dash/export/png HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()));
    assert!(r.starts_with("HTTP/1.1 200") && r.contains("\"ok\": true"), "{}", &r[..r.len().min(400)]);
    drop(rt);
}

/// 連携契約 v1 §4: ランチャーが開く前に確かめる口
#[test]
fn health_answers_app_id_pid_and_mode() {
    let _e = env();
    let h = get("/api/health");
    assert_eq!(h["app_id"], "all-lines-graph-analysis");
    assert_eq!(h["pid"], json!(std::process::id()));
    assert_eq!((h["ready"].as_bool(), h["mode"].as_str()), (Some(true), Some("browser")));
    let (s, _, body) = call("GET", "/api/health", None, Transport::Bridge, None);
    assert_eq!(s, 200);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["mode"], "desktop");
    // 画面の知らせはよそのオリジンからは受けない
    assert_eq!(call("POST", "/api/client/state", Some(json!({"page": "p", "dirty": true})), Transport::Http(8741), Some("http://evil.example")).0, 403);
    assert_eq!(post("/api/client/state", json!({"page": "p", "dirty": true}))["ok"], true);
}
