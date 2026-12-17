// Optional, speculative tool selection. This module has no device handles.
// The model selects an operation, never a bundle ID or arbitrary coordinates.
use crate::intent::Profile;
use reqwest::Client;
use serde_json::{Value, json};
use std::time::Duration;

pub const MODEL: &str = "Qwen3-0.6B-Q8_0";
const MANDARIN: [&str; 9] = [
    include_str!("prompts/zh/open.txt"),
    include_str!("prompts/zh/view.txt"),
    include_str!("prompts/zh/verify.txt"),
    include_str!("prompts/zh/tabs.txt"),
    include_str!("prompts/zh/tabs_check.txt"),
    include_str!("prompts/zh/feed.txt"),
    include_str!("prompts/zh/feed_check.txt"),
    include_str!("prompts/zh/reply.txt"),
    include_str!("prompts/zh/compose.txt"),
];

const ENGLISH: [&str; 9] = [
    include_str!("prompts/en/open.txt"),
    include_str!("prompts/en/view.txt"),
    include_str!("prompts/en/verify.txt"),
    include_str!("prompts/en/tabs.txt"),
    include_str!("prompts/en/tabs_check.txt"),
    include_str!("prompts/en/feed.txt"),
    include_str!("prompts/en/feed_check.txt"),
    include_str!("prompts/en/reply.txt"),
    include_str!("prompts/en/compose.txt"),
];

fn has_han(text: &str) -> bool {
    text.chars()
        .any(|c| (0x3400..=0x9fff).contains(&(c as u32)))
}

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
    Comments(String),
    Reply(String, usize),
}

#[derive(Clone, Default)]
pub struct Router(Option<Client>, LastDiscussion);
type LastDiscussion = std::sync::Arc<std::sync::Mutex<Option<(String, String)>>>;
impl Router {
    pub fn attach() -> Self {
        Self(
            std::env::var_os("SIDEHAND_LIVE_SOCKET").and_then(|path| {
                Client::builder()
                    .no_proxy()
                    .timeout(Duration::from_secs(4))
                    .unix_socket(std::path::PathBuf::from(path))
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .ok()
            }),
            Default::default(),
        )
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
                        predict(c, 6, ""),
                        predict(c, 7, ""),
                        predict(c, 8, "")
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
        // Remember one exact positive model decision, never coordinates.
        // Identity, geometry and the current frame are checked on every press.
        if profile.is_none()
            && self
                .1
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|(bundle, text)| bundle == id && text == &input)
        {
            return Some(Plan::Comments(id.into()));
        }
        let nav = async {
            let (a, b) = tokio::join!(predict(c, slot, &input), predict(c, slot + 1, &input));
            navigation(id, profile.is_some(), &label, &a?, &b?)
        };
        // When the utterance names an actual bottom tab, the two tab votes
        // already include rejection. A rejected request goes to the agent.
        if !label.is_empty() {
            return nav.await;
        }
        // Ordinal-only drafting and navigation are disjoint. A failed
        // draft vote must never fall through to a gesture or open a panel.
        if let Some(index) = reply_candidate(query) {
            let result = predict(c, 7, query).await?;
            let score = result["completion_probabilities"][0]["logprob"]
                .as_f64()?
                .exp();
            return (result["content"] == "R" && result["truncated"] == false && score > 0.98)
                .then(|| Plan::Reply(id.into(), index));
        }
        let (regular, extra) = tokio::join!(self.plan(query, apps), nav);
        if regular.is_none() && matches!(extra, Some(Plan::Comments(_))) {
            *self.1.lock().unwrap() = Some((id.into(), input));
        }
        match (regular, extra) {
            (Some(plan), None) | (None, Some(plan)) => Some(plan),
            _ => None,
        }
    }

    pub async fn compose(&self, body: &str) -> Option<String> {
        let c = self.0.as_ref()?;
        let text = body
            .replace('<', "＜")
            .replace('>', "＞")
            .replace(['\n', '\r'], " ");
        let zh = has_han(&text);
        let (task, input) = if zh {
            (MANDARIN[8], format!("评论：{text}\n回复："))
        } else {
            (ENGLISH[8], format!("Comment: {text}\nYour reply:"))
        };
        let out = infer_at(c, task, &input, Some(64), Some(8)).await?;
        let raw = out["content"].as_str()?.trim();
        let s = raw
            .strip_prefix("Your reply:")
            .or_else(|| raw.strip_prefix("回复："))
            .unwrap_or(raw)
            .trim();
        (!s.is_empty()
            && s != body.trim()
            && (!zh || has_han(s))
            && !task.contains(s)
            && out["truncated"] == false
            && out["stop_type"] != "limit"
            && !s.contains(['\n', '\r', '<', '>']))
        .then(|| s.to_owned())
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
            review.push(if has_han(&review) { '。' } else { '.' })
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
        (false, "C") if score(a)? > 0.98 && score(b)? > 0.65 => Some(Plan::Comments(id.into())),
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
    let task = if !has_han(input) {
        ENGLISH[slot]
    } else {
        MANDARIN[slot]
    };
    infer_at(c, task, input, None, Some(slot)).await
}
async fn infer_at(
    c: &Client,
    task: &str,
    input: &str,
    length: Option<usize>,
    slot: Option<usize>,
) -> Option<Value> {
    let prompt = format!(
        "<|im_start|>system\n{task}<|im_end|>\n<|im_start|>user\n{input}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
    );
    let mut req = json!({"prompt":prompt,"cache_prompt":true,"temperature":0,"n_predict":length.unwrap_or(1),"n_probs":if length.is_some(){0}else{3},"post_sampling_probs":false});
    if let Some(i) = slot {
        req["id_slot"] = json!(i);
    }
    c.post("http://localhost/completion")
        .json(&req)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()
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
pub fn has_target(query: &str, apps: &[Profile]) -> bool {
    matches!(ground(query, apps), Some((_, Some(_))))
}

// A phone app name is ambiguous when the same .app is installed on this Mac.
// The local router used to open the iPhone copy silently (for example
// "打开微信"). Keep such requests on the conversational planner so it can
// respect an explicit device or ask which one the user meant.
pub fn duplicate_mac_name(query: &str, id: &str, apps: &[Profile]) -> Option<String> {
    let q = query.to_lowercase();
    if q.contains("手机") || q.contains("iphone") || q.contains("ios") {
        return None;
    }
    let profile = apps.iter().find(|p| p.bundle == id)?;
    let roots = ["/Applications", "/System/Applications", "/System/Applications/Utilities"];
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|v| v.to_str()) != Some("app") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|v| v.to_str()) else { continue };
            let normalized = stem.to_lowercase().replace(' ', "");
            if profile
                .names
                .iter()
                .any(|name| name.to_lowercase().replace(' ', "") == normalized)
            {
                return Some(stem.to_string());
            }
        }
    }
    None
}

