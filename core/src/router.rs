//! 要求1件 → 応答1件。**通り道(ポート / デスクトップ版の窓)に関係しない**(Python 版 `server.Exchange`)
//!
//! ブラウザ版(`web.rs`・127.0.0.1)もデスクトップ版(Tauri の独自の宛先)も、これを呼ぶ。
//! 中の振り分けは1つなので、2つの版で食い違わない。
//!
//! 【守り】Host の検証と、書き込み系(POST)の同一オリジン確認(Python 版と同じ)。

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate};
use rust_embed::RustEmbed;
use serde_json::{json, Map, Value};

use crate::dash_store::DashError;
use crate::dashboard::RequestError;
use crate::{admin_password, agg_store, app_config, config, dash_store, dashboard, distribution, flash_report, logging, pyjson, pyval, settings_view};

#[derive(RustEmbed)]
#[folder = "../web/"]
struct Web;

/// 鍵を開けたままにする長さ(触らなければ閉じる)
pub const ADMIN_IDLE: Duration = Duration::from_secs(30 * 60);
/// デスクトップ版の画面の宛先(ネットワークを通らない名前)
pub const BRIDGE_HOSTS: [&str; 3] = ["app.localhost", "localhost", "tauri.localhost"];
pub const BRIDGE_SCHEMES: [&str; 4] = ["app", "http", "https", "tauri"];
/// 本文の上限(Python 版と同じく、これより後ろは読まない)
pub const MAX_BODY: usize = 20_000_000;

static ADMIN: Mutex<Option<Instant>> = Mutex::new(None);

fn admin_is_open() -> bool {
    let mut until = ADMIN.lock().unwrap();
    match *until {
        Some(t) if Instant::now() < t => {
            *until = Some(Instant::now() + ADMIN_IDLE);
            true
        }
        _ => false,
    }
}

fn admin_open() {
    *ADMIN.lock().unwrap() = Some(Instant::now() + ADMIN_IDLE);
}

pub fn admin_close() {
    *ADMIN.lock().unwrap() = None;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transport {
    /// ブラウザ版(待ち受けの番号)
    Http(u16),
    /// デスクトップ版(ポートなし)
    Bridge,
}

pub struct Reply {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl Reply {
    fn new(status: u16, body: impl Into<Vec<u8>>, ctype: &str) -> Self {
        Reply { status, content_type: ctype.into(), body: body.into() }
    }
    fn json(data: &Value, status: u16) -> Self {
        Reply::new(status, pyjson::dumps(data).into_bytes(), "application/json; charset=utf-8")
    }
    /// 送る見出し(通り道ごと)
    pub fn headers(&self, transport: Transport) -> Vec<(String, String)> {
        let mut h = vec![("Content-Type".to_string(), self.content_type.clone())];
        match transport {
            Transport::Http(_) => {
                h.push(("Content-Length".into(), self.body.len().to_string()));
                h.push(("Cache-Control".into(), "no-store".into()));
                h.push(("X-Content-Type-Options".into(), "nosniff".into()));
            }
            Transport::Bridge => h.push(("Cache-Control".into(), "no-store".into())),
        }
        h
    }
}

// ----------------------------------------------------------------------
// 道と問い合わせ(Python の urlparse / parse_qs と同じ読み方)
// ----------------------------------------------------------------------
fn unquote_plus(s: &str) -> String {
    let replaced = s.replace('+', " ");
    percent_encoding::percent_decode_str(&replaced).decode_utf8_lossy().into_owned()
}

fn split_target(target: &str) -> (String, HashMap<String, String>) {
    let no_frag = target.split('#').next().unwrap_or("");
    // 「http://host/path」の形で来ても道だけにする
    let rest = match no_frag.find("://") {
        Some(i) => {
            let after = &no_frag[i + 3..];
            match after.find('/') {
                Some(j) => &after[j..],
                None => "/",
            }
        }
        None => no_frag,
    };
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut q = HashMap::new();
    for pair in query.split(['&', ';']) {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = unquote_plus(v);
        if v.is_empty() {
            continue; // parse_qs は空の値を捨てる
        }
        q.insert(unquote_plus(k), v);
    }
    (path.to_string(), q)
}

fn host_only(h: &str) -> &str {
    h.split(':').next().unwrap_or("")
}

struct Origin {
    scheme: String,
    host: String,
    port: Option<u16>,
}

fn parse_origin(o: &str) -> Option<Origin> {
    let (scheme, rest) = o.split_once("://")?;
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    let (host, port) = if let Some(stripped) = auth.strip_prefix('[') {
        let (h, after) = stripped.split_once(']')?;
        (h.to_string(), after.strip_prefix(':').and_then(|p| p.parse().ok()))
    } else {
        match auth.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse().ok()),
            None => (auth.to_string(), None),
        }
    };
    Some(Origin { scheme: scheme.to_lowercase(), host: host.to_lowercase(), port })
}

