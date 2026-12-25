//! ライン速報を読む(all-tools `services/flash_report.py` が書く `<ライン>.json`。Python 版と同じ)
//!
//! 数は all-tools のものをそのまま使い、計算し直さない。書きかけ(`.tmp`)は読まない。
//! 今日の速報でなければ `is_today: false`、しばらく保存が無ければ `quiet: true`。

use std::path::Path;

use chrono::{Local, NaiveDate, NaiveDateTime};
use serde_json::{json, Map, Value};

pub const QUIET_MINUTES: f64 = 90.0;

fn num(v: Option<&Value>) -> Value {
    match v {
        None | Some(Value::Null) => Value::Null,
        Some(Value::Bool(b)) => json!(if *b { 1.0 } else { 0.0 }),
        Some(Value::Number(n)) => json!(n.as_f64().unwrap_or(0.0)),
        Some(Value::String(s)) => s.trim().parse::<f64>().map(|f| json!(f)).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

fn text(v: Option<&Value>, default: &str) -> String {
    match v {
        None | Some(Value::Null) => default.to_string(),
        Some(Value::String(s)) if s.is_empty() => default.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(false)) => default.to_string(),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => default.to_string(),
        Some(other) => other.to_string(),
    }
}

/// Python の datetime.fromisoformat に近い読み方(よく使う形だけ)
pub fn parse_iso(s: &str) -> Option<NaiveDateTime> {
    for f in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(s, f) {
            return Some(d);
        }
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().map(|d| d.and_hms_opt(0, 0, 0).unwrap())
}

pub fn read_one(path: &Path, today: NaiveDate, now: NaiveDateTime) -> Map<String, Value> {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut out = Map::new();
    out.insert("file".into(), json!(path.display().to_string()));
    out.insert("line".into(), json!(stem));
    out.insert("error".into(), json!(""));
    let data = match std::fs::read(path) {
        Err(e) => Err(e.to_string()),
        Ok(bytes) => {
            let t = String::from_utf8_lossy(&bytes).into_owned();
            let t = t.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(t);
            match serde_json::from_str::<Value>(&t) {
                Ok(Value::Object(m)) => Ok(m),
                Ok(_) => Err("中身が { } ではありません".to_string()),
                Err(e) => Err(e.to_string()),
            }
        }
    };
    let data = match data {
        Ok(d) => d,
        Err(e) => {
            out.insert("error".into(), json!(format!("読めません: {e}")));
            return out;
        }
    };
    let mut shifts = Map::new();
    if let Some(Value::Object(s)) = data.get("shifts") {
        for (k, v) in s {
            shifts.insert(k.clone(), num(Some(v)));
        }
    }
    let date = text(data.get("date"), "");
    let updated = text(data.get("updated_at"), "");
    out.insert("line".into(), json!(text(data.get("line"), &stem)));
    out.insert("date".into(), json!(date));
    out.insert("date_label".into(), json!(text(data.get("date_label"), "")));
    out.insert("shift".into(), json!(text(data.get("shift"), "")));
    out.insert("shift_count".into(), num(data.get("shift_count")));
    out.insert("shifts".into(), Value::Object(shifts));
    out.insert("day_total".into(), num(data.get("day_total")));
    out.insert("target".into(), num(data.get("target")));
    out.insert("diff".into(), num(data.get("diff")));
    out.insert("updated_at".into(), json!(updated));
    out.insert("is_today".into(), json!(NaiveDate::parse_from_str(&date, "%Y-%m-%d").map(|d| d == today).unwrap_or(false)));
    match parse_iso(&updated) {
        Some(at) => {
            let age = (now - at).num_milliseconds() as f64 / 60000.0;
            out.insert("minutes_ago".into(), json!(age.trunc().max(0.0) as i64));
            out.insert("quiet".into(), json!(age > QUIET_MINUTES));
        }
        None => {
            out.insert("minutes_ago".into(), Value::Null);
            out.insert("quiet".into(), json!(false));
        }
    }
    out
}

/// 置き場所の `*.json` を全部。例外にしない(届かなければ理由を返す)。
pub fn read_all(folder: Option<&Path>, today: Option<NaiveDate>, now: Option<NaiveDateTime>) -> Value {
    let now = now.unwrap_or_else(|| Local::now().naive_local());
    let today = today.unwrap_or(now.date());
    let read_at = now.format("%Y-%m-%dT%H:%M:%S").to_string();
    let Some(folder) = folder else {
        return json!({"folder": "", "items": [], "error": "ライン速報の置き場所を決めていません(設定の参照設定)", "read_at": read_at});
    };
    if !folder.is_dir() {
        return json!({"folder": folder.display().to_string(), "items": [], "error": format!("ライン速報の置き場所がありません: {}", folder.display()), "read_at": read_at});
    }
    let mut files: Vec<_> = match std::fs::read_dir(folder) {
        Ok(rd) => rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_file() && p.extension().map(|e| e == "json").unwrap_or(false)).collect(),
        Err(e) => return json!({"folder": folder.display().to_string(), "items": [], "error": format!("ライン速報の置き場所に届きません: {e}"), "read_at": read_at}),
    };
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
    let items: Vec<Value> = files.iter().map(|p| Value::Object(read_one(p, today, now))).collect();
    json!({"folder": folder.display().to_string(), "items": items, "error": "", "read_at": read_at})
}
