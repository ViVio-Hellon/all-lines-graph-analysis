//! Python 版の `json.dumps(..., ensure_ascii=False)` と同じ形で JSON を書く
//!
//! 設定ファイル・配布設定・出来事の記録は、Python 版と**同じバイト列**になるようにする
//! (配った先が古い版でも新しい版でも同じに読めるように)。
//! - 1行のとき: 区切りは `", "` と `": "`(Python の既定)
//! - indent のとき: 行末の `,`、`": "`、空の {} / [] はそのまま

use serde_json::Value;

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Python の `repr(float)` と同じ文字(最短で元に戻る桁・1e16 以上と 1e-4 未満は指数表記)
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    let sci = format!("{:e}", f); // 例: -1.2345e-5
    let (mant, exp) = sci.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let sign = if neg { "-" } else { "" };
    if (-4..16).contains(&exp) {
        let n = digits.len() as i32;
        let body = if exp >= 0 {
            let int_len = exp + 1;
            if n <= int_len {
                format!("{}{}.0", digits, "0".repeat((int_len - n) as usize))
            } else {
                format!("{}.{}", &digits[..int_len as usize], &digits[int_len as usize..])
            }
        } else {
            format!("0.{}{}", "0".repeat((-exp - 1) as usize), digits)
        };
        format!("{sign}{body}")
    } else {
        let m = if digits.len() == 1 { digits.clone() } else { format!("{}.{}", &digits[..1], &digits[1..]) };
        format!("{sign}{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
    }
}

fn write_num(out: &mut String, n: &serde_json::Number) {
    match n.as_f64().filter(|_| n.is_f64()) {
        Some(f) => out.push_str(&float_repr(f)),
        None => out.push_str(&n.to_string()),
    }
}

fn write(out: &mut String, v: &Value, indent: Option<usize>, level: usize) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_num(out, n),
        Value::String(s) => write_str(out, s),
        Value::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                    if indent.is_none() {
                        out.push(' ');
                    }
                }
                if let Some(n) = indent {
                    out.push('\n');
                    out.push_str(&" ".repeat(n * (level + 1)));
                }
                write(out, item, indent, level + 1);
            }
            if let Some(n) = indent {
                out.push('\n');
                out.push_str(&" ".repeat(n * level));
            }
            out.push(']');
        }
        Value::Object(m) => {
            if m.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, item)) in m.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                    if indent.is_none() {
                        out.push(' ');
                    }
                }
                if let Some(n) = indent {
                    out.push('\n');
                    out.push_str(&" ".repeat(n * (level + 1)));
                }
                write_str(out, k);
                out.push_str(": ");
                write(out, item, indent, level + 1);
            }
            if let Some(n) = indent {
                out.push('\n');
                out.push_str(&" ".repeat(n * level));
            }
            out.push('}');
        }
    }
}

/// `json.dumps(v, ensure_ascii=False)`
pub fn dumps(v: &Value) -> String {
    let mut out = String::new();
    write(&mut out, v, None, 0);
    out
}

/// `json.dumps(v, ensure_ascii=False, indent=n)`
pub fn dumps_indent(v: &Value, n: usize) -> String {
    let mut out = String::new();
    write(&mut out, v, Some(n), 0);
    out
}

/// `json.dumps(v, ensure_ascii=False, sort_keys=True)`(指紋に使う)
pub fn dumps_sorted(v: &Value) -> String {
    fn sort(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                let mut out = serde_json::Map::new();
                for k in keys {
                    out.insert(k.clone(), sort(&m[k]));
                }
                Value::Object(out)
            }
            Value::Array(a) => Value::Array(a.iter().map(sort).collect()),
            other => other.clone(),
        }
    }
    dumps(&sort(v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn same_as_python() {
        let v = json!({"a": 1, "b": [1.0, "日本"], "c": {}, "d": []});
        assert_eq!(dumps(&v), r#"{"a": 1, "b": [1.0, "日本"], "c": {}, "d": []}"#);
        assert_eq!(dumps_indent(&v, 2), "{\n  \"a\": 1,\n  \"b\": [\n    1.0,\n    \"日本\"\n  ],\n  \"c\": {},\n  \"d\": []\n}");
        assert_eq!(dumps_sorted(&json!({"b": 1, "a": 2})), r#"{"a": 2, "b": 1}"#);
    }
}

/// テキストを書くときの改行。Python のテキストモードと同じく、Windows では "\r\n" にする
pub fn newlines(text: &str) -> String {
    if cfg!(windows) { text.replace("\r\n", "\n").replace('\n', "\r\n") } else { text.to_string() }
}

#[cfg(test)]
mod float_tests {
    use super::float_repr;
    #[test]
    fn like_python() {
        for (f, want) in [(800.0, "800.0"), (0.1, "0.1"), (1e-5, "1e-05"), (0.0001, "0.0001"), (1e16, "1e+16"),
                          (123456789012345.6, "123456789012345.6"), (-2.5, "-2.5"), (1.5e300, "1.5e+300"),
                          (93.33333333333333, "93.33333333333333"), (1234.5678, "1234.5678"), (9999999999999998.0, "9999999999999998.0")] {
            assert_eq!(float_repr(f), want);
        }
    }
}
