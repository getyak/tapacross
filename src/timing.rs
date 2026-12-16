// Merge two monotonic clocks using a random utterance ticket. Only offsets
// cross the boundary. Never persist the utterance or the observed screen.
use serde_json::{Value, json};
use std::{collections::VecDeque, sync::Mutex};

#[derive(Default)]
pub struct Timeline(Mutex<VecDeque<(String, Value)>>);
impl Timeline {
    fn update(&self, ticket: &str, update: impl FnOnce(&mut Value)) {
        let mut ring = self.0.lock().unwrap();
        if let Some((_, entry)) = ring.iter_mut().find(|(k, _)| k == ticket) {
            update(entry);
            return;
        }
        let mut entry = json!({});
        update(&mut entry);
        if ring.len() == 128 {
            ring.pop_front();
        }
        ring.push_back((ticket.into(), entry));
    }
    pub fn audio(&self, id: &str, data: Value) {
        self.update(id, |v| {
            for key in ["speech_ms", "chunk_ms", "gate_ms", "response_ms"] {
                if let Some(n) = data[key].as_u64() {
                    v[key] = json!(n);
                }
            }
        });
    }
    pub fn finish(&self, id: &str, result: &anyhow::Result<Value>) {
        self.update(id, |v| {
            let Ok(r) = result else {
                v["status"] = json!("failed_or_revoked");
                return;
            };
            v["status"] = json!(if r["superseded"] == true {
                "superseded"
            } else if r["verified"] == true {
                "verified"
            } else {
                "unverified"
            });
            v["route"] = json!(if r["model"] == crate::live::MODEL {
                "local"
            } else {
                "agent"
            });
            v["fallback"] = r["fallback"].clone();
            for key in [
                "asr_ms",
                "offline_asr_ms",
                "prepare_to_release_ms",
                "ready_ms",
                "route_ms",
                "draft_ms",
                "compose_ms",
                "editor_ms",
                "total_ms",
                "transcriber",
                "reused_draft",
            ] {
                if !r[key].is_null() {
                    v[key] = r[key].clone();
                }
            }
            let e = &r["events"][0];
            for key in [
                "sent_ms",
                "visible_ms",
                "stable_ms",
                "dispatch_ms",
                "first_seen_ms",
                "first_ms",
                "result_ms",
                "queue_ms",
                "scene_ms",
            ] {
                if let Some(n) = e[key].as_u64() {
                    v[key] = json!(n);
                }
            }
        });
    }
    pub fn snapshot(&self) -> Value {
        let rows = self.0.lock().unwrap().clone();
        json!(
            rows.into_iter()
                .map(|(id, mut r)| {
                    r["ticket"] = json!(id);
                    if let (Some(chunk), Some(ready)) =
                        (r["chunk_ms"].as_u64(), r["ready_ms"].as_u64())
                    {
                        let offset = chunk
                            .saturating_add(ready)
                            .saturating_add(r["prepare_to_release_ms"].as_u64().unwrap_or(0));
                        for key in ["sent_ms", "editor_ms", "draft_ms", "visible_ms"] {
                            if let Some(n) = r[key].as_u64() {
                                r[format!("stop_to_{key}")] = json!(offset.saturating_add(n))
                            }
                        }
                    }
                    r
                })
                .collect::<Vec<_>>()
        )
    }
}
#[test]
fn no_content_and_no_double_counting() {
    let t = Timeline::default();
    t.finish("a",&Ok(json!({"command":"private","ready_ms":45,"prepare_to_release_ms":200,"events":[{"sent_ms":12,"target":"private"}]})));
    t.audio("a", json!({"gate_ms":300,"chunk_ms":100,"body":"private"}));
    let v = t.snapshot();
    assert_eq!(v[0]["stop_to_sent_ms"], 357);
    assert!(!v.to_string().contains("private"));
}
