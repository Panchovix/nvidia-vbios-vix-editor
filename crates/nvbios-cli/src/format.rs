//! Python-compatible deterministic JSON formatting (`indent=2, sort_keys=True, ensure_ascii=True`).

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Recursively sorts all JSON object keys in Unicode codepoint order,
/// matching Python `json.dumps(..., sort_keys=True)`.
pub fn sort_keys(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map.into_iter().map(|(k, v)| (k, sort_keys(v))).collect();
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sort_keys).collect()),
        other => other,
    }
}

/// Formats `value` identically to Python `json.dumps(value, indent=2, sort_keys=True, allow_nan=False) + "\n"`.
///
/// Escapes `0x7F` and all non-ASCII Unicode codepoints as lowercase `\uXXXX` (using UTF-16
/// surrogate pairs above `U+FFFF`), matching Python's default `ensure_ascii=True`.
pub fn dumps_sorted(value: Value) -> String {
    let sorted = sort_keys(value);
    let raw = serde_json::to_string_pretty(&sorted).expect("serde_json::Value serialization is infallible");
    let mut out = String::with_capacity(raw.len() + 1);
    for ch in raw.chars() {
        if ch.is_ascii() && ch != '\x7f' {
            out.push(ch);
        } else {
            let mut buf = [0u16; 2];
            for unit in ch.encode_utf16(&mut buf) {
                let _ = write!(&mut out, "\\u{unit:04x}");
            }
        }
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sorts_keys_recursively_with_two_space_indent_and_trailing_lf() {
        let mut inner = Map::new();
        inner.insert("z".to_string(), json!(1));
        inner.insert("a".to_string(), json!(2));

        let mut outer = Map::new();
        outer.insert("b".to_string(), Value::Object(inner));
        outer.insert("a".to_string(), json!([]));
        outer.insert("c".to_string(), json!({}));

        let text = dumps_sorted(Value::Object(outer));
        assert_eq!(
            text,
            "{\n  \"a\": [],\n  \"b\": {\n    \"a\": 2,\n    \"z\": 1\n  },\n  \"c\": {}\n}\n"
        );
    }

    #[test]
    fn escapes_del_and_non_ascii_like_python_ensure_ascii() {
        let text = dumps_sorted(json!({
            "deg": "50\u{00b0}C",
            "del": "\x7f",
            "emoji": "\u{1f600}",
        }));
        assert_eq!(
            text,
            "{\n  \"deg\": \"50\\u00b0C\",\n  \"del\": \"\\u007f\",\n  \"emoji\": \"\\ud83d\\ude00\"\n}\n"
        );
    }
}
