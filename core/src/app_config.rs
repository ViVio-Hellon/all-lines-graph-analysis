//! アプリの名前・置き場所 ── 1か所だけ(Python 版 `graphapp/app_config.py` と同じ決まり)
//!
//! この端末だけのものは、アプリ本体(配布フォルダ)には書かず、利用者ごとのローカル領域に置く。
//!
//! ```text
//! %LOCALAPPDATA%\AllLinesGraph\
//!   runtime\user_config.json   この端末の設定
//!   logs\all_lines_graph\      ログ(「ログの出力パス」を決めればそちらへ)
//!   data\dashboards.sqlite3    組んだダッシュボード
//!   work\                      CSV・画像(書き出し先を決めていないとき)
//! ```

use std::path::{Path, PathBuf};

pub const APP_ID: &str = "all-lines-graph-analysis";
pub const DISPLAY_NAME: &str = "全ライン グラフ分析";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// ローカル領域のフォルダ名(%LOCALAPPDATA% の下)
pub const LOCAL_DIR_NAME: &str = "AllLinesGraph";
/// ログのフォルダ名・ファイル名の頭
pub const TOOL_ID: &str = "all_lines_graph";
/// ブラウザ版の待ち受け(127.0.0.1 だけ)。使われていれば次の番号を試す
pub const HOST: &str = "127.0.0.1";
pub const PORT: u16 = 8741;
pub const PORT_RETRY: u16 = 5;
/// 検証用の差し替え(試験が本物のローカル領域を触らないように)
pub const ENV_LOCAL_DIR: &str = "ALG_LOCAL_DIR";
/// アプリのフォルダ(Start.vbs のある所)の差し替え
pub const ENV_ROOT: &str = "ALG_ROOT";

fn env_text(name: &str) -> String {
    std::env::var(name).map(|v| v.trim().to_string()).unwrap_or_default()
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 起動用の Start.vbs / start.bat があるフォルダ。配布設定\ はこの直下にできる。
///
/// `ALG_ROOT` → exe の置き場所から上へたどって Start.vbs のある所 → exe の置き場所、の順。
pub fn app_root() -> PathBuf {
    let given = env_text(ENV_ROOT);
    if !given.is_empty() {
        return crate::config::norm(Path::new(&given));
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    let mut dir: Option<&Path> = Some(&exe_dir);
    while let Some(d) = dir {
        if d.join("Start.vbs").is_file() {
            return d.to_path_buf();
        }
        dir = d.parent();
    }
    exe_dir
}

/// `%LOCALAPPDATA%\AllLinesGraph`(Windows 以外は ~/.local/share/AllLinesGraph)
pub fn local_root() -> PathBuf {
    let over = env_text(ENV_LOCAL_DIR);
    if !over.is_empty() {
        return crate::config::norm(Path::new(&over));
    }
    let base = env_text("LOCALAPPDATA");
    if !base.is_empty() {
        return PathBuf::from(base).join(LOCAL_DIR_NAME);
    }
    home().join(".local").join("share").join(LOCAL_DIR_NAME)
}

/// ローカル領域の下のフォルダ。無ければ作る。
pub fn local_dir(name: &str) -> PathBuf {
    let path = local_root().join(name);
    let _ = std::fs::create_dir_all(&path);
    path
}

/// 日報管理ツール(all-tools)のローカル領域 `%LOCALAPPDATA%\NippouTool`
pub fn nippou_local_root() -> PathBuf {
    let base = env_text("LOCALAPPDATA");
    let root = if base.is_empty() { home().join(".local").join("share") } else { PathBuf::from(base) };
    root.join("NippouTool")
}

/// この端末の名前(ログのファイル名に入れる)。Windows の COMPUTERNAME が先。
pub fn terminal_name() -> String {
    let name = env_text("COMPUTERNAME");
    if !name.is_empty() {
        return name;
    }
    let host = gethostname::gethostname().to_string_lossy().trim().to_string();
    if host.is_empty() { "この端末".to_string() } else { host }
}
