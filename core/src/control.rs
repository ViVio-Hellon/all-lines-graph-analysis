//! 連携契約 v1(ランチャー ⇔ 業務ツール)の、ツール側の仕組み。
//!
//! ```text
//! 動いている exe(デスクトップ版・ブラウザ版のどちらか1つ)
//!   runtime\state.json      pid・起動時刻・モード・URL・状態(starting / ready / busy)を書く
//!   runtime\stop_request.json を 0.3 秒ごとに見る → runtime\stop_reply.json に 0 / 3 を書く
//!   画面からの知らせ(/api/client/state): ページごとの「保存していない変更」と生存の合図
//!
//! 別に起こした exe
//!   --status   state.json と錠と pid(起動時刻つき)で答える
//!   --stop     stop_request.json を置いて答えを待つ(--force は答えが無ければ pid を落とす)
//! ```
//!
//! - デスクトップ版はポートを開かないので、停止の頼みは HTTP ではなくファイルで受ける
//!   (この端末の利用者のフォルダの中だけ。外からは頼めない)。両モードで同じ通り道
//! - 標準出力には通知だけを書き、書けなくても止まらない(`println!` は使わない)
//! - 見回りの間隔が大きく空いたらスリープとみなし、そのぶんを無操作の時間に数えない

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use serde_json::{json, Map, Value};

use crate::{app_config, instance, logging};

pub const PROTOCOL: i64 = 1;
/// 画面からの合図がこれだけ途切れたら、その画面は無いとみなす(裏のタブはタイマーが1分ごとに落とされる)
const PAGE_LAPSE: Duration = Duration::from_secs(180);
/// 最後の合図が「裏」(ブラウザが裏のタブを休ませて合図が止まる)なら、ここまで待つ
const HIDDEN_LAPSE: Duration = Duration::from_secs(12 * 60 * 60);
/// ブラウザ版: 画面が1つも無くなってから終わるまで(画面の行き来・読み直しで終わらないように)
const EMPTY_GRACE: Duration = Duration::from_secs(15);
/// 見回りの間がこれより空いたらスリープとみなす
const SLEEP_GAP: Duration = Duration::from_secs(10);
/// --stop: 起動・最小化からの復帰の直後で画面の答えや処理の終わりがまだのとき、決めるまで待つ長さ(長くても)
const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// デスクトップ版: 画面から知らせが来なくても、これだけ経てば ready を出す
const DESKTOP_READY_FALLBACK: Duration = Duration::from_secs(20);

// ----------------------------------------------------------------------
// 標準出力(通知・--status・--stop の答え)。書けなくても止まらない
// ----------------------------------------------------------------------
pub fn out_line(text: &str) {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(text.as_bytes());
    let _ = lock.write_all(b"\n");
    let _ = lock.flush();
}

static LAUNCHER: AtomicBool = AtomicBool::new(false);

/// --launcher-protocol 1 で起こされたか(ブラウザ・エラーの窓を自分で出さない)
pub fn launcher() -> bool {
    LAUNCHER.load(Ordering::SeqCst)
}

pub fn set_launcher(on: bool) {
    LAUNCHER.store(on, Ordering::SeqCst);
}

/// ランチャーへの通知(JSON Lines)。ランチャー管理下のときだけ書く
pub fn emit(event: &str, mode: &str, pid: u32, extra: Value) {
    if !launcher() {
        return;
    }
    let mut m = Map::new();
    m.insert("protocol".into(), json!(PROTOCOL));
    m.insert("event".into(), json!(event));
    m.insert("app_id".into(), json!(app_config::APP_ID));
    m.insert("mode".into(), json!(mode));
    m.insert("pid".into(), json!(pid));
    m.insert("version".into(), json!(app_config::VERSION));
    if let Value::Object(x) = extra {
        for (k, v) in x {
            m.insert(k, v);
        }
    }
    out_line(&serde_json::to_string(&Value::Object(m)).unwrap_or_default());
}

pub fn emit_error(mode: &str, code: &str, message: &str) {
    emit("error", mode, std::process::id(), json!({"code": code, "message": message}));
}

