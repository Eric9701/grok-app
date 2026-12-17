//! Page access. Production talks to the mounted WebView; tests use [`FakeDriver`].
//! Scripts are compiled into the binary and receive JSON as data, not as code.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tauri::AppHandle;

const PAGE_JS: &str = include_str!("page.js");
const CALL_MARK: &str = "/*__GROK_CALL__*/";

pub trait PageDriver: Send + Sync {
    fn current_url(&self, label: &str) -> Result<String, String>;
    fn eval(&self, label: &str, script: &str) -> Result<Value, String>;
    fn navigate(&self, label: &str, url: &str) -> Result<(), String>;
    fn window_action(&self, label: &str, close: bool) -> Result<(), String>;
}

pub struct WebViewDriver {
    app: AppHandle,
}

impl WebViewDriver {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl PageDriver for WebViewDriver {
    fn window_action(&self, label: &str, close: bool) -> Result<(), String> {
        let view = crate::side_browser_host::get_side_webview(&self.app, label)?;
        let window = view.window();
        if close {
            if window.label() != label || !label.starts_with("resource-browser-native_") {
                return Err("ACTION_DENIED".into());
            }
            return window.close().map_err(|e| e.to_string());
        }
        window.unminimize().map_err(|e| e.to_string())?;
        window.set_focus().map_err(|e| e.to_string())
    }

    fn current_url(&self, label: &str) -> Result<String, String> {
        crate::side_browser_host::current_url(&self.app, label.to_string())
    }

    fn eval(&self, label: &str, script: &str) -> Result<Value, String> {
        let raw = crate::side_browser_host::eval_timeout(
            &self.app,
            label.to_string(),
            script.to_string(),
            Duration::from_secs(2),
        )?;
        decode_eval_json(&raw)
    }

    fn navigate(&self, label: &str, url: &str) -> Result<(), String> {
        crate::side_browser_host::navigate(&self.app, label.to_string(), url.to_string())
    }
}

pub struct FakeDriver {
    url: Mutex<String>,
    observe: Mutex<Value>,
    act: Mutex<Value>,
    evals: AtomicU32,
    fail_timeout: Mutex<bool>,
}

impl FakeDriver {
    pub fn new(url: &str, observe: Value) -> Self {
        Self {
            url: Mutex::new(url.to_string()),
            observe: Mutex::new(observe),
            act: Mutex::new(json!({ "ok": true, "accepted": true, "dispatched": true })),
            evals: AtomicU32::new(0),
            fail_timeout: Mutex::new(false),
        }
    }

    pub fn set_url(&self, url: &str) {
        *self.url.lock() = url.to_string();
    }

    pub fn set_observe(&self, value: Value) {
        *self.observe.lock() = value;
    }

    pub fn set_act(&self, value: Value) {
        *self.act.lock() = value;
    }

    pub fn set_timeout(&self, on: bool) {
        *self.fail_timeout.lock() = on;
    }

    pub fn evals(&self) -> u32 {
        self.evals.load(Ordering::SeqCst)
    }
}

impl PageDriver for FakeDriver {
    fn window_action(&self, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn current_url(&self, _label: &str) -> Result<String, String> {
        Ok(self.url.lock().clone())
    }

    fn eval(&self, _label: &str, script: &str) -> Result<Value, String> {
        self.evals.fetch_add(1, Ordering::SeqCst);
        if *self.fail_timeout.lock() {
            return Err("eval timeout".into());
        }
        if script.contains("return JSON.stringify(grokAct(") {
            Ok(self.act.lock().clone())
        } else {
            Ok(self.observe.lock().clone())
        }
    }

    fn navigate(&self, _label: &str, url: &str) -> Result<(), String> {
        *self.url.lock() = url.to_string();
        Ok(())
    }
}

pub fn observe_script(offset: u32, limit: u32, origin: &str) -> String {
    script_with_call(&format!(
        "grokObserve(JSON.parse({}))",
        js_string(&json!({ "offset": offset, "limit": limit,"origin":origin }))
    ))
}

pub fn act_script(args: &Value) -> String {
    script_with_call(&format!("grokAct(JSON.parse({}))", js_string(args)))
}

fn script_with_call(call: &str) -> String {
    PAGE_JS.replacen(CALL_MARK, call, 1)
}

fn js_string(value: &Value) -> String {
    let inner = serde_json::to_string(value).unwrap_or_else(|_| "{}".into());
    serde_json::to_string(&inner)
        .unwrap_or_else(|_| "\"{}\"".into())
        .replace('<', r"\u003c")
}

pub fn decode_eval_json(raw: &str) -> Result<Value, String> {
    let mut cur = raw.trim().to_string();
    if cur.is_empty() || cur == "null" || cur == "undefined" {
        return Ok(Value::Null);
    }
    // At most three string wrappers around the native JSON value.
    for _ in 0..=3 {
        match serde_json::from_str::<Value>(&cur) {
            Ok(Value::String(next)) => cur = next,
            Ok(value) => return Ok(value),
            Err(err) => return Err(err.to_string()),
        }
    }
    Err("eval json nested too deep".into())
}

pub fn eval_timed_out(err: &str) -> bool {
    err.to_ascii_lowercase().contains("timeout")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_accepts_plain_nested_and_empty_payloads() {
        assert_eq!(decode_eval_json("").unwrap(), Value::Null);
        assert_eq!(decode_eval_json("undefined").unwrap(), Value::Null);
        assert_eq!(
            decode_eval_json(r#"{"ok":true}"#).unwrap()["ok"],
            Value::Bool(true)
        );
        let nested = serde_json::to_string(&serde_json::json!(r#"{"n":1}"#).to_string()).unwrap();
        // `to_string` of a JSON string value is a quoted string. One more parse
        // layer matches a WebView that stringifies an already-string result.
        let quoted = serde_json::to_string(&nested).unwrap();
        assert_eq!(decode_eval_json(&quoted).unwrap(), json!({"n":1}));
    }

    #[test]
    fn scripts_pass_arguments_as_json_data() {
        let script = act_script(&json!({"text": "a\"b</script>", "op": "fill"}));
        assert!(script.contains("JSON.parse("));
        assert!(!script.contains("</script>"));
        assert!(script.contains("grokAct("));
        assert!(!PAGE_JS.contains("eval("));
    }

    #[test]
    fn fake_driver_can_swap_the_page_and_time_out() {
        let driver = FakeDriver::new("http://127.0.0.1:9/", json!({}));
        driver.set_observe(json!({ "path": "/" }));
        driver.set_act(json!({ "ok": true }));
        driver.set_timeout(true);
        assert!(driver.eval("label", "grokAct(").is_err());
        driver.set_timeout(false);
        assert_eq!(driver.eval("label", "grokObserve(").unwrap()["path"], "/");
    }
}
