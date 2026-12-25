//! ダッシュボードの中身を作る所(Python 版 `dashboard.py` と同じ。画面は描くだけ、数と判断はここ)
//!
//! * グラフ1枚 = 項目1つ × ライン N 本。**ラインごとに独立したグラフ**を返す(重ねない)。
//! * 組み合わせ(棒+線): 直ごとの積み上げ/合計の棒 + 日毎累計(と目標の45度線)または別の項目の線。
//! * 書き出しはブラウザのダウンロードを使わず、設定の書き出し先 `<yyyy.mm>\` へ書く。

use std::path::PathBuf;

use base64::Engine;
use chrono::{Local, NaiveDate};
use serde_json::{json, Map, Value};

use crate::agg_data::{self, DayData};
use crate::metrics::{self, Metric};
use crate::{agg_store, config, line_target, logging, pyval};

/// 画面へ理由を返すもの。`internal` は Python 版で例外になっていたもの(500 で返す)
#[derive(Debug)]
pub struct RequestError(pub String, pub bool);

impl RequestError {
    fn new(m: impl Into<String>) -> Self {
        RequestError(m.into(), false)
    }
    fn internal(m: impl Into<String>) -> Self {
        RequestError(m.into(), true)
    }
}

type R<T> = Result<T, RequestError>;

fn err<T>(m: impl Into<String>) -> R<T> {
    Err(RequestError::new(m))
}

fn parse_date(v: Option<&Value>, name: &str) -> R<NaiveDate> {
    let text = v.map(pyval::py_str).unwrap_or_else(|| "None".into());
    let t = text.as_str();
    NaiveDate::parse_from_str(t, "%Y-%m-%d")
        .ok()
        .filter(|_| t.len() == 10)
        .or_else(|| if t.len() == 8 && t.chars().all(|c| c.is_ascii_digit()) { NaiveDate::parse_from_str(t, "%Y%m%d").ok() } else { None })
        .ok_or_else(|| RequestError::new(format!("{name}の日付が読めません({text})。yyyy-mm-dd で指定してください。")))
}

