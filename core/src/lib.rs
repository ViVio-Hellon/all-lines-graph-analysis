//! 全ライン グラフ分析 ── 本体(Python 版 graphapp の置き換え)
//!
//! 画面(HTML / CSS / JavaScript)はそのまま埋め込み、API は Python 版と同じ道・同じ JSON を返す。

pub mod admin_password;
pub mod agg_data;
pub mod agg_store;
pub mod app_config;
pub mod config;
pub mod dash_store;
pub mod distribution;
pub mod flash_report;
pub mod line_target;
pub mod log_names;
pub mod logging;
pub mod metrics;
pub mod pyjson;
pub mod pyval;
pub mod user_settings;
pub mod dashboard;
pub mod router;
pub mod settings_view;
pub mod store_migrate;
pub mod instance;
pub mod launch;
pub mod web;
pub mod control;
