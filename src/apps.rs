// Resolve tool parameters only. Speech and conversational intent belong to the model.
use crate::{context, intent::Profile, phone::Phone};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::SystemTime,
};

#[derive(PartialEq, Eq)]
struct Stamp([Option<(SystemTime, u64)>; 3]);

fn stamp(phone: &Phone) -> Stamp {
    fn file(path: &Path) -> Option<(SystemTime, u64)> {
        let m = path.metadata().ok()?;
        Some((m.modified().ok()?, m.len()))
    }
    Stamp([
        file(&phone.dir.join("config.json")),
        file(&phone.dir.join("apps-installed-cache.json")),
        std::env::var_os("HOME")
            .and_then(|h| file(&Path::new(&h).join(".config/sidehand/phone-names.json"))),
    ])
}

type Snapshot = Arc<Vec<Profile>>;
#[derive(Default)]
pub struct Catalog(Mutex<Option<(Stamp, Snapshot)>>);
impl Catalog {
    // Keep stable tab profiles at the front. A single action sees one consistent
    // snapshot even if the bridge replaces the cache during dispatch.
    pub fn snapshot(&self, phone: &Phone, base: &[Profile]) -> Snapshot {
        let mut state = self.0.lock().unwrap();
        let current = stamp(phone);
        if let Some((old, apps)) = state.as_ref()
            && old == &current
        {
            return apps.clone();
        }
        let mut items = base.to_vec();
        if std::env::var_os("VELOTAP_PROFILE").is_none() {
            match context::installed(phone) {
                Ok(installed) => merge(&mut items, installed),
                Err(_) => return Arc::new(items),
            }
        }
        let result = Arc::new(items);
        *state = Some((current, result.clone()));
        result
    }
}

fn merge(items: &mut Vec<Profile>, installed: Vec<Profile>) {
    for mut p in installed {
        if let Some(old) = items
            .iter_mut()
            .find(|a| a.bundle.eq_ignore_ascii_case(&p.bundle))
        {
            for n in p.names.drain(..) {
                if !old.names.contains(&n) {
                    old.names.push(n)
                }
            }
        } else {
            items.push(p)
        }
    }
}
pub fn aliases(bundle: &str) -> &'static [&'static str] {
    match bundle {
        "com.ss.iphone.ugc.Aweme" => &["抖音", "Douyin"],
        "com.zhiliaoapp.musically" => &["TikTok"],
        "com.xingin.discover" => &["小红书", "小紅書", "Xiaohongshu", "rednote"],
        "com.apple.mobilesafari" => &["浏览器", "Safari"],
        "com.getyak.tapacross.pocket" => &["搭手", "Sidehand", "TapAcross"],
        _ => &[],
    }
}
fn key(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(*c, '\u{200b}' | '\u{feff}'))
        .collect()
}
pub fn lookup(items: &[Profile], name: &str) -> Result<usize> {
    let name = name.trim();
    let normalized = key(name);
    ensure!(
        !normalized.is_empty(),
        "缺少 iPhone 应用名，请在 app 传入名称或 bundle ID"
    );
    if let Some(i) = items
        .iter()
        .position(|p| p.bundle.eq_ignore_ascii_case(name))
    {
        return Ok(i);
    }
    let mut matched = items
        .iter()
        .enumerate()
        .filter(|(_, p)| p.names.iter().any(|n| key(n) == normalized));
    let (i, _) = matched.next().with_context(|| {
        format!("手机应用清单未匹配「{name}」，请用 apps 返回的名称或 bundle ID")
    })?;
    ensure!(
        matched.next().is_none(),
        "多个应用同名「{name}」，请用 apps 返回的 bundle ID"
    );
    Ok(i)
}
pub fn fields(call: &Value) -> impl Iterator<Item = &str> {
    ["app", "arg", "bundle_id", "bundle", "name", "bundleId"]
        .into_iter()
        .filter_map(|field| call[field].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
pub fn open(items: &[Profile], call: &Value) -> Result<usize> {
    let mut target = None;
    for name in fields(call) {
        let i = lookup(items, name)?;
        ensure!(
            target.is_none_or(|prev| prev == i),
            "应用参数指向不同目标，未打开任何应用"
        );
        target = Some(i)
    }
    target.context("缺少应用名，请传 app，例如 {\"op\":\"open\",\"app\":\"时钟\"}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn app(id: &str, name: &str) -> Profile {
        let mut names = vec![name.into()];
        names.extend(aliases(id).iter().map(|s| s.to_string()));
        Profile {
            bundle: id.into(),
            names,
            tabs: vec![],
        }
    }
    #[test]
    fn open_supports_both_schemas_and_localized_names() {
        let list = [
            app("com.ss.iphone.ugc.Aweme", "抖音"),
            app("com.zhiliaoapp.musically", "TikTok"),
            app("com.xingin.discover", "rednote"),
        ];
        for call in [
            json!({"app":"抖音"}),
            json!({"arg":"Douyin"}),
            json!({"app":" 抖音\n","arg":" "}),
            json!({"bundle_id":"com.ss.iphone.ugc.aweme"}),
            json!({"app":"Douyin","arg":"抖音"}),
        ] {
            assert_eq!(open(&list, &call).unwrap(), 0)
        }
        assert_eq!(lookup(&list, "Tik Tok").unwrap(), 1);
        assert_eq!(lookup(&list, "小红书").unwrap(), 2);
        assert!(open(&list, &json!({"app":"抖音","arg":"TikTok"})).is_err());
        assert!(
            open(&list, &json!({}))
                .unwrap_err()
                .to_string()
                .contains("缺少")
        );
        assert!(lookup(&list, "抖音极速版").is_err());
    }
    #[test]
    fn same_name_needs_identifier_and_builtins_keep_tabs() {
        let mut items = vec![app("example.one", "Reader"), app("example.two", "Reader")];
        items[0].tabs = vec![vec!["A".into()]];
        merge(&mut items, vec![app("example.one", "阅读")]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].tabs.len(), 1);
        assert_eq!(lookup(&items, "阅读").unwrap(), 0);
        assert!(lookup(&items, "Reader").is_err());
        assert_eq!(lookup(&items, "example.two").unwrap(), 1);
    }
}

#[cfg(test)]
mod refresh_tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn live_cache_reloads_and_rejects_another_device() {
        let root = std::env::temp_dir().join(format!("tapacross-cache-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut phone = Phone::attach().unwrap();
        phone.dir = root.clone();
        fs::write(root.join("config.json"), r#"{"udid":"abc"}"#).unwrap();
        let path = root.join("apps-installed-cache.json");
        let write = |name: &str| {
            let data = json!({"device_key":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","apps":[
                {"bundle_id":"example.demo","name":name,"aliases":["Alternate"],"installed_verified":true},
                {"bundle_id":"example.skip","name":"Other","installed_verified":false}
            ]});
            fs::write(&path, data.to_string()).unwrap();
        };
        write("First");
        let catalog = Catalog::default();
        let before = catalog.snapshot(&phone, &[]);
        assert_eq!(before.len(), 1);
        assert_eq!(lookup(&before, "Alternate").unwrap(), 0);
        write("Second");
        let after = catalog.snapshot(&phone, &[]);
        assert_eq!(lookup(&after, "Second").unwrap(), 0);
        assert!(lookup(&after, "First").is_err());
        assert_eq!(lookup(&before, "First").unwrap(), 0);
        fs::write(root.join("config.json"), r#"{"udid":"second device"}"#).unwrap();
        assert!(catalog.snapshot(&phone, &[]).is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
