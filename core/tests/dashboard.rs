//! ダッシュボード: 集計値と式は all-tools を正とする・欠損と0を分ける・保存と復元(Python 版 test_dashboard と同じ確かめ)
mod common;
use alg_core::{agg_data, config, dash_store, dashboard, metrics, user_settings};
use chrono::NaiveDate;
use common::*;
use serde_json::{json, Map, Value};

fn d1() -> NaiveDate { d(2026, 11, 2) }
fn d2() -> NaiveDate { d(2026, 11, 3) }
fn d3() -> NaiveDate { d(2026, 11, 9) }

fn st(loss: f64, sudden: f64, handling: f64, other: f64) -> Stops {
    Stops { loss, sudden, handling, other }
}

fn metrics_setup(e: &Env) -> std::path::PathBuf {
    let root = e.path().join("集計出力");
    write_day(&root, "L-1", d1(),
              &[shift_row(d1(), "L-1", "1直", 500.0, 6.0, st(30.0, 60.0, 0.0, 0.0)), shift_row(d1(), "L-1", "2直", 300.0, 3.0, st(0.0, 0.0, 20.0, 10.0))],
              Some(&[("1直", "段取り・突発停止", "ア", "段取り替え", 2, 60.0), ("1直", "管理ロス設備停止", "1", "設備点検", 1, 30.0),
                     ("2直", "ハンドリング停止", "A", "ﾌｫｰｸ待ち", 1, 20.0)]),
              Some(&[("1直", "1111111", Some(5.0)), ("1直", "2222222", None), ("2直", "3333333", Some(4.0))]));
    write_day(&root, "L-1", d2(), &[shift_row(d2(), "L-1", "1直", 0.0, 0.0, Stops::default())], None, None); // 動いたが 0 枚
    set(config::KEY_AGG_ROOT, &root.display().to_string());
    root
}

fn compute(root: &std::path::Path, key: &str, chart: &str, grain: &str, start: NaiveDate, end: NaiveDate, shift: &str) -> Map<String, Value> {
    let days = agg_data::load(&[root.to_path_buf()], "L-1", start, end).unwrap();
    metrics::compute(&days, metrics::by_key(key).unwrap(), start, end, grain, chart, shift)
}

fn first(r: &Map<String, Value>) -> f64 {
    r["series"][0]["values"][0].as_f64().unwrap()
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-7, "{a} != {b}");
}

fn pairs(r: &Map<String, Value>) -> Vec<(String, Value)> {
    r["labels"].as_array().unwrap().iter().zip(r["series"][0]["values"].as_array().unwrap()).map(|(l, v)| (l.as_str().unwrap().to_string(), v.clone())).collect()
}

