//! ダッシュボード構成の保存(アプリ専用の SQLite。Python 版 `dash_store.py` と同じ表・同じ形)
//!
//! ```text
//! %LOCALAPPDATA%\AllLinesGraph\data\dashboards.sqlite3
//!   dashboards(id, name, config, created_at, updated_at, revision) / meta(key, value)
//! ```
//! config は Python 版の `json.dumps(normalize(config), ensure_ascii=False)` と同じ文字で入れる。
//! **上書き保存は revision を見る**(別の窓で先に保存されていたら上書きしない)。

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use chrono::Local;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{app_config, metrics, pyjson, pyval};

pub const FILE_NAME: &str = "dashboards.sqlite3";
pub const GRID_COLUMNS: i64 = 12;
pub const PALETTES: [&str; 4] = ["A", "B", "C", "excel"];
pub const MARKERS: [&str; 3] = ["white", "navy", "purple"];

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS dashboards (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    config TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone)]
pub struct DashError {
    pub message: String,
    pub reason: String,
}

impl DashError {
    fn new(m: impl Into<String>, r: &str) -> Self {
        DashError { message: m.into(), reason: r.into() }
    }
}

type R<T> = Result<T, DashError>;

pub fn path() -> PathBuf {
    app_config::local_dir("data").join(FILE_NAME)
}

