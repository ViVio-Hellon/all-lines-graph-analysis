//! ブラウザ版とデスクトップ版を同時に動かさない(どちらを後から開いても止まる)
//!
//! 錠の名前・手順は Python 版 `instance_guard.py` と同じ(古い Python 版がまだ動いている端末でも
//! 止め合える)。錠は OS の名前付きミューテックス(`Local\<名前>`)。Windows 以外は一時フォルダの
//! ファイルの錠(`ALG_LOCK_DIR` で差し替え)で同じことをする。
//!
//! ```text
//! 1. 自分の種類の目印を作る(desktop / browser)
//! 2. 本体の錠を作る
//!    ├─ 作れた                → 起動してよい(終わるまで握る)
//!    └─ すでにあった
//!       ├─ 相手の目印がある   → 相手の版が動いている。止まる
//!       └─ 無い               → 同じ版がもう動いている
//! ```

pub const BROWSER: &str = "browser";
pub const DESKTOP: &str = "desktop";

/// 錠の名前の頭(Python の `instance_guard.base_name` と同じ規則)
pub fn base_name(app_id: &str) -> String {
    let app_id = if app_id.trim().is_empty() { "all-lines-graph-analysis" } else { app_id.trim() };
    app_id
        .chars()
        .map(|c| if c.is_alphanumeric() || "._-".contains(c) { c } else { '_' })
        .collect()
}

pub struct Names {
    pub instance: String,
    pub desktop: String,
    pub browser: String,
}

pub fn names(app_id: &str) -> Names {
    let base = base_name(app_id);
    Names {
        instance: format!("{base}.instance"),
        desktop: format!("{base}.desktop"),
        browser: format!("{base}.browser"),
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Outcome {
    /// 起動してよい(錠を握っている)
    Go,
    /// ブラウザ版が動いている
    BrowserRunning,
    /// デスクトップ版が動いている
    DesktopRunning,
}

/// 握っている錠(落とすと離す)
pub struct Held(#[allow(dead_code)] Vec<sys::Lock>);

/// `kind` = DESKTOP / BROWSER
pub fn acquire(kind: &str, app_id: &str) -> (Outcome, Option<Held>) {
    let n = names(app_id);
    let (mine, other) = if kind == BROWSER { (&n.browser, &n.desktop) } else { (&n.desktop, &n.browser) };
    let marker = sys::create(mine);
    match sys::create(&n.instance) {
        Some(instance) => {
            let mut locks = vec![instance];
            if let Some(m) = marker {
                locks.push(m);
            }
            (Outcome::Go, Some(Held(locks)))
        }
        None => {
            drop(marker);
            let other_running = sys::exists(other);
            let who_other = if kind == BROWSER { Outcome::DesktopRunning } else { Outcome::BrowserRunning };
            let same = if kind == BROWSER { Outcome::BrowserRunning } else { Outcome::DesktopRunning };
            (if other_running { who_other } else { same }, None)
        }
    }
}

/// どちらかの版が動いているか(錠を握らずに見る)
pub fn running(app_id: &str) -> bool {
    sys::exists(&names(app_id).instance)
}

/// 動いている版(browser / desktop)。分からなければ None
pub fn running_kind(app_id: &str) -> Option<&'static str> {
    let n = names(app_id);
    if sys::exists(&n.browser) {
        Some(BROWSER)
    } else if sys::exists(&n.desktop) {
        Some(DESKTOP)
    } else {
        None
    }
}

/// 止まるときに出す文(Python 版と同じ)
pub fn message(kind: &str, outcome: Outcome) -> &'static str {
    match (kind == BROWSER, outcome) {
        (true, Outcome::DesktopRunning) => "デスクトップ版(全ライン グラフ分析.exe)が動いています。そちらの窓を使ってください。",
        (false, Outcome::BrowserRunning) => "ブラウザ版(Start.vbs / start.bat)が動いています。ブラウザ版を終えてから開いてください。",
        _ => "すでに起動しています。",
    }
}

#[cfg(windows)]
mod sys {
    use std::ffi::c_void;

    type Handle = *mut c_void;
    const ERROR_ALREADY_EXISTS: u32 = 183;
    const SYNCHRONIZE: u32 = 0x0010_0000;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attrs: *mut c_void, owner: i32, name: *const u16) -> Handle;
        fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> Handle;
        fn CloseHandle(h: Handle) -> i32;
        fn GetLastError() -> u32;
    }

    pub struct Lock(Handle);
    unsafe impl Send for Lock {}
    unsafe impl Sync for Lock {}
    impl Drop for Lock {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    fn wide(name: &str) -> Vec<u16> {
        format!("Local\\{name}").encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 作れたら錠を返す。すでにあれば None
    pub fn create(name: &str) -> Option<Lock> {
        let w = wide(name);
        unsafe {
            let h = CreateMutexW(std::ptr::null_mut(), 0, w.as_ptr());
            let existed = GetLastError() == ERROR_ALREADY_EXISTS;
            if h.is_null() {
                return None;
            }
            if existed {
                CloseHandle(h);
                return None;
            }
            Some(Lock(h))
        }
    }

    pub fn exists(name: &str) -> bool {
        let w = wide(name);
        unsafe {
            let h = OpenMutexW(SYNCHRONIZE, 0, w.as_ptr());
            if h.is_null() {
                false
            } else {
                CloseHandle(h);
                true
            }
        }
    }
}

#[cfg(not(windows))]
mod sys {
    use std::fs::{File, OpenOptions};
    use std::path::PathBuf;

    pub struct Lock(#[allow(dead_code)] File);

    fn dir() -> PathBuf {
        match std::env::var("ALG_LOCK_DIR") {
            Ok(d) if !d.trim().is_empty() => PathBuf::from(d),
            _ => std::env::temp_dir(),
        }
    }

    pub fn create(name: &str) -> Option<Lock> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(dir().join(format!("{name}.lock")))
            .ok()?;
        match file.try_lock() {
            Ok(()) => Some(Lock(file)),
            Err(_) => None,
        }
    }

    pub fn exists(name: &str) -> bool {
        match create(name) {
            Some(lock) => {
                drop(lock);
                false
            }
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_python_rule() {
        let n = names("all-lines-graph-analysis");
        assert_eq!(n.instance, "all-lines-graph-analysis.instance");
        assert_eq!(base_name("a b/c"), "a_b_c");
    }

    #[test]
    fn second_desktop_is_refused_and_browser_is_detected() {
        let dir = std::env::temp_dir().join(format!("alg-lock-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("ALG_LOCK_DIR", &dir);
        let id = "alg-test-app";
        let (first, held) = acquire(DESKTOP, id);
        assert_eq!(first, Outcome::Go);
        assert_eq!(acquire(DESKTOP, id).0, Outcome::DesktopRunning);
        assert_eq!(acquire(BROWSER, id).0, Outcome::DesktopRunning);
        drop(held);
        let (b, held_b) = acquire(BROWSER, id);
        assert_eq!(b, Outcome::Go);
        assert_eq!(acquire(DESKTOP, id).0, Outcome::BrowserRunning);
        assert_eq!(acquire(BROWSER, id).0, Outcome::BrowserRunning);
        drop(held_b);
        assert_eq!(acquire(DESKTOP, id).0, Outcome::Go);
    }
}