// ----------------------------------------------------------------------
// 置き場所
// ----------------------------------------------------------------------
fn runtime_dir() -> PathBuf {
    let d = app_config::local_dir("runtime");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn state_file() -> PathBuf {
    runtime_dir().join("state.json")
}
fn request_file() -> PathBuf {
    runtime_dir().join("stop_request.json")
}
fn reply_file() -> PathBuf {
    runtime_dir().join("stop_reply.json")
}

fn write_json(path: &PathBuf, v: &Value) {
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec(v).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn read_json(path: &PathBuf) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn random_id() -> String {
    let mut b = [0u8; 12];
    let _ = getrandom::getrandom(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// ----------------------------------------------------------------------
// プロセス(pid は起動時刻と組で確かめる)
// ----------------------------------------------------------------------
pub mod process {
    /// 起動時刻(OS の値そのまま)。動いていなければ None
    #[cfg(windows)]
    pub fn started(pid: u32) -> Option<u64> {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
            fn GetProcessTimes(h: *mut c_void, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
            fn GetExitCodeProcess(h: *mut c_void, code: *mut u32) -> i32;
            fn CloseHandle(h: *mut c_void) -> i32;
        }
        unsafe {
            let h = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
            if h.is_null() {
                return None;
            }
            let (mut c, mut e, mut k, mut u, mut code) = (0u64, 0u64, 0u64, 0u64, 0u32);
            let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) != 0;
            let alive = GetExitCodeProcess(h, &mut code) != 0 && code == 259; // STILL_ACTIVE
            CloseHandle(h);
            if ok && alive { Some(c) } else { None }
        }
    }

    #[cfg(not(windows))]
    pub fn started(pid: u32) -> Option<u64> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let rest = stat.rsplit_once(')')?.1;
        let fields: Vec<&str> = rest.split_whitespace().collect();
        if fields.first() == Some(&"Z") {
            return None; // 終わったが親が片付けていない
        }
        fields.get(19)?.parse().ok()
    }

    /// 確かめた pid を落とす(--stop --force)
    #[cfg(windows)]
    pub fn kill(pid: u32) -> bool {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
            fn TerminateProcess(h: *mut c_void, code: u32) -> i32;
            fn CloseHandle(h: *mut c_void) -> i32;
        }
        unsafe {
            let h = OpenProcess(0x0001, 0, pid); // PROCESS_TERMINATE
            if h.is_null() {
                return false;
            }
            let ok = TerminateProcess(h, 1) != 0;
            CloseHandle(h);
            ok
        }
    }

    #[cfg(not(windows))]
    pub fn kill(pid: u32) -> bool {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe { kill(pid as i32, 9) == 0 }
    }
}

// ----------------------------------------------------------------------
// 動いている側
// ----------------------------------------------------------------------
struct Page {
    last_seen: SystemTime,
    dirty: bool,
    closed: bool,
    /// 最後の合図のとき、画面が裏にあったか(visibilitychange)
    hidden: bool,
    /// 画面が合図に付けた通し番号(届く順番が入れ替わっても、古い中身で上書きしない)
    seq: u64,
}

/// 画面からの1回の知らせ
#[derive(Debug, Clone, Copy, Default)]
pub struct Signal {
    pub dirty: bool,
    pub closed: bool,
    pub hidden: bool,
    /// 付いていなければ、届いた順に受ける
    pub seq: Option<u64>,
}

/// 知らせを1つ受ける。(受けたか, いま閉じたか)。
/// 閉じた画面は、あとから何が届いても閉じたまま(閉じるときは「閉じた」と「裏に回った」が続けて送られ、順番も決まらない)。
/// 読み直し・「戻る」で本当に戻った画面は、新しい名前(page)で知らせて来る(web/ui.js)
fn apply_signal(l: &mut Live, page: &str, s: Signal, now: SystemTime) -> (bool, bool) {
    l.ever_page = true;
    match l.pages.get_mut(page) {
        Some(p) if p.closed => return (false, false),
        Some(p) => {
            p.last_seen = now;
            p.closed = s.closed;
            if s.seq.map(|n| n >= p.seq).unwrap_or(true) {
                p.dirty = s.dirty;
                p.hidden = s.hidden;
                p.seq = s.seq.unwrap_or(p.seq);
            }
        }
        None => {
            l.pages.insert(page.into(), Page { last_seen: now, dirty: s.dirty, closed: s.closed, hidden: s.hidden, seq: s.seq.unwrap_or(0) });
        }
    }
    if !s.closed {
        l.answers += 1;
    }
    (true, s.closed)
}

/// 画面がまだあるとみなすか。最後の合図が表なら3分、裏なら12時間まで待つ。閉じた知らせが来たら無い
fn page_live(p: &Page, now: SystemTime) -> bool {
    !p.closed && age(now, p.last_seen) < if p.hidden { HIDDEN_LAPSE } else { PAGE_LAPSE }
}

/// ブラウザ版を終えてよいか(画面が無くなってから少し待つ)。処理中・未保存(閉じた知らせの無い画面に
/// 最後に知らされた未保存を含む)なら、合図が途切れていても終わらない
fn browser_should_end(l: &mut Live, now: SystemTime) -> bool {
    if l.mode != "browser" || !l.ever_page {
        return false;
    }
    if l.pages.values().any(|p| page_live(p, now)) {
        l.empty_since = None;
        return false;
    }
    let since = *l.empty_since.get_or_insert(now);
    let unsaved = l.pages.values().any(|p| !p.closed && p.dirty);
    age(now, since) > EMPTY_GRACE && !busy_now(l, now) && !unsaved
}

struct Live {
    mode: String,
    url: String,
    nonce: String,
    started: u64,
    ready: bool,
    ready_at: Option<SystemTime>,
    started_at: SystemTime,
    pages: HashMap<String, Page>,
    ever_page: bool,
    empty_since: Option<SystemTime>,
    test_busy: bool,
    stopping: bool,
    /// 開いている画面から受けた知らせの数(停止の頼みのあとに答えが来たかを見る)
    answers: u64,
    pending: Option<Pending>,
    last_written: String,
}

/// 決めるのを待っている停止の頼み
struct Pending {
    id: String,
    since: SystemTime,
    /// 頼みを受けたときの answers
    answers: u64,
}

static LIVE: OnceLock<Mutex<Live>> = OnceLock::new();
static INFLIGHT: AtomicUsize = AtomicUsize::new(0);
type ExitHook = Box<dyn Fn() + Send + Sync>;
static EXIT_HOOK: OnceLock<Mutex<Option<ExitHook>>> = OnceLock::new();
static ASK_HOOK: OnceLock<ExitHook> = OnceLock::new();

fn live() -> Option<std::sync::MutexGuard<'static, Live>> {
    LIVE.get().map(|m| m.lock().unwrap_or_else(|e| e.into_inner()))
}

