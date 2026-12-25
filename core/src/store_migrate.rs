//! Microsoft Store 版 Python で動かしていた端末のデータを引き写す
//!
//! Store 版 Python は `%LOCALAPPDATA%` への書き込みを、こっそり
//! `%LOCALAPPDATA%\Packages\PythonSoftwareFoundation.Python.<版>_<id>\LocalCache\Local\AllLinesGraph\`
//! へ振り替えていた。Rust の exe からは本当の `%LOCALAPPDATA%\AllLinesGraph\` が見えるので、
//! そのままだと「設定もダッシュボードも消えた」ように見える。
//!
//! * 本当の置き場所に**無いファイルだけ**写す(ある物は上書きしない)
//! * 元は**消さない**(戻せるように)
//! * 何を写したかを起動の記録に残す

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::app_config;

/// 試験用の差し替え(Packages フォルダの場所)
pub const ENV_PACKAGES: &str = "ALG_STORE_PACKAGES";
/// 写すもの(ローカル領域からの相対)
pub const ITEMS: [&str; 2] = ["runtime/user_config.json", "data/dashboards.sqlite3"];

fn packages_dir() -> Option<PathBuf> {
    if let Ok(p) = std::env::var(ENV_PACKAGES) {
        if !p.trim().is_empty() {
            return Some(PathBuf::from(p.trim()));
        }
    }
    let base = std::env::var("LOCALAPPDATA").ok().filter(|s| !s.trim().is_empty())?;
    Some(PathBuf::from(base).join("Packages"))
}

fn newest(dir: &Path) -> Option<SystemTime> {
    ITEMS.iter().filter_map(|i| std::fs::metadata(dir.join(i)).and_then(|m| m.modified()).ok()).max()
}

/// Store 版の振り替え先にある AllLinesGraph(いちばん新しく使われたもの)
pub fn find_virtualized() -> Option<PathBuf> {
    let packages = packages_dir()?;
    let mut found: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&packages)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("PythonSoftwareFoundation.Python"))
        .map(|e| e.path().join("LocalCache").join("Local").join(app_config::LOCAL_DIR_NAME))
        .filter_map(|d| newest(&d).map(|t| (t, d)))
        .collect();
    found.sort();
    found.pop().map(|(_, d)| d)
}

/// 引き写す。写したもの(相対の名前)を返す。ALG_LOCAL_DIR で差し替えているときは何もしない。
pub fn run() -> (Vec<String>, Option<PathBuf>) {
    if std::env::var(app_config::ENV_LOCAL_DIR).map(|v| !v.trim().is_empty()).unwrap_or(false)
        && std::env::var(ENV_PACKAGES).map(|v| v.trim().is_empty()).unwrap_or(true)
    {
        return (Vec::new(), None);
    }
    let Some(source) = find_virtualized() else { return (Vec::new(), None) };
    let target = app_config::local_root();
    if source == target {
        return (Vec::new(), None);
    }
    let mut copied = Vec::new();
    for item in ITEMS {
        let from = source.join(item);
        let to = target.join(item);
        if !from.is_file() || to.exists() {
            continue;
        }
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // SQLite は書きかけの日誌(-wal / -journal)があれば一緒に写す
        if std::fs::copy(&from, &to).is_ok() {
            for side in ["-wal", "-shm", "-journal"] {
                let f = PathBuf::from(format!("{}{}", from.display(), side));
                if f.is_file() {
                    let _ = std::fs::copy(&f, PathBuf::from(format!("{}{}", to.display(), side)));
                }
            }
            copied.push(item.to_string());
        }
    }
    (copied, Some(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_missing_only_and_keeps_source() {
        let tmp = tempfile::tempdir().unwrap();
        let pk = tmp.path().join("Packages");
        let src = pk.join("PythonSoftwareFoundation.Python.3.12_abc").join("LocalCache").join("Local").join(app_config::LOCAL_DIR_NAME);
        std::fs::create_dir_all(src.join("runtime")).unwrap();
        std::fs::create_dir_all(src.join("data")).unwrap();
        std::fs::write(src.join("runtime/user_config.json"), "{\"log_dir\": \"X\"}\n").unwrap();
        std::fs::write(src.join("data/dashboards.sqlite3"), b"SQLite").unwrap();
        let local = tmp.path().join("Local").join(app_config::LOCAL_DIR_NAME);
        std::fs::create_dir_all(local.join("data")).unwrap();
        std::fs::write(local.join("data/dashboards.sqlite3"), b"mine").unwrap();
        std::env::set_var(ENV_PACKAGES, &pk);
        std::env::set_var(app_config::ENV_LOCAL_DIR, &local);
        let (copied, from) = run();
        std::env::remove_var(ENV_PACKAGES);
        assert_eq!(copied, vec!["runtime/user_config.json".to_string()]);
        assert_eq!(from.unwrap(), src);
        assert_eq!(std::fs::read(local.join("data/dashboards.sqlite3")).unwrap(), b"mine");
        assert!(src.join("runtime/user_config.json").is_file());
    }
}
