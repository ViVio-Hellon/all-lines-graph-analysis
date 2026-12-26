//! 試験の置き場所を一時フォルダへ閉じ込める(本物のローカル領域・配布設定を触らない)
//! と、all-tools と同じ見出し・同じ置き方の集計CSVの見本。
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use chrono::{Datelike, NaiveDate};

static LOCK: Mutex<()> = Mutex::new(());

/// 試験1つぶんの置き場所。環境変数はプロセスに1つなので、試験は1つずつ動かす。
pub struct Env {
    pub tmp: tempfile::TempDir,
    _guard: MutexGuard<'static, ()>,
}

impl Env {
    pub fn path(&self) -> &Path {
        self.tmp.path()
    }
}

pub fn env() -> Env {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::Builder::new().prefix("alg_test_").tempdir().unwrap();
    let p = tmp.path();
    std::env::set_var("ALG_LOCAL_DIR", p.join("local"));
    std::env::set_var("ALG_DIST_DIR", p.join("app").join("配布設定"));
    std::env::set_var("LOCALAPPDATA", p.join("appdata"));
    std::env::set_var("ALG_LOCK_DIR", p.join("lock"));
    std::env::set_var("ALG_QUIET", "1");
    std::env::remove_var("ALG_STORE_PACKAGES");
    std::fs::create_dir_all(p.join("lock")).unwrap();
    alg_core::agg_data::clear_cache();
    alg_core::router::admin_close();
    Env { tmp, _guard: guard }
}

pub fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

pub const SUMMARY_HEADER: [&str; 15] = ["日付", "ライン", "直", "合計枚数", "合計重量(t)", "作業時間合計(分)", "稼働時間合計(分)",
    "操業時間(分)", "管理ロス設備停止(分)", "段取り・突発停止(分)", "ハンドリング停止(分)", "その他(分)", "停止合計(分)", "稼働率(%)", "生産性(t/h)"];
pub const STOP_HEADER: [&str; 15] = ["日付", "ライン", "直", "区分", "分類", "記号", "内訳", "ページ", "行", "LOTNO", "停止の位置",
    "回数", "停止時間(分)", "その直の停止に占める割合(%)", "休憩の時刻"];
pub const DETAIL_HEADER: [&str; 12] = ["日付", "ライン", "直", "ページ", "行", "係数処理ﾛｯﾄ数", "ロット№", "材・調質",
    "梱包数量 梱包単位 包数", "作業人数", "実績合計 枚数", "実績合計 重量"];

#[derive(Default, Clone, Copy)]
pub struct Stops {
    pub loss: f64,
    pub sudden: f64,
    pub handling: f64,
    pub other: f64,
}

/// 1直ぶん。稼働率・生産性は all-tools と同じ式で入れる(ShiftAggregate)
pub fn shift_row(day: NaiveDate, line: &str, shift: &str, sheets: f64, weight_t: f64, s: Stops) -> Vec<String> {
    let stop = s.loss + s.sudden + s.handling + s.other;
    let operating = 1440.0 - stop;
    let prod = if operating > 0.0 { weight_t / (operating / 60.0) } else { 0.0 };
    vec![
        format!("{}年{}月{}日", day.year(), day.month(), day.day()), line.into(), shift.into(),
        format!("{sheets:.0}"), format!("{weight_t:.2}"), "400".into(), format!("{operating:.0}"),
        format!("{:.0}", 1440.0 - s.loss - s.other), format!("{:.0}", s.loss), format!("{:.0}", s.sudden),
        format!("{:.0}", s.handling), format!("{:.0}", s.other), format!("{stop:.0}"),
        format!("{:.1}", operating / 1440.0 * 100.0), format!("{prod:.2}"),
    ]
}