/// 画面の部品: 項目の一覧・見つかったライン・直の並び・大本
pub fn meta() -> Value {
    let roots = config::agg_roots();
    let mut out = match metrics::catalog() {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    out.insert("lines".into(), json!(agg_store::lines(&roots)));
    out.insert("shifts".into(), json!(agg_data::SHIFT_ORDER));
    let scans: Vec<Value> = roots
        .iter()
        .map(|r| {
            let s = agg_store::scan_root(r, false);
            json!({"root": s["root"], "exists": s["exists"], "error": s["error"], "level": s["level"]})
        })
        .collect();
    out.insert("roots".into(), Value::Array(scans));
    Value::Object(out)
}

fn one_of<'a>(v: Option<&'a Value>, allowed: &[&'a str], default: &'a str) -> String {
    match v.and_then(Value::as_str) {
        Some(s) if allowed.contains(&s) => s.to_string(),
        _ => default.to_string(),
    }
}

struct Combo {
    bars: String,
    line: String,
    metric2: String,
    target: bool,
}

impl Combo {
    fn to_json(&self) -> Value {
        json!({"bars": self.bars, "line": self.line, "metric2": self.metric2, "target": self.target})
    }
}

fn combo_of(spec: &Map<String, Value>, metric: &Metric) -> R<Combo> {
    let raw = match spec.get("combo") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let keys: Vec<&str> = metrics::METRICS.iter().map(|m| m.key).collect();
    let line = one_of(raw.get("line"), &["cumulative", "metric", "none"], "cumulative");
    let metric2 = one_of(raw.get("metric2"), &keys, "rate");
    let m2 = metrics::by_key(&metric2).unwrap();
    if line == "metric" && (!m2.available || m2.kind == "breakdown") {
        return err(format!("「{}」は線に重ねられません(内訳・取れない項目は不可)。", m2.label));
    }
    let target_flag = !matches!(raw.get("target"), Some(Value::Bool(false)));
    Ok(Combo {
        bars: if raw.get("bars").and_then(Value::as_str) == Some("total") { "total".into() } else { "stacked".into() },
        target: line == "cumulative" && metric.key == "sheets" && target_flag,
        line,
        metric2,
    })
}

#[allow(clippy::too_many_arguments)]
fn combo_result(days: &[DayData], metric: &Metric, start: NaiveDate, end: NaiveDate, grain: &str, shift: &str,
                combo: &Combo, targets: Option<&line_target::Targets>, line: &str) -> Map<String, Value> {
    let mut bars = metrics::compute(days, metric, start, end, grain, if combo.bars == "stacked" { "combo_stacked" } else { "bar" }, shift);
    let mut overlays: Vec<Value> = Vec::new();
    if combo.line == "cumulative" {
        let totals: Vec<Option<f64>> = bars["totals"].as_array().map(|a| a.iter().map(Value::as_f64).collect()).unwrap_or_default();
        let mut running = 0.0;
        let mut seen = false;
        let values: Vec<Value> = totals
            .iter()
            .map(|v| {
                if let Some(x) = v {
                    running += x;
                    seen = true;
                }
                if seen { json!(running) } else { Value::Null }
            })
            .collect();
        overlays.push(json!({"name": if grain == "day" { "日毎累計" } else { "累計" }, "values": values, "unit": metric.unit, "kind": "cumulative"}));
        if combo.target {
            if let Some(t) = targets {
                match t.of(line) {
                    Some(goal) => {
                        let days_n: Vec<usize> = bars["days"].as_array().map(|a| a.iter().map(|v| v.as_u64().unwrap_or(0) as usize).collect()).unwrap_or_default();
                        let vals: Vec<Value> = line_target::cumulative(Some(goal), &days_n).into_iter().map(|v| v.map(|x| json!(x)).unwrap_or(Value::Null)).collect();
                        overlays.push(json!({"name": "目標値", "values": vals, "unit": metric.unit, "kind": "target", "per_day": goal}));
                    }
                    None => {
                        let note = if t.error.is_empty() { format!("ライン毎目標に {line} がありません") } else { t.error.clone() };
                        bars.insert("target_note".into(), json!(note));
                    }
                }
            }
        }
    } else if combo.line == "metric" {
        let m2 = metrics::by_key(&combo.metric2).unwrap();
        let second = metrics::compute(days, m2, start, end, grain, "line", shift);
        overlays.push(json!({"name": m2.label, "values": second["series"][0]["values"], "unit": m2.unit, "kind": "metric", "digits": m2.digits}));
    }
    bars.insert("overlays".into(), Value::Array(overlays));
    bars
}

fn has_source(day: &DayData, metric: &Metric) -> bool {
    match metric.source {
        "stop" => day.stops.is_some(),
        "detail" => day.lots.is_some(),
        _ => !day.shifts.is_empty(),
    }
}

/// グラフ1枚ぶん。spec = {metric, chart, lines[], start, end, grain, shift, combo}
pub fn graph(spec: &Map<String, Value>) -> R<Value> {
    let key = spec.get("metric").map(pyval::py_str).unwrap_or_else(|| "None".into());
    let Some(metric) = spec.get("metric").and_then(Value::as_str).and_then(metrics::by_key) else {
        return err(format!("知らない項目です: {key}"));
    };
    if !metric.available {
        return err(format!("「{}」は選べません: {}", metric.label, metric.reason));
    }
    let chart = one_of(spec.get("chart"), &metrics::CHARTS, "bar");
    let why = metric.chart_reason(&chart);
    if !why.is_empty() {
        return err(format!("「{}」は{}にできません: {}", metric.label, metrics::chart_label(&chart), why));
    }
    let (mut start, mut end) = (parse_date(spec.get("start"), "開始")?, parse_date(spec.get("end"), "終了")?);
    if end < start {
        std::mem::swap(&mut start, &mut end);
    }
    if (end - start).num_days() > 366 * 5 {
        return err("期間は5年までにしてください。");
    }
    let grain = one_of(spec.get("grain"), &metrics::GRAINS, "day");
    let shift = pyval::str_or(spec.get("shift"), "");
    let roots = config::agg_roots();
    let known = agg_store::lines(&roots);
    let asked: Vec<String> = match spec.get("lines") {
        Some(Value::Array(a)) => a.iter().map(pyval::py_str).filter(|s| !s.is_empty()).collect(),
        _ => Vec::new(),
    };
    let lines = if asked.is_empty() { known.clone() } else { asked };
    let combo = if chart == "combo" { Some(combo_of(spec, metric)?) } else { None };
    let targets = match &combo {
        Some(c) if c.target => Some(line_target::load(config::line_target_path().as_deref())),
        _ => None,
    };
    let timer = logging::Timed::new(&format!("グラフのデータ({}/{})", metric.label, metrics::chart_label(&chart)), &lines, Some(start), Some(end));
    let mut out = Vec::new();
    let mut count = 0;
    for line in &lines {
        if !known.contains(line) {
            out.push(json!({"line": line, "error": "このラインの集計データが見つかりません", "result": null}));
            continue;
        }
        let days = match agg_data::load(&roots, line, start, end) {
            Ok(d) => d,
            Err(e) => {
                timer.failed(&e);
                return Err(RequestError::internal(e));
            }
        };
        count += days.len();
        let mut result = match &combo {
            Some(c) => combo_result(&days, metric, start, end, &grain, &shift, c, targets.as_ref(), line),
            None => metrics::compute(&days, metric, start, end, &grain, &chart, &shift),
        };
        result.insert("data_days".into(), json!(days.len()));
        result.insert("source_days".into(), json!(days.iter().filter(|d| has_source(d, metric)).count()));
        out.push(json!({"line": line, "error": "", "result": result}));
    }
    let mut timer = timer;
    timer.info.push(("days".into(), count.to_string()));
    timer.done();
    Ok(json!({
        "metric": metric.to_json(), "chart": chart, "start": start.to_string(), "end": end.to_string(),
        "grain": grain, "shift": shift, "lines": out,
        "combo": combo.as_ref().map(Combo::to_json).unwrap_or(Value::Null),
        "targets": targets.as_ref().map(|t| t.to_json(&known)).unwrap_or(Value::Null),
        "fetched_at": Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
    }))
}

// ----------------------------------------------------------------------
// 書き出す
// ----------------------------------------------------------------------
pub const UNSAFE_CHARS: &str = "\\/:*?\"<>|";

/// 書き出すファイル名に使えない字を除く(all-tools `file_names.safe_name` と同じ)
pub fn safe_name(text: &str, default: &str, limit: Option<usize>) -> String {
    let cleaned: String = text.chars().filter(|c| !UNSAFE_CHARS.contains(*c) && *c >= ' ').collect();
    let mut cleaned = cleaned.trim().to_string();
    if let Some(n) = limit {
        cleaned = cleaned.chars().take(n).collect();
    }
    if cleaned.is_empty() { default.to_string() } else { cleaned }
}

fn out_dir() -> R<PathBuf> {
    let folder = config::export_dir().join(Local::now().format("%Y.%m").to_string());
    std::fs::create_dir_all(&folder).map_err(|e| RequestError::internal(format!("{} を作れません: {}", folder.display(), e)))?;
    Ok(folder)
}

pub const CSV_HEADER: [&str; 15] = ["ダッシュボード", "グラフ", "ライン", "項目", "単位", "グラフの種類", "集計単位", "直",
                                    "期間の開始", "期間の終了", "区切り・内訳", "系列", "値", "データのある日数", "取得日時"];

fn cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        other => pyval::py_str(other),
    }
}

