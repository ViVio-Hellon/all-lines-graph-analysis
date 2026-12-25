//! ログの置き場所と名前(Python 版 `log_names.py` と同じ形)
//!
//! ```text
//! <ログの出力パス>\all_lines_graph\
//!   all_lines_graph_動作記録_<端末>.log
//!   all_lines_graph_出来事_<yyyy-mm-dd>_<端末>.jsonl
//!   all_lines_graph_起動_<端末>.log
//! ```

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::Regex;

use crate::app_config::TOOL_ID;

static UNSAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[\\/:*?"<>|\s]+"#).unwrap());
static EVENT_DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^{}_出来事_(\d{{4}}-\d{{2}}-\d{{2}})_(.+)\.jsonl$", regex::escape(TOOL_ID))).unwrap()
});

pub fn safe(name: &str) -> String {
    let s = UNSAFE.replace_all(name, "_");
    let s = s.trim_matches('_');
    if s.is_empty() { "端末".to_string() } else { s.to_string() }
}

pub fn tool_dir(base: &Path) -> PathBuf {
    base.join(TOOL_ID)
}

pub fn text_log_name(terminal: &str) -> String {
    format!("{TOOL_ID}_動作記録_{}.log", safe(terminal))
}

pub fn launch_log_name(terminal: &str) -> String {
    format!("{TOOL_ID}_起動_{}.log", safe(terminal))
}

pub fn event_name(day: NaiveDate, terminal: &str) -> String {
    format!("{TOOL_ID}_出来事_{}_{}.jsonl", day.format("%Y-%m-%d"), safe(terminal))
}

pub fn event_parts(name: &str) -> Option<(NaiveDate, String)> {
    let c = EVENT_DATE.captures(name)?;
    let d = NaiveDate::parse_from_str(&c[1], "%Y-%m-%d").ok()?;
    Some((d, c[2].to_string()))
}
