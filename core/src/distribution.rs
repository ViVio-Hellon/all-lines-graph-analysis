//! 配布設定(Python 版 `distribution.py` と同じフォルダ・同じファイル・同じ決まり)
//!
//! ```text
//! <起動用のファイルと同じ階層>\配布設定\
//!   設定.json            format 1 / app / created_at / created_on / version / labels / settings
//!   ダッシュボード.json   {format, app, dashboards: [{name, config}]}
//!   はじめに読む.txt      (BOM付きUTF-8)
//! ```
//! * 起動時: **この端末で決めていないものだけ**読む。配布から来たままの値は配り直しで置き換える。
//! * 「読み込み直す」: この端末で決めた値も上書き。
//! * ダッシュボードは名前で突き合わせ、指紋で「配布から取り込んだまま」かを見分ける。

use std::path::{Path, PathBuf};

use chrono::Local;
use serde_json::{json, Map, Value};

use crate::{admin_password, app_config, config, dash_store, logging, pyjson, user_settings};

pub const DIR_NAME: &str = "配布設定";
pub const DASH_FILE: &str = "ダッシュボード.json";
pub const ITEM_DASHBOARDS: &str = "dashboards";
pub const KEY_DASH_FROM: &str = "distribution_dashboards";
pub const SETTINGS_NAME: &str = "設定.json";
pub const README_NAME: &str = "はじめに読む.txt";
pub const LAUNCHERS: [&str; 2] = ["Start.vbs", "start.bat"];
pub const FORMAT: i64 = 1;
pub const APP_KEY: &str = "app";
pub const KEY_APPLIED: &str = "distribution_applied";
pub const KEY_FROM_DIST: &str = "distribution_values";
pub const ENV_DIST_DIR: &str = "ALG_DIST_DIR";

pub const REFUSE_NEED_PASSWORD: &str = "need_password";
pub const REFUSE_BAD_INPUT: &str = "bad_input";
pub const REFUSE_FAILED: &str = "failed";
pub const REFUSE_NOTHING: &str = "nothing";
pub const REFUSE_UNREADABLE: &str = "settings_unreadable";

pub struct Item {
    pub key: &'static str,
    pub label: &'static str,
    pub default: bool,
}

pub const ITEMS: [Item; 10] = [
    Item { key: config::KEY_AGG_ROOT, label: "集計データの大本", default: true },
    Item { key: config::KEY_AGG_ROOT2, label: "集計データの大本(2つ目)", default: true },
    Item { key: config::KEY_ACCESS_DIR, label: "共有の日報データの置き場所", default: true },
    Item { key: config::KEY_ACCESS_DB_FILE, label: "共有の日報データのファイル名", default: true },
    Item { key: config::KEY_LINE_TARGET_FILE, label: "ライン毎目標のCSV", default: true },
    Item { key: config::KEY_FLASH_DIR, label: "ライン速報の置き場所", default: true },
    Item { key: config::KEY_LOG_DIR, label: "ログの出力パス", default: true },
    Item { key: config::KEY_EXPORT_DIR, label: "CSV・画像の書き出し先", default: true },
    Item { key: config::KEY_ADMIN_PASSWORD, label: "管理者パスワード", default: true },
    Item { key: ITEM_DASHBOARDS, label: "ダッシュボード(この端末に保存したもの全部)", default: true },
];

pub fn item(key: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|i| i.key == key)
}

fn is_setting_key(key: &str) -> bool {
    key != ITEM_DASHBOARDS && item(key).is_some()
}

/// `配布設定\`。起動用のファイルと同じ階層。検証用に ALG_DIST_DIR で差し替え。
pub fn folder() -> PathBuf {
    match std::env::var(ENV_DIST_DIR) {
        Ok(v) if !v.trim().is_empty() => PathBuf::from(v.trim()),
        _ => app_config::app_root().join(DIR_NAME),
    }
}

pub fn settings_path(base: Option<&Path>) -> PathBuf {
    base.map(Path::to_path_buf).unwrap_or_else(folder).join(SETTINGS_NAME)
}

pub struct Bundle {
    pub settings: Map<String, Value>,
    pub dashboards: Vec<Value>,
    pub created_at: String,
    pub created_on: String,
    pub version: String,
    pub file: Option<PathBuf>,
}

/// 結果(Python の Result.to_dict と同じ鍵)
#[derive(Default, Debug, Clone)]
pub struct Outcome {
    pub ok: bool,
    pub message: String,
    pub reason: String,
    pub applied: Vec<String>,
    pub kept: Vec<String>,
    pub error: String,
}

