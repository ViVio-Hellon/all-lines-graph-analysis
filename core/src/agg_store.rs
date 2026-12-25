//! 集計データの格納ルール ── **大本だけ決めれば、ライン・年月・日はこちらでたどる**
//! (Python 版 `agg_store.py` と同じ。all-tools `reporting/csv_export.py` の `dated_dir` の形)
//!
//! ```text
//! <大本>\<ライン>\集計\<yyyy.mm>\<dd>\集計_<yyyy-mm-dd>_<ライン>.csv / 集計明細_… / 停止内訳_…
//! ```
//! * 大本を1段ずれて指しても読む(ラインのフォルダ・集計フォルダを指したとき)
//! * 2つ目の大本は、1つ目に無い日・種類だけ拾う
//! * 日付が読めず `集計\` 直下に出たCSVもファイル名の日付で拾う
//! * 期間別の書き出し(集計_ロット別_…_…)は日の集計ではないので外す

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::{Datelike, Duration, NaiveDate};
use regex::Regex;
use serde_json::{json, Map, Value};

pub const KIND_AGGREGATE: &str = "集計";
pub const FILE_KINDS: [&str; 3] = ["summary", "detail", "stop"];
pub const MONTH_README: &str = "CSVの読み方.txt";
pub const MONTH_FORMULA: &str = "計算内容.csv";

static MONTH_DIR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{4})\.(\d{2})$").unwrap());
static DAY_DIR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{2})$").unwrap());
static FILE_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(集計明細|集計|停止内訳)_(\d{4}-\d{2}-\d{2})_(.+)\.csv$").unwrap());
static PERIOD_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_\d{4}-\d{2}-\d{2}_\d{4}-\d{2}-\d{2}_").unwrap());
static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());

fn is_dir(p: &Path) -> bool {
    p.is_dir()
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn entries(path: &Path, dirs: bool) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(path) else { return Vec::new() };
    let mut out: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| if dirs { p.is_dir() } else { p.is_file() })
        .collect();
    out.sort_by_key(|p| name_of(p));
    out
}

fn subdirs(path: &Path) -> Vec<PathBuf> {
    entries(path, true)
}

fn files(path: &Path) -> Vec<PathBuf> {
    entries(path, false)
}

fn has_months(kind_dir: &Path) -> bool {
    subdirs(kind_dir).iter().any(|p| MONTH_DIR.is_match(&name_of(p))) || files(kind_dir).iter().any(|p| FILE_NAME.is_match(&name_of(p)))
}

/// {ライン名: そのラインの `集計` フォルダ}(ライン名の順)。指した段がずれていても拾う。
pub fn line_dirs(root: &Path) -> BTreeMap<String, PathBuf> {
    let mut found = BTreeMap::new();
    if !is_dir(root) {
        return found;
    }
    if name_of(root) == KIND_AGGREGATE && has_months(root) {
        found.insert(root.parent().map(name_of).unwrap_or_default(), root.to_path_buf());
        return found;
    }
    for child in subdirs(root) {
        let kind = child.join(KIND_AGGREGATE);
        if is_dir(&kind) {
            found.insert(name_of(&child), kind);
        }
    }
    if !found.is_empty() {
        return found;
    }
    let own = root.join(KIND_AGGREGATE);
    if is_dir(&own) && has_months(&own) {
        found.insert(name_of(root), own);
    }
    found
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    S(String),
    N(u128),
}

/// L-2 が L-10 より先に来るように、数字は数として並べる(Python の `_line_sort_key`)
pub fn line_sort_key(name: &str) -> Vec<(Part,)> {
    let mut out = Vec::new();
    let mut last = 0;
    for m in DIGITS.find_iter(name) {
        out.push((Part::S(name[last..m.start()].to_string()),));
        out.push((m.as_str().parse::<u128>().map(Part::N).unwrap_or_else(|_| Part::S(m.as_str().into())),));
        last = m.end();
    }
    out.push((Part::S(name[last..].to_string()),));
    out
}

pub fn sort_lines(names: &mut [String]) {
    names.sort_by(|a, b| line_sort_key(a).cmp(&line_sort_key(b)));
}

/// 大本(複数)から見つかったライン名。名前順・重複なし。
pub fn lines(roots: &[PathBuf]) -> Vec<String> {
    let mut set = HashSet::new();
    for r in roots {
        set.extend(line_dirs(r).into_keys());
    }
    let mut out: Vec<String> = set.into_iter().collect();
    sort_lines(&mut out);
    out
}

