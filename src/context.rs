// A snapshot is local and short-lived. Persist neither UI trees nor screenshots.
use crate::{intent::Profile, phone::Phone};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    io::Write,
    process::{Command, Stdio},
};

pub fn installed(p: &Phone) -> Result<Vec<Profile>> {
    let data = p.read("apps-installed-cache.json")?;
    let config = p.read("config.json")?;
    let udid = config["udid"].as_str().context("device not configured")?;
    let mut hash = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    hash.stdin
        .take()
        .context("missing hash pipe")?
        .write_all(udid.as_bytes())?;
    let output = hash.wait_with_output()?;
    let digest = std::str::from_utf8(&output.stdout)?
        .split_whitespace()
        .next()
        .context("no hash")?;
    ensure!(
        output.status.success() && data["device_key"] == digest,
        "different phone"
    );
    // User pronunciation hints can only name apps already verified on
    // this device. They cannot map arbitrary speech to a command.
    let aliases = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .and_then(|home| std::fs::read(home.join(".config/sidehand/phone-names.json")).ok())
        .and_then(|bytes| {
            serde_json::from_slice::<std::collections::HashMap<String, Vec<String>>>(&bytes).ok()
        })
        .unwrap_or_default();
    let mut all = vec![];
    for row in data["apps"].as_array().context("missing app list")? {
        if row["installed_verified"] != true {
            continue;
        }
        let (Some(bundle), Some(name)) = (row["bundle_id"].as_str(), row["name"].as_str()) else {
            continue;
        };
        if name.trim().is_empty()
            || !bundle.contains('.')
            || !bundle
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            continue;
        }
        let mut names = vec![name.to_string()];
        if bundle == "com.apple.mobilesafari" {
            names.push("浏览器".into());
        }
        if let Some(words) = aliases.get(bundle) {
            names.extend(
                words
                    .iter()
                    .filter(|s| !s.is_empty() && s.chars().all(char::is_alphanumeric))
                    .cloned(),
            );
        }
        all.push(Profile {
            bundle: bundle.to_string(),
            names,
            tabs: vec![],
        });
    }
    Ok(all)
}

pub fn root(raw: &Value) -> Result<(String, String)> {
    let tree = roxmltree::Document::parse(raw.as_str().context("没有可读页面")?)?;
    let app = tree.root_element();
    let bundle = app.attribute("bundleId").context("无法确认当前应用")?;
    Ok((
        bundle.to_owned(),
        app.attribute("label")
            .filter(|s| !s.is_empty())
            .unwrap_or(bundle)
            .to_owned(),
    ))
}

pub fn tabs(raw: &Value) -> Result<Profile> {
    let (bundle, title) = root(raw)?;
    let tree = roxmltree::Document::parse(raw.as_str().unwrap())?;
    let bars: Vec<_> = tree
        .descendants()
        .filter(|x| x.has_tag_name("XCUIElementTypeTabBar"))
        .collect();
    ensure!(bars.len() == 1, "当前 App 没有唯一的系统底栏");
    let mut tabs = vec![];
    for b in bars[0].descendants().filter(|b| {
        b.has_tag_name("XCUIElementTypeButton") && b.attribute("enabled") == Some("true")
    }) {
        let label = b.attribute("label").context("底栏有未命名按钮")?.trim();
        ensure!(
            !label.is_empty() && !tabs.iter().any(|v: &Vec<String>| v[0] == label),
            "底栏名称不唯一"
        );
        tabs.push(vec![label.to_string()]);
    }
    ensure!(tabs.len() >= 2, "可用标签不足");
    Ok(Profile {
        bundle,
        names: vec![title],
        tabs,
    })
}

// A changed list geometry is evidence of movement. Never log label contents.
type Viewport = (String, u32, u32, Vec<(String, i32)>);
pub fn viewport(raw: &Value) -> Result<Viewport> {
    let (id, _) = root(raw)?;
    let tree = roxmltree::Document::parse(raw.as_str().unwrap())?;
    let root = tree.root_element();
    let w: u32 = root.attribute("width").context("no viewport")?.parse()?;
    let h: u32 = root.attribute("height").context("no viewport")?.parse()?;
    ensure!(
        (250..=1500).contains(&w) && h > w && h < 2200 && id != "com.apple.springboard",
        "请在 App 竖屏页面中操作"
    );
    let mut items = vec![];
    for n in root.descendants().filter(|n| n.is_element()) {
        let name = n.tag_name().name().trim_start_matches("XCUIElementType");
        ensure!(
            !matches!(name, "Alert" | "Sheet" | "SecureTextField" | "Keyboard"),
            "当前有弹窗或输入框，未滑动"
        );
        if matches!(name, "StaticText" | "Cell" | "Link" | "Image") {
            let y = n
                .attribute("y")
                .unwrap_or("-1")
                .parse::<i32>()
                .unwrap_or(-1);
            if y >= 0 && y < (h as i32) {
                items.push((n.attribute("label").unwrap_or_default().to_owned(), y));
            }
        }
    }
    Ok((id, w, h, items))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolve_live_tabs() {
        let xml=Value::String(r#"<App bundleId="local.qa" label="QA"><XCUIElementTypeTabBar><XCUIElementTypeButton enabled="true" label="阅读"/><XCUIElementTypeButton enabled="true" label="收藏"/></XCUIElementTypeTabBar></App>"#.into());
        assert_eq!(tabs(&xml).unwrap().tabs[1][0], "收藏");
        assert!(
            tabs(&Value::String(
                xml.as_str().unwrap().replace("收藏", "阅读")
            ))
            .is_err()
        );
    }
    #[test]
    fn scrolling_checks_modals() {
        let xml =
            r#"<App bundleId="local.qa" width="390" height="800"><XCUIElementTypeKeyboard/></App>"#;
        assert!(viewport(&Value::String(xml.into())).is_err());
        assert!(viewport(&Value::String(xml.replace("Keyboard", "Cell"))).is_ok());
    }
}