fn write_csv(path: &Path, header: &[&str], rows: &[Vec<String>]) {
    let mut buf: Vec<u8> = "\u{feff}".as_bytes().to_vec();
    {
        let mut w = csv::WriterBuilder::new().terminator(csv::Terminator::CRLF).from_writer(&mut buf);
        w.write_record(header).unwrap();
        for r in rows {
            w.write_record(r).unwrap();
        }
    }
    std::fs::write(path, buf).unwrap();
}

pub fn day_folder(root: &Path, line: &str, day: NaiveDate) -> PathBuf {
    root.join(line).join("集計").join(format!("{:04}.{:02}", day.year(), day.month())).join(format!("{:02}", day.day()))
}

/// (直, 分類, 記号, 内訳, 回数, 分) / (直, ロット, 包数)
pub type StopLine<'a> = (&'a str, &'a str, &'a str, &'a str, i64, f64);
pub type DetailLine<'a> = (&'a str, &'a str, Option<f64>);

pub fn write_day(root: &Path, line: &str, day: NaiveDate, shifts: &[Vec<String>], stops: Option<&[StopLine]>, details: Option<&[DetailLine]>) -> PathBuf {
    let folder = day_folder(root, line, day);
    std::fs::create_dir_all(&folder).unwrap();
    let stamp = day.to_string();
    write_csv(&folder.join(format!("集計_{stamp}_{line}.csv")), &SUMMARY_HEADER, shifts);
    if let Some(stops) = stops {
        let mut rows = Vec::new();
        for (shift, kind, code, name, count, minutes) in stops {
            rows.push(vec![stamp.clone(), line.into(), shift.to_string(), "直の合計".into(), kind.to_string(), code.to_string(), name.to_string(),
                           "".into(), "".into(), "".into(), "".into(), count.to_string(), minutes.to_string(), "".into(), "".into()]);
            // 足すと二重になる行(読まないこと)
            rows.push(vec![stamp.clone(), line.into(), shift.to_string(), "1件ずつ".into(), kind.to_string(), code.to_string(), name.to_string(),
                           "1".into(), "1".into(), "1234567".into(), "作業停止①".into(), "1".into(), minutes.to_string(), "".into(), "".into()]);
        }
        write_csv(&folder.join(format!("停止内訳_{stamp}_{line}.csv")), &STOP_HEADER, &rows);
    }
    if let Some(details) = details {
        let rows: Vec<Vec<String>> = details
            .iter()
            .enumerate()
            .map(|(i, (shift, lot, packages))| vec![stamp.clone(), line.into(), shift.to_string(), "1".into(), (i + 1).to_string(), "".into(),
                 lot.to_string(), "A5052".into(), packages.map(|p| p.to_string()).unwrap_or_default(), "3".into(), "100".into(), "1000".into()])
            .collect();
        write_csv(&folder.join(format!("集計明細_{stamp}_{line}.csv")), &DETAIL_HEADER, &rows);
    }
    folder
}

/// 中身は気にしない集計CSVを、3種類とも置く
pub fn make_agg(base: &Path, line: &str, days: &[NaiveDate]) {
    for day in days {
        let folder = day_folder(base, line, *day);
        std::fs::create_dir_all(&folder).unwrap();
        for head in ["集計", "集計明細", "停止内訳"] {
            std::fs::write(folder.join(format!("{head}_{day}_{line}.csv")), "\u{feff}直,生産重量(kg)\n1直,1200\n").unwrap();
        }
    }
}

pub fn set(key: &str, value: &str) {
    assert!(alg_core::user_settings::save(key, serde_json::json!(value)));
}

// ----------------------------------------------------------------------
// 振り分け(router)を通して呼ぶ
// ----------------------------------------------------------------------
pub fn call(method: &str, target: &str, body: Option<serde_json::Value>, transport: alg_core::router::Transport, origin: Option<&str>) -> (u16, String, Vec<u8>) {
    let host = match transport {
        alg_core::router::Transport::Http(p) => format!("127.0.0.1:{p}"),
        alg_core::router::Transport::Bridge => "app.localhost".into(),
    };
    let mut headers = vec![("Host".to_string(), host)];
    if let Some(o) = origin {
        headers.push(("Origin".to_string(), o.to_string()));
    }
    let raw = body.map(|b| serde_json::to_vec(&b).unwrap()).unwrap_or_default();
    let r = alg_core::router::handle(&alg_core::router::Request { method, target, headers: &headers, body: &raw, transport });
    (r.status, r.content_type, r.body)
}

