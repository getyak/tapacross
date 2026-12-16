// Optional, speculative tool selection. This module has no device handles.
// The model selects an operation, never a bundle ID or arbitrary coordinates.
use crate::intent::Profile;
use reqwest::Client;
use serde_json::{Value, json};
use std::time::Duration;

pub const MODEL: &str = "Qwen3-0.6B-Q8_0";
const PROMPTS: [&str; 7] = [
    include_str!("open.txt"),
    include_str!("view.txt"),
    include_str!("verify.txt"),
    include_str!("tabs.txt"),
    include_str!("tabs_check.txt"),
    include_str!("feed.txt"),
    include_str!("feed_check.txt"),
];

#[derive(Debug, PartialEq, Clone)]
pub enum Plan {
    Open(String),
    Show,
    Hide,
    Current,
    Home,
    Tabs(String),
    Tab(String, String),
    Swipe(String, bool),
}

#[derive(Clone, Default)]
pub struct Router(Option<Client>);
impl Router {
    pub fn attach() -> Self {
        Self(std::env::var_os("SIDEHAND_LIVE_SOCKET").and_then(|path| {
            Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(4))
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
                    tokio::join!(
                        predict(c, 0, ""),
                        predict(c, 1, ""),
                        predict(c, 2, ""),
                        predict(c, 3, ""),
                        predict(c, 4, ""),
                        predict(c, 5, ""),
                        predict(c, 6, "")
                    );
                    break;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        })
        .await;
    }
    pub async fn route(
        &self,
        query: &str,
        apps: &[Profile],
        foreground: Option<&str>,
    ) -> Option<Plan> {
        let Some(id) = foreground else {
            return self.plan(query, apps).await;
        };
        let c = self.0.as_ref()?;
        if query.contains(['<', '>', '\n', '\r']) {
            return None;
        }
        let profile = apps.iter().find(|p| p.bundle == id && !p.tabs.is_empty());
        let tab = profile.and_then(|p| bind_tab(query, p));
        // Do not mask the clock's full "world clock" label as a request to
        // launch Clock. Keep multiple devices and unrelated apps with the agent.
        let (_, app) = ground(query, apps)?;
        if app.is_some() && tab.is_none() {
            return self.plan(query, apps).await;
        }
        let (input, label) = tab.unwrap_or_else(|| (query.trim().to_owned(), String::new()));
        let slot = if profile.is_some() { 3 } else { 5 };
        let nav = async {
            let (a, b) = tokio::join!(predict(c, slot, &input), predict(c, slot + 1, &input));
            navigation(id, profile.is_some(), &label, &a?, &b?)
        };
        // When the utterance names an actual bottom tab, the two tab votes
        // already include rejection. A rejected request goes to the agent.
        if !label.is_empty() {
            return nav.await;
        }
        let (regular, extra) = tokio::join!(self.plan(query, apps), nav);
        match (regular, extra) {
            (Some(plan), None) | (None, Some(plan)) => Some(plan),
            _ => None,
        }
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
        // The transport timeout covers a stalled socket. A latency target
        // must not force a valid local decision into a full cloud round trip.
        let (a, b) = tokio::join!(predict(client, slot, &input), predict(client, 2, &review));
        let plan = decide(bundle, &a?)?;
        agrees(&plan, &b?).then_some(plan)
    }
}

fn bind_tab(query: &str, p: &Profile) -> Option<(String, String)> {
    let mut text = query.trim().to_lowercase();
    let mut hit = None;
    for labels in &p.tabs {
        for name in labels {
            let needle = name.to_lowercase();
            if needle.is_empty() {
                continue;
            }
            for (start, s) in text.match_indices(&needle) {
                let end = start + s.len();
                if (needle.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && text[..start].ends_with(|c: char| c.is_ascii_alphanumeric()))
                    || (needle.ends_with(|c: char| c.is_ascii_alphanumeric())
                        && text[end..].starts_with(|c: char| c.is_ascii_alphanumeric()))
                {
                    continue;
                }
                if let Some((i, j, label)) = hit {
                    if label != &labels[0] || start >= j || end <= i {
                        return None;
                    }
                    if end - start <= j - i {
                        continue;
                    }
                }
                hit = Some((start, end, &labels[0]));
            }
        }
    }
    let (i, j, name) = hit?;
    text.replace_range(i..j, "TAB");
    Some((text, name.clone()))
}

fn navigation(id: &str, tabs: bool, label: &str, a: &Value, b: &Value) -> Option<Plan> {
    if a["content"] != b["content"] || [a, b].iter().any(|r| r["truncated"] != false) {
        return None;
    }
    let score = |v: &Value| {
        v["completion_probabilities"][0]["logprob"]
            .as_f64()
            .map(f64::exp)
    };
    let min = score(a)?.min(score(b)?);
    match (tabs, a["content"].as_str()?) {
        (true, "L") if label.is_empty() && min > 0.90 => Some(Plan::Tabs(id.into())),
        (true, "T") if !label.is_empty() && min > 0.95 => Some(Plan::Tab(id.into(), label.into())),
        (false, dir @ ("N" | "P")) if min > 0.98 => Some(Plan::Swipe(id.into(), dir == "N")),
        _ => None,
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
    fn navigation_needs_a_grounded_target_and_consensus() {
        let clock = Profile {
            bundle: "device".into(),
            names: vec![],
            tabs: vec![vec!["Foo".into()], vec!["Bar".into()]],
        };
        assert_eq!(
            bind_tab("切到foo", &clock),
            Some(("切到TAB".into(), "Foo".into()))
        );
        assert!(bind_tab("切到foo和bar", &clock).is_none());
        assert!(bind_tab("打开foot", &clock).is_none());
        let vote = |c: &str| json!({"truncated":false,"content":c,"completion_probabilities":[{"logprob":-0.001}]});
        assert!(navigation("id", true, "", &vote("T"), &vote("T")).is_none());
        assert!(navigation("id", false, "", &vote("N"), &vote("P")).is_none());
        assert!(navigation("id", true, "", &vote("N"), &vote("N")).is_none());
        assert_eq!(
            navigation("id", false, "", &vote("N"), &vote("N")),
            Some(Plan::Swipe("id".into(), true))
        );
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
    #[ignore = "requires the seven-slot llama-server on SIDEHAND_LIVE_SOCKET"]
    async fn real_navigation() {
        let model = Router::attach();
        model.warm().await;
        let apps = [Profile {
            bundle: "tabs".into(),
            names: vec!["Example".into()],
            tabs: vec![vec!["发现".into()], vec!["专栏".into()]],
        }];
        for (q, id, expected) in [
            (
                "请只读检查我手机上当前应用的底部标签，按顺序告诉我名称，不做任何修改，不点击。",
                "tabs",
                Some(Plan::Tabs("tabs".into())),
            ),
            (
                "帮我切到专栏",
                "tabs",
                Some(Plan::Tab("tabs".into(), "专栏".into())),
            ),
            ("别切到发现", "tabs", None),
            ("在电脑上切换到专栏", "tabs", None),
            ("下一个视频", "feed", Some(Plan::Swipe("feed".into(), true))),
            (
                "上一个视频",
                "feed",
                Some(Plan::Swipe("feed".into(), false)),
            ),
            ("别翻下一条视频", "feed", None),
            ("下一条评论", "feed", None),
            ("在电脑上播放下一个视频", "feed", None),
            ("你刚才翻到下一条视频了吗", "feed", None),
            ("先翻下一条视频再点赞", "feed", None),
        ] {
            assert_eq!(model.route(q, &apps, Some(id)).await, expected, "{q}");
        }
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
