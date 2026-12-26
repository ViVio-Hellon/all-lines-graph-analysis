//! 集計データの格納ルール: 大本だけ決めれば、ライン・年月・日はたどる(Python 版 test_agg_store と同じ確かめ)
mod common;
use alg_core::agg_store;
use common::*;

fn setup(e: &Env) -> std::path::PathBuf {
    let root = e.path().join("共有").join("集計出力");
    make_agg(&root, "L-1", &[d(2026, 10, 31), d(2026, 11, 2), d(2026, 11, 20)]);
    make_agg(&root, "L-2", &[d(2026, 11, 3)]);
    make_agg(&root, "L-10", &[d(2026, 11, 3)]);
    std::fs::create_dir_all(root.join("L-1").join("印刷").join("2026.11").join("02")).unwrap();
    root
}

#[test]
fn lines_found_from_root_only() {
    let e = env();
    let root = setup(&e);
    assert_eq!(agg_store::lines(&[root]), vec!["L-1", "L-2", "L-10"]);
}

#[test]
fn days_in_period_across_months_and_reversed() {
    let e = env();
    let root = setup(&e);
    let days = agg_store::find_days(&[root.clone()], "L-1", d(2026, 10, 1), d(2026, 11, 10));
    assert_eq!(days.iter().map(|x| x.day).collect::<Vec<_>>(), vec![d(2026, 10, 31), d(2026, 11, 2)]);
    assert!(days[0].summary.is_some() && days[0].detail.is_some() && days[0].stop.is_some());
    assert!(days[0].summary.as_ref().unwrap().file_name().unwrap().to_string_lossy().starts_with("集計_2026-10-31_L-1"));
    assert_eq!(agg_store::find_days(&[root], "L-1", d(2026, 11, 30), d(2026, 11, 1)).len(), 2);
}

#[test]
fn pointing_at_line_or_kind_folder_still_reads() {
    let e = env();
    let root = setup(&e);
    let line_dir = root.join("L-1");
    assert_eq!(agg_store::lines(&[line_dir.clone()]), vec!["L-1"]);
    assert_eq!(agg_store::scan_root(&line_dir, true)["level"], "ライン");
    assert_eq!(agg_store::find_days(&[line_dir], "L-1", d(2026, 11, 1), d(2026, 11, 30)).len(), 2);
    let kind_dir = root.join("L-1").join("集計");
    assert_eq!(agg_store::lines(&[kind_dir.clone()]), vec!["L-1"]);
    assert_eq!(agg_store::scan_root(&kind_dir, true)["level"], "集計");
}

#[test]
fn second_root_fills_only_missing_days() {
    let e = env();
    let root = setup(&e);
    let second = e.path().join("管理").join("集計出力");
    make_agg(&second, "L-1", &[d(2026, 11, 2), d(2026, 11, 5)]);
    make_agg(&second, "L-3", &[d(2026, 11, 5)]);
    let days = agg_store::find_days(&[root.clone(), second.clone()], "L-1", d(2026, 11, 1), d(2026, 11, 30));
    assert_eq!(days.iter().map(|x| x.day.format("%d").to_string()).collect::<Vec<_>>(), vec!["02", "05", "20"]);
    assert_eq!(days[0].root, root);
    assert_eq!(days[1].root, second);
    assert!(agg_store::lines(&[root, second]).contains(&"L-3".to_string()));
}

#[test]
fn undated_files_and_period_exports() {
    let e = env();
    let root = setup(&e);
    std::fs::write(root.join("L-2").join("集計").join("集計_2026-11-07_L-2.csv"), "\u{feff}a\n1\n").unwrap();
    let folder = day_folder(&root, "L-2", d(2026, 11, 3));
    std::fs::write(folder.join("集計_ロット別_2026-11-01_2026-11-30_L-2.csv"), "a\n").unwrap();
    let days = agg_store::find_days(&[root], "L-2", d(2026, 11, 1), d(2026, 11, 30));
    assert_eq!(days.iter().map(|x| x.day).collect::<Vec<_>>(), vec![d(2026, 11, 3), d(2026, 11, 7)]);
}

#[test]
fn latest_day_and_scan() {
    let e = env();
    let root = setup(&e);
    assert_eq!(agg_store::latest_day(&[root.clone()], "L-1"), Some(d(2026, 11, 20)));
    let scan = agg_store::scan_root(&root, true);
    assert_eq!(scan["level"], "大本");
    let row = scan["lines"].as_array().unwrap().iter().find(|r| r["line"] == "L-1").unwrap().clone();
    assert_eq!((row["first_month"].as_str(), row["last_month"].as_str(), row["latest_day"].as_str()), (Some("2026.10"), Some("2026.11"), Some("2026-11-20")));
}

#[test]
fn missing_root_is_reported_not_raised() {
    let e = env();
    let none = e.path().join("無い");
    let scan = agg_store::scan_root(&none, true);
    assert_eq!(scan["exists"], false);
    assert!(!scan["error"].as_str().unwrap().is_empty());
    assert!(agg_store::find_days(&[none], "L-1", d(2026, 1, 1), d(2026, 12, 31)).is_empty());
}

#[test]
fn read_csv_bom_and_cp932() {
    let e = env();
    let root = setup(&e);
    let day = agg_store::find_day(&[root], "L-2", d(2026, 11, 3)).unwrap();
    let rows = agg_store::read_csv(day.summary.as_ref().unwrap()).unwrap();
    assert_eq!(rows, vec![vec![("直".to_string(), "1直".to_string()), ("生産重量(kg)".to_string(), "1200".to_string())]]);
    let sjis = e.path().join("sjis.csv");
    let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode("直,重量\r\n2直,5\r\n");
    std::fs::write(&sjis, bytes).unwrap();
    assert_eq!(agg_store::cell(&agg_store::read_csv(&sjis).unwrap()[0], "直"), Some("2直"));
}
