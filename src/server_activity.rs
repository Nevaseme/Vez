// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::Value;
use std::{collections::BTreeMap, time::Instant};

#[derive(Default)]
pub(super) struct CompileInfo {
    pub state: String,
    started: Option<Instant>,
    pub elapsed: Option<u128>,
    pub counts: Option<(u64, u64, u64)>,
}

impl CompileInfo {
    pub fn record(&mut self, state: &str, msg: &Value, now: Instant) -> bool {
        let changed = self.state != state;
        if changed {
            if state == "compiling" {
                self.started = Some(now);
            } else {
                self.elapsed = self
                    .started
                    .take()
                    .map(|t| now.duration_since(t).as_millis());
            }
            state.clone_into(&mut self.state);
        }
        if state != "compileSuccess" {
            return changed;
        }
        // On failure the UI labels the last good counts. On a new success
        // without metrics they no longer describe the displayed document.
        let count = &msg["wordsCount"];
        let counts = match (
            count["words"].as_u64(),
            count["chars"].as_u64(),
            msg["pageCount"].as_u64(),
        ) {
            (Some(w), Some(c), Some(p)) if p > 0 => Some((w, c, p)),
            _ => None,
        };
        let update = changed || self.counts != counts;
        self.counts = counts;
        update
    }
}

#[derive(Default)]
pub struct ServerActivity {
    requests: BTreeMap<u64, (String, Instant)>,
    methods: BTreeMap<String, (usize, usize, u128, u128)>,
    bytes: [usize; 2],
    skipped: usize,
}
impl ServerActivity {
    // Bound the work on the LSP thread. Retain method names and timestamps
    // only, even when the message contains an unsaved document.
    pub fn observe(&mut self, sent: bool, text: &str, now: Instant) {
        self.bytes[sent as usize] += text.len();
        if text.len() > 128 * 1024 {
            self.skipped += 1;
            return;
        }
        let Ok(data) = serde_json::from_str::<Value>(text) else {
            return;
        };
        if let Some(method) = data["method"].as_str() {
            if method.len() > 120
                || !method
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_/$.-".contains(c))
                || (self.methods.len() >= 200 && !self.methods.contains_key(method))
            {
                return;
            }
            self.methods.entry(method.into()).or_default().0 += 1;
            if sent
                && let Some(id) = data["id"].as_u64()
                && self.requests.len() < 512
            {
                self.requests.insert(id, (method.to_owned(), now));
            }
        } else if !sent
            && let Some(id) = data["id"].as_u64()
            && let Some((name, time)) = self.requests.remove(&id)
        {
            let elapsed = now.saturating_duration_since(time).as_micros();
            let row = self.methods.entry(name).or_default();
            row.1 += 1;
            row.2 += elapsed;
            row.3 = row.3.max(elapsed);
        }
    }
    pub fn summary(&self, ja: bool) -> String {
        let sent = self.bytes[1];
        let received = self.bytes[0];
        let skipped = self.skipped;
        let mut report = if ja {
            format!(
                "送信 {sent} バイト　受信 {received} バイト　サイズ超過で除外 {skipped} 件\n\n送受信数   応答数   平均 (ms)  最長 (ms)  メソッド\n"
            )
        } else {
            format!(
                "Sent {sent} bytes   Received {received} bytes   Oversized messages skipped: {skipped}\n\nMessages  Replies  Mean (ms)   Max (ms)  Method\n"
            )
        };
        for (name, &(count, n, sum, max)) in &self.methods {
            let times = if n > 0 {
                format!(
                    "{:10.2} {:10.2}",
                    sum as f64 / n as f64 / 1000.,
                    max as f64 / 1000.
                )
            } else {
                "         –          –".into()
            };
            report.push_str(&format!("{count:8} {n:8} {times}  {name}\n"));
        }
        report
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_belong_to_the_last_success_and_notifications_are_deduplicated() {
        let mut info = CompileInfo::default();
        let start = Instant::now();
        let ok = serde_json::json!({"wordsCount":{"chars":120,"words":30},"pageCount":2});
        assert!(info.record("compileSuccess", &ok, start));
        assert!(!info.record("compileSuccess", &ok, start));
        assert!(info.record("compiling", &Value::Null, start));
        let end = start + std::time::Duration::from_millis(65);
        assert!(!info.record("compiling", &Value::Null, end));
        assert!(info.record("compileError", &Value::Null, end));
        assert_eq!(info.elapsed, Some(65));
        assert_eq!(info.counts, Some((30, 120, 2)));
        assert!(info.record("compileSuccess", &Value::Null, end));
        assert_eq!(info.counts, None, "do not label old counts as current");
    }

    #[test]
    fn profile_matches_out_of_order_ids_and_drops_contents() {
        let mut view = ServerActivity::default();
        let t = Instant::now();
        view.observe(
            true,
            r#"{"method":"completion","params":"private text","id":1}"#,
            t,
        );
        view.observe(true, r#"{"method":"hover","id":2}"#, t);
        view.observe(false, r#"{"method":"server/request","id":1}"#, t);
        view.observe(
            false,
            r#"{"id":2,"result":true}"#,
            t + std::time::Duration::from_millis(7),
        );
        view.observe(
            false,
            r#"{"id":1,"result":"private text"}"#,
            t + std::time::Duration::from_millis(21),
        );
        view.observe(true, &"X".repeat(256 * 1024), t);
        assert_eq!(view.methods["completion"], (1, 1, 21000, 21000));
        assert_eq!(view.methods["hover"].3, 7000);
        assert_eq!(view.skipped, 1);
        assert!(!view.summary(false).contains("private") && view.summary(true).contains("受信"));
    }
}