/// (年, 月, フォルダ)。古い順。
pub fn months(kind_dir: &Path) -> Vec<(i32, u32, PathBuf)> {
    subdirs(kind_dir)
        .into_iter()
        .filter_map(|sub| {
            let n = name_of(&sub);
            let c = MONTH_DIR.captures(&n)?;
            let (y, m) = (c[1].parse::<i32>().ok()?, c[2].parse::<u32>().ok()?);
            (1..=12).contains(&m).then_some((y, m, sub))
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct DayFiles {
    pub line: String,
    pub day: NaiveDate,
    pub folder: PathBuf,
    pub root: PathBuf,
    pub summary: Option<PathBuf>,
    pub detail: Option<PathBuf>,
    pub stop: Option<PathBuf>,
}

impl DayFiles {
    pub fn get(&self, kind: &str) -> Option<&PathBuf> {
        match kind {
            "summary" => self.summary.as_ref(),
            "detail" => self.detail.as_ref(),
            _ => self.stop.as_ref(),
        }
    }
    fn slot(&mut self, kind: &str) -> &mut Option<PathBuf> {
        match kind {
            "summary" => &mut self.summary,
            "detail" => &mut self.detail,
            _ => &mut self.stop,
        }
    }
    pub fn to_json(&self) -> Value {
        let mut files = Map::new();
        for k in FILE_KINDS {
            if let Some(p) = self.get(k) {
                files.insert(k.into(), json!(p.display().to_string()));
            }
        }
        json!({"line": self.line, "day": self.day.to_string(), "folder": self.folder.display().to_string(),
               "root": self.root.display().to_string(), "files": files})
    }
}

/// (種類, 日)。日の集計でなければ None。
fn parse_name(name: &str) -> Option<(&'static str, NaiveDate)> {
    if PERIOD_NAME.is_match(name) {
        return None;
    }
    let c = FILE_NAME.captures(name)?;
    let day = NaiveDate::parse_from_str(&c[2], "%Y-%m-%d").ok()?;
    let kind = match &c[1] {
        "集計" => "summary",
        "集計明細" => "detail",
        _ => "stop",
    };
    Some((kind, day))
}

fn collect(folder: &Path, line: &str, root: &Path, start: NaiveDate, end: NaiveDate, into: &mut BTreeMap<NaiveDate, DayFiles>) {
    for file in files(folder) {
        let Some((kind, day)) = parse_name(&name_of(&file)) else { continue };
        if day < start || day > end {
            continue;
        }
        let entry = into.entry(day).or_insert_with(|| DayFiles {
            line: line.into(), day, folder: folder.into(), root: root.into(), summary: None, detail: None, stop: None,
        });
        let slot = entry.slot(kind);
        if slot.is_none() {
            *slot = Some(file);
        }
    }
}

fn days_in_root(root: &Path, line: &str, start: NaiveDate, end: NaiveDate, into: &mut BTreeMap<NaiveDate, DayFiles>) {
    let Some(kind_dir) = line_dirs(root).remove(line) else { return };
    let first = (start.year(), start.month());
    let last = (end.year(), end.month());
    for (y, m, month_dir) in months(&kind_dir) {
        if (y, m) < first || (y, m) > last {
            continue; // 期間の外の月は開かない
        }
        for day_dir in subdirs(&month_dir) {
            if DAY_DIR.is_match(&name_of(&day_dir)) {
                collect(&day_dir, line, root, start, end, into);
            }
        }
        collect(&month_dir, line, root, start, end, into);
    }
    collect(&kind_dir, line, root, start, end, into);
}

/// 期間の各日の集計CSV。1つ目の大本が先、無い日・無い種類だけ2つ目から。
pub fn find_days(roots: &[PathBuf], line: &str, start: NaiveDate, end: NaiveDate) -> Vec<DayFiles> {
    let (start, end) = if end < start { (end, start) } else { (start, end) };
    let mut found = BTreeMap::new();
    for r in roots {
        days_in_root(r, line, start, end, &mut found);
    }
    found.into_values().collect()
}

pub fn find_day(roots: &[PathBuf], line: &str, day: NaiveDate) -> Option<DayFiles> {
    find_days(roots, line, day, day).into_iter().next()
}

/// いちばん新しい日(新しい月から順に見る ── 全部は開かない)
pub fn latest_day(roots: &[PathBuf], line: &str) -> Option<NaiveDate> {
    let mut best: Option<NaiveDate> = None;
    for root in roots {
        let Some(kind_dir) = line_dirs(root).remove(line) else { continue };
        for (y, m, _) in months(&kind_dir).into_iter().rev() {
            if let Some(b) = best {
                if (y, m) < (b.year(), b.month()) {
                    break;
                }
            }
            let start = NaiveDate::from_ymd_opt(y, m, 1).unwrap();
            let next = if m == 12 { NaiveDate::from_ymd_opt(y + 1, 1, 1) } else { NaiveDate::from_ymd_opt(y, m + 1, 1) }.unwrap();
            let mut got = BTreeMap::new();
            days_in_root(root, line, start, next - Duration::days(1), &mut got);
            if let Some((&newest, _)) = got.iter().next_back() {
                best = Some(best.map_or(newest, |b| b.max(newest)));
                break;
            }
        }
    }
    best
}

/// その年月の説明ファイル
pub fn month_notes(roots: &[PathBuf], line: &str, year: i32, month: u32) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for root in roots {
        let Some(kind_dir) = line_dirs(root).remove(line) else { continue };
        let folder = kind_dir.join(format!("{year:04}.{month:02}"));
        for name in [MONTH_README, MONTH_FORMULA] {
            if !out.iter().any(|(n, _)| n == name) && folder.join(name).is_file() {
                out.push((name.into(), folder.join(name)));
            }
        }
    }
    out
}

/// CSV を読む(BOM付きUTF-8を先に、だめなら CP932)。1行 = {見出し: 値}(足りない欄は無い)。
pub fn read_csv(path: &Path) -> Result<Vec<Vec<(String, String)>>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    let text = match String::from_utf8(bytes.clone()) {
        Ok(s) => s.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(s),
        Err(_) => {
            let (cow, _, bad) = encoding_rs::SHIFT_JIS.decode(&bytes);
            if bad {
                return Err(format!("{} の文字コードを読めません", path.display()));
            }
            cow.into_owned()
        }
    };
    let mut rdr = csv::ReaderBuilder::new().has_headers(false).flexible(true).from_reader(text.as_bytes());
    let mut records = rdr.records();
    let header: Vec<String> = loop {
        match records.next() {
            None => return Ok(Vec::new()),
            Some(Ok(r)) if r.len() == 1 && r[0].is_empty() => continue,
            Some(Ok(r)) => break r.iter().map(str::to_string).collect(),
            Some(Err(e)) => return Err(e.to_string()),
        }
    };
    let mut rows = Vec::new();
    for rec in records {
        let rec = rec.map_err(|e| e.to_string())?;
        if rec.len() == 1 && rec[0].is_empty() {
            continue; // 空の行は飛ばす(Python の DictReader と同じ)
        }
        let mut row: Vec<(String, String)> = Vec::new();
        for (i, h) in header.iter().enumerate() {
            if let Some(v) = rec.get(i) {
                if let Some(slot) = row.iter_mut().find(|(k, _)| k == h) {
                    slot.1 = v.to_string(); // 同じ見出しは後のものを使う
                } else {
                    row.push((h.clone(), v.to_string()));
                }
            }
        }
        rows.push(row);
    }
    Ok(rows)
}

/// 1行から欄の値
pub fn cell<'a>(row: &'a [(String, String)], key: &str) -> Option<&'a str> {
    row.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// 大本1つの中身(ライン・年月の数・いちばん新しい日)。例外にしない。