/// 書き出しなど、止めてはいけない処理の間だけ持つ
pub struct Busy;
impl Busy {
    pub fn start() -> Busy {
        INFLIGHT.fetch_add(1, Ordering::SeqCst);
        Busy
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        INFLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 終わり方(窓を閉じる・待ち受けを止める)を登録する
pub fn set_exit_hook(f: impl Fn() + Send + Sync + 'static) {
    let cell = EXIT_HOOK.get_or_init(|| Mutex::new(None));
    *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(f));
}

/// デスクトップ版: 画面に「いまの状態をすぐ知らせて」と頼む方法を登録する(最小化で合図が間遠になっていても答えが来る)
pub fn set_ask_hook(f: impl Fn() + Send + Sync + 'static) {
    let _ = ASK_HOOK.set(Box::new(f));
}

fn run_exit_hook() {
    if let Some(cell) = EXIT_HOOK.get() {
        if let Some(f) = cell.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            f();
            return;
        }
    }
    std::process::exit(0);
}

/// 起動を始めた(錠を握ったあと)。見回りを始める
pub fn begin(mode: &str) {
    let pid = std::process::id();
    let test_busy = launcher() && std::env::var("LAUNCHER_CONTRACT_TEST_BUSY").map(|v| v.trim() == "1").unwrap_or(false);
    let l = Live {
        mode: mode.into(),
        url: String::new(),
        nonce: random_id(),
        started: process::started(pid).unwrap_or(0),
        ready: false,
        ready_at: None,
        started_at: SystemTime::now(),
        pages: HashMap::new(),
        ever_page: false,
        empty_since: None,
        test_busy,
        stopping: false,
        answers: 0,
        pending: None,
        last_written: String::new(),
    };
    if LIVE.set(Mutex::new(l)).is_err() {
        return;
    }
    let _ = std::fs::remove_file(request_file());
    let _ = std::fs::remove_file(reply_file());
    if test_busy {
        logging::info("連携", "試験のため、起動直後から処理中として振る舞います(LAUNCHER_CONTRACT_TEST_BUSY)");
    }
    write_state();
    std::thread::spawn(watch);
}

/// ブラウザ版: 待ち受けを始めた → ready
pub fn ready_browser(url: &str) {
    if let Some(mut l) = live() {
        l.url = url.into();
        l.ready = true;
        l.ready_at = Some(SystemTime::now());
    }
    write_state();
    emit("ready", "browser", std::process::id(), json!({"url": url, "reused": false}));
}

fn ready_desktop_once() {
    let fire = match live() {
        Some(mut l) if !l.ready && l.mode == "desktop" => {
            l.ready = true;
            l.ready_at = Some(SystemTime::now());
            true
        }
        _ => false,
    };
    if fire {
        write_state();
        emit("ready", "desktop", std::process::id(), json!({"reused": false}));
    }
}

