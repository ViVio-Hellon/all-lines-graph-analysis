//! ログ出力(Python 版 `logging_setup.py` と同じ置き場所・名前・中身)
//!
//! * 書き先は設定の「ログの出力パス」。決めていなければこの端末の `logs`。
//! * 設定の先に**書けなければこの端末へ書く**(理由は覚えて設定画面に出す)。
//! * 動いた記録: `時刻\tLEVEL\t名前\t文`(5MBで回す。.log.1〜.log.5)
//! * 出来事: WARNING 以上と操作(`note`)を、日ごと・端末ごとの JSONL に書く(半年残す)。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use chrono::{Duration, Local, NaiveDate, NaiveDateTime};
use serde_json::{json, Map, Value};

use crate::{app_config, config, log_names, pyjson};

pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
pub const BACKUPS: u32 = 5;
pub const KEEP_DAYS: i64 = 180;
pub const LOGGER: &str = app_config::TOOL_ID;

#[derive(Default)]
struct State {
    path: Option<PathBuf>,
    dir: Option<PathBuf>,
    problem: String,
    launch: Option<PathBuf>,
}

static STATE: Mutex<State> = Mutex::new(State { path: None, dir: None, problem: String::new(), launch: None });
static WRITE: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Info,
    Warning,
    Error,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Warning => "WARNING",
            Level::Error => "ERROR",
        }
    }
}

/// `all_lines_graph` / `all_lines_graph.<部品>`
pub fn logger_name(component: &str) -> String {
    if component.is_empty() { LOGGER.to_string() } else { format!("{LOGGER}.{component}") }
}

fn usable(wanted: &Path, problem: &mut String) -> PathBuf {
    let probe = wanted.join(format!(".{}_write_check", app_config::TOOL_ID));
    let ok = std::fs::create_dir_all(wanted).and_then(|_| std::fs::write(&probe, b"")).and_then(|_| std::fs::remove_file(&probe));
    match ok {
        Ok(()) => {
            problem.clear();
            wanted.to_path_buf()
        }
        Err(e) => {
            let fallback = log_names::tool_dir(&config::default_log_dir());
            *problem = format!("{} に書けません({})", wanted.display(), e);
            let _ = std::fs::create_dir_all(&fallback);
            fallback
        }
    }
}

/// ログを組む。何度呼んでもよい(書き先が変わったときだけ移る)。
pub fn init(log_dir: Option<&Path>) {
    let wanted = log_dir.map(Path::to_path_buf).unwrap_or_else(config::log_dir);
    let problem_text;
    {
        let mut st = STATE.lock().unwrap();
        let mut problem = String::new();
        let folder = usable(&log_names::tool_dir(&wanted), &mut problem);
        st.path = Some(folder.join(log_names::text_log_name(&app_config::terminal_name())));
        st.dir = Some(folder);
        st.problem = problem.clone();
        problem_text = problem;
    }
    if !problem_text.is_empty() {
        log(Level::Warning, "", &format!("ログの出力パスに書けないので、この端末へ書きます: {problem_text}"), None);
    }
}

fn asctime(now: NaiveDateTime) -> String {
    format!("{},{:03}", now.format("%Y-%m-%d %H:%M:%S"), now.and_utc().timestamp_subsec_millis())
}

fn rotate(path: &Path) {
    for i in (1..BACKUPS).rev() {
        let from = PathBuf::from(format!("{}.{}", path.display(), i));
        let to = PathBuf::from(format!("{}.{}", path.display(), i + 1));
        if from.exists() {
            let _ = std::fs::rename(&from, &to);
        }
    }
    let _ = std::fs::rename(path, PathBuf::from(format!("{}.1", path.display())));
}

fn append(path: &Path, line: &str, max: u64) {
    let _g = WRITE.lock().unwrap();
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() + line.len() as u64 >= max {
            rotate(path);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(pyjson::newlines(line).as_bytes());
    }
}

