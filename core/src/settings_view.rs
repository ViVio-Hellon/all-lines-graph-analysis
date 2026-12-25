//! 設定タブの中身を組み立てる所(Python 版 `settings_view.py` と同じ。画面は写すだけ、判断はここ)
//!
//! * 参照設定は「読みに行く先 / 書き出す先」に分け、「設定した値」と「実際に見る道」を両方出す。
//! * 欄ごとに保存する。保存は**送った欄だけ**を書く。
//! * 守る欄(読みに行く先)は管理者の鍵が要る。ログの出力パスは要らない。

use std::path::{Path, PathBuf};

use chrono::Local;
use serde_json::{json, Map, Value};

use crate::{agg_store, app_config, config, distribution, flash_report, line_target, logging, pyval, user_settings};

pub const GROUP_READ: &str = "読みに行く先";
pub const GROUP_WRITE: &str = "書き出す先";

pub struct PathSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub note: &'static str,
    pub empty_text: &'static str,
    pub protected: bool,
    pub is_file: bool,
}

pub const SPECS: [PathSpec; 8] = [
    PathSpec { key: config::KEY_AGG_ROOT, label: "集計データの大本", group: GROUP_READ,
               note: "日報管理ツールの「集計CSV・印刷用HTMLの出力パス」と同じフォルダを指します。決めるのは大本だけ ── <ライン>\\集計\\<yyyy.mm>\\<dd> はアプリがたどります。",
               empty_text: "空なら この端末の日報管理ツールの既定の出力先(NippouTool\\work)", protected: true, is_file: false },
    PathSpec { key: config::KEY_AGG_ROOT2, label: "集計データの大本(2つ目)", group: GROUP_READ,
               note: "日報管理ツールで「集計CSVの出力パス(2つ目)」を使っているときだけ。1つ目に無い日だけ、ここから拾います。",
               empty_text: "空なら見ない", protected: true, is_file: false },
    PathSpec { key: config::KEY_ACCESS_DIR, label: "共有の日報データの置き場所", group: GROUP_READ,
               note: "読み取り専用で読みます(書き込み・テーブルの変更はしません)。",
               empty_text: "空なら使わない", protected: true, is_file: false },
    PathSpec { key: config::KEY_ACCESS_DB_FILE, label: "共有の日報データのファイル名", group: GROUP_READ,
               note: "ふつうは決めなくて構いません。",
               empty_text: config::DEFAULT_ACCESS_DB_FILE, protected: true, is_file: true },
    PathSpec { key: config::KEY_LINE_TARGET_FILE, label: "ライン毎目標のCSV(45度線)", group: GROUP_READ,
               note: "生産枚数のグラフに目標の45度線を引くときに読みます(日報管理ツールと同じ ライン毎目標.csv)。ファイルを指しても、それが入っているフォルダを指してもかまいません。書き方は「L-1,120」を1行ずつ(目標は1日あたりの枚数)。",
               empty_text: "空なら 45度線を引かない", protected: false, is_file: false },
    PathSpec { key: config::KEY_FLASH_DIR, label: "ライン速報の置き場所", group: GROUP_READ,
               note: "日報管理ツールの「ライン速報の置き場所」と同じフォルダを指します。日報を保存するたびに <ライン>.json が書かれ、ダッシュボードの「ライン速報」に今の直・今日の枚数が出ます。",
               empty_text: "空なら ライン速報を出さない", protected: false, is_file: false },
    PathSpec { key: config::KEY_LOG_DIR, label: "ログの出力パス", group: GROUP_WRITE,
               note: "この下の all_lines_graph\\ に端末ごとのファイルで書きます。共有のフォルダにすると、どの端末のエラーも1か所で見られます。",
               empty_text: "空なら この端末の中(%LOCALAPPDATA%\\AllLinesGraph\\logs)", protected: false, is_file: false },
    PathSpec { key: config::KEY_EXPORT_DIR, label: "CSV・画像の書き出し先", group: GROUP_WRITE,
               note: "ダッシュボードの「CSVに出す」「画像で保存」はここの下の <yyyy.mm> フォルダへ書きます(ブラウザのダウンロードは使いません)。",
               empty_text: "空なら この端末の中(%LOCALAPPDATA%\\AllLinesGraph\\work)", protected: false, is_file: false },
];

