//! 画面から来た値を Python 版と同じに解釈する小さな部品
//!
//! 保存の形(`dash_store::normalize`)・配布設定の判断を Python 版と同じにするため、
//! `bool(x)` / `int(x)` / `str(x)` / `x or 既定` の決まりをここに1か所だけ持つ。

use serde_json::Value;

/// Python の真偽(None・False・0・空文字・空の [] {} は偽)
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `bool(d.get(key, default))`
pub fn get_bool(obj: &serde_json::Map<String, Value>, key: &str, default: bool) -> bool {
    obj.get(key).map(truthy).unwrap_or(default)
}

fn py_float(f: f64) -> String {
    crate::pyjson::float_repr(f)
}

/// Python の `round(x, n)`(正しく丸めた10進から)
pub fn round(x: f64, n: usize) -> f64 {
    format!("{:.*}", n, x).parse().unwrap_or(x)
}

pub fn float_text(f: f64) -> String {
    py_float(f)
}

/// Python の `str(x)`(よく来る形だけ)
pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        Value::Number(n) => if n.is_f64() { py_float(n.as_f64().unwrap()) } else { n.to_string() },
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// `str(x or default)`
pub fn str_or(v: Option<&Value>, default: &str) -> String {
    match v {
        Some(x) if truthy(x) => py_str(x),
        _ => default.to_string(),
    }
}

/// 先頭から n 文字(Python の `s[:n]`。文字で数える)
pub fn take(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Python の `int(x)`。変えられなければ None。
pub fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(*b as i64),
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().replace('_', "").parse::<i64>().ok(),
        _ => None,
    }
}

/// `str(x).strip()` が空でないものだけ、`str(x)` の並び(リストでなければ空)
pub fn lines(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().map(py_str).filter(|s| !s.trim().is_empty()).collect(),
        _ => Vec::new(),
    }
}