pub struct Request<'a> {
    pub method: &'a str,
    pub target: &'a str,
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
    pub transport: Transport,
}

impl Request<'_> {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn host_ok(&self) -> bool {
        let host = host_only(self.header("host").unwrap_or(""));
        match self.transport {
            Transport::Bridge => host.is_empty() || BRIDGE_HOSTS.contains(&host),
            Transport::Http(_) => host == "127.0.0.1" || host == "localhost",
        }
    }

    fn origin_ok(&self) -> bool {
        let origin = match self.header("origin") {
            None => return true,
            Some(o) if o.is_empty() || o == "null" => return true,
            Some(o) => o,
        };
        let Some(p) = parse_origin(origin) else { return false };
        match self.transport {
            Transport::Bridge => BRIDGE_SCHEMES.contains(&p.scheme.as_str()) && BRIDGE_HOSTS.contains(&p.host.as_str()),
            Transport::Http(port) => (p.host == "127.0.0.1" || p.host == "localhost") && p.port == Some(port),
        }
    }

    fn body_json(&self) -> Map<String, Value> {
        if self.body.is_empty() {
            return Map::new();
        }
        let raw = &self.body[..self.body.len().min(MAX_BODY)];
        let Ok(text) = std::str::from_utf8(raw) else { return Map::new() };
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        }
    }
}

/// 1件さばく(落ちても「内部エラー」で返す)
pub fn handle(req: &Request) -> Reply {
    let method = req.method.to_uppercase();
    let run = || match method.as_str() {
        "GET" => get(req),
        "POST" => post(req),
        _ => Reply::new(405, b"method not allowed".to_vec(), "text/plain"),
    };
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(r) => r,
        Err(p) => {
            let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            logging::error("server", &format!("{} {} に失敗: {}", method, req.target, msg));
            Reply::json(&json!({"ok": false, "message": format!("内部エラー: {msg}")}), 500)
        }
    }
}

fn internal(method: &str, path: &str, msg: &str) -> Reply {
    logging::error("server", &format!("{method} {path} に失敗: {msg}"));
    Reply::json(&json!({"ok": false, "message": format!("内部エラー: {msg}")}), 500)
}

/// Python の date.fromisoformat(text) / 読めなければ既定
fn date_or(text: Option<&String>, default: NaiveDate) -> NaiveDate {
    match text {
        Some(t) if !t.is_empty() => parse_iso_date(t).unwrap_or(default),
        _ => default,
    }
}

fn parse_iso_date(t: &str) -> Option<NaiveDate> {
    if t.len() == 10 {
        return NaiveDate::parse_from_str(t, "%Y-%m-%d").ok();
    }
    if t.len() == 8 && t.chars().all(|c| c.is_ascii_digit()) {
        return NaiveDate::parse_from_str(t, "%Y%m%d").ok();
    }
    None
}

/// Python の int(text)。だめなら ValueError と同じ文
fn py_int_text(t: &str) -> Result<i64, String> {
    t.trim().replace('_', "").parse::<i64>().map_err(|_| format!("invalid literal for int() with base 10: '{t}'"))
}