/// 画面からの知らせ(/api/client/state)
pub fn client_report(page: &str, signal: Signal) {
    if page.is_empty() {
        return;
    }
    if std::env::var("ALG_SIGNAL_TRACE").is_ok() { eprintln!("TRACE {:?} {page} {signal:?}", SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis()); }
    let desktop = {
        let Some(mut l) = live() else { return };
        let (accepted, closed) = apply_signal(&mut l, page, signal, SystemTime::now());
        if closed {
            logging::info("連携", &format!("画面が閉じました(残り {})", l.pages.values().filter(|p| !p.closed).count()));
        }
        accepted && !closed && l.mode == "desktop"
    };
    if desktop {
        ready_desktop_once();
    }
    write_state();
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Stop,
    Refuse(&'static str),
    /// 画面の答え・処理の終わりを待つ
    Wait,
}

/// 停止の頼みへの答え。waited = 頼みを受けてからの長さ、answered = そのあと画面が知らせて来たか。
/// 分からないまま ANSWER_WAIT を過ぎたら止めない
fn assess(l: &Live, inflight: bool, answered: bool, waited: Duration, now: SystemTime) -> Verdict {
    if l.test_busy {
        return Verdict::Refuse("処理中です(契約確認の試験)。終わってから止めてください。");
    }
    if l.pages.values().any(|p| p.dirty && page_live(p, now)) {
        return Verdict::Refuse("保存していない変更があります。画面で保存するか、変更を捨ててから止めてください。");
    }
    let late = waited >= ANSWER_WAIT;
    if inflight {
        // 起動した直後は、画面がデータを読む要求が続く。短いものは終わるのを待つ
        return if late { Verdict::Refuse("処理中です(書き出し・読み込み)。終わってから止めてください。") } else { Verdict::Wait };
    }
    if l.mode == "desktop" && !answered {
        if !late {
            return Verdict::Wait;
        }
        // 答えが無くても、最後の知らせで保存していない変更が無いと分かっていれば止めてよい(変われば1秒以内に知らせて来る)
        let open: Vec<&Page> = l.pages.values().filter(|p| !p.closed).collect();
        if open.is_empty() || open.iter().any(|p| p.dirty) {
            return Verdict::Refuse("画面が答えないため、保存していない変更があるか分かりません。窓を確かめてください。");
        }
    }
    Verdict::Stop
}

fn age(now: SystemTime, then: SystemTime) -> Duration {
    now.duration_since(then).unwrap_or_default()
}

fn busy_now(l: &Live, now: SystemTime) -> bool {
    if l.test_busy || INFLIGHT.load(Ordering::SeqCst) > 0 {
        return true;
    }
    l.pages.values().any(|p| p.dirty && page_live(p, now))
}

fn write_state() {
    let Some(mut l) = live() else { return };
    let now = SystemTime::now();
    let state = if !l.ready { "starting" } else if busy_now(&l, now) { "busy" } else { "ready" };
    let v = json!({
        "app_id": app_config::APP_ID, "pid": std::process::id(), "started": l.started, "mode": l.mode,
        "url": l.url, "state": state, "nonce": l.nonce, "version": app_config::VERSION,
    });
    let text = v.to_string();
    if text != l.last_written {
        write_json(&state_file(), &v);
        l.last_written = text;
    }
}

/// 終わるときに状態を片付ける(この exe が書いたものだけ)
pub fn finish() {
    if let Some(v) = read_json(&state_file()) {
        if v["pid"].as_u64() == Some(std::process::id() as u64) {
            let _ = std::fs::remove_file(state_file());
        }
    }
}

fn watch() {
    let mut last_tick = SystemTime::now();
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = SystemTime::now();
        let gap = age(now, last_tick);
        last_tick = now;
        let mut shutdown = None;
        {
            let Some(mut l) = live() else { return };
            if l.stopping {
                continue;
            }
            if gap > SLEEP_GAP {
                // スリープから戻った: 眠っていた時間を無操作に数えない
                for p in l.pages.values_mut() {
                    p.last_seen += gap;
                }
                if let Some(t) = l.empty_since.as_mut() {
                    *t += gap;
                }
                if let Some(p) = l.pending.as_mut() {
                    p.since += gap;
                }
                logging::info("連携", &format!("スリープから戻ったとみなしました({} 秒)", gap.as_secs()));
            }
            // デスクトップ版: 画面が知らせて来なくても、しばらく経てば ready
            let fallback = l.mode == "desktop" && !l.ready && age(now, l.started_at) > DESKTOP_READY_FALLBACK;
            // ブラウザ版: 画面を閉じたら終わる(処理中・未保存なら待つ)
            if browser_should_end(&mut l, now) {
                l.stopping = true;
                shutdown = Some("ブラウザの画面が閉じられたので終わります");
            }
            drop(l);
            if fallback {
                ready_desktop_once();
            }
        }
        if let Some(why) = shutdown {
            logging::info("連携", why);
            finish();
            run_exit_hook();
            continue;
        }
        handle_request();
        write_state();
    }
}

