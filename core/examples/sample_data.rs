//! 見本の集計データ(作り物の数)を作る。画面を試すとき用。
//!
//! ```text
//! cargo run --example sample_data -- 見本\集計出力 120
//! ```
//! L-1 / L-2 / L-3 / L-10 / 機側 を、今日までの <日数> 日ぶん(既定 120)作る。
#[path = "../tests/common/mod.rs"]
#[allow(dead_code)]
mod common;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(target) = args.first() else {
        eprintln!("使い方: cargo run --example sample_data -- <作る先のフォルダ> [日数]");
        std::process::exit(2);
    };
    let count: i64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(120);
    let today = chrono::Local::now().date_naive();
    common::generate(std::path::Path::new(target), &["L-1", "L-2", "L-3", "L-10", "機側"], today - chrono::Duration::days(count - 1), count, 7);
    println!("見本を作りました: {target}");
}
