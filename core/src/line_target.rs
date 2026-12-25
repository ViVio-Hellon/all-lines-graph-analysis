//! ライン毎目標(45度線)── all-tools `logic/line_target.py` / Python 版 `line_target.py` と同じ読み方・同じ線
//!
//! 目標は「1日あたりの枚数」。k 日目の累積目標 = 目標 × k(データのある日を数える)。
//! CSV は寛容に読む(`L-1,12` / タブ・空白区切り / 全角 / `#` の覚え書き)。読めない行は理由を残す。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde_json::{json, Map, Value};
use unicode_normalization::UnicodeNormalization;

pub const FILE_NAME: &str = "ライン毎目標.csv";
const SEPARATORS: [char; 3] = [',', '\t', ';'];
const COMMENT_MARKS: [&str; 3] = ["#", "//", "'"];

#[derive(Clone, Debug, Default)]
pub struct Targets {
    pub values: Vec<(String, f64)>,
    pub names: Vec<(String, String)>,
    pub problems: Vec<Value>,
    pub source: String,
    pub error: String,
}

fn set(map: &mut Vec<(String, f64)>, k: &str, v: f64) {
    if let Some(s) = map.iter_mut().find(|(x, _)| x == k) { s.1 = v } else { map.push((k.into(), v)) }
}

impl Targets {
    pub fn of(&self, line: &str) -> Option<f64> {
        let k = fold(line);
        self.values.iter().find(|(x, _)| *x == k).map(|(_, v)| *v).filter(|v| *v != 0.0)
    }
    fn name(&self, k: &str) -> String {
        self.names.iter().find(|(x, _)| x == k).map(|(_, n)| n.clone()).unwrap_or_else(|| k.to_string())
    }
    pub fn to_json(&self, lines: &[String]) -> Value {
        let mut values = Map::new();
        for (k, v) in &self.values {
            values.insert(self.name(k), json!(v));
        }
        let folded: Vec<String> = lines.iter().map(|l| fold(l)).collect();
        let unmatched: Vec<String> = if lines.is_empty() { Vec::new() } else {
            self.values.iter().filter(|(k, _)| !folded.contains(k)).map(|(k, _)| self.name(k)).collect()
        };
        json!({"source": self.source, "error": self.error, "problems": self.problems, "values": values, "unmatched": unmatched})
    }
}

fn nfkc(s: &str) -> String {
    s.nfkc().collect()
}

/// 突き合わせる形(全角→半角・大文字・区切り記号と空白を落とす)
pub fn fold(text: &str) -> String {
    let mut f = nfkc(text).trim().to_uppercase();
    for mark in ["-", "_", " ", "\u{3000}", ".", "．", "ー"] {
        f = f.replace(mark, "");
    }
    f
}

pub fn to_number(text: &str) -> Option<f64> {
    let f = nfkc(text).trim().replace(',', "").replace('\u{3000}', "");
    if f.is_empty() {
        return None;
    }
    f.replace('_', "").parse::<f64>().ok()
}

fn split(line: &str) -> Vec<String> {
    let folded = nfkc(line);
    for sep in SEPARATORS {
        if folded.contains(sep) {
            return folded.split(sep).map(|p| p.trim().to_string()).collect();
        }
    }
    folded.split_whitespace().map(str::to_string).collect()
}