fn handle_request() {
    if let Some(req) = read_json(&request_file()) {
        let _ = std::fs::remove_file(request_file());
        let id = req["id"].as_str().unwrap_or("").to_string();
        let accepted = {
            let Some(mut l) = live() else { return };
            let ok = req["nonce"].as_str() == Some(l.nonce.as_str());
            if ok {
                l.pending = Some(Pending { id: id.clone(), since: SystemTime::now(), answers: l.answers });
            }
            ok
        };
        if !accepted {
            write_json(&reply_file(), &json!({"id": id, "code": 1, "message": "停止の頼みが、いま動いている版のものではありません。"}));
        } else if req["force"].as_bool().unwrap_or(false) {
            accept_stop(&id, true);
            return;
        } else if let Some(ask) = ASK_HOOK.get() {
            ask();
        }
    }
    let (id, verdict) = {
        let Some(mut l) = live() else { return };
        let now = SystemTime::now();
        let Some(p) = l.pending.as_ref() else { return };
        let id = p.id.clone();
        let verdict = assess(&l, INFLIGHT.load(Ordering::SeqCst) > 0, l.answers > p.answers, age(now, p.since), now);
        if verdict != Verdict::Wait {
            l.pending = None;
        }
        (id, verdict)
    };
    match verdict {
        Verdict::Wait => {}
        Verdict::Stop => accept_stop(&id, false),
        Verdict::Refuse(why) => {
            logging::info("連携", &format!("停止の頼みを断りました: {why}"));
            write_json(&reply_file(), &json!({"id": id, "code": 3, "message": why}));
        }
    }
}

fn accept_stop(id: &str, force: bool) {
    logging::info("連携", if force { "強制終了の頼みを受けて終わります" } else { "停止の頼みを受けて終わります" });
    write_json(&reply_file(), &json!({"id": id, "code": 0, "message": "終了します。"}));
    if let Some(mut l) = live() {
        l.stopping = true;
    }
    finish();
    if force {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(5));
            std::process::exit(0);
        });
    }
    run_exit_hook();
}

// ----------------------------------------------------------------------
// 別に起こした exe の側(--status / --stop / 2つ目の起動)
// ----------------------------------------------------------------------
#[derive(Debug, Clone)]
pub struct Seen {
    /// stopped / starting / ready / busy
    pub state: String,
    pub mode: Option<String>,
    pub pid: Option<u32>,
    pub url: String,
    nonce: String,
}

/// いま動いているもの(錠・state.json・pid と起動時刻で確かめる)
pub fn seen() -> Seen {
    let stopped = Seen { state: "stopped".into(), mode: None, pid: None, url: String::new(), nonce: String::new() };
    let held = instance::running(app_config::APP_ID);
    let file = read_json(&state_file());
    let valid = file.as_ref().and_then(|v| {
        let pid = v["pid"].as_u64()? as u32;
        let started = v["started"].as_u64()?;
        (process::started(pid) == Some(started)).then_some((pid, v))
    });
    match (held, valid) {
        (_, Some((pid, v))) => Seen {
            state: v["state"].as_str().unwrap_or("starting").into(),
            mode: v["mode"].as_str().map(str::to_string),
            pid: Some(pid),
            url: v["url"].as_str().unwrap_or("").into(),
            nonce: v["nonce"].as_str().unwrap_or("").into(),
        },
        (true, None) => {
            let mode = instance::running_kind(app_config::APP_ID).map(str::to_string);
            Seen { state: "starting".into(), mode, ..stopped }
        }
        (false, None) => {
            if file.is_some() {
                // 前に落ちた残り。確かめて片付ける
                let _ = std::fs::remove_file(state_file());
                logging::info("連携", "前の起動の状態ファイルが残っていたので片付けました(異常終了の後始末)");
            }
            stopped
        }
    }
}

/// 準備ができるまで待つ(2つ目の起動)
pub fn wait_ready(limit: Duration) -> Seen {
    wait_seen(limit, |_| false)
}

