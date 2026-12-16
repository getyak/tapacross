// Optional, speculative tool selection. This module has no device handles.
// The model selects an operation, never a bundle ID or arbitrary coordinates.
use crate::intent::Profile;
use reqwest::Client;
use serde_json::{Value, json};
use std::time::Duration;

pub const MODEL: &str = "Qwen3-0.6B-Q8_0";
const PROMPTS: [&str; 3] = [
    include_str!("open.txt"),
    include_str!("view.txt"),
    include_str!("verify.txt"),
];

#[derive(Debug, PartialEq)]
pub enum Plan {
    Open(String),
    Show,
    Hide,
    Current,
    Home,
}

#[derive(Clone, Default)]
pub struct Router(Option<Client>);
impl Router {
    pub fn attach() -> Self {
        Self(std::env::var_os("SIDEHAND_LIVE_SOCKET").and_then(|path| {
            Client::builder()
                .no_proxy()
                .unix_socket(std::path::PathBuf::from(path))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok()
        }))
    }
    pub async fn warm(&self) {
        let Some(c) = &self.0 else { return };
        // Startup only. If the optional server is unavailable the normal agent still runs.
        let _ = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if c.get("http://localhost/health")
                    .send()
                    .await
                    .is_ok_and(|r| r.status().is_success())
                {
                    tokio::join!(predict(c, 0, ""), predict(c, 1, ""), predict(c, 2, ""));
                    break;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        })
        .await;
    }
    pub async fn plan(&self, query: &str, apps: &[Profile]) -> Option<Plan> {
        let client = self.0.as_ref()?;
        if query.contains(['<', '>', '\n', '\r']) {
            return None;
        }
        let (input, bundle) = ground(query, apps)?;
        let slot = usize::from(bundle.is_none());
        let mut review = input.clone();
        if !review.ends_with(['。', '！', '!', '？', '?', '.']) {
            review.push('。')
        }
        // Different prompts, same weights. Batch both prefilled slots. Never
        // wait for a local backlog before falling through to the main agent.
        let (a, b) = tokio::time::timeout(Duration::from_millis(180), async {
            tokio::join!(predict(client, slot, &input), predict(client, 2, &review))
        })
        .await
        .ok()?;
        let plan = decide(bundle, &a?)?;
        agrees(&plan, &b?).then_some(plan)
    }
}

fn agrees(plan: &Plan, r: &Value) -> bool {
    let Some(score) = r["completion_probabilities"][0]["logprob"]
        .as_f64()
        .map(f64::exp)
    else {
        return false;
    };
    if r["truncated"] != false {
        return false;
    }
    // The verifier must confirm the same operation. A current-app query
    // can also be categorized as inspecting the screen, but stays read-only.
    match (plan, r["content"].as_str()) {
        (Plan::Open(_), Some("A")) => score >= 0.65,
        (Plan::Show, Some("B"))
        | (Plan::Hide, Some("C"))
        | (Plan::Current, Some("G" | "B"))
        | (Plan::Home, Some("F")) => score >= 0.79,
        _ => false,
    }
}

async fn predict(c: &Client, slot: usize, input: &str) -> Option<Value> {
    let task = PROMPTS[slot];
    let prompt = format!(
        "<|im_start|>system\n{task}<|im_end|>\n<|im_start|>user\n{input}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
    );
    c.post("http://localhost/completion")
        .json(&json!({"prompt":prompt,"id_slot":slot,"cache_prompt":true,"temperature":0,"n_predict":1,"n_probs":3,"post_sampling_probs":false}))
        .send().await.ok()?.error_for_status().ok()?.json().await.ok()
}

fn decide(bundle: Option<String>, r: &Value) -> Option<Plan> {
    let score = r["completion_probabilities"][0]["logprob"].as_f64()?.exp();
    // A confidence gate for the local shortcut, not an estimate of real accuracy.
    if r["truncated"] != false || !(0.995..=1.0).contains(&score) {
        return None;
    }
    match (bundle, r["content"].as_str()?) {
        (Some(id), "A") => Some(Plan::Open(id)),
        (None, "B") => Some(Plan::Show),
        (None, "C") => Some(Plan::Hide),
        (None, "G") => Some(Plan::Current),
        (None, "F") => Some(Plan::Home),
        _ => None,
    }
}