pub fn spec(key: &str) -> Option<&'static PathSpec> {
    SPECS.iter().find(|s| s.key == key)
}

fn show(p: &Path) -> String {
    p.display().to_string()
}

fn exists(p: &Path) -> (bool, String) {
    match std::fs::metadata(p) {
        Ok(_) => (true, String::new()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, String::new()),
        Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => (false, String::new()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => (false, e.to_string()),
        Err(_) => (false, String::new()),
    }
}

fn target_of(key: &str) -> Option<PathBuf> {
    match key {
        config::KEY_AGG_ROOT => Some(config::agg_root()),
        config::KEY_AGG_ROOT2 => config::agg_root_2(),
        config::KEY_ACCESS_DIR => config::access_dir(),
        config::KEY_ACCESS_DB_FILE => config::access_db_path(),
        config::KEY_LINE_TARGET_FILE => config::line_target_path(),
        config::KEY_FLASH_DIR => config::flash_report_dir(),
        config::KEY_EXPORT_DIR => Some(config::export_dir()),
        _ => Some(config::log_dir()),
    }
}

fn view(spec: &PathSpec, current: &Map<String, Value>, came: &Map<String, Value>) -> Value {
    let raw = current.get(spec.key);
    let value = match raw {
        Some(Value::String(s)) => s.trim().to_string(),
        _ => String::new(),
    };
    let mut v = Map::new();
    v.insert("key".into(), json!(spec.key));
    v.insert("label".into(), json!(spec.label));
    v.insert("group".into(), json!(spec.group));
    v.insert("note".into(), json!(spec.note));
    v.insert("empty_text".into(), json!(spec.empty_text));
    v.insert("protected".into(), json!(spec.protected));
    v.insert("is_file".into(), json!(spec.is_file));
    v.insert("value".into(), json!(value));
    v.insert("resolved".into(), json!(""));
    v.insert("is_default".into(), json!(value.is_empty()));
    v.insert("from_dist".into(), json!(!value.is_empty() && came.get(spec.key) == raw));
    v.insert("is_relative".into(), json!(config::is_relative_setting(&value)));
    v.insert("off".into(), json!(false));
    v.insert("exists".into(), json!(false));
    v.insert("found_text".into(), json!(""));
    v.insert("missing_text".into(), json!(""));
    v.insert("error".into(), json!(""));
    v.insert("checked_at".into(), json!(Local::now().format("%H:%M:%S").to_string()));
    v.insert("extra".into(), json!({}));
    let Some(target) = target_of(spec.key) else {
        v.insert("off".into(), json!(true));
        let resolved = if spec.key == config::KEY_ACCESS_DB_FILE {
            format!("(置き場所が空なので使っていません){}", config::access_db_filename())
        } else {
            "(使っていません)".into()
        };
        v.insert("resolved".into(), json!(resolved));
        return Value::Object(v);
    };
    v.insert("resolved".into(), json!(show(&target)));
    let (ex, err) = exists(&target);
    v.insert("exists".into(), json!(ex));
    v.insert("error".into(), json!(err));
    let (found, missing) = if spec.is_file { ("このファイルがあります", "このファイルがありません") } else { ("このフォルダがあります", "このフォルダがありません") };
    v.insert("found_text".into(), json!(found));
    v.insert("missing_text".into(), json!(missing));
    if (spec.key == config::KEY_LOG_DIR || spec.key == config::KEY_EXPORT_DIR) && !ex {
        v.insert("missing_text".into(), json!("このフォルダがありません(初めて書くときに作ります)"));
    }
    if spec.key == config::KEY_LINE_TARGET_FILE {
        let csv_path = line_target::resolve(Some(&target)).unwrap();
        v.insert("resolved".into(), json!(show(&csv_path)));
        let (ex2, err2) = exists(&csv_path);
        v.insert("exists".into(), json!(ex2));
        v.insert("error".into(), json!(err2));
        v.insert("found_text".into(), json!("このファイルがあります"));
        v.insert("missing_text".into(), json!("このファイルがありません"));
        if ex2 {
            let t = line_target::load(Some(&target));
            v.insert("extra".into(), json!({"targets": t.to_json(&agg_store::lines(&config::agg_roots()))}));
        }
    }
    if spec.key == config::KEY_FLASH_DIR && ex {
        let got = flash_report::read_all(Some(&target), None, None);
        let items = got["items"].as_array().cloned().unwrap_or_default();
        let lines: Vec<String> = items.iter().map(|i| format!("{}({} {})", pyval::py_str(&i["line"]),
            i.get("date").map(pyval::py_str).unwrap_or_default(), i.get("shift").map(pyval::py_str).unwrap_or_default())).collect();
        let errors: Vec<String> = items.iter().filter(|i| pyval::truthy(&i["error"])).map(|i| {
            let name = Path::new(i["file"].as_str().unwrap_or("")).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            format!("{}: {}", name, pyval::py_str(&i["error"]))
        }).collect();
        v.insert("extra".into(), json!({"flash": {"count": items.len(), "lines": lines, "errors": errors}}));
        if items.is_empty() {
            v.insert("found_text".into(), json!("フォルダはありますが、まだ速報のファイルがありません(日報を保存すると書かれます)"));
        }
    }
    if (spec.key == config::KEY_AGG_ROOT || spec.key == config::KEY_AGG_ROOT2) && ex {
        let scan = agg_store::scan_root(&target, true);
        let level = scan["level"].as_str().unwrap_or("");
        let base = match level {
            "大本" => target.clone(),
            "ライン" => target.parent().map(Path::to_path_buf).unwrap_or(target.clone()),
            _ => target.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or(target.clone()),
        };
        let first_line = scan["lines"].as_array().and_then(|l| l.first()).and_then(|r| r["line"].as_str()).unwrap_or("<ライン>").to_string();
        let has_error = pyval::truthy(&scan["error"]);
        v.insert("extra".into(), json!({"scan": scan, "example": agg_store::example_path(&base, &first_line, None)}));
        if has_error {
            v.insert("found_text".into(), json!("フォルダはありますが、集計データが見つかりません"));
        }
    }
    Value::Object(v)
}

pub fn paths_state() -> Value {
    let current = user_settings::load();
    let came = match current.get(distribution::KEY_FROM_DIST) {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let rows: Vec<Value> = SPECS.iter().map(|s| view(s, &current, &came)).collect();
    let groups: Vec<Value> = [GROUP_READ, GROUP_WRITE]
        .iter()
        .map(|g| json!({"label": g, "rows": rows.iter().filter(|r| r["group"] == *g).cloned().collect::<Vec<_>>()}))
        .collect();
    json!({"groups": groups, "problem": user_settings::last_problem()})
}

pub struct SaveResult {
    pub ok: bool,
    pub message: String,
    pub reason: String,
    pub saved: Vec<String>,
}

impl SaveResult {
    fn no(message: impl Into<String>, reason: &str) -> Self {
        SaveResult { ok: false, message: message.into(), reason: reason.into(), saved: Vec::new() }
    }
    pub fn to_json(&self) -> Value {
        json!({"ok": self.ok, "message": self.message, "reason": self.reason, "saved": self.saved})
    }
}

/// `before.get(k) or None`
fn or_none(v: Option<&Value>) -> Option<Value> {
    v.filter(|x| pyval::truthy(x)).cloned()
}

/// 送った欄だけ保存する。守る欄は鍵が要る。空は「既定に戻す」。
pub fn save_paths(values: &Map<String, Value>, admin: bool) -> SaveResult {
    let unknown: Vec<&str> = values.keys().filter(|k| spec(k).is_none()).map(String::as_str).collect();
    if !unknown.is_empty() {
        return SaveResult::no(format!("知らない欄です: {}", unknown.join(", ")), "bad_input");
    }
    let locked: Vec<&str> = values.keys().filter_map(|k| spec(k)).filter(|s| s.protected && !admin).map(|s| s.label).collect();
    if !locked.is_empty() {
        return SaveResult::no(format!("「{}」を変えるには、面の上の鍵を開けてください(管理者パスワード)。", locked.join("・")), "need_password");
    }
    let mut cleaned: Vec<(String, Option<String>)> = Vec::new();
    for (key, raw) in values {
        let text = if pyval::truthy(raw) { pyval::py_str(raw) } else { String::new() };
        let text = user_settings::clean_text(&text);
        if !text.is_empty() && spec(key).unwrap().is_file && (text.contains('\\') || text.contains('/')) {
            return SaveResult::no("ファイル名の欄には名前だけを書いてください(フォルダは置き場所の欄へ)。", "bad_input");
        }
        cleaned.push((key.clone(), if text.is_empty() { None } else { Some(text) }));
    }
    let before = match user_settings::load_checked() {
        Ok(b) => b,
        Err(e) => return SaveResult::no(format!("この端末の設定ファイルを読めないので保存しませんでした: {e}"), "settings_unreadable"),
    };
    let pairs: Vec<(&str, Value)> = cleaned.iter().map(|(k, v)| (k.as_str(), v.clone().map(Value::String).unwrap_or(Value::Null))).collect();
    if !user_settings::save_many(&pairs) {
        return SaveResult::no(format!("保存できませんでした: {}", user_settings::last_problem()), "failed");
    }
    let differs = |k: &str, v: &Option<String>| or_none(before.get(k)) != v.clone().map(Value::String);
    let changed: Vec<String> = cleaned.iter().filter(|(k, v)| differs(k, v)).map(|(k, _)| spec(k).unwrap().label.to_string()).collect();
    if cleaned.iter().any(|(k, _)| k == config::KEY_LOG_DIR) {
        logging::redirect();
    }
    for (k, v) in &cleaned {
        if differs(k, v) {
            logging::note(&format!("参照設定を変えました: {} = {}", spec(k).unwrap().label, v.clone().unwrap_or_else(|| "(既定)".into())), "参照設定を変えた");
        }
    }
    SaveResult { ok: true, message: if changed.is_empty() { "変わっていません(同じ値です)".into() } else { "保存しました".into() }, reason: String::new(), saved: changed }
}

// ----------------------------------------------------------------------
// フォルダを選ぶ窓
// ----------------------------------------------------------------------
pub const MAX_ENTRIES: usize = 300;

pub fn drives() -> Vec<Value> {
    if !cfg!(windows) {
        return vec![json!({"name": "/", "path": "/"})];
    }
    ('A'..='Z')
        .filter(|l| Path::new(&format!("{l}:\\")).is_dir())
        .map(|l| json!({"name": format!("{l}:"), "path": format!("{l}:\\")}))
        .collect()
}

fn crumbs(target: &Path) -> Vec<Value> {
    let parts: Vec<String> = target.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let mut out = Vec::new();
    let mut acc = PathBuf::new();
    for p in &parts {
        acc.push(p);
        let trimmed = p.trim_end_matches(['\\', '/']);
        let name = if trimmed.is_empty() { p.clone() } else { trimmed.to_string() };
        out.push(json!({"name": name, "path": show(&acc)}));
    }
    out
}

/// Windows では Rust の部品は「C:」と「\」に分かれる。Python の parts(「C:\」)と同じに寄せる。
fn crumbs_py(target: &Path) -> Vec<Value> {
    if !cfg!(windows) {
        return crumbs(target);
    }
    use std::path::Component;
    let mut parts: Vec<String> = Vec::new();
    for c in target.components() {
        match c {
            Component::RootDir if !parts.is_empty() => {
                let last = parts.last_mut().unwrap();
                last.push('\\');
            }
            other => parts.push(other.as_os_str().to_string_lossy().into_owned()),
        }
    }
    let mut out = Vec::new();
    let mut acc = PathBuf::new();
    for p in &parts {
        acc.push(p);
        let trimmed = p.trim_end_matches(['\\', '/']);
        let name = if trimmed.is_empty() { p.clone() } else { trimmed.to_string() };
        out.push(json!({"name": name, "path": show(&acc)}));
    }
    out
}

/// フォルダの中(フォルダ名と、集計CSV・DBらしいファイル名だけ)。中身は返さない。
pub fn browse(text: &str) -> Value {
    let raw = text.trim().trim_matches('"');
    let target = if raw.is_empty() {
        app_config::app_root()
    } else {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        let expanded = if raw == "~" || raw.starts_with("~/") || raw.starts_with("~\\") {
            match home {
                Some(h) => PathBuf::from(h).join(raw[1..].trim_start_matches(['/', '\\'])),
                None => PathBuf::from(raw),
            }
        } else {
            PathBuf::from(raw)
        };
        config::norm(&expanded)
    };
    let mut view = Map::new();
    view.insert("path".into(), json!(show(&target)));
    view.insert("exists".into(), json!(false));
    view.insert("parent".into(), json!(""));
    view.insert("dirs".into(), json!([]));
    view.insert("files".into(), json!([]));
    view.insert("truncated".into(), json!(false));
    view.insert("error".into(), json!(""));
    view.insert("crumbs".into(), json!(crumbs_py(&target)));
    view.insert("drives".into(), json!(drives()));
    let parent = target.parent().map(|p| if p.as_os_str().is_empty() { PathBuf::from(".") } else { p.to_path_buf() });
    let parent_text = match parent {
        Some(p) if p != target => show(&p),
        _ => String::new(),
    };
    // Python: Path("a").parent == Path(".") → "." / Path(".").parent == "." → ""
    let parent_text = if show(&target) == "." { String::new() } else { parent_text };
    view.insert("parent".into(), json!(parent_text));
    let is_dir = target.is_dir();
    view.insert("exists".into(), json!(is_dir));
    if !is_dir {
        view.insert("error".into(), json!("フォルダがありません"));
        return Value::Object(view);
    }
    let mut entries: Vec<PathBuf> = match std::fs::read_dir(&target) {
        Ok(rd) => rd.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(e) => {
            view.insert("error".into(), json!(e.to_string()));
            return Value::Object(view);
        }
    };
    let name_of = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    entries.sort_by_key(|p| name_of(p).to_lowercase());
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let mut truncated = false;
    for e in &entries {
        if dirs.len() + files.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        if e.is_dir() {
            dirs.push(name_of(e));
        } else {
            let ext = e.extension().map(|x| format!(".{}", x.to_string_lossy().to_lowercase())).unwrap_or_default();
            if [".csv", ".sqlite3", ".sqlite", ".db", ".accdb"].contains(&ext.as_str()) {
                files.push(name_of(e));
            }
        }
    }
    view.insert("dirs".into(), json!(dirs));
    view.insert("files".into(), json!(files));
    view.insert("truncated".into(), json!(truncated));
    let scan = agg_store::scan_root(&target, false);
    view.insert("agg_level".into(), scan["level"].clone());
    let lines: Vec<Value> = scan["lines"].as_array().map(|l| l.iter().map(|r| r["line"].clone()).collect()).unwrap_or_default();
    view.insert("agg_lines".into(), Value::Array(lines));
    Value::Object(view)
}

pub fn full_state(admin: bool) -> Value {
    json!({
        "app": {"name": app_config::DISPLAY_NAME, "version": app_config::VERSION,
                "terminal": app_config::terminal_name(), "root": show(&app_config::app_root()),
                "local": show(&app_config::local_root()),
                "settings_file": show(&user_settings::path())},
        "admin": admin,
        "paths": paths_state(),
        "distribution": distribution::summary(),
        "log": logging::status(),
    })
}
