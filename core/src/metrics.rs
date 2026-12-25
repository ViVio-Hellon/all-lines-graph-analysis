//! グラフにできる項目と、期間(日・週・月・年)へのまとめ方(Python 版 `metrics.py` と同じ)
//!
//! * all-tools の集計値と式を正とする。量は足すだけ。
//! * 稼働率(%) = (1440分 × 日数 − 停止合計) ÷ (1440分 × 日数) × 100(all-tools「日別稼働率推移」と同じ)
//! * 生産性(t/h) = 重量(t) ÷ ((1440分 × 日数 − 停止合計) ÷ 60)
//! * 欠損と 0 を分ける(その期間に1日もデータが無ければ null)

use chrono::{Datelike, Duration, NaiveDate};
use serde_json::{json, Map, Value};

use crate::agg_data::{DayData, ShiftRow, SHIFT_ORDER};

pub const MINUTES_PER_DAY: f64 = 1440.0;
pub const CHARTS: [&str; 6] = ["bar", "hbar", "line", "stacked", "pie", "combo"];
pub const CHART_LABELS: [(&str, &str); 6] = [
    ("bar", "棒グラフ"), ("hbar", "横棒グラフ"), ("line", "折れ線グラフ"),
    ("stacked", "積み上げ棒"), ("pie", "円グラフ"), ("combo", "組み合わせ(棒+線)"),
];
pub const GRAINS: [&str; 4] = ["day", "week", "month", "year"];
pub const GRAIN_LABELS: [(&str, &str); 4] = [("day", "日別"), ("week", "週別"), ("month", "月別"), ("year", "年別")];
pub const CATEGORIES: [&str; 5] = ["生産実績", "稼働状況", "停止分析", "生産性", "人員・作業"];
pub const TOP_N: usize = 8;
pub const OTHER_TOP: &str = "その他(上位以外)";

pub fn chart_label(key: &str) -> &'static str {
    CHART_LABELS.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or("棒グラフ")
}
pub fn grain_label(key: &str) -> &'static str {
    GRAIN_LABELS.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or("日別")
}

#[derive(Clone, Copy, Debug)]
pub struct Metric {
    pub key: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub unit: &'static str,
    pub kind: &'static str,
    pub source: &'static str,
    pub note: &'static str,
    pub available: bool,
    pub reason: &'static str,
    pub digits: u32,
}

const fn m(key: &'static str, label: &'static str, category: &'static str, unit: &'static str, kind: &'static str,
           source: &'static str, note: &'static str, digits: u32) -> Metric {
    Metric { key, label, category, unit, kind, source, note, available: true, reason: "", digits }
}
const fn off(key: &'static str, label: &'static str, category: &'static str, unit: &'static str, kind: &'static str,
             source: &'static str, reason: &'static str) -> Metric {
    Metric { key, label, category, unit, kind, source, note: "", available: false, reason, digits: 0 }
}

pub const METRICS: [Metric; 19] = [
    m("sheets", "生産枚数", "生産実績", "枚", "sum", "summary", "集計CSVの「合計枚数」", 0),
    m("weight", "生産重量", "生産実績", "t", "sum", "summary", "集計CSVの「合計重量(t)」", 2),
    m("packages", "包数", "生産実績", "包", "sum", "detail", "集計明細CSVの「梱包数量 梱包単位 包数」の合計", 0),
    m("lots", "ロット数", "生産実績", "件", "sum", "detail", "集計明細CSVでロット№のある行の数", 0),
    m("operating", "稼働時間", "稼働状況", "分", "sum", "summary", "集計CSVの「稼働時間合計(分)」", 0),
    m("operational", "操業時間", "稼働状況", "分", "sum", "summary", "集計CSVの「操業時間(分)」", 0),
    m("stop_total", "停止時間", "稼働状況", "分", "sum", "summary", "集計CSVの「停止合計(分)」", 0),
    m("rate", "稼働率", "稼働状況", "%", "ratio", "summary",
      "(1440分×日数−停止合計)÷(1440分×日数)。all-tools の「日別稼働率推移」と同じ式", 1),
    m("stop_kinds", "停止の分類別 時間", "停止分析", "分", "breakdown", "summary",
      "管理ロス設備停止・段取り・突発停止・ハンドリング停止・その他(集計CSV)", 0),
    m("stop_reason_min", "停止理由別 時間", "停止分析", "分", "breakdown", "stop", "停止内訳CSVの「直の合計」行・内訳ごと", 0),
    m("stop_reason_count", "停止理由別 回数", "停止分析", "回", "breakdown", "stop", "停止内訳CSVの「直の合計」行・内訳ごと", 0),
    m("loss", "管理ロス設備停止", "停止分析", "分", "sum", "summary", "集計CSVの「管理ロス設備停止(分)」", 0),
    m("sudden", "段取り・突発停止", "停止分析", "分", "sum", "summary", "集計CSVの「段取り・突発停止(分)」", 0),
    m("handling", "ハンドリング停止", "停止分析", "分", "sum", "summary", "集計CSVの「ハンドリング停止(分)」", 0),
    m("productivity", "生産性(時間当たり生産重量)", "生産性", "t/h", "ratio", "summary",
      "重量(t)÷((1440分×日数−停止合計)÷60)。稼働率と同じく、その日の全直を足して出す", 2),
    off("sheets_per_hour", "時間当たり生産枚数", "生産性", "枚/h", "ratio", "summary",
        "all-tools の集計に無い数です。独自の式で出さない決まりのため、式が決まるまで選べません"),
    m("work", "作業時間", "人員・作業", "分", "sum", "summary", "集計CSVの「作業時間合計(分)」", 0),
    off("workers", "作業人数・投入人員", "人員・作業", "人", "sum", "detail",
        "集計CSVに直ごとの人数がありません(明細の行ごとの人数を足すと延べ人数になり、意味が変わります)"),
    off("standard_time", "標準時間と実績時間の比較", "人員・作業", "分", "sum", "summary",
        "標準作業時間は集計CSVとは別の出力です。取り込み方を決めてから対応します"),
];