// Replace a unique installed entity. Never choose between multiple targets,
// or match a short Latin alias embedded inside another word.
fn ground(query: &str, apps: &[Profile]) -> Option<(String, Option<String>)> {
    let q = query.trim().to_lowercase();
    let mut found = None;
    for app in apps {
        for name in &app.names {
            let alias = name.trim().to_lowercase();
            if alias.is_empty() {
                continue;
            }
            for (i, s) in q.match_indices(&alias) {
                let j = i + s.len();
                if (s.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && q[..i].ends_with(|c: char| c.is_ascii_alphanumeric()))
                    || (s.ends_with(|c: char| c.is_ascii_alphanumeric())
                        && q[j..].starts_with(|c: char| c.is_ascii_alphanumeric()))
                {
                    continue;
                }
                if let Some((a, b, id)) = found {
                    if id != &app.bundle || i >= b || j <= a {
                        return None;
                    }
                    if b - a >= j - i {
                        continue;
                    }
                }
                found = Some((i, j, &app.bundle));
            }
        }
    }
    if let Some((i, j, id)) = found {
        let mut masked = format!("{}APP{}", &q[..i], &q[j..]);
        if !masked.ends_with(['。', '！', '!', '？', '?', '.']) {
            masked.push('。')
        }
        Some((masked, Some(id.clone())))
    } else {
        Some((q, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app(name: &str, id: &str) -> Profile {
        Profile {
            names: vec![name.into()],
            bundle: id.into(),
            tabs: vec![],
        }
    }
    #[test]
    fn only_unique_installed_entities_bind() {
        let apps = [app("X", "one"), app("Astra", "two"), app("天气", "three")];
        assert_eq!(
            ground("在手机上打开AsTrA", &apps),
            Some(("在手机上打开APP。".into(), Some("two".into())))
        );
        assert_eq!(ground("example", &apps).unwrap().1, None);
        assert!(ground("从天气去X", &apps).is_none());
        assert!(ground("天气和天气", &apps).is_none());
        assert!(ground("天气", &[app("天气", "a"), app("天气", "b")]).is_none());
    }
    #[test]
    fn reject_low_scores_bad_tokens_and_unbound_actions() {
        let mut r = json!({"truncated":false,"content":"A","completion_probabilities":[{"logprob":-0.0001}]});
        assert_eq!(decide(Some("a".into()), &r), Some(Plan::Open("a".into())));
        assert_eq!(decide(None, &r), None);
        r["content"] = json!("G");
        assert_eq!(decide(None, &r), Some(Plan::Current));
        assert_eq!(decide(Some("a".into()), &r), None);
        r["truncated"] = json!(true);
        assert_eq!(decide(None, &r), None);
        r["truncated"] = json!(false);
        r["completion_probabilities"][0]["logprob"] = json!(-0.1);
        assert_eq!(decide(None, &r), None);
        assert_eq!(decide(None, &json!({})), None);
        assert!(!agrees(&Plan::Home, &r));
        assert!(!agrees(&Plan::Show, &json!({})));
    }
    #[tokio::test]
    #[ignore = "requires pinned, running llama-server on SIDEHAND_LIVE_SOCKET"]
    async fn real_router() {
        let model = Router::attach();
        model.warm().await;
        let apps = [app("星图", "example.stars")];
        for query in [
            "在我手机上打开星图",
            "打开星图",
            "请你帮我把手机上的星图打开",
        ] {
            assert_eq!(
                model.plan(query, &apps).await,
                Some(Plan::Open("example.stars".into())),
                "{query}"
            );
        }
        for query in [
            "不要打开星图",
            "在电脑上打开星图",
            "请在我的Mac上打开星图",
            "打开星图然后搜索做饭",
            "在手机上打开星图并打开评论",
            "怎么打开星图",
            "我刚才在手机上打开星图",
            "关掉手机上的星图",
            "打开星图之前先问我",
            "别回到手机桌面",
            "不要打开投屏",
            "回到电脑桌面",
            "打开YouTube",
            "在手机上打开谷歌地图",
            "手机打开Instagram",
            "帮我打开网页版星图",
            "看一下",
            "请看屏幕",
            "打开相册",
            "我刚才说去我的手机看一下",
        ] {
            assert_eq!(model.plan(query, &apps).await, None, "{query}");
        }
        assert_eq!(
            model.plan("去我的手机看一下", &apps).await,
            Some(Plan::Show)
        );
        assert_eq!(model.plan("收起手机镜像", &apps).await, Some(Plan::Hide));
    }
}