fn ground(query: &str, apps: &[Profile]) -> Option<(String, Option<String>)> {
    let q = query.trim().to_lowercase();
    // Keep offsets into the utterance. Whitespace within a label may differ
    // in ASR output. Word boundaries are checked on the uncompressed text.
    let mut compact = String::new();
    let mut offsets = Vec::new();
    for (i, c) in q.char_indices().filter(|(_, c)| !c.is_whitespace()) {
        compact.push(c);
        offsets.extend(i..i + c.len_utf8());
    }
    let mut hits = vec![];
    for app in apps {
        for name in &app.names {
            let alias: String = name
                .to_lowercase()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if alias.is_empty() {
                continue;
            }
            for (a, s) in compact.match_indices(&alias) {
                let i = offsets[a];
                let j = offsets[a + s.len() - 1] + 1;
                if (s.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && q[..i].ends_with(|c: char| c.is_ascii_alphanumeric()))
                    || (s.ends_with(|c: char| c.is_ascii_alphanumeric())
                        && q[j..].starts_with(|c: char| c.is_ascii_alphanumeric()))
                {
                    continue;
                }
                hits.push((i, j, &app.bundle));
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    let mut maximal = hits.iter().copied().filter(|(a, b, _)| {
        !hits
            .iter()
            .any(|(x, y, _)| x <= a && y >= b && (x < a || y > b))
    });
    let found = maximal.next();
    if maximal.next().is_some() {
        return None;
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
    fn nested_labels_and_cross_clause_mentions() {
        let mut apps = [app("Paper", "a"), app("Paper Mill", "b"), app("Mill", "c")];
        for _ in 0..3 {
            assert_eq!(
                ground("打开Paper Mill", &apps).unwrap().1.as_deref(),
                Some("b")
            );
            assert_eq!(
                ground("打开 paperMill", &apps).unwrap().1.as_deref(),
                Some("b")
            );
            assert!(ground("打开Paper Mill 再打开Paper", &apps).is_none());
            apps.rotate_left(1);
        }
        for a in &apps {
            for b in &apps {
                let q = format!("打开{}，再打开{}", a.names[0], b.names[0]);
                assert!(ground(&q, &apps).is_none());
            }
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
    #[ignore = "requires the nine-slot llama-server on SIDEHAND_LIVE_SOCKET"]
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
            ("打开评论区", "feed", Some(Plan::Comments("feed".into()))),
            ("把评论区点开", "feed", Some(Plan::Comments("feed".into()))),
            ("不要打开评论区", "feed", None),
            ("回复评论", "feed", None),
            ("关闭评论区", "feed", None),
            ("在电脑上打开评论区", "feed", None),
            ("打开评论区然后点赞", "feed", None),
            ("打开评论区读一条给我", "feed", None),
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

// The ordinal binds the user reference, not the operation. Reject unseen
// bigrams for the local draft shortcut so dictation and corrections stay
// intact for the general planner. Derive support from the model examples.
fn reply_candidate(q: &str) -> Option<usize> {
    if !has_han(q) {
        let normalized = q.to_ascii_lowercase();
        let words: Vec<_> = normalized
            .trim_end_matches(['.', '!'])
            .split_whitespace()
            .collect();
        let ordinals = [
            "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth",
            "tenth",
        ];
        let mut found = words
            .iter()
            .filter_map(|w| ordinals.iter().position(|n| n == w));
        let idx = found.next()?;
        if found.next().is_some() {
            return None;
        }
        // Only extract the row here. The model still has to authorize a draft.
        let canonical = words.join(" ").replace(ordinals[idx], "first");
        return ENGLISH[7]
            .lines()
            .filter_map(|l| l.strip_suffix(" → R"))
            .any(|l| l.replace("second", "first") == canonical)
            .then_some(idx);
    }
    fn parse(q: &str) -> Option<(usize, String)> {
        let mut parts = q.split('第');
        let before = parts.next()?;
        let suffix = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let suffix = suffix.trim_start();
        let n = suffix.chars().take_while(|c| c.is_ascii_digit()).count();
        let (ord, end) = if n > 0 {
            (suffix[..n].parse::<usize>().ok()?, &suffix[n..])
        } else {
            let c = suffix.chars().next()?;
            (
                "一二三四五六七八九十".chars().position(|d| d == c)? + 1,
                &suffix[c.len_utf8()..],
            )
        };
        Some((
            ord.checked_sub(1)?,
            format!("{before}第#{end}")
                .chars()
                .filter(|c| !c.is_whitespace() && !"，。！,.!".contains(*c))
                .collect(),
        ))
    }
    let (idx, masked) = parse(q)?;
    let grams = |s: &str| {
        let t = format!("^{s}$");
        t.chars()
            .zip(t.chars().skip(1))
            .collect::<std::collections::HashSet<_>>()
    };
    static SUPPORT: std::sync::OnceLock<std::collections::HashSet<(char, char)>> =
        std::sync::OnceLock::new();
    let known = SUPPORT.get_or_init(|| {
        include_str!("prompts/zh/reply.txt")
            .lines()
            .filter_map(|l| l.strip_suffix(" → R"))
            .filter_map(parse)
            .flat_map(|(_, s)| grams(&s))
            .collect()
    });
    grams(&masked).is_subset(known).then_some(idx)
}
#[test]
fn ordinal_is_not_consent() {
    assert_eq!(
        reply_candidate("Write a reply to the first comment."),
        Some(0)
    );
    assert_eq!(reply_candidate("Do not reply to the first comment"), None);
    assert_eq!(
        reply_candidate("Reply to the second comment and send it"),
        None
    );
    assert_eq!(reply_candidate("帮我回复第一条评论"), Some(0));
    assert_eq!(reply_candidate("回复第12条评论"), Some(11));
    for q in [
        "不要回复第一条评论",
        "给第一条评论点赞",
        "回复第三条评论说谢谢",
        "回复第三条并发送",
        "帮我回复评论",
        "第一条和第二条",
        "读第一条评论",
        "回复第0条评论",
    ] {
        assert_eq!(reply_candidate(q), None, "{q}");
    }
}

#[tokio::test]
#[ignore = "requires a verified phone catalog"]
async fn installed_label_audit() {
    let p = crate::phone::Phone::attach().unwrap();
    let profiles = Profile::load().unwrap();
    let apps = crate::apps::Catalog::default().snapshot(&p, &profiles);
    let mut abstain = 0;
    let mut count = 0;
    for app in apps.iter() {
        let q = format!("打开{}", app.names[0]);
        if let Some((_, Some(id))) = ground(&q, &apps) {
            assert!(id == app.bundle)
        } else {
            abstain += 1
        }
        for b in apps.iter().filter(|b| b.bundle != app.bundle) {
            let pair = format!("{q}再打开{}", b.names[0]);
            assert!(!has_target(&pair, &apps));
            count += 1;
        }
    }
    eprintln!("profiles={} abstained={abstain} pairs={count}", apps.len());
    assert!(count > 0)
}

#[cfg(test)]
mod duplicate_mac_tests {
    use super::*;

    #[test]
    fn same_name_wechat_on_mac_requires_device_question() {
        if !std::path::Path::new("/Applications/WeChat.app").exists() {
            return;
        }
        let wechat = Profile {
            bundle: "com.tencent.xin".into(),
            names: vec!["微信".into(), "WeChat".into()],
            tabs: vec![],
        };
        let apps = [wechat];
        assert_eq!(
            duplicate_mac_name("打开微信", "com.tencent.xin", &apps),
            Some("WeChat".into())
        );
        assert_eq!(
            duplicate_mac_name("打开手机上的微信", "com.tencent.xin", &apps),
            None
        );
    }
}
