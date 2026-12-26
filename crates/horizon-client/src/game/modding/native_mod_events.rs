//! The client's cross-mod event emitter (`ModStateClientHost::emit_mod_event`).

use super::Game;

impl Game<'_> {
    /// `ModStateClientHost::emit_mod_event`: dispatch `name` with `payload` to every mod
    /// listening to `mod_event` and return their merged JSON responses.
    pub(in crate::game) fn emit_mod_event(&self, name: &str, payload: &str) -> String {
        let mut raw = String::new();
        self.native_mod_event(mod_api::__private::ModEventCall {
            name,
            payload,
            response: &mut raw,
        });
        merge_responses(&raw)
    }
}

/// Merges balanced JSON objects written by successive listeners, later keys winning.
/// Non-JSON writes and partial objects are ignored; an empty merge is an empty string.
pub(in crate::game) fn merge_responses(raw: &str) -> String {
    let mut merged = serde_json::Map::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'{' {
            i += 1;
            continue;
        }
        let start = i;
        let mut depth = 0i32;
        let mut in_string = false;
        let mut escaped = false;
        while i < bytes.len() {
            let c = bytes[i];
            if in_string {
                if escaped {
                    escaped = false;
                } else if c == b'\\' {
                    escaped = true;
                } else if c == b'"' {
                    in_string = false;
                }
            } else if c == b'"' {
                in_string = true;
            } else if c == b'{' {
                depth += 1;
            } else if c == b'}' {
                depth -= 1;
                if depth == 0 {
                    i += 1;
                    break;
                }
            }
            i += 1;
        }
        if let Ok(serde_json::Value::Object(map)) =
            serde_json::from_str::<serde_json::Value>(&raw[start..i])
        {
            for (key, value) in map {
                merged.insert(key, value);
            }
        }
    }
    if merged.is_empty() {
        String::new()
    } else {
        serde_json::Value::Object(merged).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_objects_in_order_and_ignores_noise() {
        let merged = merge_responses(
            r#"{"nutrition":6,"saturation_increment":3.0}{"cancel":true}noise{"nutrition":8}"#,
        );
        let value: serde_json::Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(value["nutrition"], 8);
        assert_eq!(value["saturation_increment"], 3.0);
        assert_eq!(value["cancel"], true);
        assert_eq!(merge_responses(""), "");
        assert_eq!(merge_responses("not json"), "");
    }
}
