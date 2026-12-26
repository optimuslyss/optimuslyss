//! Event hub (plan §3): one subscription per sink key, a `seq` per topic.

use std::collections::HashMap;
use std::sync::Mutex;

use oly_domain::events::{CoreEvent, EventData, EventSink};

/// Families the interface can subscribe to; a family also matches `family:<id>`.
pub const FAMILIES: [&str; 12] = [
    "task.stream",
    "task.updated",
    "usage.recorded",
    "provider.status",
    "vault.status",
    // M2 (docs/arquitetura/m2-plano.md §2).
    "approval.requested",
    "approval.decided",
    "mcp.status",
    "mcp.log",
    "memory.changed",
    "thread.context",
    // M3 (docs/arquitetura/m3-plano.md §10).
    "slot.usage",
];

#[derive(Default)]
pub struct EventHub {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    subs: HashMap<String, (Vec<String>, EventSink)>,
    seq: HashMap<String, u32>,
}

impl EventHub {
    /// Replaces any subscription with the same key (React StrictMode, a reload, a
    /// reconnect). Returns the families accepted; unknown ones are dropped.
    pub fn subscribe(&self, sink: EventSink, topics: &[String]) -> Vec<String> {
        let mut families: Vec<String> = topics
            .iter()
            .filter(|t| FAMILIES.contains(&t.as_str()))
            .cloned()
            .collect();
        families.dedup();
        let mut inner = self.lock();
        inner
            .subs
            .insert(sink.key().to_owned(), (families.clone(), sink));
        families
    }

    pub fn unsubscribe(&self, key: &str) {
        self.lock().subs.remove(key);
    }

    /// Sends to every matching subscriber, in `seq` order (sinks never block), and
    /// drops the ones whose other end is gone.
    ///
    /// Back-pressure differs per transport: the WebSocket sink drops past 256
    /// queued events (a `seq` gap), but the Tauri `Channel` has no queue limit
    /// (each send schedules a webview eval), so a stalled webview buffers there.
    pub fn publish(&self, topic: &str, at: String, data: EventData) {
        let mut inner = self.lock();
        let seq = inner.seq.entry(topic.to_owned()).or_insert(0);
        *seq = seq.wrapping_add(1);
        let event = CoreEvent {
            topic: topic.to_owned(),
            seq: *seq,
            at,
            data,
        };
        let family = topic.split(':').next().unwrap_or(topic);
        inner.subs.retain(|_, (families, sink)| {
            !families.iter().any(|f| f == family) || sink.send(event.clone())
        });
    }

    /// Forgets the counter of a finished topic (`task.stream:<id>`).
    pub fn forget(&self, topic: &str) {
        self.lock().seq.remove(topic);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oly_domain::events::{VaultState, VaultStatus};
    use std::sync::{Arc, Mutex};

    type Got = Arc<Mutex<Vec<CoreEvent>>>;

    fn sink(key: &str, open: bool) -> (EventSink, Got) {
        let got: Got = Arc::default();
        let g = got.clone();
        let s = EventSink::new(key, move |e| {
            g.lock().unwrap().push(e);
            open
        });
        (s, got)
    }

    fn vault() -> EventData {
        EventData::VaultStatus(VaultStatus {
            state: VaultState::Unlocked,
            source: "os_keyring".into(),
        })
    }

    fn topics(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn same_key_replaces_the_subscription() {
        let hub = EventHub::default();
        let (a, got_a) = sink("tauri:main", true);
        let (b, got_b) = sink("tauri:main", true);
        hub.subscribe(a, &topics(&["vault.status"]));
        hub.subscribe(b, &topics(&["vault.status"]));
        hub.publish("vault.status", "t".into(), vault());
        assert_eq!(got_a.lock().unwrap().len(), 0);
        assert_eq!(got_b.lock().unwrap().len(), 1);
    }

    #[test]
    fn keys_families_seq_and_unsubscribe() {
        let hub = EventHub::default();
        let (a, got_a) = sink("ws:1", true);
        let (b, got_b) = sink("ws:2", true);
        let accepted = hub.subscribe(a, &topics(&["task.stream", "nope"]));
        assert_eq!(accepted, ["task.stream"]);
        hub.subscribe(b, &topics(&["task.stream", "vault.status"]));
        hub.publish("task.stream:tsk_1", "t".into(), vault());
        hub.publish("task.stream:tsk_1", "t".into(), vault());
        hub.publish("task.stream:tsk_2", "t".into(), vault());
        hub.publish("vault.status", "t".into(), vault());
        let seqs = |g: &Got| g.lock().unwrap().iter().map(|e| e.seq).collect::<Vec<_>>();
        // Contract: a new topic starts at 1, then +1 (`CoreEvent.seq`).
        assert_eq!(seqs(&got_a), [1, 2, 1]);
        assert_eq!(seqs(&got_b), [1, 2, 1, 1]);
        hub.unsubscribe("ws:2");
        hub.publish("vault.status", "t".into(), vault());
        assert_eq!(got_b.lock().unwrap().len(), 4);
    }

    #[test]
    fn closed_sinks_are_dropped() {
        let hub = EventHub::default();
        let (a, got) = sink("ws:1", false);
        hub.subscribe(a, &topics(&["vault.status"]));
        hub.publish("vault.status", "t".into(), vault());
        hub.publish("vault.status", "t".into(), vault());
        assert_eq!(got.lock().unwrap().len(), 1);
        assert!(hub.lock().subs.is_empty());
    }
}