pub fn scan_root(root: &Path, with_latest: bool) -> Value {
    let mut scan = Map::new();
    scan.insert("root".into(), json!(root.display().to_string()));
    let exists = is_dir(root);
    scan.insert("exists".into(), json!(exists));
    scan.insert("level".into(), json!(""));
    scan.insert("lines".into(), json!([]));
    scan.insert("error".into(), json!(""));
    if !exists {
        scan.insert("error".into(), json!("フォルダがありません(共有に届いていないか、道が違います)"));
        return Value::Object(scan);
    }
    let found = line_dirs(root);
    if found.is_empty() {
        scan.insert("error".into(), json!("ラインのフォルダ(<ライン>\\集計\\)が見つかりません。日報管理ツールの「集計CSV・印刷用HTMLの出力パス」と同じフォルダを指してください"));
        return Value::Object(scan);
    }
    // Python は dict の入れた順の先頭(フォルダ名順で最初のライン)で段を決める
    let first = found.values().next().unwrap();
    let level = if first == root { "集計" } else if first.parent() == Some(root) { "ライン" } else { "大本" };
    scan.insert("level".into(), json!(level));
    let mut names: Vec<String> = found.keys().cloned().collect();
    sort_lines(&mut names);
    let mut rows = Vec::new();
    for name in names {
        let ml = months(&found[&name]);
        let latest = if with_latest { latest_day(&[root.to_path_buf()], &name) } else { None };
        rows.push(json!({
            "line": name,
            "months": ml.len(),
            "first_month": ml.first().map(|(y, m, _)| format!("{y}.{m:02}")).unwrap_or_default(),
            "last_month": ml.last().map(|(y, m, _)| format!("{y}.{m:02}")).unwrap_or_default(),
            "latest_day": latest.map(|d| d.to_string()).unwrap_or_default(),
        }));
    }
    scan.insert("lines".into(), Value::Array(rows));
    Value::Object(scan)
}

/// その大本で、ある日の集計CSVがどこにあるか(画面の説明用)
pub fn example_path(root: &Path, line: &str, day: Option<NaiveDate>) -> String {
    let ym = day.map(|d| format!("{:04}.{:02}", d.year(), d.month())).unwrap_or_else(|| "<yyyy.mm>".into());
    let dd = day.map(|d| format!("{:02}", d.day())).unwrap_or_else(|| "<dd>".into());
    let stamp = day.map(|d| d.to_string()).unwrap_or_else(|| "<yyyy-mm-dd>".into());
    root.join(line).join(KIND_AGGREGATE).join(ym).join(dd).join(format!("集計_{stamp}_{line}.csv")).display().to_string()
}
