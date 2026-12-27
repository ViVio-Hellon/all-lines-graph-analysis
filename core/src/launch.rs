//! 起動の準備(ブラウザ版・デスクトップ版で同じ。Python 版 start_app.py / bridge.py の startup と同じ順)
//!
//! 1. Store 版 Python の振り替え先にあるデータを引き写す(無いものだけ・元は消さない)
//! 2. ログを組む(「ログの出力パス」。届かなければこの端末へ)
//! 3. `配布設定\` があれば、この端末で決めていない項目だけ読み込む
//! 4. 読み込んだ設定でログの書き先を移す・古い出来事を消す

use crate::logging::{self, Level};
use crate::{app_config, config, distribution, store_migrate};

pub fn startup(mode: &str) {
    logging::launch(Level::Info, &format!("起動します {} {}({})", app_config::DISPLAY_NAME, app_config::VERSION, mode));
    let (copied, from) = store_migrate::run();
    logging::init(None);
    if !copied.is_empty() {
        let from = from.map(|p| p.display().to_string()).unwrap_or_default();
        let text = format!("Microsoft Store 版 Python の置き場所から引き写しました({} → {}): {}(元はそのまま残しています)",
                           from, app_config::local_root().display(), copied.join("・"));
        logging::launch(Level::Info, &text);
        logging::note(&text, "前の版のデータを引き写した");
    }
    let applied = distribution::apply_on_start();
    logging::launch(Level::Info, &distribution::describe());
    if !applied.error.is_empty() {
        logging::launch(Level::Warning, &applied.error);
    }
    logging::redirect();
    logging::prune_events(None);
    // ダッシュボードの写し(1日1回・7世代)。失敗しても起動は止めない
    match crate::dash_store::backup_daily(chrono::Local::now().date_naive()) {
        Ok(Some(p)) => logging::info("", &format!("ダッシュボードの写しを作りました: {}", p.display())),
        Ok(None) => {}
        Err(e) => logging::warning("", &format!("ダッシュボードの写しを作れませんでした(起動は続けます): {e}")),
    }
    let roots: Vec<String> = config::agg_roots().iter().map(|r| r.display().to_string()).collect();
    logging::info("", &format!("{}で起動しました(端末 {})。集計データの大本: {}", mode, app_config::terminal_name(), roots.join(" / ")));
}

/// `--check`: 設定と大本のたどり方を表示する(診断)
pub fn check_report() -> String {
    let mut out = String::new();
    out.push_str(&format!("{} {}\n", app_config::DISPLAY_NAME, app_config::VERSION));
    out.push_str(&format!("アプリのフォルダ: {}\n", app_config::app_root().display()));
    out.push_str(&format!("この端末の置き場所: {}\n", app_config::local_root().display()));
    out.push_str(&format!("{}\n", distribution::describe()));
    for root in config::agg_roots() {
        let scan = crate::agg_store::scan_root(&root, true);
        let level = scan["level"].as_str().unwrap_or("");
        out.push_str(&format!("[大本] {}  ({}{})\n", root.display(), if scan["exists"] == true { "あり" } else { "なし" },
                              if level.is_empty() { String::new() } else { format!(" / {level}") }));
        if let Some(e) = scan["error"].as_str().filter(|e| !e.is_empty()) {
            out.push_str(&format!("    {e}\n"));
        }
        for row in scan["lines"].as_array().into_iter().flatten() {
            let latest = row["latest_day"].as_str().filter(|s| !s.is_empty()).unwrap_or("-");
            out.push_str(&format!("    {}: {}〜{} 最新 {}\n", row["line"].as_str().unwrap_or(""), row["first_month"].as_str().unwrap_or(""),
                                  row["last_month"].as_str().unwrap_or(""), latest));
        }
    }
    out
}