pub fn by_key(key: &str) -> Option<&'static Metric> {
    METRICS.iter().find(|m| m.key == key)
}

impl Metric {
    /// {種類: 選べない理由}(空文字なら選べる)
    pub fn charts(&self) -> Vec<(&'static str, &'static str)> {
        if self.kind == "ratio" {
            let why = "率は足し合わせられないため、積み上げ・円にはできません";
            return vec![("bar", ""), ("hbar", ""), ("line", ""), ("stacked", why), ("pie", why),
                        ("combo", "組み合わせは量の項目(枚数・重量・時間など)を棒にします。率は「線に重ねる項目」で選べます")];
        }
        if self.kind == "breakdown" {
            return vec![("bar", ""), ("hbar", ""), ("line", "内訳は棒・積み上げ棒・円で表示します"),
                        ("stacked", ""), ("pie", ""), ("combo", "内訳は組み合わせにできません")];
        }
        CHARTS.iter().map(|c| (*c, "")).collect()
    }
    pub fn chart_reason(&self, chart: &str) -> &'static str {
        self.charts().into_iter().find(|(c, _)| *c == chart).map(|(_, w)| w).unwrap_or("")
    }
    pub fn to_json(&self) -> Value {
        let mut charts = Map::new();
        for (c, w) in self.charts() {
            charts.insert(c.into(), json!(w));
        }
        json!({"key": self.key, "label": self.label, "category": self.category, "unit": self.unit, "kind": self.kind,
               "source": self.source, "note": self.note, "available": self.available, "reason": self.reason,
               "digits": self.digits, "charts": charts})
    }
}

fn sum_attr(key: &str) -> &'static str {
    match key {
        "sheets" => "sheets",
        "weight" => "weight_t",
        "operating" => "operating_min",
        "operational" => "operational_min",
        "stop_total" => "stop_min",
        "loss" => "loss_min",
        "sudden" => "sudden_min",
        "handling" => "handling_min",
        _ => "work_min",
    }
}

pub const STOP_KIND_COLUMNS: [(&str, &str); 4] = [
    ("loss_min", "管理ロス設備停止"), ("sudden_min", "段取り・突発停止"), ("handling_min", "ハンドリング停止"), ("other_min", "その他停止"),
];

// ----------------------------------------------------------------------
// 期間の区切り
// ----------------------------------------------------------------------
pub fn bucket_start(day: NaiveDate, grain: &str) -> NaiveDate {
    match grain {
        "week" => day - Duration::days(day.weekday().num_days_from_monday() as i64),
        "month" => day.with_day(1).unwrap(),
        "year" => NaiveDate::from_ymd_opt(day.year(), 1, 1).unwrap(),
        _ => day,
    }
}

fn next(start: NaiveDate, grain: &str) -> NaiveDate {
    match grain {
        "week" => start + Duration::days(7),
        "month" => if start.month() == 12 { NaiveDate::from_ymd_opt(start.year() + 1, 1, 1) } else { NaiveDate::from_ymd_opt(start.year(), start.month() + 1, 1) }.unwrap(),
        "year" => NaiveDate::from_ymd_opt(start.year() + 1, 1, 1).unwrap(),
        _ => start + Duration::days(1),
    }
}

