//! この端末の設定ファイル(`runtime\user_config.json`)── Python 版 `user_settings.py` と同じ約束
//!
//! * **読めないのを「無い」と取り違えない。** 開けない・壊れているときは `Unreadable`。
//! * **書くときは丸ごと作ってから入れ替える**(途中で落ちても半分の JSON を残さない)。
//! * 値に null / 空文字を渡すと、その鍵を消す(= 既定に戻す)。知らない鍵は消さずに残す。

use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{Map, Value};

use crate::app_config;

pub const FILE_NAME: &str = "user_config.json";

static LOCK: Mutex<()> = Mutex::new(());
static PROBLEM: Mutex<String> = Mutex::new(String::new());

#[derive(Debug, Clone)]
pub struct Unreadable(pub String);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub fn path() -> PathBuf {
    app_config::local_dir("runtime").join(FILE_NAME)
}

fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// 中身。無ければ空。**読めなければ `Unreadable`。**
pub fn load_checked() -> Result<Map<String, Value>, Unreadable> {
    let target = path();
    let text = match std::fs::read(&target) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(Unreadable(format!("{} を開けません: {}", target.display(), e))),
    };
    let text = strip_bom(&text);
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(Unreadable(format!("{} の形が違います(中身が {{ }} ではありません)", target.display()))),
        Err(e) => Err(Unreadable(format!("{} が壊れています: {}", target.display(), e))),
    }
}

/// 中身。読めなければ空(画面を出すとき用。**判断には `load_checked` を使う**)。
pub fn load() -> Map<String, Value> {
    match load_checked() {
        Ok(m) => m,
        Err(e) => {
            *PROBLEM.lock().unwrap() = e.0;
            Map::new()
        }
    }
}

pub fn get(key: &str) -> Option<Value> {
    load().get(key).cloned()
}

/// 文字の設定。前後の空白と引用符を落とす。無ければ空。
pub fn text(key: &str) -> String {
    match get(key) {
        Some(Value::String(s)) => clean_text(&s),
        _ => String::new(),
    }
}

/// Python の `value.strip().strip('"').strip()` と同じ
pub fn clean_text(s: &str) -> String {
    s.trim().trim_matches('"').trim().to_string()
}

/// 値が入っているか(null と空白だけの文字は「無い」)
pub fn is_set(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(_) => true,
    }
}

/// まとめて書く。**読めない設定ファイルには書かない**(他の値を消さない)。
pub fn save_many(values: &[(&str, Value)]) -> bool {
    let _g = LOCK.lock().unwrap();
    let mut current = match load_checked() {
        Ok(m) => m,
        Err(e) => {
            *PROBLEM.lock().unwrap() = e.0;
            return false;
        }
    };
    for (key, value) in values {
        if !is_set(Some(value)) {
            current.shift_remove(*key); // 残りの並びを崩さない(Python の dict と同じ)
        } else {
            current.insert(key.to_string(), value.clone());
        }
    }
    let target = path();
    let temp = target.with_file_name(format!("{FILE_NAME}.tmp"));
    let mut body = crate::pyjson::dumps_indent(&Value::Object(current), 2);
    body.push('\n');
    let written = std::fs::write(&temp, crate::pyjson::newlines(&body).as_bytes()).and_then(|_| std::fs::rename(&temp, &target));
    match written {
        Ok(()) => {
            PROBLEM.lock().unwrap().clear();
            true
        }
        Err(e) => {
            *PROBLEM.lock().unwrap() = format!("{} に書けません: {}", target.display(), e);
            let _ = std::fs::remove_file(&temp);
            false
        }
    }
}

pub fn save(key: &str, value: Value) -> bool {
    save_many(&[(key, value)])
}

pub fn last_problem() -> String {
    PROBLEM.lock().unwrap().clone()
}