fn db<T>(f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> rusqlite::Result<T> {
    let _g = LOCK.lock().unwrap();
    let con = Connection::open(path())?;
    con.busy_timeout(Duration::from_secs(10))?;
    con.execute_batch(SCHEMA)?;
    con.execute("INSERT OR IGNORE INTO meta(key, value) VALUES('schema', '1')", [])?;
    f(&con)
}

fn sql_err(e: rusqlite::Error) -> DashError {
    // Python 版では例外(画面へは 500「内部エラー」)。振り分け側で reason "internal" を見て 500 にする
    DashError::new(e.to_string(), "internal")
}

fn now() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

// ----------------------------------------------------------------------
// 形をそろえる
// ----------------------------------------------------------------------
fn int(v: Option<&Value>, default: i64, low: i64, high: i64) -> i64 {
    v.and_then(pyval::py_int).unwrap_or(default).clamp(low, high)
}

fn obj(v: Option<&Value>) -> Map<String, Value> {
    match v {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

fn period(v: Option<&Value>) -> Value {
    let v = obj(v);
    json!({"preset": pyval::str_or(v.get("preset"), "this_month"),
           "start": pyval::str_or(v.get("start"), ""), "end": pyval::str_or(v.get("end"), "")})
}

fn one_of(v: Option<&Value>, allowed: &[&str], default: &str) -> String {
    match v {
        Some(Value::String(s)) if allowed.contains(&s.as_str()) => s.clone(),
        _ => default.to_string(),
    }
}

fn num_or_null(v: Option<&Value>) -> Value {
    match v {
        Some(Value::Number(n)) => Value::Number(n.clone()),
        _ => Value::Null,
    }
}

/// 保存する形(知らない鍵は捨てる・範囲の外は丸める)
pub fn normalize(config: &Value) -> Value {
    let c = obj(Some(config));
    let common = obj(c.get("common"));
    let metric_keys: Vec<&str> = metrics::METRICS.iter().map(|m| m.key).collect();
    let out_common = json!({
        "all_lines": pyval::get_bool(&common, "all_lines", true),
        "lines": pyval::lines(common.get("lines")),
        "period": period(common.get("period")),
        "grain": one_of(common.get("grain"), &metrics::GRAINS, "day"),
        "shift": pyval::str_or(common.get("shift"), ""),
        "switch": pyval::get_bool(&common, "switch", false),
        "current": pyval::str_or(common.get("current"), ""),
        "auto_refresh": pyval::get_bool(&common, "auto_refresh", true),
        "palette": one_of(common.get("palette"), &PALETTES, "B"),
        "marker": one_of(common.get("marker"), &MARKERS, "white"),
        "separator": pyval::get_bool(&common, "separator", true),
        "flash": pyval::get_bool(&common, "flash", true),
        "flash_follow": pyval::get_bool(&common, "flash_follow", true),
        "flash_lines": pyval::lines(common.get("flash_lines")),
    });
    let mut charts: Vec<Value> = Vec::new();
    if let Some(Value::Array(list)) = c.get("charts") {
        for raw in list {
            let Value::Object(raw) = raw else { continue };
            let metric = one_of(raw.get("metric"), &metric_keys, "weight");
            let mut chart = one_of(raw.get("chart"), &metrics::CHARTS, "bar");
            if !metrics::by_key(&metric).unwrap().chart_reason(&chart).is_empty() {
                chart = "bar".into();
            }
            let own = obj(raw.get("own"));
            let mut own_out = Map::new();
            if own.contains_key("lines") {
                own_out.insert("lines".into(), json!(pyval::lines(own.get("lines"))));
            }
            if own.contains_key("period") {
                own_out.insert("period".into(), period(own.get("period")));
            }
            if let Some(Value::String(g)) = own.get("grain") {
                if metrics::GRAINS.contains(&g.as_str()) {
                    own_out.insert("grain".into(), json!(g));
                }
            }
            if own.contains_key("shift") {
                own_out.insert("shift".into(), json!(pyval::str_or(own.get("shift"), "")));
            }
            let combo = obj(raw.get("combo"));
            let style = obj(raw.get("style"));
            let default_id = format!("g{}", charts.len() + 1);
            charts.push(json!({
                "id": pyval::take(&pyval::str_or(raw.get("id"), &default_id), 40),
                "title": pyval::take(&pyval::str_or(raw.get("title"), ""), 80),
                "metric": metric,
                "chart": chart,
                "x": int(raw.get("x"), 0, 0, GRID_COLUMNS - 1),
                "y": int(raw.get("y"), 0, 0, 1000),
                "w": int(raw.get("w"), 6, 2, GRID_COLUMNS),
                "h": int(raw.get("h"), 4, 2, 20),
                "own": own_out,
                "combo": {
                    "bars": if combo.get("bars").and_then(Value::as_str) == Some("total") { "total" } else { "stacked" },
                    "line": one_of(combo.get("line"), &["cumulative", "metric", "none"], "cumulative"),
                    "metric2": one_of(combo.get("metric2"), &metric_keys, "rate"),
                    "target": pyval::get_bool(&combo, "target", true),
                },
                "style": {
                    "color": pyval::take(&pyval::str_or(style.get("color"), ""), 20),
                    "legend": pyval::get_bool(&style, "legend", true),
                    "labels": pyval::get_bool(&style, "labels", false),
                    "same_scale": pyval::get_bool(&style, "same_scale", true),
                    "y_min": num_or_null(style.get("y_min")),
                    "y_max": num_or_null(style.get("y_max")),
                },
            }));
        }
    }
    charts.truncate(60);
    json!({"version": 1, "common": out_common, "charts": charts})
}

fn name_of(name: Option<&Value>) -> R<String> {
    let text = name.map(|v| if pyval::truthy(v) { pyval::py_str(v) } else { String::new() }).unwrap_or_default();
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err(DashError::new("ダッシュボードの名前を入れてください。", "bad_input"));
    }
    if text.chars().count() > 60 {
        return Err(DashError::new("名前は60文字までにしてください。", "bad_input"));
    }
    Ok(text)
}

struct Row {
    id: i64,
    name: String,
    config: String,
    created_at: String,
    updated_at: String,
    revision: i64,
}

fn read_row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row { id: r.get("id")?, name: r.get("name")?, config: r.get("config")?, created_at: r.get("created_at")?,
             updated_at: r.get("updated_at")?, revision: r.get("revision")? })
}

