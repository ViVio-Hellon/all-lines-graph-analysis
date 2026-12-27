//! ブラウザ版の待ち受け(Axum・127.0.0.1 だけ)。中身は `router::handle` に渡すだけ。
//!
//! 待ち受けはポート0(OS が選ぶ)だけ。起動中の URL は `runtime\browser.json` と `runtime\state.json` に書き、
//! 2つ目のブラウザ版はそこを開くだけで終わる(ランチャー管理下では ready(reused) を出す)。

use std::net::SocketAddr;

use axum::body::{to_bytes, Body};
use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderName, HeaderValue, Response, StatusCode};
use axum::Router;
use serde_json::json;

use crate::router::{self, Transport};
use crate::{app_config, logging};

/// 本文を受け取る上限(Python 版は 20MB まで読んで後ろは捨てる)
pub const BODY_LIMIT: usize = 64 * 1024 * 1024;

pub fn runtime_file() -> std::path::PathBuf {
    app_config::local_dir("runtime").join("browser.json")
}

/// GET / POST 以外は Python 版(http.server)と同じ 501 の画面
fn unsupported(method: &str) -> Response<Body> {
    let page = format!("<!DOCTYPE HTML>\n<html lang=\"en\">\n    <head>\n        <meta charset=\"utf-8\">\n        <title>Error response</title>\n    </head>\n    <body>\n        <h1>Error response</h1>\n        <p>Error code: 501</p>\n        <p>Message: Unsupported method ('{}').</p>\n        <p>Error code explanation: 501 - Server does not support this operation.</p>\n    </body>\n</html>\n",
        method.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")); // Python は html.escape(quote=False)
    Response::builder()
        .status(StatusCode::NOT_IMPLEMENTED)
        .header("Content-Type", "text/html;charset=utf-8")
        .header("Content-Length", page.len().to_string())
        .header("Connection", "close")
        .body(Body::from(page))
        .unwrap()
}

async fn serve_one(port: u16, req: Request) -> Response<Body> {
    let method = req.method().as_str().to_string();
    if method != "GET" && method != "POST" {
        return unsupported(&method);
    }
    let target = req.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| "/".into());
    let headers: Vec<(String, String)> = req
        .headers()
        .iter()
        .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
        .collect();
    let body = match to_bytes(req.into_body(), BODY_LIMIT).await {
        Ok(b) => b,
        Err(_) => {
            return Response::builder().status(StatusCode::PAYLOAD_TOO_LARGE).body(Body::from("大きすぎます")).unwrap();
        }
    };
    // 集計CSVを読むなど、時間の掛かる仕事は別の糸で(待ち受けを止めない)
    let reply = tokio::task::spawn_blocking(move || {
        router::handle(&router::Request { method: &method, target: &target, headers: &headers, body: &body, transport: Transport::Http(port) })
    })
    .await
    .unwrap_or_else(|e| router::Reply { status: 500, content_type: "text/plain".into(), body: e.to_string().into_bytes() });
    let mut b = Response::builder().status(StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR));
    for (k, v) in reply.headers(Transport::Http(port)) {
        if let (Ok(k), Ok(v)) = (HeaderName::try_from(k), HeaderValue::from_str(&v)) {
            b = b.header(k, v);
        }
    }
    b.header("Server", format!("AllLinesGraph/{}", app_config::VERSION)).body(Body::from(reply.body)).unwrap()
}

pub fn app(port: u16) -> Router {
    Router::new().fallback(move |ConnectInfo(_addr): ConnectInfo<SocketAddr>, req: Request| serve_one(port, req))
}

/// 待ち受けを作る。port = None ならポート0(OS が選ぶ)。Some(n) は試験用。
pub async fn bind(port: Option<u16>) -> std::io::Result<tokio::net::TcpListener> {
    // 連携契約 v1 §4: ポート0で OS に選ばせ、このリスナーをそのままサーバーへ渡す。
    // 決まった番号へ戻る道は持たない(--port は試験用だけ)
    tokio::net::TcpListener::bind((app_config::HOST, port.unwrap_or(0))).await
}

/// ブラウザ版を動かす(止まるまで戻らない)。open_browser でダッシュボードを開く。
pub fn run(port: Option<u16>, open_browser: bool) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let listener = bind(port).await.map_err(|e| {
            logging::launch(logging::Level::Error, &format!("待ち受けを始められません: {e}"));
            e.to_string()
        })?;
        let actual = listener.local_addr().map_err(|e| e.to_string())?.port();
        let url = format!("http://{}:{}/dashboard", app_config::HOST, actual);
        logging::launch(logging::Level::Info, &format!("待ち受けを始めました: {url}"));
        let _ = std::fs::write(runtime_file(), crate::pyjson::dumps(&json!({"url": url})));
        logging::info("", &format!("起動しました: {}(端末 {}{})", url, app_config::terminal_name(),
                                   if crate::control::launcher() { "・ランチャー管理下" } else { "" }));
        let stop = std::sync::Arc::new(tokio::sync::Notify::new());
        let stop2 = stop.clone();
        crate::control::set_exit_hook(move || stop2.notify_one());
        // 契約の url は入口(/)。/ はダッシュボードを返し、url + api/health で確かめられる
        crate::control::ready_browser(&format!("http://{}:{}/", app_config::HOST, actual));
        if !crate::control::launcher() {
            crate::control::out_line(&url); // start.bat の窓に出す
            if open_browser {
                let _ = webbrowser::open(&url); // 待ち受けを始めてから開く
            }
        }
        let served = axum::serve(listener, app(actual).into_make_service_with_connect_info::<SocketAddr>())
            .with_graceful_shutdown(async move {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = stop.notified() => {}
                }
            })
            .await;
        let _ = std::fs::remove_file(runtime_file());
        crate::control::finish();
        logging::info("", "終了しました");
        served.map_err(|e| e.to_string())
    })
}

/// 動いているブラウザ版の URL(runtime\browser.json)
pub fn running_url() -> String {
    std::fs::read_to_string(runtime_file())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("url").and_then(|u| u.as_str()).map(str::to_string))
        .unwrap_or_default()
}