impl Outcome {
    fn ok() -> Self {
        Outcome { ok: true, ..Default::default() }
    }
    fn refuse(message: impl Into<String>, reason: &str) -> Self {
        Outcome { ok: false, message: message.into(), reason: reason.into(), ..Default::default() }
    }
    pub fn to_json(&self) -> Value {
        json!({"ok": self.ok, "message": self.message, "reason": self.reason, "applied": self.applied,
               "kept": self.kept, "error": self.error})
    }
}

fn clean(raw: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(Value::Object(m)) = raw {
        for (k, v) in m {
            if is_setting_key(k) && user_settings::is_set(Some(v)) {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    out
}

fn read_json(path: &Path) -> Result<Option<Value>, String> {
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
        Ok(bytes) => {
            let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            serde_json::from_str(text).map(Some).map_err(|e| e.to_string())
        }
    }
}

fn str_of(v: Option<&Value>) -> String {
    match v {
        None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) => "None".into(),
        Some(other) => crate::pyval::py_str(other),
    }
}

/// (中身, 読めなかった理由)。無ければ (None, "")。
pub fn read() -> (Option<Bundle>, String) {
    let path = settings_path(None);
    let data = match read_json(&path) {
        Ok(None) => return (None, String::new()),
        Err(e) => return (None, format!("配布設定を読めません({}): {}", path.display(), e)),
        Ok(Some(d)) => d,
    };
    let Value::Object(data) = data else {
        return (None, format!("配布設定の形が違います({})", path.display()));
    };
    if data.get("format").and_then(Value::as_i64) != Some(FORMAT) || data.get("format").map(|v| v.is_boolean()).unwrap_or(false) {
        let shown = data.get("format").map(crate::pyval::py_str).unwrap_or_else(|| "None".into());
        return (None, format!("配布設定の版が違います({}: format={})", path.display(), shown));
    }
    match data.get(APP_KEY) {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s == app_config::APP_ID => {}
        Some(other) => {
            return (None, format!("別のアプリの配布設定です({}: {})。{}の設定画面で書き出し直してください",
                                  path.display(), crate::pyval::py_str(other), app_config::DISPLAY_NAME));
        }
    }
    let dash_path = path.parent().unwrap_or(Path::new(".")).join(DASH_FILE);
    let mut dashboards = Vec::new();
    match read_json(&dash_path) {
        Ok(None) => {}
        Err(e) => return (None, format!("配布設定のダッシュボードを読めません({}): {}", dash_path.display(), e)),
        Ok(Some(raw)) => {
            if let Some(Value::Array(list)) = raw.get("dashboards") {
                for d in list {
                    let named = d.get("name").map(|n| crate::pyval::truthy(n) && !crate::pyval::py_str(n).trim().is_empty()).unwrap_or(false);
                    if named && d.get("config").map(Value::is_object).unwrap_or(false) {
                        dashboards.push(d.clone());
                    }
                }
            }
        }
    }
    let bundle = Bundle {
        settings: clean(data.get("settings")),
        dashboards,
        created_at: str_of(data.get("created_at")),
        created_on: str_of(data.get("created_on")),
        version: str_of(data.get("version")),
        file: Some(path),
    };
    (Some(bundle), String::new())
}

fn show(key: &str, value: &Value) -> String {
    if key == config::KEY_ADMIN_PASSWORD {
        return "(撹拌した値。伏せます)".into();
    }
    crate::pyval::py_str(value)
}

fn dash_name(d: &Value) -> String {
    d.get("name").map(crate::pyval::py_str).unwrap_or_default()
}

pub fn contents(settings: &Map<String, Value>, dashboards: &[Value]) -> Vec<Value> {
    let mut rows: Vec<Value> = ITEMS
        .iter()
        .filter_map(|i| settings.get(i.key).map(|v| json!({"key": i.key, "label": i.label, "value": show(i.key, v)})))
        .collect();
    if !dashboards.is_empty() {
        let names: Vec<String> = dashboards.iter().map(dash_name).collect();
        rows.push(json!({"key": ITEM_DASHBOARDS, "label": "ダッシュボード",
                         "value": format!("{}件({})", dashboards.len(), names.join("・"))}));
    }
    rows
}

fn now() -> String {
    Local::now().format("%Y-%m-%d %H:%M").to_string()
}

fn from_distribution(current: &Map<String, Value>) -> Map<String, Value> {
    match current.get(KEY_FROM_DIST) {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

/// 設定画面に出す、いまの配布設定と、この端末での読み込みの様子
pub fn summary() -> Value {
    let (bundle, error) = read();
    let current = user_settings::load();
    let came = from_distribution(&current);
    let mut applied: Vec<String> = ITEMS
        .iter()
        .filter(|i| came.contains_key(i.key) && current.get(i.key) == came.get(i.key))
        .map(|i| i.label.to_string())
        .collect();
    let mut kept = Vec::new();
    if let Some(b) = &bundle {
        for i in ITEMS.iter() {
            if let Some(new) = b.settings.get(i.key) {
                if !came.contains_key(i.key) {
                    let mine = current.get(i.key);
                    if user_settings::is_set(mine) && mine != Some(new) {
                        kept.push(i.label.to_string());
                    }
                }
            }
        }
    }
    let mut items = Vec::new();
    for i in ITEMS.iter() {
        if i.key == ITEM_DASHBOARDS {
            let local = dash_store::list_all("").unwrap_or_default();
            let value = if local.is_empty() { String::new() } else {
                format!("{}件({})", local.len(), local.iter().map(dash_name).collect::<Vec<_>>().join("・"))
            };
            items.push(json!({"key": i.key, "label": i.label, "default": i.default, "value": value}));
            continue;
        }
        let value = current.get(i.key);
        let shown = if user_settings::is_set(value) { show(i.key, value.unwrap()) } else { String::new() };
        items.push(json!({"key": i.key, "label": i.label, "default": i.default, "value": shown}));
    }
    if let Some(Value::Object(dash_came)) = current.get(KEY_DASH_FROM) {
        if !dash_came.is_empty() {
            let names: Vec<&str> = dash_came.keys().map(String::as_str).collect();
            applied.push(format!("ダッシュボード{}件({})", dash_came.len(), names.join("・")));
        }
    }
    let applied_at = match current.get(KEY_APPLIED) {
        Some(Value::Object(m)) => m.get("at").map(crate::pyval::py_str).unwrap_or_default(),
        _ => String::new(),
    };
    let b = bundle.as_ref();
    json!({
        "path": folder().display().to_string(),
        "launchers": LAUNCHERS,
        "exists": bundle.is_some(),
        "error": error,
        "created_at": b.map(|b| b.created_at.clone()).unwrap_or_default(),
        "created_on": b.map(|b| b.created_on.clone()).unwrap_or_default(),
        "version": b.map(|b| b.version.clone()).unwrap_or_default(),
        "contents": b.map(|b| contents(&b.settings, &b.dashboards)).unwrap_or_default(),
        "applied_at": applied_at,
        "reading": {"applied": applied, "kept": kept},
        "items": items,
        "warnings": warnings(&current),
    })
}

fn warnings(current: &Map<String, Value>) -> Vec<Value> {
    let mut out = Vec::new();
    let agg = current.get(config::KEY_AGG_ROOT);
    if !user_settings::is_set(agg) {
        out.push(json!({"level": "alert", "text": "集計データの大本が既定(この端末の日報管理ツールの出力先)のままです。配った先の端末も自分の中を見ます ── 共有のフォルダを指してから書き出してください。"}));
    } else if config::is_relative_setting(&crate::pyval::py_str(agg.unwrap())) {
        out.push(json!({"level": "warn", "text": "集計データの大本が相対の道です。配った先ではその端末のアプリのフォルダからたどります(同じ場所に置かないと見えません)。"}));
    }
    for (key, label) in [(config::KEY_AGG_ROOT, "集計データの大本"), (config::KEY_LOG_DIR, "ログの出力パス"), (config::KEY_ACCESS_DIR, "共有の日報データの置き場所")] {
        if let Some(Value::String(text)) = current.get(key) {
            let chars: Vec<char> = text.chars().collect();
            if chars.len() > 2 && chars[1] == ':' && chars[0].to_ascii_uppercase() == 'C' {
                out.push(json!({"level": "warn", "text": format!("{label}が C: ドライブ({text})です。配った先でもその端末の C: を見ます(共有にはなりません)。")}));
            }
        }
    }
    if !user_settings::is_set(current.get(config::KEY_LOG_DIR)) {
        out.push(json!({"level": "info", "text": "ログの出力パスが既定(各端末の中)です。共有のフォルダにすると、どの端末のエラーも1か所で見られます。"}));
    }
    out
}

fn refusal(password: &str, admin: bool, what: &str) -> Option<Outcome> {
    if admin || admin_password::verify(password) {
        return None;
    }
    Some(Outcome::refuse(format!("{what}には管理者パスワードが要ります(違っていたか、空でした)。"), REFUSE_NEED_PASSWORD))
}

fn host_name() -> String {
    gethostname::gethostname().to_string_lossy().into_owned()
}

fn write_text(path: &Path, text: &str, bom: bool) -> std::io::Result<()> {
    let mut body = pyjson::newlines(text).into_bytes();
    if bom {
        let mut b = "\u{feff}".as_bytes().to_vec();
        b.extend(body);
        body = b;
    }
    std::fs::write(path, body)
}

/// この端末のいまの設定を `配布設定\` に書き出す(前の中身は置き換える)
pub fn export(password: &str, items: &[String], admin: bool) -> Outcome {
    if let Some(r) = refusal(password, admin, "配布設定を書き出す") {
        return r;
    }
    let unknown: Vec<&str> = items.iter().filter(|k| item(k).is_none()).map(String::as_str).collect();
    if !unknown.is_empty() {
        return Outcome::refuse(format!("知らない項目です: {}", unknown.join(", ")), REFUSE_BAD_INPUT);
    }
    if items.is_empty() {
        return Outcome::refuse("入れる項目を1つ以上選んでください。", REFUSE_BAD_INPUT);
    }
    let current = match user_settings::load_checked() {
        Ok(c) => c,
        Err(e) => return Outcome::refuse(format!("この端末の設定ファイルを読めないので、書き出しませんでした: {e}"), REFUSE_UNREADABLE),
    };
    let mut settings = Map::new();
    let mut defaults: Vec<String> = Vec::new();
    for key in items {
        if key == ITEM_DASHBOARDS || settings.contains_key(key) {
            continue;
        }
        match current.get(key.as_str()) {
            Some(v) if user_settings::is_set(Some(v)) => {
                settings.insert(key.clone(), v.clone());
            }
            _ => defaults.push(item(key).unwrap().label.to_string()),
        }
    }
    let mut dashboards = Vec::new();
    if items.iter().any(|k| k == ITEM_DASHBOARDS) {
        match dash_store::export_all() {
            Ok(d) => dashboards = d,
            Err(e) => return Outcome::refuse(format!("ダッシュボードを読めないので、書き出しませんでした: {}", e.message), REFUSE_FAILED),
        }
        if dashboards.is_empty() {
            defaults.push("ダッシュボード(保存したものがありません)".into());
        }
    }
    if settings.is_empty() && dashboards.is_empty() {
        return Outcome::refuse(format!("書き出せる設定がありません({} はこの端末で変えていないため既定のままです)。", defaults.join("・")), REFUSE_NOTHING);
    }
    let target = folder();
    let staging = target.with_file_name(format!("{}.作成中", target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let mut labels = Map::new();
    for k in settings.keys() {
        labels.insert(k.clone(), json!(item(k).unwrap().label));
    }
    let meta = json!({"format": FORMAT, APP_KEY: app_config::APP_ID, "created_at": now(), "created_on": host_name(),
                      "version": app_config::VERSION, "labels": labels, "settings": settings});
    let written = (|| -> std::io::Result<()> {
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::create_dir_all(&staging)?;
        write_text(&settings_path(Some(&staging)), &(pyjson::dumps_indent(&meta, 2) + "\n"), false)?;
        if !dashboards.is_empty() {
            let body = json!({"format": FORMAT, APP_KEY: app_config::APP_ID, "dashboards": dashboards});
            write_text(&staging.join(DASH_FILE), &(pyjson::dumps_indent(&body, 2) + "\n"), false)?;
        }
        write_text(&staging.join(README_NAME), &readme(&meta, &settings, &dashboards), true)?;
        if target.exists() {
            std::fs::remove_dir_all(&target)?;
        }
        std::fs::rename(&staging, &target)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_dir_all(&staging);
        return Outcome::refuse(format!("{} に書けませんでした: {}", target.display(), e), REFUSE_FAILED);
    }
    let mut names: Vec<String> = settings.keys().map(|k| item(k).unwrap().label.to_string()).collect();
    if !dashboards.is_empty() {
        names.push(format!("ダッシュボード{}件", dashboards.len()));
    }
    let dir_name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut message = format!("配布設定を書き出しました({}項目)。起動用の Start.vbs と同じフォルダの「{}」に入っています({})。フォルダごと配ってください。",
                              names.len(), dir_name, target.display());
    if !defaults.is_empty() {
        message += &format!(" 既定のままなので入れていないもの: {}。", defaults.join("・"));
    }
    logging::note(&format!("配布設定を書き出しました: {}", names.join("・")), "配布設定を書き出した");
    Outcome { ok: true, message, applied: names, ..Default::default() }
}

fn readme(meta: &Value, settings: &Map<String, Value>, dashboards: &[Value]) -> String {
    let mut lines: Vec<String> = vec![
        format!("{} 配布設定", app_config::DISPLAY_NAME),
        String::new(),
        format!("作成: {}({}) 版 {}", meta["created_at"].as_str().unwrap_or(""), meta["created_on"].as_str().unwrap_or(""), meta["version"].as_str().unwrap_or("")),
        String::new(),
        "このフォルダに入っているもの".into(),
    ];
    for row in contents(settings, dashboards) {
        lines.push(format!("  {}: {}", row["label"].as_str().unwrap_or(""), row["value"].as_str().unwrap_or("")));
    }
    for l in ["", "置き場所", "  起動用の Start.vbs / start.bat と同じフォルダに置いたままにしてください。", "",
              "配った先で起きること", "  起動したときにこのフォルダを読み込みます。",
              "  その端末で決めてある設定は読み込みません(上書きしない)。",
              "  揃えたいときは、設定の「配布設定」→「配布設定を読み込み直す」。", "",
              "集計データの大本について",
              "  決めるのは大本のフォルダだけです。<ライン>\\集計\\<yyyy.mm>\\<dd> はアプリがたどります。", ""] {
        lines.push(l.into());
    }
    lines.join("\n")
}

pub fn remove(password: &str, admin: bool) -> Outcome {
    if let Some(r) = refusal(password, admin, "配布設定を消す") {
        return r;
    }
    let target = folder();
    if target.exists() {
        if let Err(e) = std::fs::remove_dir_all(&target) {
            return Outcome::refuse(format!("消せませんでした: {e}"), REFUSE_FAILED);
        }
    }
    logging::note("配布設定を消しました", "配布設定を消した");
    Outcome { ok: true, message: "配布設定を消しました。この端末の設定はそのままです。".into(), ..Default::default() }
}

fn apply(bundle: &Bundle, overwrite: bool) -> Outcome {
    let mut result = Outcome::ok();
    let current = match user_settings::load_checked() {
        Ok(c) => c,
        Err(e) => {
            logging::warning("distribution", &format!("配布設定を読み込みませんでした(この端末の設定ファイルを読めない): {e}"));
            result.ok = false;
            result.error = format!("この端末の設定ファイルを読めなかったので、配布設定を読み込みませんでした(次の起動、または「配布設定を読み込み直す」でもう一度読みます): {e}");
            return result;
        }
    };
    let came = from_distribution(&current);
    let mut to_write = Map::new();
    for i in ITEMS.iter() {
        let Some(new) = bundle.settings.get(i.key) else { continue };
        let mine = current.get(i.key);
        let decided_here = user_settings::is_set(mine) && !(came.contains_key(i.key) && came.get(i.key) == mine);
        if !overwrite && decided_here {
            if mine != Some(new) {
                result.kept.push(i.label.into());
            }
            continue;
        }
        if mine == Some(new) {
            continue;
        }
        to_write.insert(i.key.into(), new.clone());
        result.applied.push(i.label.into());
    }
    apply_dashboards(bundle, &current, overwrite, &mut result, &mut to_write);
    let mut final_ = current.clone();
    for (k, v) in &to_write {
        final_.insert(k.clone(), v.clone());
    }
    let mut remembered: Map<String, Value> = came.iter().filter(|(k, v)| final_.get(k.as_str()) == Some(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
    // Python 版と同じく to_write をそのまま覚える(ダッシュボードの指紋の鍵も入る)
    for (k, v) in &to_write {
        remembered.insert(k.clone(), v.clone());
    }
    if remembered != came {
        to_write.insert(KEY_FROM_DIST.into(), Value::Object(remembered));
    }
    if !result.applied.is_empty() {
        let from = bundle.file.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        to_write.insert(KEY_APPLIED.into(), json!({"at": now(), "from": from}));
    }
    if !to_write.is_empty() {
        let pairs: Vec<(&str, Value)> = to_write.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        if !user_settings::save_many(&pairs) {
            result.ok = false;
            result.error = format!("配布設定を、この端末の設定ファイルに書けませんでした({})", user_settings::last_problem());
            result.applied.clear();
        }
    }
    result
}

fn apply_dashboards(bundle: &Bundle, current: &Map<String, Value>, overwrite: bool, result: &mut Outcome, to_write: &mut Map<String, Value>) {
    if bundle.dashboards.is_empty() {
        return;
    }
    let came = match current.get(KEY_DASH_FROM) {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let mut remembered = came.clone();
    for d in &bundle.dashboards {
        let name = dash_name(d).trim().to_string();
        let cfg = &d["config"];
        let new_fp = dash_store::fingerprint(cfg);
        let step = (|| -> Result<bool, dash_store::DashError> {
            match dash_store::find_by_name(&name)? {
                None => {
                    dash_store::create(Some(&json!(name)), cfg)?;
                    result.applied.push(format!("ダッシュボード「{name}」"));
                }
                Some(local) => {
                    let local_fp = dash_store::fingerprint(&local["config"]);
                    if local_fp == new_fp {
                    } else if overwrite || came.get(&name).and_then(Value::as_str) == Some(local_fp.as_str()) {
                        dash_store::save(local["id"].as_i64().unwrap_or(0), cfg, None, None)?;
                        result.applied.push(format!("ダッシュボード「{name}」"));
                    } else {
                        result.kept.push(format!("ダッシュボード「{name}」"));
                        return Ok(false);
                    }
                }
            }
            Ok(true)
        })();
        match step {
            Ok(true) => {
                remembered.insert(name, json!(new_fp));
            }
            Ok(false) => {
                remembered.shift_remove(&name);
            }
            Err(e) => {
                logging::warning("distribution", &format!("配布設定のダッシュボード「{name}」を取り込めませんでした: {}", e.message));
                result.kept.push(format!("ダッシュボード「{name}」(取り込めませんでした: {})", e.message));
            }
        }
    }
    if remembered != came {
        to_write.insert(KEY_DASH_FROM.into(), Value::Object(remembered));
    }
}

/// 起動時に呼ぶ。`配布設定\` があれば、この端末で決めていないものだけ読む。
pub fn apply_on_start() -> Outcome {
    let (bundle, error) = read();
    if !error.is_empty() {
        logging::warning("distribution", &error);
        return Outcome { ok: true, error, ..Default::default() };
    }
    let Some(bundle) = bundle else { return Outcome::ok() };
    let mut result = apply(&bundle, false);
    if !result.applied.is_empty() {
        let kept = if result.kept.is_empty() { String::new() } else { format!("(この端末で決めてあったので読まなかったもの: {})", result.kept.join("・")) };
        logging::note(&format!("配布設定を読み込みました: {}{}", result.applied.join("・"), kept), "配布設定を読み込んだ");
        result.message = "配布設定を読み込みました".into();
    }
    result
}

/// 設定画面から。この端末で決めた値も上書きして読み込み直す。
pub fn reapply(password: &str, admin: bool) -> Outcome {
    if let Some(r) = refusal(password, admin, "配布設定を読み込み直す") {
        return r;
    }
    let (bundle, error) = read();
    if !error.is_empty() {
        return Outcome::refuse(error, REFUSE_BAD_INPUT);
    }
    let Some(bundle) = bundle else { return Outcome::refuse("配布設定が置かれていません。", REFUSE_BAD_INPUT) };
    let mut result = apply(&bundle, true);
    if !result.error.is_empty() {
        return Outcome::refuse(result.error, REFUSE_FAILED);
    }
    if !result.applied.is_empty() {
        result.message = format!("配布設定を読み込みました({}項目: {})", result.applied.len(), result.applied.join("・"));
        logging::note(&result.message, "配布設定を読み込み直した");
    } else {
        result.message = "この端末はもう配布設定のとおりです。".into();
    }
    result
}

/// 起動のたびにログへ残す1行
pub fn describe() -> String {
    let (bundle, error) = read();
    if !error.is_empty() {
        return error;
    }
    match bundle {
        None => format!("配布設定はありません({})", folder().display()),
        Some(b) => format!("配布設定を読みます: {}(設定 {}件)", b.file.map(|p| p.display().to_string()).unwrap_or_default(), b.settings.len()),
    }
}