pub fn bucket_label(start: NaiveDate, grain: &str, multi_year: bool) -> String {
    let (y, mo, d) = (start.year(), start.month(), start.day());
    match grain {
        "week" => if multi_year { format!("{y:04}/{mo}/{d}週") } else { format!("{mo}/{d}週") },
        "month" => format!("{y}.{mo:02}"),
        "year" => format!("{y}年"),
        _ => if multi_year { format!("{y:04}/{mo}/{d}") } else { format!("{mo}/{d}") },
    }
}

pub fn buckets(start: NaiveDate, end: NaiveDate, grain: &str) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut cur = bucket_start(start, grain);
    while cur <= end {
        out.push(cur);
        cur = next(cur, grain);
    }
    out
}

// ----------------------------------------------------------------------
// まとめる
// ----------------------------------------------------------------------
fn shifts<'a>(day: &'a DayData, shift: &str) -> Vec<&'a ShiftRow> {
    day.shifts.iter().filter(|r| shift.is_empty() || r.shift == shift).collect()
}

fn opt_sum(values: impl IntoIterator<Item = Option<f64>>) -> Option<f64> {
    let mut any = false;
    let mut total = 0.0;
    for v in values.into_iter().flatten() {
        any = true;
        total += v;
    }
    any.then_some(total)
}

fn ratio(day_rows: &[Vec<&ShiftRow>], key: &str) -> Option<f64> {
    let days: Vec<Vec<&ShiftRow>> = day_rows
        .iter()
        .map(|rows| rows.iter().copied().filter(|r| r.stop_min.is_some()).collect::<Vec<_>>())
        .filter(|rows| !rows.is_empty())
        .collect();
    let usable: Vec<&ShiftRow> = days.iter().flatten().copied().collect();
    if usable.is_empty() {
        return None;
    }
    let stopped: f64 = usable.iter().map(|r| r.stop_min.unwrap()).sum();
    let whole_days = MINUTES_PER_DAY * days.len() as f64;
    if key == "rate" {
        return Some((whole_days - stopped) / whole_days * 100.0);
    }
    let operating = whole_days - stopped;
    let weight = opt_sum(usable.iter().map(|r| r.weight_t))?;
    Some(if operating <= 0.0 { 0.0 } else { weight / (operating / 60.0) })
}

/// その日の {直: 値}(量の項目)。入れた順を保つ。
fn shift_values(day: &DayData, metric: &Metric, shift: &str) -> Vec<(String, Option<f64>)> {
    if metric.source == "detail" {
        let table = if metric.key == "lots" { &day.lots } else { &day.packages };
        let Some(table) = table else { return Vec::new() };
        let mut names: Vec<String> = Vec::new();
        for n in day.shifts.iter().map(|r| r.shift.clone()).chain(table.iter().map(|(k, _)| k.clone())) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        return names
            .into_iter()
            .filter(|s| shift.is_empty() || s == shift)
            .map(|s| {
                let v = table.iter().find(|(k, _)| *k == s).map(|(_, v)| *v).unwrap_or(0.0);
                (s, Some(v))
            })
            .collect();
    }
    let attr = sum_attr(metric.key);
    let mut out: Vec<(String, Option<f64>)> = Vec::new();
    for r in shifts(day, shift) {
        let v = r.attr(attr);
        if let Some(slot) = out.iter_mut().find(|(k, _)| *k == r.shift) {
            slot.1 = v; // Python の dict 内包と同じく、同じ直は後のもの
        } else {
            out.push((r.shift.clone(), v));
        }
    }
    out
}

type Ord_ = Vec<(String, f64)>;

fn add(map: &mut Ord_, key: &str, v: f64) {
    if let Some(slot) = map.iter_mut().find(|(k, _)| k == key) {
        slot.1 += v;
    } else {
        map.push((key.to_string(), v));
    }
}

fn get(map: &Ord_, key: &str) -> f64 {
    map.iter().find(|(k, _)| k == key).map(|(_, v)| *v).unwrap_or(0.0)
}