fn wait_seen(limit: Duration, enough: impl Fn(&Seen) -> bool) -> Seen {
    let end = SystemTime::now() + limit;
    loop {
        let s = seen();
        if s.state != "starting" || enough(&s) || SystemTime::now() > end {
            return s;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn mode_label(mode: Option<&str>) -> &'static str {
    match mode {
        Some("browser") => "ブラウザ版",
        Some("desktop") => "デスクトップ版",
        _ => "",
    }
}

/// --status。(標準出力の1行, 終了コード)
pub fn status(text: bool) -> (String, i32) {
    let s = seen();
    let label = mode_label(s.mode.as_deref());
    let (message, code) = match s.state.as_str() {
        "ready" if s.mode.as_deref() == Some("browser") => (format!("ブラウザ版が使えます({})", s.url), 0),
        "ready" => (format!("{label}が使えます"), 0),
        "busy" if s.mode.as_deref() == Some("browser") => (format!("ブラウザ版が使えます(処理中か、保存していない変更があります)({})", s.url), 0),
        "busy" => (format!("{label}が使えます(処理中か、保存していない変更があります)"), 0),
        "starting" => (format!("{}準備中です", if label.is_empty() { String::new() } else { format!("{label}の") }), 2),
        _ => ("動いていません".to_string(), 1),
    };
    if text {
        return (message, code);
    }
    let mut m = Map::new();
    m.insert("protocol".into(), json!(PROTOCOL));
    m.insert("app_id".into(), json!(app_config::APP_ID));
    m.insert("state".into(), json!(s.state));
    m.insert("mode".into(), json!(s.mode));
    m.insert("pid".into(), json!(s.pid));
    if s.mode.as_deref() == Some("browser") && !s.url.is_empty() {
        m.insert("url".into(), json!(s.url));
    }
    m.insert("message".into(), json!(message));
    (serde_json::to_string(&Value::Object(m)).unwrap_or_default(), code)
}

fn wait_gone(pid: u32, started: Option<u64>, limit: Duration) -> bool {
    let end = SystemTime::now() + limit;
    while SystemTime::now() < end {
        let now = process::started(pid);
        if now.is_none() || (started.is_some() && now != started) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// --stop。(標準出力の1行, 終了コード 0 / 3 / 1)
pub fn stop(force: bool) -> (String, i32) {
    // デスクトップ版は、起動の途中でも動いている側が画面の答えを待って決める(ここでは相手が分かれば頼む)
    let s = wait_seen(Duration::from_secs(if force { 3 } else { 10 }), |s| s.pid.is_some() && s.mode.as_deref() == Some("desktop"));
    if s.state == "stopped" {
        return ("動いていません(止める必要はありません)。".into(), 0);
    }
    let Some(pid) = s.pid else {
        return ("起動の途中で、止める相手を確かめられませんでした。少し待ってからもう一度止めてください。".into(), 1);
    };
    let started = process::started(pid);
    let label = mode_label(s.mode.as_deref());
    let id = random_id();
    let _ = std::fs::remove_file(reply_file());
    write_json(&request_file(), &json!({"id": id, "force": force, "nonce": s.nonce, "by": std::process::id()}));
    let end = SystemTime::now() + if force { Duration::from_secs(5) } else { ANSWER_WAIT + Duration::from_secs(5) };
    let mut reply = None;
    while SystemTime::now() < end {
        if let Some(r) = read_json(&reply_file()) {
            if r["id"].as_str() == Some(id.as_str()) {
                let _ = std::fs::remove_file(reply_file());
                reply = Some(r);
                break;
            }
        }
        if process::started(pid).is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = std::fs::remove_file(request_file());
    match reply.as_ref().and_then(|r| r["code"].as_i64()) {
        Some(3) => (reply.unwrap()["message"].as_str().unwrap_or("処理中のため止めませんでした。").to_string(), 3),
        Some(0) | None => {
            if wait_gone(pid, started, Duration::from_secs(20)) {
                logging::info("連携", &format!("{label}を止めました(pid {pid}{})", if force { "・強制" } else { "" }));
                return (format!("{label}を終了しました。"), 0);
            }
            if force && process::kill(pid) && wait_gone(pid, started, Duration::from_secs(10)) {
                logging::warning("連携", &format!("{label}が答えないので落としました(pid {pid})"));
                return (format!("{label}が答えないので強制終了しました。"), 0);
            }
            if reply.is_some() {
                (format!("{label}は終了の手続きをしましたが、まだ動いています。"), 1)
            } else {
                (format!("{label}が答えません(固まっているかもしれません)。強制終了するときは --stop --force で止めてください。"), 1)
            }
        }
        Some(_) => (reply.unwrap()["message"].as_str().unwrap_or("止められませんでした。").to_string(), 1),
    }
}

/// 起動して何秒か(ログ用)
pub fn uptime_secs() -> u64 {
    live().map(|l| age(SystemTime::now(), l.started_at).as_secs()).unwrap_or(0)
}


#[cfg(test)]
mod tests {
    use super::*;

    fn live(test_busy: bool) -> Live {
        Live {
            mode: "browser".into(), url: String::new(), nonce: String::new(), started: 0, ready: true, ready_at: None,
            started_at: SystemTime::now(), pages: HashMap::new(), ever_page: true, empty_since: None,
            test_busy, stopping: false, answers: 0, pending: None, last_written: String::new(),
        }
    }

    fn page(l: &mut Live, id: &str, ago: Duration, now: SystemTime, dirty: bool, closed: bool, hidden: bool) {
        l.pages.insert(id.into(), Page { last_seen: now - ago, dirty, closed, hidden, seq: 0 });
    }

    fn signal(l: &mut Live, id: &str, s: Signal, now: SystemTime) {
        apply_signal(l, id, s, now);
    }

    const OPEN: Signal = Signal { dirty: false, closed: false, hidden: false, seq: None };
    const BACK: Signal = Signal { hidden: true, ..OPEN };
    const CLOSED: Signal = Signal { closed: true, ..OPEN };

    #[test]
    fn closed_page_stays_closed_in_any_order() {
        let now = SystemTime::now();
        for order in [[CLOSED, BACK], [BACK, CLOSED]] {
            let mut l = live(false);
            signal(&mut l, "a", OPEN, now);
            for s in order {
                signal(&mut l, "a", s, now);
            }
            assert!(ends(&mut l, now), "「閉じた」のあと・前に「裏」が届いても閉じたまま: {order:?}");
        }
    }

    #[test]
    fn page_that_really_came_back_counts_as_open() {
        // 読み直し・「戻る」は新しい名前で知らせて来る。前の名前の遅れた合図は数えない
        let now = SystemTime::now();
        let mut l = live(false);
        signal(&mut l, "a", CLOSED, now);
        assert!(!browser_should_end(&mut l, now));
        signal(&mut l, "a2", OPEN, now + Duration::from_secs(5));
        signal(&mut l, "a", BACK, now + Duration::from_secs(5));
        assert!(!ends(&mut l, now + Duration::from_secs(6)));
    }

    #[test]
    fn closing_one_of_two_keeps_running_even_if_the_other_lapsed_unsaved() {
        let now = SystemTime::now();
        let mut l = live(false);
        signal(&mut l, "a", OPEN, now);
        signal(&mut l, "b", OPEN, now);
        signal(&mut l, "b", CLOSED, now);
        signal(&mut l, "b", BACK, now);
        assert!(!ends(&mut l, now), "もう1つが開いている");
        signal(&mut l, "a", Signal { dirty: true, ..OPEN }, now);
        assert!(!ends(&mut l, now + Duration::from_secs(5 * MIN)), "残りが未保存なら、合図が途切れても終わらない");
    }

    #[test]
    fn late_older_signal_does_not_overwrite_newer() {
        let now = SystemTime::now();
        let mut l = live(false);
        signal(&mut l, "a", Signal { dirty: true, hidden: true, seq: Some(3), ..OPEN }, now);
        signal(&mut l, "a", Signal { seq: Some(2), ..OPEN }, now);
        assert!(l.pages["a"].hidden && l.pages["a"].dirty);
        signal(&mut l, "a", Signal { seq: Some(1), ..CLOSED }, now);
        assert!(l.pages["a"].closed, "閉じた知らせは順番によらず効く");
    }

    #[test]
    fn stop_waits_for_the_desktop_screen_then_decides() {
        let now = SystemTime::now();
        let s = Duration::from_secs;
        let mut l = live(false);
        l.mode = "desktop".into();
        // 起動した直後: 画面がまだ何も言っていない
        assert_eq!(assess(&l, false, false, s(1), now), Verdict::Wait);
        assert!(matches!(assess(&l, false, false, s(10), now), Verdict::Refuse(_)), "分からないなら断る");
        // 答えが来た
        signal(&mut l, "a", OPEN, now);
        assert_eq!(assess(&l, false, true, s(1), now), Verdict::Stop);
        // 最小化で合図が途切れていた: 待つ。答えが無くても、最後に未保存なしと分かっていれば止める
        let later = now + s(5 * MIN);
        assert_eq!(assess(&l, false, false, s(1), later), Verdict::Wait);
        assert_eq!(assess(&l, false, false, s(10), later), Verdict::Stop);
        // 未保存のまま合図が途切れている: 断る
        signal(&mut l, "a", Signal { dirty: true, ..OPEN }, now);
        assert!(matches!(assess(&l, false, true, s(1), now), Verdict::Refuse(_)));
        assert!(matches!(assess(&l, false, false, s(10), later), Verdict::Refuse(_)));
    }

    #[test]
    fn stop_waits_for_short_work_and_refuses_long_work() {
        let now = SystemTime::now();
        for mode in ["desktop", "browser"] {
            let mut l = live(false);
            l.mode = mode.into();
            signal(&mut l, "a", OPEN, now);
            assert_eq!(assess(&l, true, true, Duration::from_secs(1), now), Verdict::Wait);
            assert!(matches!(assess(&l, true, true, ANSWER_WAIT, now), Verdict::Refuse(_)));
            assert_eq!(assess(&l, false, true, Duration::from_secs(2), now), Verdict::Stop);
            l.test_busy = true;
            assert!(matches!(assess(&l, false, true, Duration::ZERO, now), Verdict::Refuse(_)));
        }
    }

    /// 画面が無くなったと判断してから、待ち時間(15秒)を過ぎたときに終えるか
    fn ends(l: &mut Live, now: SystemTime) -> bool {
        if browser_should_end(l, now) {
            return true;
        }
        browser_should_end(l, now + EMPTY_GRACE + Duration::from_secs(1))
    }

    const MIN: u64 = 60;
    const HOUR: u64 = 60 * MIN;

    #[test]
    fn front_page_lapses_after_three_minutes() {
        let now = SystemTime::now();
        let mut l = live(false);
        page(&mut l, "a", Duration::from_secs(2 * MIN), now, false, false, false);
        assert!(!ends(&mut l, now), "表で2分なら、まだ開いている");
        let mut l = live(false);
        page(&mut l, "a", Duration::from_secs(4 * MIN), now, false, false, false);
        assert!(ends(&mut l, now), "表で3分を過ぎたら閉じたとみなす");
    }

    #[test]
    fn hidden_page_waits_up_to_twelve_hours() {
        let now = SystemTime::now();
        let mut l = live(false);
        page(&mut l, "a", Duration::from_secs(4 * MIN), now, false, false, true);
        assert!(!ends(&mut l, now), "裏なら3分では終わらない");
        let mut l = live(false);
        page(&mut l, "a", Duration::from_secs(11 * HOUR), now, false, false, true);
        assert!(!ends(&mut l, now), "裏で11時間なら、まだ待つ");
        let mut l = live(false);
        page(&mut l, "a", Duration::from_secs(12 * HOUR + MIN), now, false, false, true);
        assert!(ends(&mut l, now), "裏で12時間を過ぎたら閉じたとみなす");
    }

    #[test]
    fn closed_notice_ends_after_grace_as_before() {
        let now = SystemTime::now();
        let mut l = live(false);
        page(&mut l, "a", Duration::from_secs(1), now, false, true, true);
        assert!(!browser_should_end(&mut l, now), "閉じた知らせのすぐあとは待つ(画面の行き来)");
        assert!(browser_should_end(&mut l, now + EMPTY_GRACE + Duration::from_secs(1)), "15秒で終わる");
    }

    #[test]
    fn another_page_still_open_keeps_running() {
        let now = SystemTime::now();
        let mut l = live(false);
        page(&mut l, "a", Duration::from_secs(1), now, false, true, false);
        page(&mut l, "b", Duration::from_secs(5 * HOUR), now, false, false, true);
        assert!(!ends(&mut l, now));
    }

    #[test]
    fn unsaved_or_busy_never_ends_front_or_hidden() {
        let now = SystemTime::now();
        for hidden in [false, true] {
            let ago = Duration::from_secs(if hidden { 13 * HOUR } else { 4 * MIN });
            let mut l = live(false);
            page(&mut l, "a", ago, now, true, false, hidden);
            assert!(!ends(&mut l, now), "未保存なら終わらない(hidden={hidden})");
            let mut l = live(true);
            page(&mut l, "a", ago, now, false, false, hidden);
            assert!(!ends(&mut l, now), "処理中なら終わらない(hidden={hidden})");
        }
    }

    #[test]
    fn desktop_and_unvisited_browser_are_not_ended() {
        let now = SystemTime::now();
        let mut l = live(false);
        l.ever_page = false;
        assert!(!ends(&mut l, now), "画面を一度も開いていないブラウザ版(--no-browser)は終わらない");
        let mut l = live(false);
        l.mode = "desktop".into();
        page(&mut l, "a", Duration::from_secs(4 * MIN), now, false, false, false);
        assert!(!ends(&mut l, now), "デスクトップ版は窓で終わる");
    }
}