fn spec(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

#[test]
fn sum_keeps_missing_apart_from_zero() {
    let e = env();
    let root = metrics_setup(&e);
    let r = compute(&root, "sheets", "bar", "day", d1(), d3(), "");
    let v: std::collections::HashMap<String, Value> = pairs(&r).into_iter().collect();
    assert_eq!(v["11/2"], json!(800.0));
    assert_eq!(v["11/3"], json!(0.0)); // 0 と書いてある
    assert!(v["11/4"].is_null()); // ファイルが無い = データなし
    assert_eq!(r["total"], json!(800.0));
}

#[test]
fn rates_follow_all_tools() {
    let e = env();
    let root = metrics_setup(&e);
    let one = compute(&root, "rate", "line", "day", d1(), d1(), "1直");
    close(first(&one), (1440.0 - 90.0) / 1440.0 * 100.0);
    let csv_rate = agg_data::load(&[root.clone()], "L-1", d1(), d1()).unwrap()[0].shifts[0].rate_pct.unwrap();
    close((first(&one) * 10.0).round() / 10.0, csv_rate);
    // 「日別稼働率推移」: その日の全直を足して (1440 − 停止合計 120) ÷ 1440
    close(first(&compute(&root, "rate", "line", "day", d1(), d1(), "")), (1440.0 - 120.0) / 1440.0 * 100.0);
    // 週: 11/2 と 11/3。データの無い日は数えない
    close(first(&compute(&root, "rate", "line", "week", d1(), d(2026, 11, 8), "")), (2880.0 - 120.0) / 2880.0 * 100.0);
}

#[test]
fn rate_is_not_clamped_like_all_tools() {
    let e = env();
    let root = e.path().join("多い停止");
    let rows: Vec<_> = ["1直", "2直", "3直"].iter().map(|s| shift_row(d1(), "L-9", s, 1.0, 0.1, st(0.0, 600.0, 0.0, 0.0))).collect();
    write_day(&root, "L-9", d1(), &rows, None, None);
    let days = agg_data::load(&[root], "L-9", d1(), d1()).unwrap();
    let r = metrics::compute(&days, metrics::by_key("rate").unwrap(), d1(), d1(), "day", "line", "");
    close(first(&r), (1440.0 - 1800.0) / 1440.0 * 100.0);
}

#[test]
fn productivity_matches_shift_formula_and_rolls_up() {
    let e = env();
    let root = metrics_setup(&e);
    close(first(&compute(&root, "productivity", "bar", "day", d1(), d1(), "1直")), 6.0 / ((1440.0 - 90.0) / 60.0));
    close(first(&compute(&root, "productivity", "bar", "day", d1(), d1(), "")), 9.0 / ((1440.0 - 120.0) / 60.0));
    close(first(&compute(&root, "productivity", "bar", "week", d1(), d3(), "")), 9.0 / ((2880.0 - 120.0) / 60.0));
}

#[test]
fn ratio_cannot_be_stacked_or_pie() {
    let _e = env();
    assert!(!metrics::by_key("rate").unwrap().chart_reason("pie").is_empty());
    assert!(dashboard::graph(&spec(json!({"metric": "rate", "chart": "pie", "start": "2026-11-01", "end": "2026-11-30"}))).is_err());
}

#[test]
fn stacked_by_shift_and_pie() {
    let e = env();
    let root = metrics_setup(&e);
    let s = compute(&root, "sheets", "stacked", "day", d1(), d3(), "");
    let names: Vec<&str> = s["series"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["1直", "2直"]);
    let pie = compute(&root, "weight", "pie", "day", d1(), d3(), "");
    assert_eq!(pairs(&pie), vec![("1直".into(), json!(6.0)), ("2直".into(), json!(3.0))]);
}

#[test]
fn stop_reasons_read_only_shift_totals_and_kinds() {
    let e = env();
    let root = metrics_setup(&e);
    let r = compute(&root, "stop_reason_min", "pie", "day", d1(), d3(), "");
    assert_eq!(pairs(&r), vec![("段取り替え".into(), json!(60.0)), ("設備点検".into(), json!(30.0)), ("ﾌｫｰｸ待ち".into(), json!(20.0))]);
    let c = compute(&root, "stop_reason_count", "hbar", "day", d1(), d3(), "");
    assert_eq!(pairs(&c)[0], ("段取り替え".into(), json!(2.0)));
    let k = compute(&root, "stop_kinds", "pie", "day", d1(), d3(), "");
    assert_eq!(pairs(&k), vec![("管理ロス設備停止".into(), json!(30.0)), ("段取り・突発停止".into(), json!(60.0)),
                               ("ハンドリング停止".into(), json!(20.0)), ("その他停止".into(), json!(10.0))]);
}

#[test]
fn lots_and_packages_from_detail() {
    let e = env();
    let root = metrics_setup(&e);
    assert_eq!(first(&compute(&root, "lots", "bar", "day", d1(), d1(), "")), 3.0);
    assert_eq!(first(&compute(&root, "packages", "bar", "day", d1(), d1(), "")), 9.0);
    // 11/3 は明細CSVが無い → データなし(0 にしない)
    assert!(compute(&root, "lots", "bar", "day", d2(), d2(), "")["series"][0]["values"][0].is_null());
}

#[test]
fn month_and_year_buckets() {
    let e = env();
    let root = metrics_setup(&e);
    assert_eq!(compute(&root, "sheets", "bar", "month", d1(), d3(), "")["labels"], json!(["2026.11"]));
    let r = compute(&root, "sheets", "bar", "year", d(2025, 12, 1), d3(), "");
    assert_eq!(r["labels"], json!(["2025年", "2026年"]));
    assert_eq!(r["series"][0]["values"], json!([null, 800.0]));
}

#[test]
fn graph_returns_one_result_per_line() {
    let e = env();
    let root = metrics_setup(&e);
    write_day(&root, "L-2", d1(), &[shift_row(d1(), "L-2", "1直", 100.0, 1.0, Stops::default())], None, None);
    let body = dashboard::graph(&spec(json!({"metric": "sheets", "chart": "bar", "start": "2026-11-01", "end": "2026-11-30", "lines": ["L-1", "L-2", "L-9"]}))).unwrap();
    let lines: Vec<&str> = body["lines"].as_array().unwrap().iter().map(|l| l["line"].as_str().unwrap()).collect();
    assert_eq!(lines, vec!["L-1", "L-2", "L-9"]);
    assert!(!body["lines"][2]["error"].as_str().unwrap().is_empty());
    assert_eq!(body["lines"][1]["result"]["total"], json!(100.0));
}

#[test]
fn unavailable_metric_is_refused_with_reason() {
    let _e = env();
    let err = dashboard::graph(&spec(json!({"metric": "sheets_per_hour", "chart": "bar", "start": "2026-11-01", "end": "2026-11-02"}))).unwrap_err();
    assert!(err.0.contains("独自"));
}

#[test]
fn csv_export_writes_to_export_dir() {
    let e = env();
    metrics_setup(&e);
    let out = e.path().join("書き出し");
    set(config::KEY_EXPORT_DIR, &out.display().to_string());
    let r = dashboard::export_csv("朝会", &[json!({"metric": "sheets", "chart": "bar", "start": "2026-11-02", "end": "2026-11-03", "lines": ["L-1"], "title": "枚数"})]).unwrap();
    let path = std::path::PathBuf::from(r["path"].as_str().unwrap());
    assert!(path.starts_with(&out));
    let raw = std::fs::read(&path).unwrap();
    assert!(raw.starts_with("\u{feff}".as_bytes()));
    let text = String::from_utf8(raw).unwrap();
    assert!(text.contains("朝会,枚数,L-1,生産枚数,枚"));
    assert!(text.contains(",800.0,")); // Python 版と同じ数の書き方
}

#[test]
fn png_export_needs_png_data() {
    let e = env();
    set(config::KEY_EXPORT_DIR, &e.path().join("書き出し").display().to_string());
    assert!(dashboard::export_png("a", "b", "data:image/jpeg;base64,AA==").is_err());
    let r = dashboard::export_png("画面:1", "L-1/枚数", "data:image/png;base64,iVBORw0KGgo=").unwrap();
    let name = std::path::Path::new(r["path"].as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("グラフ分析_画面1_L-1枚数_"), "{name}");
}

// ----------------------------------------------------------------------
// 保存
// ----------------------------------------------------------------------
#[test]
fn create_save_conflict_duplicate_delete() {
    let _e = env();
    let cfg = json!({"common": {"all_lines": false, "lines": ["L-1"], "grain": "week"},
                     "charts": [{"id": "a", "metric": "rate", "chart": "pie", "x": 30, "w": 1, "own": {"grain": "month"}}]});
    let item = dash_store::create(Some(&json!("朝会")), &cfg).unwrap();
    let c = &item["config"]["charts"][0];
    assert_eq!(c["chart"], "bar"); // 率は円にできない → 棒へ
    assert_eq!((c["x"].as_i64(), c["w"].as_i64()), (Some(11), Some(2)));
    assert_eq!(c["own"], json!({"grain": "month"}));
    assert_eq!(dash_store::create(Some(&json!("朝会")), &cfg).unwrap_err().reason, "duplicate_name");
    let id = item["id"].as_i64().unwrap();
    let saved = dash_store::save(id, &cfg, item["revision"].as_i64(), None).unwrap();
    assert_eq!(saved["revision"], 2);
    assert_eq!(dash_store::save(id, &cfg, Some(1), None).unwrap_err().reason, "conflict");
    assert_eq!(dash_store::duplicate(id, None).unwrap()["name"], "朝会 のコピー");
    assert_eq!(dash_store::duplicate(id, None).unwrap()["name"], "朝会 のコピー (2)");
    dash_store::delete(id).unwrap();
    assert_eq!(dash_store::list_all("").unwrap().len(), 2);
    assert_eq!(dash_store::list_all("コピー (2)").unwrap().len(), 1);
}

#[test]
fn switch_view_and_pinned_lines_are_kept() {
    let _e = env();
    let item = dash_store::create(Some(&json!("切替")), &json!({"common": {"switch": true, "current": "L-2"},
        "charts": [{"id": "p", "metric": "weight", "own": {"lines": ["L-1"]}}]})).unwrap();
    let c = &item["config"];
    assert_eq!((c["common"]["switch"].as_bool(), c["common"]["current"].as_str()), (Some(true), Some("L-2")));
    assert_eq!(c["charts"][0]["own"], json!({"lines": ["L-1"]}));
}

#[test]
fn survives_restart() {
    let _e = env();
    let item = dash_store::create(Some(&json!("復元")), &json!({"charts": [{"id": "x", "metric": "weight", "chart": "line", "x": 3, "y": 4, "w": 5, "h": 6}]})).unwrap();
    let id = item["id"].as_i64().unwrap();
    dash_store::set_last_opened(Some(id));
    let again = dash_store::get(id).unwrap()["config"]["charts"][0].clone();
    assert_eq!((again["x"].as_i64(), again["y"].as_i64(), again["w"].as_i64(), again["h"].as_i64(), again["chart"].as_str()),
               (Some(3), Some(4), Some(5), Some(6), Some("line")));
    assert_eq!(dash_store::last_opened(), Some(id));
    assert!(dash_store::path().to_string_lossy().ends_with(".sqlite3"));
}

#[test]
fn reads_sqlite_written_by_python_version() {
    // Python 版の dash_store が書いた行(config は json.dumps(ensure_ascii=False))をそのまま読む
    let _e = env();
    let path = dash_store::path();
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch("CREATE TABLE dashboards (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, config TEXT NOT NULL,
        created_at TEXT NOT NULL, updated_at TEXT NOT NULL, revision INTEGER NOT NULL DEFAULT 1);
        CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        INSERT INTO meta VALUES('schema','1'); INSERT INTO meta VALUES('last_opened','7');").unwrap();
    con.execute("INSERT INTO dashboards(id,name,config,created_at,updated_at,revision) VALUES(7,'朝会',?, '2026-11-01 08:00:00','2026-11-02 09:00:00',4)",
                [r#"{"version": 1, "common": {"all_lines": false, "lines": ["L-1"], "palette": "C"}, "charts": [{"id": "g1", "metric": "sheets", "chart": "combo", "x": 0, "y": 0, "w": 6, "h": 4, "own": {}, "combo": {"bars": "total", "line": "cumulative", "metric2": "rate", "target": true}, "style": {"color": "", "legend": true, "labels": false, "same_scale": true, "y_min": null, "y_max": null}}]}"#]).unwrap();
    drop(con);
    assert_eq!(dash_store::last_opened(), Some(7));
    let item = dash_store::get(7).unwrap();
    assert_eq!(item["revision"], 4);
    assert_eq!(item["config"]["common"]["palette"], "C");
    assert_eq!(item["config"]["charts"][0]["combo"]["bars"], "total");
    // 書いた形も Python 版と同じ文字(区切りは ", " と ": ")
    let saved = dash_store::save(7, &item["config"], Some(4), None).unwrap();
    assert_eq!(saved["revision"], 5);
    let con = rusqlite::Connection::open(&path).unwrap();
    let text: String = con.query_row("SELECT config FROM dashboards WHERE id=7", [], |r| r.get(0)).unwrap();
    assert!(text.starts_with(r#"{"version": 1, "common": {"all_lines": false, "lines": ["L-1"], "period": {"preset": "this_month""#), "{text}");
}

// ----------------------------------------------------------------------
// 目標の45度線・組み合わせ
// ----------------------------------------------------------------------
fn combo_setup(e: &Env) {
    let root = e.path().join("集計出力");
    write_day(&root, "L-1", d1(), &[shift_row(d1(), "L-1", "1直", 50.0, 0.5, Stops::default()), shift_row(d1(), "L-1", "2直", 30.0, 0.3, Stops::default())], None, None);
    write_day(&root, "L-1", d2(), &[shift_row(d2(), "L-1", "1直", 20.0, 0.2, Stops::default())], None, None);
    set(config::KEY_AGG_ROOT, &root.display().to_string());
}

#[test]
fn combo_cumulative_and_45_degree_target() {
    let e = env();
    combo_setup(&e);
    std::fs::write(e.path().join("ライン毎目標.csv"), "L-1,60\n").unwrap();
    set(config::KEY_LINE_TARGET_FILE, &e.path().display().to_string()); // フォルダでもよい
    let body = dashboard::graph(&spec(json!({"metric": "sheets", "chart": "combo", "start": "2026-11-02", "end": "2026-11-05", "lines": ["L-1"],
                                              "combo": {"bars": "stacked", "line": "cumulative"}}))).unwrap();
    let r = &body["lines"][0]["result"];
    let names: Vec<&str> = r["series"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["1直合計", "2直合計"]);
    let over: std::collections::HashMap<&str, &Value> = r["overlays"].as_array().unwrap().iter().map(|o| (o["kind"].as_str().unwrap(), &o["values"])).collect();
    assert_eq!(over["cumulative"], &json!([80.0, 100.0, 100.0, 100.0])); // データの無い日は横ばい
    assert_eq!(over["target"], &json!([60.0, 120.0, 120.0, 120.0])); // 目標 × データのある日数
}

#[test]
fn target_missing_is_explained_not_silent() {
    let e = env();
    combo_setup(&e);
    let body = dashboard::graph(&spec(json!({"metric": "sheets", "chart": "combo", "start": "2026-11-02", "end": "2026-11-03", "lines": ["L-1"]}))).unwrap();
    let r = &body["lines"][0]["result"];
    assert!(!r["overlays"].as_array().unwrap().iter().any(|o| o["kind"] == "target"));
    assert!(r["target_note"].as_str().unwrap().contains("決めていません"));
}

#[test]
fn combo_with_another_metric_and_ratio_refused() {
    let e = env();
    combo_setup(&e);
    let body = dashboard::graph(&spec(json!({"metric": "weight", "chart": "combo", "start": "2026-11-02", "end": "2026-11-03", "lines": ["L-1"],
                                              "combo": {"bars": "total", "line": "metric", "metric2": "rate"}}))).unwrap();
    let r = &body["lines"][0]["result"];
    assert_eq!(r["overlays"][0]["unit"], "%");
    assert_eq!(r["series"].as_array().unwrap().len(), 1);
    assert!(dashboard::graph(&spec(json!({"metric": "rate", "chart": "combo", "start": "2026-11-02", "end": "2026-11-03"}))).is_err());
}

// ----------------------------------------------------------------------
// 見た目の選び方
// ----------------------------------------------------------------------
#[test]
fn look_defaults_choices_and_screen_keys() {
    let _e = env();
    let c = dash_store::normalize(&json!({}))["common"].clone();
    assert_eq!((c["palette"].as_str(), c["marker"].as_str(), c["separator"].as_bool()), (Some("B"), Some("white"), Some(true)));
    assert_eq!((c["flash"].as_bool(), c["flash_follow"].as_bool(), c["flash_lines"].clone()), (Some(true), Some(true), json!([])));
    let c = dash_store::normalize(&json!({"common": {"palette": "A", "marker": "navy", "separator": false}}))["common"].clone();
    assert_eq!((c["palette"].as_str(), c["marker"].as_str(), c["separator"].as_bool()), (Some("A"), Some("navy"), Some(false)));
    let c = dash_store::normalize(&json!({"common": {"palette": "Z", "marker": "red"}}))["common"].clone();
    assert_eq!((c["palette"].as_str(), c["marker"].as_str()), (Some("B"), Some("white")));
    let js = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../web/dashboard.js")).unwrap();
    for key in dash_store::PALETTES {
        assert!(js.contains(&format!("\n  {key}: {{ label:")), "{key}");
    }
    for key in dash_store::MARKERS {
        assert!(js.contains(&format!("{key}: {{ label:")), "{key}");
    }
}

// ----------------------------------------------------------------------
// 画面の API(振り分けを通す)
// ----------------------------------------------------------------------
#[test]
fn api_flow() {
    let e = env();
    let root = e.path().join("集計出力");
    write_day(&root, "L-1", d1(), &[shift_row(d1(), "L-1", "1直", 500.0, 6.0, Stops::default())], None, None);
    set(config::KEY_AGG_ROOT, &root.display().to_string());
    let (status, ctype, body) = call("GET", "/dashboard", None, alg_core::router::Transport::Http(8741), None);
    assert_eq!((status, ctype.as_str()), (200, "text/html; charset=utf-8"));
    assert!(String::from_utf8(body).unwrap().contains("グラフ追加"));
    assert_eq!(get("/api/dash/meta")["lines"], json!(["L-1"]));
    let data = post("/api/dash/data", json!({"metric": "sheets", "chart": "bar", "start": "2026-11-01", "end": "2026-11-30", "grain": "week"}));
    assert_eq!(data["ok"], true);
    assert_eq!(data["lines"][0]["result"]["total"], json!(500.0));
    let created = post("/api/dash/create", json!({"name": "A", "config": {"charts": []}}));
    assert_eq!(created["ok"], true);
    assert_eq!(post("/api/dash/create", json!({"name": "A", "config": {}}))["ok"], false);
    let id = created["item"]["id"].as_i64().unwrap();
    assert_eq!(get(&format!("/api/dash/get?id={id}"))["item"]["name"], "A");
    assert_eq!(get("/api/dash/list")["last_opened"], json!(id));
    let bad = post("/api/dash/data", json!({"metric": "rate", "chart": "pie", "start": "2026-11-01", "end": "2026-11-02"}));
    assert_eq!((bad["ok"].as_bool(), bad["reason"].as_str()), (Some(false), Some("bad_input")));
    assert_eq!(get("/api/dash/get?id=abc")["message"], "invalid literal for int() with base 10: 'abc'");
    assert_eq!(post("/api/dash/delete", json!({}))["message"], "ダッシュボードが選ばれていません。");
    assert_eq!(post("/api/dash/delete", json!({"id": id}))["ok"], true);
    assert!(get("/api/dash/list")["last_opened"].is_null());
    let _ = user_settings::path();
}

/// ⑧ バックアップ: 書き込み中でも壊れない写し方で1日1回・7世代。写した中身がそのまま読める
#[test]
fn daily_backup_keeps_seven_and_is_readable() {
    let _e = env();
    assert!(dash_store::backup_daily(d(2026, 12, 1)).unwrap().is_none()); // まだ DB が無い
    dash_store::create(Some(&json!("朝会")), &json!({"charts": []})).unwrap();
    // 別の接続で書き込みの途中(トランザクションを開いたまま)でも写せる
    let busy = rusqlite::Connection::open(dash_store::path()).unwrap();
    busy.execute_batch("BEGIN; UPDATE meta SET value=value WHERE key='schema';").unwrap();
    let first = dash_store::backup_daily(d(2026, 12, 1)).unwrap().unwrap();
    busy.execute_batch("COMMIT;").unwrap();
    assert!(dash_store::backup_daily(d(2026, 12, 1)).unwrap().is_none()); // 同じ日は1回
    let con = rusqlite::Connection::open(&first).unwrap();
    let name: String = con.query_row("SELECT name FROM dashboards", [], |r| r.get(0)).unwrap();
    assert_eq!(name, "朝会");
    drop(con); // Windows では開いたままのファイルを消せない
    for day in 2..=10 {
        dash_store::backup_daily(d(2026, 12, day)).unwrap();
    }
    let mut names: Vec<String> = std::fs::read_dir(dash_store::backup_dir()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names.len(), dash_store::BACKUP_KEEP);
    assert_eq!(names[0], "dashboards_20261204.sqlite3");
    // 写せなくても(置き場所がファイルで塞がれていても)起動は止まらず、理由が返る
    std::fs::remove_dir_all(dash_store::backup_dir()).unwrap();
    std::fs::write(dash_store::backup_dir(), "x").unwrap();
    assert!(dash_store::backup_daily(d(2026, 12, 11)).is_err());
    alg_core::launch::startup("試験");
}