/// 1行書く。WARNING 以上と、`label` の付いた操作は出来事にも残す。
pub fn log(level: Level, component: &str, message: &str, label: Option<&str>) {
    let now = Local::now().naive_local();
    let name = logger_name(component);
    let (path, dir) = {
        let st = STATE.lock().unwrap();
        (st.path.clone(), st.dir.clone())
    };
    if let Some(p) = &path {
        append(p, &format!("{}\t{}\t{}\t{}\n", asctime(now), level.name(), name, message), MAX_BYTES);
    }
    if level >= Level::Warning || label.is_some() {
        if let Some(d) = dir {
            let terminal = app_config::terminal_name();
            let mut row = Map::new();
            row.insert("at".into(), json!(now.format("%Y-%m-%d %H:%M:%S").to_string()));
            row.insert("level".into(), json!(if level >= Level::Warning { level.name() } else { "操作" }));
            row.insert("terminal".into(), json!(terminal));
            row.insert("where".into(), json!(name));
            row.insert("message".into(), json!(message));
            if let Some(l) = label {
                row.insert("label".into(), json!(l));
            }
            let file = d.join(log_names::event_name(now.date(), &terminal));
            append(&file, &(pyjson::dumps(&Value::Object(row)) + "\n"), u64::MAX);
        }
    }
}

pub fn info(component: &str, message: &str) {
    log(Level::Info, component, message, None);
}
pub fn warning(component: &str, message: &str) {
    log(Level::Warning, component, message, None);
}
pub fn error(component: &str, message: &str) {
    log(Level::Error, component, message, None);
}

/// **操作**を出来事にも残す(設定を変えた・配布設定を書き出した など)
pub fn note(message: &str, label: &str) {
    log(Level::Info, "操作", message, Some(if label.is_empty() { "操作" } else { label }));
}

/// 設定の「ログの出力パス」へ書き先を移す
pub fn redirect() -> Value {
    let before = STATE.lock().unwrap().path.clone();
    init(None);
    let after = STATE.lock().unwrap().path.clone();
    if before != after {
        let show = |p: &Option<PathBuf>| p.as_ref().map(|x| x.display().to_string()).unwrap_or_else(|| "None".into());
        note(&format!("ログの書き先を移しました: {} → {}", show(&before), show(&after)), "ログの出力パスを変えた");
    }
    status()
}

pub fn status() -> Value {
    let st = STATE.lock().unwrap();
    let show = |p: &Option<PathBuf>| p.as_ref().map(|x| x.display().to_string()).unwrap_or_default();
    json!({"path": show(&st.path), "dir": show(&st.dir), "problem": st.problem,
           "configured": config::log_dir().display().to_string(),
           "fallback": config::default_log_dir().display().to_string()})
}

/// 取得にかかった時間と条件を1行で残す(要件定義 8 のログ)
pub struct Timed {
    what: String,
    lines: Vec<String>,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    began: Instant,
    pub info: Vec<(String, String)>,
}

impl Timed {
    pub fn new(what: &str, lines: &[String], start: Option<NaiveDate>, end: Option<NaiveDate>) -> Self {
        Timed { what: what.into(), lines: lines.to_vec(), start, end, began: Instant::now(), info: Vec::new() }
    }
    fn cond(&self) -> (String, String, String) {
        let l = if self.lines.is_empty() { "-".into() } else { self.lines.join(",") };
        let d = |x: Option<NaiveDate>| x.map(|v| v.to_string()).unwrap_or_else(|| "-".into());
        (l, d(self.start), d(self.end))
    }
    pub fn done(self) {
        let (l, s, e) = self.cond();
        let extra: Vec<String> = self.info.iter().map(|(k, v)| format!("{k}={v}")).collect();
        info("取得", &format!("{} {:.3}秒 ライン={} 期間={}〜{} {}", self.what, self.began.elapsed().as_secs_f64(), l, s, e, extra.join(" ")));
    }
    pub fn failed(self, err: &str) {
        let (l, s, e) = self.cond();
        error("取得", &format!("{} に失敗(ライン {} / 期間 {}〜{}): {}", self.what, l, s, e, err));
    }
}

// ----------------------------------------------------------------------
// 読む(設定画面のログの面)
// ----------------------------------------------------------------------
fn read_folders() -> Vec<PathBuf> {
    let mut out = vec![log_names::tool_dir(&config::log_dir())];
    let fb = log_names::tool_dir(&config::default_log_dir());
    if !out.contains(&fb) {
        out.push(fb);
    }
    out
}

fn event_files(folder: &Path, first: NaiveDate, last: NaiveDate) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut names: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    names.sort();
    names
        .into_iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(log_names::event_parts)
                .map(|(d, _)| first <= d && d <= last)
                .unwrap_or(false)
        })
        .collect()
}

