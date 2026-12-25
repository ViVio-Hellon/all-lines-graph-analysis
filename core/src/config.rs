//! 設定の鍵と、**実際に見に行く道**(Python 版 `config.py` と同じ)
//!
//! 鍵の名前は all-tools(日報管理ツール)と同じ。集計データは「大本」だけ決め、
//! `<大本>\<ライン>\集計\<yyyy.mm>\<dd>\` は `agg_store` がたどる。

use std::path::{Path, PathBuf};

use crate::{app_config, user_settings};

pub const KEY_AGG_ROOT: &str = "report_output_dir";
pub const KEY_AGG_ROOT2: &str = "report_output_dir_2";
pub const KEY_ACCESS_DIR: &str = "access_dir";
pub const KEY_ACCESS_DB_FILE: &str = "access_db_filename";
pub const KEY_LOG_DIR: &str = "log_dir";
pub const KEY_EXPORT_DIR: &str = "graph_export_dir";
pub const KEY_LINE_TARGET_FILE: &str = "line_target_file";
pub const KEY_FLASH_DIR: &str = "flash_report_dir";
pub const KEY_ADMIN_PASSWORD: &str = "admin_password";

pub const DEFAULT_ACCESS_DB_FILE: &str = "日報データ.sqlite3";
/// 管理者パスワードの既定(all-tools と同じ)
pub const DEFAULT_ADMIN_PASSWORD: &str = "nisk";

fn expand_user(text: &str) -> PathBuf {
    if text == "~" || text.starts_with("~/") || text.starts_with("~\\") {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        if let Some(h) = home {
            let rest = text[1..].trim_start_matches(['/', '\\']);
            return if rest.is_empty() { PathBuf::from(h) } else { PathBuf::from(h).join(rest) };
        }
    }
    PathBuf::from(text)
}

/// 打たれた道を、実際に見に行く道にする。絶対はそのまま、相対はアプリのフォルダから。
pub fn resolve_dir(text: &str) -> Option<PathBuf> {
    let trimmed = user_settings::clean_text(text);
    if trimmed.is_empty() {
        return None;
    }
    let path = expand_user(&trimmed);
    Some(norm(&if path.is_absolute() { path } else { app_config::app_root().join(path) }))
}

pub fn is_relative_setting(text: &str) -> bool {
    let trimmed = user_settings::clean_text(text);
    !trimmed.is_empty() && !expand_user(&trimmed).is_absolute()
}

fn configured(key: &str) -> Option<PathBuf> {
    resolve_dir(&user_settings::text(key))
}

pub fn agg_root() -> PathBuf {
    configured(KEY_AGG_ROOT).unwrap_or_else(default_agg_root)
}

pub fn default_agg_root() -> PathBuf {
    app_config::nippou_local_root().join("work")
}

pub fn agg_root_2() -> Option<PathBuf> {
    configured(KEY_AGG_ROOT2)
}

/// 見に行く大本を、先に見るほうから。同じ道は1回だけ。
pub fn agg_roots() -> Vec<PathBuf> {
    let mut out = vec![agg_root()];
    if let Some(r) = agg_root_2() {
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

pub fn access_dir() -> Option<PathBuf> {
    configured(KEY_ACCESS_DIR)
}

pub fn access_db_filename() -> String {
    let t = user_settings::text(KEY_ACCESS_DB_FILE);
    if t.is_empty() { DEFAULT_ACCESS_DB_FILE.to_string() } else { t }
}

pub fn access_db_path() -> Option<PathBuf> {
    access_dir().map(|d| d.join(access_db_filename()))
}

pub fn log_dir() -> PathBuf {
    configured(KEY_LOG_DIR).unwrap_or_else(default_log_dir)
}

pub fn line_target_path() -> Option<PathBuf> {
    configured(KEY_LINE_TARGET_FILE)
}

pub fn flash_report_dir() -> Option<PathBuf> {
    configured(KEY_FLASH_DIR)
}

pub fn export_dir() -> PathBuf {
    configured(KEY_EXPORT_DIR).unwrap_or_else(|| app_config::local_dir("work"))
}

pub fn default_log_dir() -> PathBuf {
    app_config::local_dir("logs")
}

/// Python の `Path(...)` と同じ形にそろえる(区切りの重ね・末尾の区切り・途中の `.` を落とす。
/// Windows では `/` を `\\` にする)。`..` はそのまま残す(pathlib と同じ)。
pub fn norm(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        if matches!(c, Component::CurDir) {
            continue;
        }
        out.push(c.as_os_str());
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// 道を Python の `str(Path)` と同じ形で文字にする
pub fn show(p: &Path) -> String {
    p.display().to_string()
}