pub fn get(target: &str) -> serde_json::Value {
    let (status, _, body) = call("GET", target, None, alg_core::router::Transport::Http(8741), None);
    assert!(status == 200 || status == 404, "{target}: {status}");
    serde_json::from_slice(&body).unwrap()
}

pub fn post(target: &str, body: serde_json::Value) -> serde_json::Value {
    let (status, _, out) = call("POST", target, Some(body), alg_core::router::Transport::Http(8741), Some("http://127.0.0.1:8741"));
    assert_eq!(status, 200, "{target}: {}", String::from_utf8_lossy(&out));
    serde_json::from_slice(&out).unwrap()
}

// ----------------------------------------------------------------------
// 見本データ(作り物の数): 日曜は稼働なし(ファイルが無い = 欠損)・L-10 は3直なし
// ----------------------------------------------------------------------
pub const REASONS: [(&str, &str, &str); 5] = [("管理ロス設備停止", "1", "設備点検"), ("段取り・突発停止", "ア", "段取り替え"),
    ("段取り・突発停止", "イ", "機械トラブル"), ("ハンドリング停止", "A", "ﾌｫｰｸ待ち"), ("ハンドリング停止", "B", "資材待ち")];

/// 決まった種から作る小さな乱数(同じ引数なら毎回同じ見本になる)
struct Rnd(u64);
impl Rnd {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn pick(&mut self, xs: &[f64]) -> f64 {
        xs[(self.next() % xs.len() as u64) as usize]
    }
    fn int(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % (hi - lo + 1) as u64) as i64
    }
    fn uniform(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (self.next() % 1_000_000) as f64 / 1_000_000.0 * (hi - lo)
    }
}

pub fn generate(root: &Path, lines: &[&str], start: NaiveDate, days: i64, seed: u64) {
    let mut rnd = Rnd(seed.max(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    for (li, line) in lines.iter().enumerate() {
        for n in 0..days {
            let day = start + chrono::Duration::days(n);
            if day.weekday() == chrono::Weekday::Sun {
                continue;
            }
            let (mut shifts, mut stops, mut details) = (Vec::new(), Vec::new(), Vec::new());
            for shift in ["1直", "2直", "3直"] {
                if line.ends_with("10") && shift == "3直" {
                    continue;
                }
                let st = Stops { loss: rnd.pick(&[0.0, 0.0, 15.0, 30.0]), sudden: rnd.pick(&[0.0, 10.0, 25.0, 60.0]),
                                 handling: rnd.pick(&[0.0, 5.0, 20.0]), other: rnd.pick(&[0.0, 0.0, 0.0, 10.0]) };
                let sheets = rnd.int(300, 900) as f64 * (1.0 + li as f64 * 0.15);
                shifts.push(shift_row(day, line, shift, sheets, sheets * rnd.uniform(0.9, 1.3) / 100.0, st));
                for (kind, code, name) in REASONS {
                    let m = match kind { "管理ロス設備停止" => st.loss, "段取り・突発停止" => st.sudden, _ => st.handling };
                    if m > 0.0 {
                        stops.push((shift, kind, code, name, 1, m / 2.0));
                    }
                }
                for _ in 0..rnd.int(3, 8) {
                    details.push((shift, rnd.int(1_000_000, 9_999_999).to_string(), Some(rnd.int(2, 12) as f64)));
                }
            }
            let details: Vec<DetailLine> = details.iter().map(|(s, l, p)| (*s, l.as_str(), *p)).collect();
            write_day(root, line, day, &shifts, Some(&stops), Some(&details));
        }
    }
}
