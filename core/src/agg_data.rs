//! 集計CSVの中身を読む(**読むだけ。書かない・計算し直さない**。Python 版 `agg_data.py` と同じ)
//!
//! * 集計_ … 直ごとの合計  * 停止内訳_ … 区分「直の合計」の行だけ  * 集計明細_ … ロット数と包数だけ
//! * **欠損と 0 を分ける**: ファイルが無い日・空欄は None。
//! * 読んだ中身は(道, 大きさ, 更新時刻)で覚えておき、変わっていなければ読み直さない。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use chrono::NaiveDate;

use crate::agg_store::{self, cell, DayFiles};

pub const SHIFT_ORDER: [&str; 6] = ["1直", "2直", "3直", "日勤", "4直", "5直"];
pub const STOP_TOTAL_KIND: &str = "直の合計";
pub const DETAIL_LOT: &str = "ロット№";
pub const DETAIL_PACKAGES: &str = "梱包数量 梱包単位 包数";

/// 集計_ CSV の欄
pub const SUMMARY_COLUMNS: [&str; 12] = [
    "合計枚数", "合計重量(t)", "作業時間合計(分)", "稼働時間合計(分)", "操業時間(分)", "管理ロス設備停止(分)",
    "段取り・突発停止(分)", "ハンドリング停止(分)", "その他(分)", "停止合計(分)", "稼働率(%)", "生産性(t/h)",
];

/// CSVの数。**空は None**(0 にしない)。
pub fn number(text: Option<&str>) -> Option<f64> {
    let cleaned = text?.trim().replace(',', "").replace('_', "");
    if cleaned.is_empty() {
        return None;
    }
    cleaned.parse::<f64>().ok()
}

#[derive(Clone, Debug, Default)]
pub struct ShiftRow {
    pub shift: String,
    pub sheets: Option<f64>,
    pub weight_t: Option<f64>,
    pub work_min: Option<f64>,
    pub operating_min: Option<f64>,
    pub operational_min: Option<f64>,
    pub loss_min: Option<f64>,
    pub sudden_min: Option<f64>,
    pub handling_min: Option<f64>,
    pub other_min: Option<f64>,
    pub stop_min: Option<f64>,
    pub rate_pct: Option<f64>,
    pub productivity: Option<f64>,
}

impl ShiftRow {
    /// 欄の名前(Python の属性名)で値
    pub fn attr(&self, name: &str) -> Option<f64> {
        match name {
            "sheets" => self.sheets,
            "weight_t" => self.weight_t,
            "work_min" => self.work_min,
            "operating_min" => self.operating_min,
            "operational_min" => self.operational_min,
            "loss_min" => self.loss_min,
            "sudden_min" => self.sudden_min,
            "handling_min" => self.handling_min,
            "other_min" => self.other_min,
            "stop_min" => self.stop_min,
            "rate_pct" => self.rate_pct,
            "productivity" => self.productivity,
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct StopRow {
    pub shift: String,
    pub kind: String,
    pub code: String,
    pub name: String,
    pub count: Option<f64>,
    pub minutes: Option<f64>,
}

/// 直 → 値(入れた順を保つ。Python の dict と同じ)
pub type Ordered = Vec<(String, f64)>;

#[derive(Clone, Debug)]
pub struct DayData {
    pub line: String,
    pub day: NaiveDate,
    pub shifts: Vec<ShiftRow>,
    pub stops: Option<Vec<StopRow>>,
    pub lots: Option<Ordered>,
    pub packages: Option<Ordered>,
}

type Rows = Vec<Vec<(String, String)>>;
static CACHE: Mutex<Option<HashMap<PathBuf, ((u64, Option<SystemTime>), Rows)>>> = Mutex::new(None);
const CACHE_MAX: usize = 5000;

fn rows(path: &Path) -> Result<Rows, String> {
    let Ok(meta) = std::fs::metadata(path) else { return Ok(Vec::new()) };
    let stamp = (meta.len(), meta.modified().ok());
    {
        let guard = CACHE.lock().unwrap();
        if let Some(Some(hit)) = guard.as_ref().map(|m| m.get(path)) {
            if hit.0 == stamp {
                return Ok(hit.1.clone());
            }
        }
    }
    let read = agg_store::read_csv(path)?;
    let mut guard = CACHE.lock().unwrap();
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() >= CACHE_MAX {
        map.clear();
    }
    map.insert(path.to_path_buf(), (stamp, read.clone()));
    Ok(read)
}

pub fn clear_cache() {
    *CACHE.lock().unwrap() = None;
}

fn shift_key(name: &str) -> (usize, String) {
    (SHIFT_ORDER.iter().position(|s| *s == name).unwrap_or(SHIFT_ORDER.len()), name.to_string())
}

fn add(map: &mut Ordered, key: &str, v: f64) {
    if let Some(slot) = map.iter_mut().find(|(k, _)| k == key) {
        slot.1 += v;
    } else {
        map.push((key.to_string(), v));
    }
}

fn day(files: &DayFiles) -> Result<DayData, String> {
    let mut data = DayData { line: files.line.clone(), day: files.day, shifts: Vec::new(), stops: None, lots: None, packages: None };
    if let Some(p) = &files.summary {
        for raw in rows(p)? {
            let shift = cell(&raw, "直").unwrap_or("").trim().to_string();
            if shift.is_empty() {
                continue;
            }
            let n = |c: &str| number(cell(&raw, c));
            data.shifts.push(ShiftRow {
                shift,
                sheets: n("合計枚数"),
                weight_t: n("合計重量(t)"),
                work_min: n("作業時間合計(分)"),
                operating_min: n("稼働時間合計(分)"),
                operational_min: n("操業時間(分)"),
                loss_min: n("管理ロス設備停止(分)"),
                sudden_min: n("段取り・突発停止(分)"),
                handling_min: n("ハンドリング停止(分)"),
                other_min: n("その他(分)"),
                stop_min: n("停止合計(分)"),
                rate_pct: n("稼働率(%)"),
                productivity: n("生産性(t/h)"),
            });
        }
        data.shifts.sort_by_key(|r| shift_key(&r.shift));
    }
    if let Some(p) = &files.stop {
        let mut stops = Vec::new();
        for raw in rows(p)? {
            if cell(&raw, "区分").unwrap_or("").trim() != STOP_TOTAL_KIND {
                continue;
            }
            let t = |c: &str| cell(&raw, c).unwrap_or("").trim().to_string();
            stops.push(StopRow {
                shift: t("直"), kind: t("分類"), code: t("記号"), name: t("内訳"),
                count: number(cell(&raw, "回数")), minutes: number(cell(&raw, "停止時間(分)")),
            });
        }
        data.stops = Some(stops);
    }
    if let Some(p) = &files.detail {
        let mut lots = Vec::new();
        let mut packages = Vec::new();
        for raw in rows(p)? {
            let shift = cell(&raw, "直").unwrap_or("").trim().to_string();
            if !cell(&raw, DETAIL_LOT).unwrap_or("").trim().is_empty() {
                add(&mut lots, &shift, 1.0);
            }
            if let Some(v) = number(cell(&raw, DETAIL_PACKAGES)) {
                add(&mut packages, &shift, v);
            }
        }
        data.lots = Some(lots);
        data.packages = Some(packages);
    }
    Ok(data)
}

/// 期間のうち、**集計CSVが置いてある日だけ**(無い日は入らない = 欠損)
pub fn load(roots: &[PathBuf], line: &str, start: NaiveDate, end: NaiveDate) -> Result<Vec<DayData>, String> {
    agg_store::find_days(roots, line, start, end).iter().map(day).collect()
}