fn to_json(row: &Row, with_config: bool) -> Value {
    let parsed: Option<Value> = serde_json::from_str(&row.config).ok();
    let mut out = Map::new();
    out.insert("id".into(), json!(row.id));
    out.insert("name".into(), json!(row.name));
    out.insert("created_at".into(), json!(row.created_at));
    out.insert("updated_at".into(), json!(row.updated_at));
    out.insert("revision".into(), json!(row.revision));
    if with_config {
        let cfg = normalize(&parsed.unwrap_or(Value::Null));
        let n = cfg["charts"].as_array().map(Vec::len).unwrap_or(0);
        out.insert("config".into(), cfg);
        out.insert("charts".into(), json!(n));
    } else {
        let n = parsed.as_ref().and_then(|p| p.get("charts")).and_then(Value::as_array).map(Vec::len).unwrap_or(0);
        out.insert("charts".into(), json!(n));
    }
    Value::Object(out)
}

// ----------------------------------------------------------------------
// 操作
// ----------------------------------------------------------------------
pub fn list_all(query: &str) -> R<Vec<Value>> {
    let rows = db(|con| {
        let mut st = con.prepare("SELECT * FROM dashboards ORDER BY updated_at DESC, id DESC")?;
        let rows = st.query_map([], read_row)?.collect::<rusqlite::Result<Vec<_>>>();
        rows
    })
    .map_err(sql_err)?;
    let q = query.trim().to_lowercase();
    Ok(rows.iter().filter(|r| q.is_empty() || r.name.to_lowercase().contains(&q)).map(|r| to_json(r, false)).collect())
}

pub fn get(id: i64) -> R<Value> {
    let row = db(|con| con.query_row("SELECT * FROM dashboards WHERE id = ?", [id], read_row).optional()).map_err(sql_err)?;
    row.map(|r| to_json(&r, true)).ok_or_else(|| DashError::new("そのダッシュボードはありません(消された可能性があります)。", "not_found"))
}

fn is_unique(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation)
}

pub fn create(name: Option<&Value>, config: &Value) -> R<Value> {
    let name = name_of(name)?;
    let stamp = now();
    let body = pyjson::dumps(&normalize(config));
    let new_id = db(|con| {
        con.execute("INSERT INTO dashboards(name, config, created_at, updated_at) VALUES(?,?,?,?)", params![name, body, stamp, stamp])?;
        Ok(con.last_insert_rowid())
    })
    .map_err(|e| if is_unique(&e) { DashError::new(format!("「{name}」という名前はもうあります。別の名前にするか、上書き保存してください。"), "duplicate_name") } else { sql_err(e) })?;
    get(new_id)
}

/// 上書き保存。revision が違えば保存しない(別の窓で先に保存されている)。
pub fn save(id: i64, config: &Value, revision: Option<i64>, name: Option<&Value>) -> R<Value> {
    let current = get(id)?;
    if let Some(rev) = revision {
        if Some(rev) != current["revision"].as_i64() {
            return Err(DashError::new(format!("「{}」は {} に別の画面で保存されています。読み直してからもう一度保存するか、「別名で保存」してください。",
                                              current["name"].as_str().unwrap_or(""), current["updated_at"].as_str().unwrap_or("")), "conflict"));
        }
    }
    let new_name = match name {
        Some(v) if !v.is_null() => name_of(Some(v))?,
        _ => current["name"].as_str().unwrap_or("").to_string(),
    };
    let body = pyjson::dumps(&normalize(config));
    let stamp = now();
    db(|con| con.execute("UPDATE dashboards SET name=?, config=?, updated_at=?, revision=revision+1 WHERE id=?", params![new_name, body, stamp, id]))
        .map_err(|e| if is_unique(&e) { DashError::new(format!("「{new_name}」という名前はもうあります。"), "duplicate_name") } else { sql_err(e) })?;
    get(id)
}

