use crate::{logs_dir, now_unix_ms, Result};
use serde::Serialize;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct DiagEvent {
    pub ts_ms: u64,
    pub level: &'static str,
    pub component: &'static str,
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct Diagnostics {
    path: PathBuf,
    verbose: bool,
}

impl Diagnostics {
    pub fn open_default(verbose: bool) -> Self {
        Self::open(logs_dir().join("gameauth.jsonl"), verbose)
    }

    pub fn open(path: PathBuf, verbose: bool) -> Self {
        Self { path, verbose }
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn info(&self, component: &'static str, event: &str, detail: Option<Value>) {
        self.write("INFO", component, event, detail);
    }

    pub fn warn(&self, component: &'static str, event: &str, detail: Option<Value>) {
        self.write("WARN", component, event, detail);
    }

    pub fn error(&self, component: &'static str, event: &str, detail: Option<Value>) {
        self.write("ERROR", component, event, detail);
    }

    pub fn debug(&self, component: &'static str, event: &str, detail: Option<Value>) {
        if self.verbose {
            self.write("DEBUG", component, event, detail);
        }
    }

    fn write(&self, level: &'static str, component: &'static str, event: &str, detail: Option<Value>) {
        let ev = DiagEvent {
            ts_ms: now_unix_ms(),
            level,
            component,
            event: redact(event),
            detail: detail.map(redact_value),
        };
        if let Ok(line) = serde_json::to_string(&ev) {
            if let Some(parent) = self.path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(meta) = fs::metadata(&self.path) {
                if meta.len() >= MAX_LOG_BYTES {
                    let rotated = self.path.with_extension("jsonl.1");
                    let _ = fs::remove_file(&rotated);
                    let _ = fs::rename(&self.path, rotated);
                }
            }
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.path) {
                let _ = writeln!(f, "{line}");
            }
            if self.verbose {
                eprintln!("[{level}][{component}] {}", ev.event);
            }
        }
    }

    pub fn read_tail(&self, max_lines: usize) -> Result<Vec<String>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let content = fs::read_to_string(&self.path)?;
        let lines: Vec<String> = content.lines().map(ToOwned::to_owned).collect();
        let start = lines.len().saturating_sub(max_lines);
        Ok(lines[start..].to_vec())
    }
}

/// Redacts sensitive credential/token fragments from strings before logging.
pub fn redact(input: &str) -> String {
    let mut out = input.to_string();

    // Command-line switches carrying secrets.
    for key in [
        "-AUTH_PASSWORD=",
        "-auth_password=",
        "AUTH_PASSWORD=",
        "-epicuserid=",
        "-epicusername=",
        "exchange_code=",
        "exchangeCode=",
        "refresh_token=",
        "access_token=",
        "password=",
        "token=",
        "cookie=",
        "Authorization: Bearer ",
        "authorization: bearer ",
    ] {
        out = mask_after_key(&out, key);
    }

    // YAML/JSON style secrets on single line.
    for key in [
        "\"access_token\":",
        "\"refresh_token\":",
        "\"exchange_code\":",
        "\"password\":",
        "\"token\":",
        "\"client_secret\":",
        "\"cookie\":",
        "exchangeCode:",
        "password:",
    ] {
        out = mask_structured_value(&out, key);
    }

    out
}

fn mask_after_key(input: &str, key: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find(key) {
        result.push_str(&rest[..idx + key.len()]);
        result.push_str("[REDACTED]");
        let after = &rest[idx + key.len()..];
        let skip = if let Some(stripped) = after.strip_prefix('"') {
            stripped.find('"').map(|p| p + 2).unwrap_or(after.len())
        } else {
            after
                .find(|c: char| c.is_whitespace() || c == '&' || c == ';' || c == '"' || c == '\'')
                .unwrap_or(after.len())
        };
        rest = &after[skip..];
    }
    result.push_str(rest);
    result
}

fn mask_structured_value(input: &str, key: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find(key) {
        result.push_str(&rest[..idx + key.len()]);
        let after = &rest[idx + key.len()..];
        let trimmed_ws = after.len() - after.trim_start().len();
        result.push_str(&after[..trimmed_ws]);
        let val = &after[trimmed_ws..];
        if val.starts_with("\"\"") {
            result.push_str("\"\"");
            rest = &val[2..];
        } else if let Some(stripped) = val.strip_prefix('"') {
            result.push_str("\"[REDACTED]\"");
            let skip = stripped.find('"').map(|p| p + 1).unwrap_or(stripped.len());
            rest = &stripped[skip..];
        } else {
            let skip = val
                .find(|c: char| c == ',' || c == '}' || c == '\n' || c == '\r' || c.is_whitespace())
                .unwrap_or(val.len());
            if skip > 0 {
                result.push_str("[REDACTED]");
            }
            rest = &val[skip..];
        }
    }
    result.push_str(rest);
    result
}

pub fn redact_value(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(redact(&s)),
        Value::Array(arr) => Value::Array(arr.into_iter().map(redact_value).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, val)| {
                    let lk = k.to_ascii_lowercase();
                    if lk.contains("token")
                        || lk.contains("password")
                        || lk.contains("secret")
                        || lk.contains("cookie")
                        || lk.contains("exchangecode")
                        || lk.contains("exchange_code")
                        || lk.contains("authorization")
                        || lk == "email"
                    {
                        (k, Value::String("[REDACTED]".to_string()))
                    } else {
                        (k, redact_value(val))
                    }
                })
                .collect(),
        ),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn redacts_cli_auth_password_and_bearer() {
        let s = "game.exe -AUTH_LOGIN=unused -AUTH_PASSWORD=supersecretvalue123 -epicapp=Fortnite";
        let r = redact(s);
        assert!(!r.contains("supersecretvalue123"));
        assert!(r.contains("-AUTH_PASSWORD=[REDACTED]"));
        assert!(r.contains("-epicapp=Fortnite"));

        let h = "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig";
        assert_eq!(redact(h), "Authorization: Bearer [REDACTED]");
    }

    #[test]
    fn redacts_json_secret_fields() {
        let v = json!({
            "platform": "epic",
            "access_token": "abc123",
            "nested": { "refresh_token": "xyz", "email": "user@example.com", "ok": 42 }
        });
        let r = redact_value(v);
        assert_eq!(r["access_token"], "[REDACTED]");
        assert_eq!(r["nested"]["refresh_token"], "[REDACTED]");
        assert_eq!(r["nested"]["email"], "[REDACTED]");
        assert_eq!(r["nested"]["ok"], 42);
    }
}