fn breakdown(day: &DayData, metric: &Metric, shift: &str) -> Option<Ord_> {
    if metric.key == "stop_kinds" {
        let rows = shifts(day, shift);
        if rows.is_empty() {
            return None;
        }
        let mut out = Vec::new();
        for (attr, label) in STOP_KIND_COLUMNS {
            if let Some(v) = opt_sum(rows.iter().map(|r| r.attr(attr))) {
                out.push((label.to_string(), v));
            }
        }
        return Some(out);
    }
    let stops = day.stops.as_ref()?;
    let mut out = Vec::new();
    for s in stops {
        if !shift.is_empty() && s.shift != shift {
            continue;
        }
        let name = if !s.name.is_empty() { s.name.clone() } else if !s.code.is_empty() { s.code.clone() } else { "(記号なし)".into() };
        let v = if metric.key == "stop_reason_min" { s.minutes } else { s.count };
        if let Some(v) = v {
            add(&mut out, &name, v);
        }
    }
    Some(out)
}

pub fn order_shifts(names: &mut Vec<String>) {
    names.sort_by(|a, b| {
        let ka = (SHIFT_ORDER.iter().position(|s| s == a).unwrap_or(99), a.clone());
        let kb = (SHIFT_ORDER.iter().position(|s| s == b).unwrap_or(99), b.clone());
        ka.cmp(&kb)
    });
    names.dedup();
}

fn jnum(v: Option<f64>) -> Value {
    v.map(|x| json!(x)).unwrap_or(Value::Null)
}

fn jarr(vals: &[Option<f64>]) -> Value {
    Value::Array(vals.iter().map(|v| jnum(*v)).collect())
}