pub fn duplicate(id: i64, name: Option<&Value>) -> R<Value> {
    let src = get(id)?;
    let base = match name {
        Some(v) if pyval::truthy(v) => pyval::py_str(v).trim().to_string(),
        _ => format!("{} のコピー", src["name"].as_str().unwrap_or("")),
    };
    let taken: Vec<String> = list_all("")?.iter().filter_map(|d| d["name"].as_str().map(str::to_string)).collect();
    let mut candidate = base.clone();
    let mut n = 2;
    while taken.contains(&candidate) {
        candidate = format!("{base} ({n})");
        n += 1;
    }
    create(Some(&json!(candidate)), &src["config"])
}

pub fn delete(id: i64) -> R<()> {
    get(id)?;
    db(|con| con.execute("DELETE FROM dashboards WHERE id = ?", [id])).map_err(sql_err)?;
    Ok(())
}

pub fn find_by_name(name: &str) -> R<Option<Value>> {
    let row = db(|con| con.query_row("SELECT * FROM dashboards WHERE name = ?", [name], read_row).optional()).map_err(sql_err)?;
    Ok(row.map(|r| to_json(&r, true)))
}

/// 構成の指紋(Python 版と同じ: sort_keys で書いた JSON の SHA-256 の先頭16字)
pub fn fingerprint(config: &Value) -> String {
    let text = pyjson::dumps_sorted(&normalize(config));
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect::<String>()[..16].to_string()
}

/// 配布設定に入れる形(名前と構成だけ)
pub fn export_all() -> R<Vec<Value>> {
    let mut out = Vec::new();
    for d in list_all("")? {
        let id = d["id"].as_i64().unwrap_or(0);
        out.push(json!({"name": d["name"], "config": get(id)?["config"]}));
    }
    Ok(out)
}

pub fn last_opened() -> Option<i64> {
    db(|con| con.query_row("SELECT value FROM meta WHERE key='last_opened'", [], |r| r.get::<_, String>(0)).optional())
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse::<i64>().ok())
}

pub fn set_last_opened(id: Option<i64>) {
    let _ = db(|con| match id {
        None => con.execute("DELETE FROM meta WHERE key='last_opened'", []),
        Some(i) => con.execute("INSERT OR REPLACE INTO meta(key, value) VALUES('last_opened', ?)", [i.to_string()]),
    });
}

// ----------------------------------------------------------------------
// バックアップ(1日1回・7世代)。書き込み中でも壊れない SQLite のバックアップ機能で写す
// ----------------------------------------------------------------------
pub const BACKUP_KEEP: usize = 7;

pub fn backup_dir() -> PathBuf {
    app_config::local_dir("data").join("backup")
}

/// 今日の写しが無ければ作り、古いものを消す。写した先を返す(写すものが無い・今日はもう写した → None)。
/// 失敗しても起動は止めない(呼び出し側がログに残す)
pub fn backup_daily(today: chrono::NaiveDate) -> Result<Option<PathBuf>, String> {
    let src = path();
    if !src.is_file() {
        return Ok(None);
    }
    let dir = backup_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let target = dir.join(format!("dashboards_{}.sqlite3", today.format("%Y%m%d")));
    let made = if target.exists() {
        None
    } else {
        let tmp = dir.join(format!("dashboards_{}.sqlite3.tmp", today.format("%Y%m%d")));
        let _ = std::fs::remove_file(&tmp);
        {
            let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let from = Connection::open_with_flags(&src, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
            from.busy_timeout(Duration::from_secs(10)).map_err(|e| e.to_string())?;
            let mut to = Connection::open(&tmp).map_err(|e| e.to_string())?;
            let b = rusqlite::backup::Backup::new(&from, &mut to).map_err(|e| e.to_string())?;
            b.run_to_completion(64, Duration::from_millis(50), None).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
        Some(target)
    };
    // 古いものを消す(この形の名前のものだけ)
    let mut all: Vec<PathBuf> = std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).map(|n| n.starts_with("dashboards_") && n.ends_with(".sqlite3")).unwrap_or(false))
        .collect();
    all.sort();
    while all.len() > BACKUP_KEEP {
        let _ = std::fs::remove_file(all.remove(0));
    }
    Ok(made)
}
