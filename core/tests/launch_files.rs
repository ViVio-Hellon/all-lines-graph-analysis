//! 起動用ファイルは CP932 + CRLF(日本語 Windows の WSH / cmd.exe がそのまま読める形)で、exe を --browser で起こす
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

#[test]
fn cp932_crlf_and_call_exe_in_browser_mode() {
    for name in ["Start.vbs", "start.bat"] {
        let raw = std::fs::read(root().join(name)).unwrap();
        let (text, _, bad) = encoding_rs::SHIFT_JIS.decode(&raw);
        assert!(!bad, "{name} が CP932 で読めない");
        assert!(std::str::from_utf8(&raw).is_err() || raw.is_ascii(), "{name} が UTF-8 になっている");
        let stripped: Vec<u8> = String::from_utf8_lossy(&raw).replace("\r\n", "").into_bytes();
        assert!(!stripped.contains(&b'\n'), "{name} に LF だけの改行がある");
        assert!(text.contains("--browser"), "{name}");
        assert!(text.contains("全ライン グラフ分析.exe") && text.contains("AllLinesGraph.exe"), "{name}");
        assert!(!text.to_lowercase().contains("python"), "{name} が Python を呼んでいる");
    }
}

#[test]
fn bat_sets_codepage_before_non_ascii() {
    for name in ["start.bat", "stop.bat", "launcher_check.bat", "launcher_stop.bat"] {
        let raw = std::fs::read(root().join(name)).unwrap();
        let pos = raw.windows(8).position(|w| w == b"chcp 932").unwrap();
        assert!(raw[..pos].is_ascii(), "{name}");
    }
}

/// 連携契約 v1 §8: 入口は exe の呼び出しだけ・終了コードをそのまま返す・pause を置かない
#[test]
fn launcher_entries_call_exe_and_return_its_code() {
    for (name, args) in [("launcher_check.bat", "--status --text"), ("launcher_stop.bat", "--stop %*"), ("stop.bat", "--stop %*")] {
        let raw = std::fs::read(root().join(name)).unwrap();
        let (text, _, bad) = encoding_rs::SHIFT_JIS.decode(&raw);
        assert!(!bad, "{name}");
        let stripped = String::from_utf8_lossy(&raw).replace("\r\n", "");
        assert!(!stripped.contains('\n'), "{name} に LF だけの改行がある");
        assert!(text.contains(&format!("start \"\" /b /wait \"%EXE%\" {args}")), "{name}");
        assert!(text.contains("exit /b %errorlevel%"), "{name}");
        assert!(!text.to_lowercase().contains("pause"), "{name}");
        assert!(text.contains("全ライン グラフ分析.exe") && text.contains("AllLinesGraph.exe"), "{name}");
    }
}

#[test]
fn no_python_left_in_app() {
    // 最終の形に Python を残さない(画面・業務の処理・起動のどこにも)
    for dir in ["graphapp", "tests", "scripts"] {
        let p = root().join(dir);
        if p.is_dir() {
            let py: Vec<_> = walk(&p).into_iter().filter(|f| f.extension().map(|e| e == "py").unwrap_or(false)).collect();
            assert!(py.is_empty(), "{py:?}");
        }
    }
    for f in ["bridge.py", "start_app.py"] {
        assert!(!root().join(f).exists(), "{f}");
    }
}

fn walk(p: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(p).unwrap().flatten() {
        let path = e.path();
        if path.is_dir() { out.extend(walk(&path)) } else { out.push(path) }
    }
    out
}

/// 版を書くのは core/Cargo.toml だけ(exe の情報は src-tauri/build.rs がそこから作る)
#[test]
fn version_is_written_in_one_place() {
    let read = |p: &str| std::fs::read_to_string(root().join(p)).unwrap();
    let conf: serde_json::Value = serde_json::from_str(&read("src-tauri/tauri.conf.json")).unwrap();
    assert!(conf.get("version").is_none(), "tauri.conf.json に版を書かない");
    assert!(!read("src-tauri/Cargo.toml").lines().any(|l| l.starts_with("version")), "src-tauri/Cargo.toml に版を書かない");
    assert!(read("core/Cargo.toml").lines().any(|l| l == format!("version = \"{}\"", alg_core::app_config::VERSION)));
}