fn content_type(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "ico" => "image/vnd.microsoft.icon",
        "jpg" | "jpeg" => "image/jpeg",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn static_file(name: &str) -> Reply {
    // 「..」で外へ出る道は断る(埋め込んだものの名前と一致したものだけ出す)
    if name.split(['/', '\\']).any(|p| p == ".." || p == ".") || name.starts_with('/') {
        return Reply::new(404, b"not found".to_vec(), "text/plain");
    }
    match Web::get(name) {
        Some(f) => Reply::new(200, f.data.into_owned(), content_type(name)),
        None => Reply::new(404, b"not found".to_vec(), "text/plain"),
    }
}

/// 埋め込んだ画面のファイル名(試験・確かめる用)
pub fn web_files() -> Vec<String> {
    Web::iter().map(|c| c.into_owned()).collect()
}

fn get(req: &Request) -> Reply {
    if !req.host_ok() {
        return Reply::new(403, b"forbidden".to_vec(), "text/plain");
    }
    let (path, q) = split_target(req.target);
    let qs = |k: &str| q.get(k).cloned().unwrap_or_default();
    match path.as_str() {
        "/" | "/dashboard" => static_file("dashboard.html"),
        "/settings" => static_file("settings.html"),
        // 連携契約 v1 §4: ランチャーが開く前に確かめる
        "/api/health" => Reply::json(&json!({"app_id": app_config::APP_ID, "pid": std::process::id(), "ready": true,
            "mode": match req.transport { Transport::Http(_) => "browser", Transport::Bridge => "desktop" },
            "version": app_config::VERSION}), 200),
        "/api/flash" => Reply::json(&flash_report::read_all(config::flash_report_dir().as_deref(), None, None), 200),
        "/api/dash/meta" => Reply::json(&dashboard::meta(), 200),
        "/api/dash/list" => match dash_store::list_all(&qs("q")) {
            Ok(items) => Reply::json(&json!({"items": items, "last_opened": dash_store::last_opened()}), 200),
            Err(e) => internal("GET", &path, &e.message),
        },
        "/api/dash/get" => {
            let raw = q.get("id").cloned().unwrap_or_else(|| "0".into());
            let id = match py_int_text(&raw) {
                Ok(i) => i,
                Err(m) => return Reply::json(&json!({"ok": false, "message": m}), 404),
            };
            match dash_store::get(id) {
                Ok(item) => {
                    dash_store::set_last_opened(item["id"].as_i64());
                    Reply::json(&json!({"ok": true, "item": item}), 200)
                }
                Err(e) if e.reason == "internal" => internal("GET", &path, &e.message),
                Err(e) => Reply::json(&json!({"ok": false, "message": e.message}), 404),
            }
        }
        p if p.starts_with("/static/") => static_file(&p["/static/".len()..]),
        "/api/settings/state" => Reply::json(&settings_view::full_state(admin_is_open()), 200),
        "/api/fs/browse" => Reply::json(&settings_view::browse(&qs("path")), 200),
        "/api/log/events" => {
            let today = Local::now().date_naive();
            let start = date_or(q.get("start"), today - chrono::Duration::days(7));
            let end = date_or(q.get("end"), today);
            Reply::json(&logging::events(start, end, &qs("terminal"), &qs("q"), &qs("level"), 500), 200)
        }
        "/api/log/tail" => {
            let raw = q.get("lines").cloned().unwrap_or_else(|| "200".into());
            match py_int_text(&raw) {
                Ok(n) => Reply::json(&logging::tail(n), 200),
                Err(m) => internal("GET", &path, &m),
            }
        }
        "/api/agg/days" => Reply::json(&agg_days(&q), 200),
        _ => Reply::new(404, "見つかりません".as_bytes().to_vec(), "text/plain; charset=utf-8"),
    }
}

fn agg_days(q: &HashMap<String, String>) -> Value {
    let roots = config::agg_roots();
    let line = q.get("line").cloned().unwrap_or_default();
    let today = Local::now().date_naive();
    let end = date_or(q.get("end"), today);
    let start = date_or(q.get("start"), end.with_day(1).unwrap());
    let mut timer = logging::Timed::new("集計CSVをたどる", std::slice::from_ref(&line), Some(start), Some(end));
    let days = if line.is_empty() { Vec::new() } else { agg_store::find_days(&roots, &line, start, end) };
    timer.info.push(("days".into(), days.len().to_string()));
    timer.done();
    json!({"roots": roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>(), "lines": agg_store::lines(&roots),
           "line": line, "start": start.to_string(), "end": end.to_string(),
           "days": days.iter().map(|d| d.to_json()).collect::<Vec<_>>()})
}

fn merge(mut base: Value, extra: &[(&str, Value)]) -> Value {
    if let Value::Object(m) = &mut base {
        for (k, v) in extra {
            m.insert((*k).to_string(), v.clone());
        }
    }
    base
}

fn post(req: &Request) -> Reply {
    if !req.host_ok() || !req.origin_ok() {
        return Reply::new(403, b"forbidden".to_vec(), "text/plain");
    }
    let (path, _) = split_target(req.target);
    let body = req.body_json();
    if path == "/api/client/state" {
        // 画面の生存の合図と「保存していない変更」(連携契約 v1 §6: 未保存なら --stop は 3)
        let on = |k: &str| body.get(k).map(pyval::truthy).unwrap_or(false);
        let signal = crate::control::Signal { dirty: on("dirty"), closed: on("closed"), hidden: on("hidden"), seq: body.get("seq").and_then(Value::as_u64) };
        crate::control::client_report(&pyval::str_or(body.get("page"), ""), signal);
        return Reply::json(&json!({"ok": true}), 200);
    }
    let _busy = crate::control::Busy::start(); // 書き込み・書き出しの間は止めない
    if path.starts_with("/api/dash/") {
        return match dash(&path, &body) {
            Ok(v) => Reply::json(&v, 200),
            Err(Failure::Request(RequestError(m, false))) => Reply::json(&json!({"ok": false, "message": m, "reason": "bad_input"}), 200),
            Err(Failure::Request(RequestError(m, true))) => internal("POST", &path, &m),
            Err(Failure::Dash(e)) if e.reason == "internal" => internal("POST", &path, &e.message),
            Err(Failure::Dash(e)) => Reply::json(&json!({"ok": false, "message": e.message, "reason": e.reason}), 200),
        };
    }
    let admin = admin_is_open();
    let pw = pyval::str_or(body.get("password"), "");
    let out = match path.as_str() {
        "/api/settings/paths" => {
            let values = match body.get("values") {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            let result = settings_view::save_paths(&values, admin);
            merge(result.to_json(), &[("paths", settings_view::paths_state())])
        }
        "/api/settings/paths/recheck" => json!({"ok": true, "paths": settings_view::paths_state()}),
        "/api/admin/unlock" => {
            if admin_password::verify(&pw) {
                admin_open();
                logging::note("管理者の鍵を開けました", "鍵を開けた");
                json!({"ok": true, "message": "鍵を開けました(30分さわらなければ閉じます)。"})
            } else {
                json!({"ok": false, "message": "管理者パスワードが違います。", "reason": "wrong_password"})
            }
        }
        "/api/admin/lock" => {
            admin_close();
            json!({"ok": true, "message": "鍵を閉じました。"})
        }
        "/api/admin/password" => {
            let s = |k: &str| pyval::str_or(body.get(k), "");
            let r = admin_password::change(&s("current"), &s("new"), &s("confirm"));
            if r.ok {
                logging::note("管理者パスワードを変えました", "パスワードを変えた");
            }
            json!({"ok": r.ok, "message": r.message, "reason": r.reason})
        }
        "/api/dist/export" => {
            let items: Vec<String> = match body.get("items") {
                Some(Value::Array(a)) => a.iter().map(pyval::py_str).collect(),
                Some(Value::String(s)) => s.chars().map(|c| c.to_string()).collect(),
                Some(Value::Object(m)) => m.keys().cloned().collect(),
                _ => Vec::new(),
            };
            merge(distribution::export(&pw, &items, admin).to_json(), &[("distribution", distribution::summary())])
        }
        "/api/dist/reapply" => {
            let r = distribution::reapply(&pw, admin);
            merge(r.to_json(), &[("distribution", distribution::summary()), ("paths", settings_view::paths_state())])
        }
        "/api/dist/remove" => merge(distribution::remove(&pw, admin).to_json(), &[("distribution", distribution::summary())]),
        _ => json!({"ok": false, "message": format!("知らない操作です: {path}")}),
    };
    Reply::json(&out, 200)
}

enum Failure {
    Request(RequestError),
    Dash(DashError),
}

impl From<RequestError> for Failure {
    fn from(e: RequestError) -> Self {
        Failure::Request(e)
    }
}
impl From<DashError> for Failure {
    fn from(e: DashError) -> Self {
        Failure::Dash(e)
    }
}

fn dash(path: &str, body: &Map<String, Value>) -> Result<Value, Failure> {
    let id = || -> Result<i64, Failure> {
        body.get("id")
            .filter(|v| !v.is_null())
            .and_then(pyval::py_int)
            .ok_or_else(|| Failure::Request(RequestError("ダッシュボードが選ばれていません。".into(), false)))
    };
    let null = Value::Null;
    let config_of = || body.get("config").unwrap_or(&null);
    match path {
        "/api/dash/data" => {
            let g = dashboard::graph(body)?;
            Ok(merge(json!({"ok": true}), &g.as_object().map(|m| m.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>()).unwrap_or_default()))
        }
        "/api/dash/create" => {
            let item = dash_store::create(body.get("name"), config_of())?;
            dash_store::set_last_opened(item["id"].as_i64());
            let name = item["name"].as_str().unwrap_or("").to_string();
            logging::note(&format!("ダッシュボードを作りました: {name}"), "ダッシュボードを保存した");
            Ok(json!({"ok": true, "item": item, "message": format!("「{name}」を保存しました。")}))
        }
        "/api/dash/save" => {
            let revision = match body.get("revision") {
                None | Some(Value::Null) => None,
                Some(v) => Some(pyval::py_int(v).ok_or_else(|| {
                    Failure::Request(RequestError(format!("invalid literal for int() with base 10: '{}'", pyval::py_str(v)), true))
                })?),
            };
            let item = dash_store::save(id()?, config_of(), revision, body.get("name"))?;
            let name = item["name"].as_str().unwrap_or("").to_string();
            logging::note(&format!("ダッシュボードを上書き保存しました: {name}"), "ダッシュボードを保存した");
            Ok(json!({"ok": true, "item": item, "message": format!("「{name}」を上書き保存しました。")}))
        }
        "/api/dash/duplicate" => {
            let item = dash_store::duplicate(id()?, body.get("name"))?;
            dash_store::set_last_opened(item["id"].as_i64());
            let name = item["name"].as_str().unwrap_or("").to_string();
            Ok(json!({"ok": true, "item": item, "message": format!("「{name}」として複製しました。")}))
        }
        "/api/dash/delete" => {
            let target = id()?;
            let name = dash_store::get(target)?["name"].as_str().unwrap_or("").to_string();
            dash_store::delete(target)?;
            if dash_store::last_opened() == Some(target) {
                dash_store::set_last_opened(None);
            }
            logging::note(&format!("ダッシュボードを消しました: {name}"), "ダッシュボードを消した");
            Ok(json!({"ok": true, "message": format!("「{name}」を消しました。")}))
        }
        "/api/dash/export/csv" => {
            let specs: Vec<Value> = match body.get("graphs") {
                Some(Value::Array(a)) => a.iter().filter(|s| s.is_object()).cloned().collect(),
                _ => Vec::new(),
            };
            Ok(dashboard::export_csv(&pyval::str_or(body.get("name"), "ダッシュボード"), &specs)?)
        }
        "/api/dash/export/png" => Ok(dashboard::export_png(
            &pyval::str_or(body.get("name"), "ダッシュボード"),
            &pyval::str_or(body.get("title"), "グラフ"),
            &pyval::str_or(body.get("png"), ""),
        )?),
        _ => Ok(json!({"ok": false, "message": format!("知らない操作です: {path}")})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_like_parse_qs() {
        let (p, q) = split_target("/api/x?a=1&b=&c=%E3%81%82+b&a=2");
        assert_eq!(p, "/api/x");
        assert_eq!(q.get("a").unwrap(), "2");
        assert!(!q.contains_key("b"));
        assert_eq!(q.get("c").unwrap(), "あ b");
    }

    #[test]
    fn origin_rules() {
        let h = vec![("Host".to_string(), "127.0.0.1:8741".to_string()), ("Origin".to_string(), "http://127.0.0.1:8741".to_string())];
        let r = Request { method: "POST", target: "/", headers: &h, body: b"", transport: Transport::Http(8741) };
        assert!(r.host_ok() && r.origin_ok());
        let r2 = Request { transport: Transport::Http(8742), ..r };
        assert!(!r2.origin_ok());
        let h3 = vec![("Host".to_string(), "evil.example".to_string())];
        let r3 = Request { method: "GET", target: "/", headers: &h3, body: b"", transport: Transport::Http(8741) };
        assert!(!r3.host_ok());
        let h4 = vec![("Origin".to_string(), "http://app.localhost".to_string())];
        let r4 = Request { method: "POST", target: "/", headers: &h4, body: b"", transport: Transport::Bridge };
        assert!(r4.host_ok() && r4.origin_ok());
    }

    #[test]
    fn web_is_embedded() {
        let files = web_files();
        for f in ["dashboard.html", "dashboard.js", "settings.html", "settings.js", "chart.js", "ui.js", "app.css", "dashboard.css"] {
            assert!(files.iter().any(|x| x == f), "{f}");
        }
        assert_eq!(static_file("../Cargo.toml").status, 404);
    }
}
