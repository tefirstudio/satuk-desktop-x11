use serde_json::{Value, json};
use std::io::Write;
use std::time::Instant;

#[derive(Clone)]
pub struct Trace {
    start: Instant,
    pid: u32,
}

impl Trace {
    pub fn new() -> Trace {
        Trace {
            start: Instant::now(),
            pid: std::process::id(),
        }
    }

    pub fn emit(&self, event: &str, detail: Value) {
        let record = json!({
            "monotonic_ns": self.start.elapsed().as_nanos() as u64,
            "pid": self.pid,
            "component": "satuk-x11",
            "event": event,
            "detail": detail,
        });
        let mut line = serde_json::to_string(&record).unwrap_or_default();
        line.push('\n');
        let _ = std::io::stderr().write_all(line.as_bytes());
    }

    pub fn message(&self, event: &str, text: &str) {
        self.emit(event, json!({ "message": text }));
        let _ = std::io::stderr().write_all(text.as_bytes());
        let _ = std::io::stderr().write_all(b"\n");
    }
}

impl Default for Trace {
    fn default() -> Trace {
        Trace::new()
    }
}

pub fn name() -> &'static str {
    "satuk-x11"
}

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