/// Python の str.splitlines と同じ区切り
pub fn splitlines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(std::mem::take(&mut cur));
            }
            '\n' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}' => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn parse(text: &str, source: &str) -> Targets {
    let mut t = Targets { source: source.into(), ..Default::default() };
    let mut seen: Vec<(String, usize)> = Vec::new();
    for (i, raw) in splitlines(text).iter().enumerate() {
        let number = i + 1;
        let line = raw.trim().trim_start_matches('\u{feff}').to_string();
        if line.is_empty() || COMMENT_MARKS.iter().any(|m| line.starts_with(m)) {
            continue;
        }
        let parts: Vec<String> = split(&line).into_iter().filter(|p| !p.is_empty()).collect();
        let problem = |reason: String| json!({"line_no": number, "text": line, "reason": reason});
        if parts.len() < 2 {
            t.problems.push(problem("「ライン,目標」の形になっていません".into()));
            continue;
        }
        let key = fold(&parts[0]);
        if key.is_empty() {
            t.problems.push(problem("ライン名が空です".into()));
            continue;
        }
        let Some(value) = to_number(&parts[1]) else {
            t.problems.push(problem(format!("目標「{}」が数字として読めません", parts[1])));
            continue;
        };
        if value < 0.0 {
            t.problems.push(problem("目標がマイナスです".into()));
            continue;
        }
        if let Some((_, at)) = seen.iter().find(|(k, _)| *k == key) {
            t.problems.push(problem(format!("{} は {}行目にもあります(この行の値を使います)", parts[0], at)));
        }
        if let Some(s) = seen.iter_mut().find(|(k, _)| *k == key) { s.1 = number } else { seen.push((key.clone(), number)) }
        set(&mut t.values, &key, value);
        let name = nfkc(&parts[0]).trim().to_string();
        if let Some(s) = t.names.iter_mut().find(|(k, _)| *k == key) { s.1 = name } else { t.names.push((key, name)) }
    }
    t
}

/// 設定の道 → CSV。フォルダを指していれば、その下の `ライン毎目標.csv`。
pub fn resolve(path: Option<&Path>) -> Option<PathBuf> {
    let p = path?;
    Some(if p.is_dir() { p.join(FILE_NAME) } else { p.to_path_buf() })
}

type Stamp = (u64, Option<SystemTime>);
static CACHE: Mutex<Option<HashMap<PathBuf, (Stamp, Targets)>>> = Mutex::new(None);

/// 読む(大きさ・更新時刻が同じなら読み直さない)。例外にしない。
pub fn load(path: Option<&Path>) -> Targets {
    let Some(target) = resolve(path) else {
        return Targets { error: "ライン毎目標のCSVを決めていません(設定の参照設定)".into(), ..Default::default() };
    };
    let Ok(meta) = std::fs::metadata(&target) else {
        return Targets { source: target.display().to_string(), error: format!("ライン毎目標のCSVがありません: {}", target.display()), ..Default::default() };
    };
    let stamp = (meta.len(), meta.modified().ok());
    if let Some(Some((s, t))) = CACHE.lock().unwrap().as_ref().map(|m| m.get(&target).cloned()) {
        if s == stamp {
            return t;
        }
    }
    let raw = std::fs::read(&target).unwrap_or_default();
    let text = match String::from_utf8(raw.clone()) {
        Ok(s) => s.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(s),
        Err(_) => {
            let (cow, _, bad) = encoding_rs::SHIFT_JIS.decode(&raw);
            if bad {
                return Targets { source: target.display().to_string(), error: "ライン毎目標のCSVの文字コードを読めません".into(), ..Default::default() };
            }
            cow.into_owned()
        }
    };
    let t = parse(&text, &target.display().to_string());
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(target, (stamp, t.clone()));
    t
}

/// 区切りごとの 45度線(目標 × その区切りまでのデータのある日数)。最初のデータの前は null。
pub fn cumulative(target: Option<f64>, data_days: &[usize]) -> Vec<Option<f64>> {
    let Some(t) = target.filter(|t| *t != 0.0) else { return vec![None; data_days.len()] };
    let mut total = 0usize;
    data_days
        .iter()
        .map(|n| {
            total += n;
            (total > 0).then(|| t * total as f64)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lenient_like_all_tools() {
        let t = parse("# 覚え書き\nL-1,12\nＬＶＣ，１１９\n機側\t100\nL-2,abc\nL1,15\n", "x");
        assert_eq!(t.of("l-1"), Some(15.0));
        assert_eq!(t.of("LVC"), Some(119.0));
        assert_eq!(t.of("機側"), Some(100.0));
        let reasons: Vec<String> = t.problems.iter().map(|p| p["reason"].as_str().unwrap().to_string()).collect();
        assert!(reasons.iter().any(|r| r.contains("数字として読めません")));
        assert!(reasons.iter().any(|r| r.contains("2行目にもあります")));
        assert_eq!(cumulative(Some(60.0), &[1, 1, 0, 0]), vec![Some(60.0), Some(120.0), Some(120.0), Some(120.0)]);
        assert_eq!(cumulative(Some(60.0), &[0, 1]), vec![None, Some(60.0)]);
    }
}