/// 1ライン分のグラフの中身(labels / series / days / total / mode、量は totals も)
pub fn compute(days: &[DayData], metric: &Metric, start: NaiveDate, end: NaiveDate, grain: &str, chart: &str, shift: &str) -> Map<String, Value> {
    let grain = if GRAINS.contains(&grain) { grain } else { "day" };
    let multi_year = start.year() != end.year();
    let starts = buckets(start, end, grain);
    let labels: Vec<String> = starts.iter().map(|b| bucket_label(*b, grain, multi_year)).collect();
    let mut per_bucket: Vec<Vec<&DayData>> = vec![Vec::new(); starts.len()];
    for d in days {
        if start <= d.day && d.day <= end {
            if let Some(i) = starts.iter().position(|b| *b == bucket_start(d.day, grain)) {
                per_bucket[i].push(d);
            }
        }
    }
    let days_count: Vec<usize> = per_bucket.iter().map(Vec::len).collect();
    let mut out = Map::new();
    let series_name = if shift.is_empty() { "全直".to_string() } else { shift.to_string() };

    if metric.kind == "ratio" {
        let values: Vec<Option<f64>> = per_bucket.iter().map(|b| ratio(&b.iter().map(|d| shifts(d, shift)).collect::<Vec<_>>(), metric.key)).collect();
        let total = ratio(&days.iter().filter(|d| start <= d.day && d.day <= end).map(|d| shifts(d, shift)).collect::<Vec<_>>(), metric.key);
        out.insert("labels".into(), json!(labels));
        out.insert("series".into(), json!([{"name": series_name, "values": jarr(&values)}]));
        out.insert("days".into(), json!(days_count));
        out.insert("total".into(), jnum(total));
        out.insert("mode".into(), json!("time"));
        return out;
    }

    if metric.kind == "sum" {
        let mut by_shift: Vec<Vec<(String, Option<f64>)>> = Vec::new();
        for bucket in &per_bucket {
            let mut acc: Vec<(String, Vec<Option<f64>>)> = Vec::new();
            for d in bucket {
                for (s, v) in shift_values(d, metric, shift) {
                    if let Some(slot) = acc.iter_mut().find(|(k, _)| *k == s) {
                        slot.1.push(v);
                    } else {
                        acc.push((s, vec![v]));
                    }
                }
            }
            by_shift.push(acc.into_iter().map(|(s, v)| (s, opt_sum(v))).collect());
        }
        let totals: Vec<Option<f64>> = by_shift.iter().map(|b| if b.is_empty() { None } else { opt_sum(b.iter().map(|(_, v)| *v)) }).collect();
        let total = opt_sum(totals.iter().copied());
        let mut names: Vec<String> = by_shift.iter().flat_map(|b| b.iter().map(|(s, _)| s.clone())).collect();
        order_shifts(&mut names);
        let lookup = |b: &Vec<(String, Option<f64>)>, s: &str| b.iter().find(|(k, _)| k == s).and_then(|(_, v)| *v);
        if chart == "pie" {
            let vals: Vec<Option<f64>> = names.iter().map(|s| opt_sum(by_shift.iter().map(|b| lookup(b, s)))).collect();
            out.insert("labels".into(), json!(names));
            out.insert("series".into(), json!([{"name": metric.label, "values": jarr(&vals)}]));
            out.insert("days".into(), json!(days_count));
            out.insert("total".into(), jnum(total));
            out.insert("mode".into(), json!("category"));
            return out;
        }
        if chart == "stacked" || chart == "combo_stacked" {
            let series: Vec<Value> = names
                .iter()
                .map(|s| {
                    let vals: Vec<Option<f64>> = by_shift.iter().map(|b| if b.is_empty() { None } else { lookup(b, s) }).collect();
                    let name = if chart == "combo_stacked" { format!("{s}合計") } else { s.clone() };
                    json!({"name": name, "values": jarr(&vals)})
                })
                .collect();
            out.insert("labels".into(), json!(labels));
            out.insert("series".into(), Value::Array(series));
            out.insert("days".into(), json!(days_count));
            out.insert("total".into(), jnum(total));
            out.insert("mode".into(), json!("time"));
            out.insert("totals".into(), jarr(&totals));
            return out;
        }
        out.insert("labels".into(), json!(labels));
        out.insert("series".into(), json!([{"name": series_name, "values": jarr(&totals)}]));
        out.insert("totals".into(), jarr(&totals));
        out.insert("days".into(), json!(days_count));
        out.insert("total".into(), jnum(total));
        out.insert("mode".into(), json!("time"));
        return out;
    }

    // 内訳
    let mut per: Vec<Option<Ord_>> = Vec::new();
    for bucket in &per_bucket {
        let parts: Vec<Ord_> = bucket.iter().filter_map(|d| breakdown(d, metric, shift)).collect();
        if parts.is_empty() {
            per.push(None);
            continue;
        }
        let mut merged = Vec::new();
        for p in &parts {
            for (k, v) in p {
                add(&mut merged, k, *v);
            }
        }
        per.push(Some(merged));
    }
    let mut grand: Ord_ = Vec::new();
    for p in per.iter().flatten() {
        for (k, v) in p {
            add(&mut grand, k, *v);
        }
    }
    let mut order: Vec<String> = if metric.key == "stop_kinds" {
        STOP_KIND_COLUMNS.iter().filter(|(_, l)| grand.iter().any(|(k, _)| k == l)).map(|(_, l)| l.to_string()).collect()
    } else {
        let mut keys: Vec<(String, f64)> = grand.clone();
        keys.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)); // 安定(同じ値は入れた順)
        keys.into_iter().map(|(k, _)| k).collect()
    };
    let other: Vec<String> = order.iter().skip(TOP_N).cloned().collect();
    order.truncate(TOP_N);
    if !other.is_empty() {
        order.push(OTHER_TOP.into());
    }
    let pick = |part: &Ord_, name: &str| -> f64 {
        if name == OTHER_TOP { other.iter().map(|k| get(part, k)).sum() } else { get(part, name) }
    };
    let total = if per.iter().any(Option::is_some) { Some(grand.iter().map(|(_, v)| *v).sum::<f64>()) } else { None };
    if chart == "stacked" {
        let series: Vec<Value> = order
            .iter()
            .map(|n| {
                let vals: Vec<Option<f64>> = per.iter().map(|p| p.as_ref().map(|p| pick(p, n))).collect();
                json!({"name": n, "values": jarr(&vals)})
            })
            .collect();
        out.insert("labels".into(), json!(labels));
        out.insert("series".into(), Value::Array(series));
        out.insert("days".into(), json!(days_count));
        out.insert("total".into(), jnum(total));
        out.insert("mode".into(), json!("time"));
        return out;
    }
    let vals: Vec<Option<f64>> = order.iter().map(|n| Some(pick(&grand, n))).collect();
    out.insert("labels".into(), json!(order));
    out.insert("series".into(), json!([{"name": metric.label, "values": jarr(&vals)}]));
    out.insert("days".into(), json!(days_count));
    out.insert("total".into(), jnum(total));
    out.insert("mode".into(), json!("category"));
    out
}

pub fn catalog() -> Value {
    let mut charts = Map::new();
    for (k, v) in CHART_LABELS {
        charts.insert(k.into(), json!(v));
    }
    let mut grains = Map::new();
    for (k, v) in GRAIN_LABELS {
        grains.insert(k.into(), json!(v));
    }
    json!({"metrics": METRICS.iter().map(Metric::to_json).collect::<Vec<_>>(), "categories": CATEGORIES,
           "charts": charts, "grains": grains})
}
