//! 配布設定: 書き出す・配った先で読む・その端末で決めた値は上書きしない(Python 版 test_distribution と同じ確かめ)
mod common;
use alg_core::{admin_password, config, dash_store, distribution, user_settings};
use common::*;
use serde_json::{json, Value};

const PW: &str = config::DEFAULT_ADMIN_PASSWORD;

fn set_many(values: &[(&str, &str)]) {
    let pairs: Vec<(&str, Value)> = values.iter().map(|(k, v)| (*k, json!(v))).collect();
    assert!(user_settings::save_many(&pairs));
}

fn keys(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn current(key: &str) -> Value {
    user_settings::load().get(key).cloned().unwrap_or(Value::Null)
}

/// 配るもとで書き出して、配った先(まっさらな端末)に見立てる
fn distribute(values: &[(&str, &str)]) {
    set_many(values);
    let ks: Vec<String> = values.iter().map(|(k, _)| k.to_string()).collect();
    assert!(distribution::export(PW, &ks, true).ok);
    std::fs::remove_file(user_settings::path()).unwrap();
}

#[test]
fn export_needs_password() {
    let _e = env();
    set_many(&[("report_output_dir", r"\\srv\共有\集計")]);
    let r = distribution::export("違う", &keys(&[config::KEY_AGG_ROOT]), false);
    assert!(!r.ok);
    assert_eq!(r.reason, distribution::REFUSE_NEED_PASSWORD);
}

#[test]
fn export_writes_folder_next_to_launchers() {
    let _e = env();
    set_many(&[("report_output_dir", r"\\srv\共有\集計"), ("log_dir", r"\\srv\共有\ログ")]);
    let r = distribution::export(PW, &keys(&[config::KEY_AGG_ROOT, config::KEY_LOG_DIR, config::KEY_ACCESS_DIR]), false);
    assert!(r.ok, "{}", r.message);
    let data: Value = serde_json::from_str(&std::fs::read_to_string(distribution::settings_path(None)).unwrap()).unwrap();
    assert_eq!(data["app"], "all-lines-graph-analysis");
    assert_eq!(data["settings"], json!({"report_output_dir": r"\\srv\共有\集計", "log_dir": r"\\srv\共有\ログ"}));
    assert!(r.message.contains("共有の日報データの置き場所")); // 既定のままなので入れていない
    let readme = std::fs::read(distribution::folder().join(distribution::README_NAME)).unwrap();
    assert!(readme.starts_with("\u{feff}".as_bytes())); // BOM付き(メモ帳で読める)
}

#[test]
fn nothing_to_export() {
    let _e = env();
    assert_eq!(distribution::export(PW, &keys(&[config::KEY_AGG_ROOT]), false).reason, distribution::REFUSE_NOTHING);
}

#[test]
fn apply_on_start_fills_only_missing() {
    let _e = env();
    distribute(&[("report_output_dir", r"\\srv\集計"), ("log_dir", r"\\srv\ログ")]);
    set_many(&[("log_dir", r"D:\手元のログ")]); // この端末で決めてある
    let r = distribution::apply_on_start();
    assert_eq!(r.applied, vec!["集計データの大本"]);
    assert_eq!(r.kept, vec!["ログの出力パス"]);
    assert_eq!(current("report_output_dir"), json!(r"\\srv\集計"));
    assert_eq!(current("log_dir"), json!(r"D:\手元のログ"));
    assert_eq!(distribution::summary()["reading"]["kept"], json!(["ログの出力パス"]));
}

#[test]
fn redistributed_value_replaces_value_that_came_from_distribution() {
    let _e = env();
    distribute(&[("report_output_dir", r"\\srv\集計_旧")]);
    distribution::apply_on_start();
    let saved = current("report_output_dir");
    set_many(&[("report_output_dir", r"\\srv\集計_新")]);
    distribution::export(PW, &keys(&[config::KEY_AGG_ROOT]), true);
    assert!(user_settings::save_many(&[("report_output_dir", saved)]));
    let r = distribution::apply_on_start();
    assert_eq!(r.applied, vec!["集計データの大本"]);
    assert_eq!(current("report_output_dir"), json!(r"\\srv\集計_新"));
}

#[test]
fn value_changed_on_terminal_after_reading_is_kept() {
    let _e = env();
    distribute(&[("report_output_dir", r"\\srv\集計")]);
    distribution::apply_on_start();
    set_many(&[("report_output_dir", r"\\srv\別")]);
    assert!(distribution::apply_on_start().applied.is_empty());
    assert_eq!(current("report_output_dir"), json!(r"\\srv\別"));
}

#[test]
fn reapply_overwrites() {
    let _e = env();
    distribute(&[("report_output_dir", r"\\srv\集計")]);
    set_many(&[("report_output_dir", r"\\srv\別")]);
    let r = distribution::reapply(PW, false);
    assert!(r.ok, "{}", r.message);
    assert_eq!(current("report_output_dir"), json!(r"\\srv\集計"));
}

#[test]
fn unreadable_terminal_settings_are_not_overwritten() {
    let _e = env();
    distribute(&[("report_output_dir", r"\\srv\集計")]);
    std::fs::write(user_settings::path(), "{壊れている").unwrap();
    assert!(!distribution::apply_on_start().error.is_empty());
    assert_eq!(std::fs::read_to_string(user_settings::path()).unwrap(), "{壊れている");
}

#[test]
fn other_apps_distribution_is_refused() {
    let _e = env();
    std::fs::create_dir_all(distribution::folder()).unwrap();
    std::fs::write(distribution::settings_path(None), r#"{"format": 1, "app": "nlm.nippou-tool", "settings": {"report_output_dir": "x"}}"#).unwrap();
    assert!(distribution::apply_on_start().error.contains("別のアプリ"));
    assert!(!user_settings::load().contains_key("report_output_dir"));
}

#[test]
fn password_is_hashed_and_distributable() {
    let _e = env();
    assert!(admin_password::change(PW, "newpass", "newpass").ok);
    assert!(current(config::KEY_ADMIN_PASSWORD).as_str().unwrap().starts_with("pbkdf2$"));
    assert!(distribution::export("newpass", &keys(&[config::KEY_ADMIN_PASSWORD]), false).ok);
    std::fs::remove_file(user_settings::path()).unwrap();
    distribution::apply_on_start();
    assert!(admin_password::verify("newpass"));
    assert!(!admin_password::verify(PW));
}

#[test]
fn remove() {
    let _e = env();
    distribute(&[("report_output_dir", r"\\srv\集計")]);
    assert!(distribution::remove(PW, false).ok);
    assert!(!distribution::folder().exists());
}

#[test]
fn settings_file_keeps_python_format() {
    // Python 版の json.dumps(indent=2, ensure_ascii=False) + "\n" と同じ。知らない鍵も消さない・並びを崩さない
    let _e = env();
    std::fs::create_dir_all(user_settings::path().parent().unwrap()).unwrap();
    std::fs::write(user_settings::path(), "{\n  \"a\": 1,\n  \"log_dir\": \"X\",\n  \"z\": [1.5, true]\n}\n").unwrap();
    set_many(&[("report_output_dir", "共有")]);
    assert!(user_settings::save_many(&[("log_dir", Value::Null)]));
    let text = std::fs::read_to_string(user_settings::path()).unwrap().replace("\r\n", "\n");
    assert_eq!(text, "{\n  \"a\": 1,\n  \"z\": [\n    1.5,\n    true\n  ],\n  \"report_output_dir\": \"共有\"\n}\n");
}

// ----------------------------------------------------------------------
// ダッシュボードも配る
// ----------------------------------------------------------------------
fn cfg() -> Value {
    json!({"charts": [{"id": "a", "metric": "weight", "chart": "bar", "own": {"lines": ["L-1"]}}]})
}

fn fresh_terminal() {
    let _ = std::fs::remove_file(user_settings::path());
    std::fs::remove_file(dash_store::path()).unwrap();
}

fn export_dash() -> distribution::Outcome {
    let r = distribution::export(PW, &keys(&[distribution::ITEM_DASHBOARDS]), true);
    assert!(r.ok, "{}", r.message);
    r
}

#[test]
fn dashboards_exported_and_imported_on_fresh_terminal() {
    let _e = env();
    dash_store::create(Some(&json!("朝会")), &cfg()).unwrap();
    let r = export_dash();
    assert!(r.applied.contains(&"ダッシュボード1件".to_string()));
    assert!(distribution::folder().join(distribution::DASH_FILE).is_file());
    let contents = distribution::summary()["contents"].as_array().unwrap().last().unwrap().clone();
    assert!(contents["value"].as_str().unwrap().contains("朝会"));
    fresh_terminal();
    assert_eq!(distribution::apply_on_start().applied, vec!["ダッシュボード「朝会」"]);
    assert_eq!(dash_store::find_by_name("朝会").unwrap().unwrap()["config"]["charts"][0]["own"], json!({"lines": ["L-1"]}));
}

#[test]
fn redistributed_replaces_untouched_but_keeps_edited() {
    let _e = env();
    dash_store::create(Some(&json!("朝会")), &cfg()).unwrap();
    dash_store::create(Some(&json!("夕会")), &cfg()).unwrap();
    export_dash();
    fresh_terminal();
    distribution::apply_on_start();
    let mine = dash_store::find_by_name("夕会").unwrap().unwrap();
    dash_store::save(mine["id"].as_i64().unwrap(), &json!({"charts": []}), None, None).unwrap();
    dash_store::create(Some(&json!("この端末だけ")), &cfg()).unwrap();
    let path = distribution::folder().join(distribution::DASH_FILE);
    let mut data: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for d in data["dashboards"].as_array_mut().unwrap() {
        d["config"] = json!({"charts": [{"id": "a", "metric": "sheets", "chart": "combo"}]});
    }
    std::fs::write(&path, serde_json::to_string(&data).unwrap()).unwrap();
    let res = distribution::apply_on_start();
    assert_eq!(res.applied, vec!["ダッシュボード「朝会」"]);
    assert_eq!(res.kept, vec!["ダッシュボード「夕会」"]);
    assert_eq!(dash_store::find_by_name("朝会").unwrap().unwrap()["config"]["charts"][0]["chart"], "combo");
    assert_eq!(dash_store::find_by_name("夕会").unwrap().unwrap()["config"]["charts"], json!([]));
    assert!(dash_store::find_by_name("この端末だけ").unwrap().is_some()); // 消さない
    let res = distribution::reapply(PW, false);
    assert!(res.applied.contains(&"ダッシュボード「夕会」".to_string()));
    assert_eq!(dash_store::find_by_name("夕会").unwrap().unwrap()["config"]["charts"][0]["chart"], "combo");
}

#[test]
fn nothing_saved_is_explained() {
    let _e = env();
    let r = distribution::export(PW, &keys(&[distribution::ITEM_DASHBOARDS]), true);
    assert!(!r.ok);
    assert!(r.message.contains("保存したものがありません"));
}

#[test]
fn flash_line_choice_travels_with_dashboard() {
    let _e = env();
    dash_store::create(Some(&json!("事務所モニター")), &json!({"common": {"flash": true, "flash_follow": false, "flash_lines": ["L-1", "HVC"]}, "charts": []})).unwrap();
    export_dash();
    fresh_terminal();
    distribution::apply_on_start();
    let c = dash_store::find_by_name("事務所モニター").unwrap().unwrap()["config"]["common"].clone();
    assert_eq!((c["flash"].as_bool(), c["flash_follow"].as_bool(), c["flash_lines"].clone()), (Some(true), Some(false), json!(["L-1", "HVC"])));
}

#[test]
fn flash_dir_is_offered_by_default_and_reaches_other_terminal() {
    let _e = env();
    let summary = distribution::summary();
    let item = summary["items"].as_array().unwrap().iter().find(|i| i["key"] == config::KEY_FLASH_DIR).unwrap();
    assert_eq!(item["label"], "ライン速報の置き場所");
    assert_eq!(item["default"], true);
    set(config::KEY_FLASH_DIR, r"\\srv\共有\ライン速報");
    assert!(distribution::export(PW, &keys(&[config::KEY_FLASH_DIR]), true).ok);
    std::fs::remove_file(user_settings::path()).unwrap();
    assert_eq!(distribution::apply_on_start().applied, vec!["ライン速報の置き場所"]);
    assert_eq!(current(config::KEY_FLASH_DIR), json!(r"\\srv\共有\ライン速報"));
}

#[test]
fn reads_distribution_written_by_python_version() {
    // Python 版が書いた 設定.json / ダッシュボード.json(BOM なし・indent=2)を読む
    let _e = env();
    let folder = distribution::folder();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(distribution::SETTINGS_NAME), "{\n  \"format\": 1,\n  \"app\": \"all-lines-graph-analysis\",\n  \"created_at\": \"2026-11-20 10:00\",\n  \"created_on\": \"PC-01\",\n  \"version\": \"0.1.0\",\n  \"labels\": {\n    \"report_output_dir\": \"集計データの大本\"\n  },\n  \"settings\": {\n    \"report_output_dir\": \"\\\\\\\\srv\\\\集計\"\n  }\n}\n").unwrap();
    std::fs::write(folder.join(distribution::DASH_FILE), "{\"format\": 1, \"app\": \"all-lines-graph-analysis\", \"dashboards\": [{\"name\": \"朝会\", \"config\": {\"version\": 1, \"charts\": []}}]}").unwrap();
    let r = distribution::apply_on_start();
    assert_eq!(r.applied, vec!["集計データの大本", "ダッシュボード「朝会」"]);
    assert_eq!(current("report_output_dir"), json!(r"\\srv\集計"));
    assert!(distribution::describe().contains("設定 1件"));
}