/// 画面のグラフをサーバで取り直して1本のCSVに(画面と同じ式・同じ元データ)
pub fn export_csv(name: &str, specs: &[Value]) -> R<Value> {
    if specs.is_empty() {
        return err("書き出すグラフがありません。");
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for spec in specs {
        let spec_map = match spec {
            Value::Object(m) => m.clone(),
            _ => Map::new(),
        };
        let body = graph(&spec_map)?;
        let metric = &body["metric"];
        let title = match spec_map.get("title") {
            Some(t) if pyval::truthy(t) => pyval::py_str(t),
            _ => cell(&metric["label"]),
        };
        let chart = body["chart"].as_str().unwrap_or("bar");
        let grain = body["grain"].as_str().unwrap_or("day");
        let shift = match body["shift"].as_str() {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => "全直".into(),
        };
        for item in body["lines"].as_array().into_iter().flatten() {
            let res = &item["result"];
            if res.is_null() {
                continue;
            }
            let labels = res["labels"].as_array().cloned().unwrap_or_default();
            for s in res["series"].as_array().into_iter().flatten() {
                for (i, label) in labels.iter().enumerate() {
                    let value = &s["values"][i];
                    let days = if res["mode"] == "time" { res["days"][i].clone() } else { res["data_days"].clone() };
                    let value_text = match value.as_f64() {
                        None => String::new(),
                        Some(f) if value.is_f64() => pyval::float_text(pyval::round(f, 4)),
                        Some(_) => value.to_string(),
                    };
                    rows.push(vec![
                        name.to_string(), title.clone(), cell(&item["line"]), cell(&metric["label"]), cell(&metric["unit"]),
                        metrics::chart_label(chart).to_string(), metrics::grain_label(grain).to_string(), shift.clone(),
                        cell(&body["start"]), cell(&body["end"]), cell(label), cell(&s["name"]), value_text, cell(&days),
                        cell(&body["fetched_at"]),
                    ]);
                }
            }
        }
    }
    let stamp = Local::now().format("%Y%m%d_%H%M%S");
    let path = out_dir()?.join(format!("グラフ分析_{}_{}.csv", safe_name(name, "ダッシュボード", Some(40)), stamp));
    let mut buf: Vec<u8> = "\u{feff}".as_bytes().to_vec();
    {
        // Python の csv.writer と同じ(区切り「,」・必要なときだけ「"」で囲む・改行は \r\n)
        let mut w = csv::WriterBuilder::new().terminator(csv::Terminator::CRLF).quote_style(csv::QuoteStyle::Necessary).from_writer(&mut buf);
        w.write_record(CSV_HEADER).map_err(|e| RequestError::internal(e.to_string()))?;
        for r in &rows {
            w.write_record(r).map_err(|e| RequestError::internal(e.to_string()))?;
        }
        w.flush().map_err(|e| RequestError::internal(e.to_string()))?;
    }
    std::fs::write(&path, &buf).map_err(|e| RequestError::internal(format!("{} に書けません: {}", path.display(), e)))?;
    let shown = path.display().to_string();
    logging::note(&format!("CSVに出しました: {}({}行)", shown, rows.len()), "CSVに出した");
    Ok(json!({"ok": true, "path": shown, "rows": rows.len(), "message": format!("CSVに出しました({}行): {}", rows.len(), shown)}))
}

pub fn export_png(name: &str, title: &str, data_url: &str) -> R<Value> {
    let head = "data:image/png;base64,";
    let Some(body) = data_url.strip_prefix(head) else { return err("画像の形が違います。") };
    let raw = base64::engine::general_purpose::STANDARD.decode(body.as_bytes()).map_err(|e| {
        // Python の base64.b64decode(validate=True) と同じ文
        RequestError::internal(match e {
            base64::DecodeError::InvalidByte(_, b) if b != b'=' => "Only base64 data is allowed",
            _ => "Incorrect padding",
        })
    })?;
    if raw.len() > 15 * 1024 * 1024 {
        return err("画像が大きすぎます。");
    }
    let stamp = Local::now().format("%Y%m%d_%H%M%S");
    let path = out_dir()?.join(format!("グラフ分析_{}_{}_{}.png", safe_name(name, "ダッシュボード", Some(40)), safe_name(title, "グラフ", Some(40)), stamp));
    std::fs::write(&path, raw).map_err(|e| RequestError::internal(format!("{} に書けません: {}", path.display(), e)))?;
    let shown = path.display().to_string();
    logging::note(&format!("画像を保存しました: {shown}"), "画像で保存した");
    Ok(json!({"ok": true, "path": shown, "message": format!("画像を保存しました: {shown}")}))
}
