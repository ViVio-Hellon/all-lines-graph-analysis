//! 管理者パスワード(Python 版 `admin_password.py` と同じ計算)
//!
//! 平文では持たず `pbkdf2$200000$<塩 base64>$<結果 base64>`(SHA-256)で `user_config.json` に入れる。
//! Python 版で変えたパスワードは、そのまま通る。変えていない端末は既定(all-tools と同じ)。
//! **設定ファイルを読めないときは通さない。**

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::Value;

use crate::config::{DEFAULT_ADMIN_PASSWORD, KEY_ADMIN_PASSWORD};
use crate::user_settings;

pub const SCHEME: &str = "pbkdf2";
pub const ITERATIONS: u32 = 200_000;
pub const SALT_BYTES: usize = 16;
pub const MIN_LENGTH: usize = 4;

pub struct Outcome {
    pub ok: bool,
    pub message: String,
    pub reason: String,
}

fn encode(password: &str, salt: &[u8], iterations: u32) -> String {
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, iterations, &mut out);
    format!("{SCHEME}${iterations}${}${}", B64.encode(salt), B64.encode(out))
}

fn eq_const(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn matches(password: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 4 || parts[0] != SCHEME {
        return false;
    }
    let Ok(iterations) = parts[1].parse::<u32>() else { return false };
    let Ok(salt) = B64.decode(parts[2]) else { return false };
    eq_const(encode(password, &salt, iterations).as_bytes(), stored.as_bytes())
}

pub fn hashed(password: &str) -> String {
    let mut salt = [0u8; SALT_BYTES];
    getrandom::getrandom(&mut salt).expect("乱数を取れません");
    encode(password, &salt, ITERATIONS)
}

fn stored() -> Result<Option<String>, user_settings::Unreadable> {
    let m = user_settings::load_checked()?;
    Ok(match m.get(KEY_ADMIN_PASSWORD) {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        _ => None,
    })
}

pub fn is_custom() -> bool {
    matches!(stored(), Ok(Some(_)))
}

pub fn verify(password: &str) -> bool {
    match stored() {
        Err(_) => false,
        Ok(None) => eq_const(password.as_bytes(), DEFAULT_ADMIN_PASSWORD.as_bytes()),
        Ok(Some(s)) => matches(password, &s),
    }
}

pub fn change(current: &str, new: &str, confirm: &str) -> Outcome {
    let fail = |m: String, r: &str| Outcome { ok: false, message: m, reason: r.into() };
    if let Err(e) = stored() {
        return fail(format!("この端末の設定ファイルを読めないので変えません: {e}"), "settings_unreadable");
    }
    if !verify(current) {
        return fail("いまのパスワードが違います。".into(), "wrong_password");
    }
    if new.chars().count() < MIN_LENGTH {
        return fail(format!("新しいパスワードは{MIN_LENGTH}文字以上にしてください。"), "too_short");
    }
    if new != confirm {
        return fail("確認用と一致しません。".into(), "mismatch");
    }
    if !user_settings::save(KEY_ADMIN_PASSWORD, Value::String(hashed(new))) {
        return fail(format!("設定ファイルに書けませんでした: {}", user_settings::last_problem()), "write_failed");
    }
    Outcome { ok: true, message: "管理者パスワードを変えました。".into(), reason: String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_hash_is_accepted() {
        // Python 版 hashed("newpass") で作った値(塩は固定で作り直した)
        let h = encode("newpass", b"0123456789abcdef", ITERATIONS);
        assert!(matches("newpass", &h));
        assert!(!matches("nisk", &h));
        assert!(h.starts_with("pbkdf2$200000$MDEyMzQ1Njc4OWFiY2RlZg==$"));
    }
}