/// 期間の出来事(新しい順)。全端末ぶん。壊れた行は飛ばす。
pub fn events(start: NaiveDate, end: NaiveDate, terminal: &str, query: &str, level: &str, limit: usize) -> Value {
    let mut rows: Vec<Map<String, Value>> = Vec::new();
    let mut terminals = std::collections::BTreeSet::new();
    for folder in read_folders() {
        for path in event_files(&folder, start, end) {
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n").replace('\r', "\n");
            for line in text.split('\n') {
                let Ok(Value::Object(row)) = serde_json::from_str::<Value>(line) else { continue };
                let t = row.get("terminal").map(|v| if v.is_null() { "None".to_string() } else { value_str(v) }).unwrap_or_default();
                terminals.insert(t.clone());
                if !terminal.is_empty() && row.get("terminal").and_then(Value::as_str) != Some(terminal) {
                    continue;
                }
                if !level.is_empty() && row.get("level").and_then(Value::as_str) != Some(level) {
                    continue;
                }
                if !query.is_empty() && !pyjson::dumps(&Value::Object(row.clone())).contains(query) {
                    continue;
                }
                rows.push(row);
            }
        }
    }
    rows.sort_by(|a, b| {
        let ka = a.get("at").map(value_str).unwrap_or_default();
        let kb = b.get("at").map(value_str).unwrap_or_default();
        kb.cmp(&ka)
    });
    let total = rows.len();
    let truncated = total > limit;
    rows.truncate(limit);
    let terms: Vec<String> = terminals.into_iter().filter(|t| !t.is_empty()).collect();
    json!({"rows": rows, "total": total, "truncated": truncated, "terminals": terms})
}

fn value_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// この端末の動いた記録の終わりのほう
pub fn tail(lines: i64) -> Value {
    let path = STATE.lock().unwrap().path.clone();
    let Some(path) = path else { return json!({"path": "", "lines": []}) };
    match std::fs::read(&path) {
        Ok(bytes) => {
            // Python のテキストの読み方と同じ(\r\n・\r は \n とみなす)
            let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n").replace('\r', "\n");
            let all: Vec<&str> = text.split_inclusive('\n').collect();
            let n = lines.clamp(1, 2000) as usize;
            let picked: Vec<String> = all[all.len().saturating_sub(n)..].iter().map(|l| l.trim_end_matches('\n').to_string()).collect();
            json!({"path": path.display().to_string(), "lines": picked})
        }
        Err(e) => json!({"path": path.display().to_string(), "lines": [], "error": e.to_string()}),
    }
}

/// 半年より古い出来事を消す(この端末が書いたものだけ)
pub fn prune_events(today: Option<NaiveDate>) -> usize {
    let today = today.unwrap_or_else(|| Local::now().date_naive());
    let mine = log_names::safe(&app_config::terminal_name());
    let limit = today - Duration::days(KEEP_DAYS);
    let mut removed = 0;
    let first = NaiveDate::from_ymd_opt(1900, 1, 1).unwrap();
    for folder in read_folders() {
        for path in event_files(&folder, first, limit - Duration::days(1)) {
            let mine_file = path.file_name().and_then(|n| n.to_str()).and_then(log_names::event_parts).map(|(_, t)| t == mine).unwrap_or(false);
            if mine_file && std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

// ----------------------------------------------------------------------
// 起動の記録(業務ログとは別のファイル)
// ----------------------------------------------------------------------
pub fn launch(level: Level, message: &str) {
    let path = {
        let mut st = STATE.lock().unwrap();
        if st.launch.is_none() {
            let name = log_names::launch_log_name(&app_config::terminal_name());
            for base in [config::log_dir(), config::default_log_dir()] {
                let folder = log_names::tool_dir(&base);
                if std::fs::create_dir_all(&folder).is_ok() && OpenOptions::new().create(true).append(true).open(folder.join(&name)).is_ok() {
                    st.launch = Some(folder.join(&name));
                    break;
                }
            }
        }
        st.launch.clone()
    };
    if let Some(p) = path {
        let now = Local::now().naive_local();
        append(&p, &format!("{}\t{}\t{}.launch\t{}\n", asctime(now), level.name(), LOGGER, message), 1024 * 1024);
    }
}
