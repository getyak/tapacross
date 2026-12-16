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
    let localized: Value = std::env::var_os("HOME")
        .and_then(|h| {
            std::fs::read(std::path::Path::new(&h).join(".config/sidehand/localized.json")).ok()
        })
        .and_then(|data| serde_json::from_slice(&data).ok())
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
        if localized["device"] == data["device_key"]
            && localized["entries"][bundle]["name"] == name
            && let Some(words) = localized["entries"][bundle]["names"].as_array()
        {
            names.extend(
                words
                    .iter()
                    .filter_map(|s| s.as_str())
                    .filter(|s| {
                        s.chars().count() > 1 && s.chars().all(|c| c.is_alphanumeric() || c == ' ')
                    })
                    .map(str::to_owned),
            );
        }
        if let Some(words) = row["aliases"].as_array() {
            names.extend(
                words
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned),
            );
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

// Approximate ASR vocabulary only. Never select an app or execute an
// operation here. Keep ties so the model can ask about ambiguous names.
pub fn speech_names(profiles: &[Profile], q: &str) -> Vec<String> {
    fn near(a: &str, b: &str) -> bool {
        let n = b.len();
        if !a.is_ascii() || !b.is_ascii() || n.abs_diff(a.len()) > n / 3 || n < 3 {
            return false;
        }
        let mut row: Vec<usize> = (0..=n).collect();
        for (i, x) in a.bytes().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, y) in b.bytes().enumerate() {
                let cost = (prev + usize::from(!x.eq_ignore_ascii_case(&y)))
                    .min(1 + row[j].min(row[j + 1]));
                prev = std::mem::replace(&mut row[j + 1], cost);
            }
        }
        row[n] <= n / 3
    }
    let words = q
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() >= 3)
        .collect::<Vec<_>>();
    profiles
        .iter()
        .filter(|p| {
            p.names.iter().any(|name| {
                let short = name.replace(' ', "");
                (!short.is_ascii() && short.chars().count() >= 2 && q.contains(&short))
                    || words.iter().any(|w| near(w, &short))
            })
        })
        .map(|p| p.names[0].clone())
        .collect()
}
pub fn root(raw: &Value) -> Result<(String, String)> {
    let tree = roxmltree::Document::parse(raw.as_str().context("No readable page")?)?;
    let app = tree.root_element();
    let bundle = app
        .attribute("bundleId")
        .context("Cannot verify the active app")?;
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
    ensure!(bars.len() == 1, "Current  App No unique system tab bar");
    let mut tabs = vec![];
    for b in bars[0].descendants().filter(|b| {
        b.has_tag_name("XCUIElementTypeButton") && b.attribute("enabled") == Some("true")
    }) {
        let label = b.attribute("label").context("Unnamed tab button")?.trim();
        ensure!(
            !label.is_empty() && !tabs.iter().any(|v: &Vec<String>| v[0] == label),
            "Duplicate tab label"
        );
        tabs.push(vec![label.to_string()]);
    }
    ensure!(tabs.len() >= 2, "Not enough available tabs");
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
        "Use App in portrait orientation"
    );
    let mut items = vec![];
    for n in root.descendants().filter(|n| n.is_element()) {
        let name = n.tag_name().name().trim_start_matches("XCUIElementType");
        ensure!(
            !matches!(name, "Alert" | "Sheet" | "SecureTextField" | "Keyboard"),
            "Dialog or text field active. Swipe cancelled."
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

pub(crate) fn screen(raw: &Value) -> Result<roxmltree::Document<'_>> {
    let doc = roxmltree::Document::parse(raw.as_str().context("Cannot read screen")?)?;
    ensure!(
        !doc.descendants()
            .any(|n| n.has_tag_name("XCUIElementTypeSecureTextField")),
        "Secure input. Continue on the phone."
    );
    Ok(doc)
}

pub(crate) fn visible_nodes<'a>(
    doc: &'a roxmltree::Document<'a>,
) -> impl Iterator<Item = roxmltree::Node<'a, 'a>> {
    let app = doc.root_element();
    let dim = |node: roxmltree::Node<'_, '_>, key: &str| {
        node.attribute(key)
            .and_then(|n| n.parse::<i32>().ok())
            .unwrap_or(-1)
    };
    let (width, height) = (dim(app, "width"), dim(app, "height"));
    app.descendants().filter(move |n| {
        if !n.is_element() || n.attribute("visible") == Some("false") {
            return false;
        }
        let (x, y, w, h) = (
            dim(*n, "x"),
            dim(*n, "y"),
            dim(*n, "width"),
            dim(*n, "height"),
        );
        (0..width).contains(&x)
            && (0..height).contains(&y)
            && w > 0
            && h > 0
            && x.saturating_add(w / 2) < width
            && y.saturating_add(h / 2) < height
    })
}
// Return compact live targets. Bind repeated labels to their nearest cell
// so a recycled comment row cannot silently become a different reply target.
#[derive(Clone)]
struct Target {
    role: String,
    label: String,
    x: u32,
    y: u32,
    key: String,
    enabled: bool,
}
fn targets(raw: &Value) -> Result<Vec<Target>> {
    use std::hash::{Hash, Hasher};
    let doc = screen(raw)?;
    let mut rows = vec![];
    let mut seen = std::collections::HashSet::new();
    for n in visible_nodes(&doc) {
        let role = n.tag_name().name().trim_start_matches("XCUIElementType");
        if matches!(
            role,
            "Window" | "Application" | "Keyboard" | "Key" | "ScrollBar"
        ) || n
            .ancestors()
            .any(|p| p.has_tag_name("XCUIElementTypeKeyboard"))
        {
            continue;
        }
        let label = ["label", "name"]
            .iter()
            .find_map(|&k| n.attribute(k).map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or_default();
        if label.is_empty() {
            continue;
        }
        let num = |k: &str| {
            n.attribute(k)
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or_default()
        };
        let (x, y) = (num("x") + num("width") / 2, num("y") + num("height") / 2);
        if num("x") == 0 && num("y") == 0 && num("width") < 100 && num("height") < 100 {
            continue;
        }
        if !seen.insert((x, y, label)) {
            continue;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (role, label, x, y).hash(&mut h);
        if let Some(row) = n
            .ancestors()
            .find(|p| p.has_tag_name("XCUIElementTypeCell"))
        {
            for part in row
                .descendants()
                .filter(|el| el.has_tag_name("XCUIElementTypeStaticText"))
            {
                part.attribute("label").hash(&mut h)
            }
        }
        rows.push(Target {
            role: role.into(),
            label: label.into(),
            x,
            y,
            key: format!("{:012x}", h.finish() & 0xffff_ffff_ffff),
            enabled: n.attribute("enabled") != Some("false"),
        });
    }
    Ok(rows)
}
pub fn elements(raw: &Value) -> Result<Vec<Value>> {
    Ok(targets(raw)?
        .into_iter()
        .map(|t| serde_json::json!([t.key, t.role, t.label, t.x, t.y]))
        .collect())
}
pub fn point(raw: &Value, label: &str, key: Option<&str>) -> Result<(u32, u32)> {
    let doc = screen(raw)?;
    ensure!(
        !doc.descendants()
            .any(|n| n.has_tag_name("XCUIElementTypeAlert")
                || n.has_tag_name("XCUIElementTypeSheet")),
        "Dismiss the system dialog first"
    );
    let rows = targets(raw)?;
    let needle = label.trim().to_lowercase();
    ensure!(!needle.is_empty(), "Missing control name");
    let exact = rows.iter().any(|t| t.label.to_lowercase() == needle);
    let mut choices = rows.iter().filter(|t| {
        if !t.enabled || key.is_some_and(|k| t.key != k) {
            return false;
        }
        let text = t.label.to_lowercase();
        if exact && key.is_none() {
            text == needle
        } else {
            text.contains(&needle)
        }
    });
    let t = choices
        .next()
        .context("Control changed or hidden. Read again.")?;
    ensure!(
        choices.next().is_none(),
        "Duplicate controls. Use read to retrieve a key to distinguish them"
    );
    ensure!(
        t.role != "Other" || key.is_some(),
        "Read the custom control and specify its key"
    );
    Ok((t.x, t.y))
}
pub fn editable(raw: &Value) -> Result<()> {
    let doc = screen(raw)?;
    ensure!(
        doc.descendants()
            .any(|n| n.has_tag_name("XCUIElementTypeKeyboard"))
            && visible_nodes(&doc).any(|n| matches!(
                n.tag_name().name(),
                "XCUIElementTypeTextField"
                    | "XCUIElementTypeTextView"
                    | "XCUIElementTypeSearchField"
            )),
        "Focus a regular text field first"
    );
    Ok(())
}
/// Locate actual keys, never assume a particular device, locale or layout.
pub fn key_point(raw: &Value, c: char) -> Result<(u32, u32, bool)> {
    editable(raw)?;
    let doc = screen(raw)?;
    let label = if c == ' ' {
        "space".to_owned()
    } else {
        c.to_string()
    };
    let find = |key: &str| {
        visible_nodes(&doc).find(|n| {
            n.ancestors()
                .any(|a| a.has_tag_name("XCUIElementTypeKeyboard"))
                && n.attribute("label") == Some(key)
        })
    };
    let shift = find(&label).is_none()
        && c.is_ascii_alphabetic()
        && find(&if c.is_ascii_lowercase() {
            label.to_uppercase()
        } else {
            label.to_lowercase()
        })
        .is_some();
    let el =
        find(if shift { "shift" } else { &label }).context("Key unavailable. Check the draft.")?;
    let dim = |k: &str| el.attribute(k).unwrap().parse::<u32>().unwrap();
    Ok((
        dim("x") + dim("width") / 2,
        dim("y") + dim("height") / 2,
        shift,
    ))
}
pub fn contains_input(raw: &Value, text: &str) -> bool {
    screen(raw).is_ok_and(|doc| {
        visible_nodes(&doc).any(|n| {
            matches!(
                n.tag_name().name(),
                "XCUIElementTypeTextField"
                    | "XCUIElementTypeTextView"
                    | "XCUIElementTypeSearchField"
            ) && n.attribute("value").is_some_and(|v| v.contains(text))
        })
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speech_candidates_do_not_rewrite_or_select() {
        let apps = ["TikTok", "TikTalk", "Clock"].map(|name| Profile {
            bundle: name.into(),
            names: vec![name.into()],
            tabs: vec![],
        });
        assert_eq!(speech_names(&apps, "Open on iPhone  jktok"), ["TikTok"]);
        assert!(speech_names(&apps, "Next video").is_empty());
        assert_eq!(speech_names(&apps, "tiktak"), ["TikTok", "TikTalk"]);
    }
    #[test]
    fn resolves_real_keys_and_shift() {
        let raw=Value::String(r#"<App width="390" height="800"><XCUIElementTypeTextView x="5" y="40" width="300" height="50"/><XCUIElementTypeKeyboard><XCUIElementTypeButton label="shift" x="10" y="700" width="40" height="50"/><XCUIElementTypeKey label="A" x="50" y="630" width="30" height="40"/></XCUIElementTypeKeyboard></App>"#.into());
        assert_eq!(key_point(&raw, 'A').unwrap(), (65, 650, false));
        assert_eq!(key_point(&raw, 'a').unwrap(), (30, 725, true));
        assert!(key_point(&raw, 'z').is_err());
    }
    #[test]
    fn repeated_reply_needs_a_current_row_key() {
        let xml = r#"<App width="390" height="800"><XCUIElementTypeCell><XCUIElementTypeStaticText label="Author"/><XCUIElementTypeButton x="30" y="100" width="50" height="28" label="Reply"/></XCUIElementTypeCell><XCUIElementTypeButton x="30" y="220" width="50" height="28" label="Reply"/></App>"#;
        let raw = Value::String(xml.into());
        let rows = elements(&raw).unwrap();
        let key = rows[0][0].as_str();
        assert!(point(&raw, "Reply", None).is_err());
        assert_eq!(point(&raw, "Reply", key).unwrap(), (55, 114));
        assert!(
            point(
                &Value::String(xml.replace("Author", "Another")),
                "Reply",
                key
            )
            .is_err()
        );
    }
    #[test]
    fn resolve_live_tabs() {
        let xml=Value::String(r#"<App bundleId="local.qa" label="QA"><XCUIElementTypeTabBar><XCUIElementTypeButton enabled="true" label="Read"/><XCUIElementTypeButton enabled="true" label="Favorites"/></XCUIElementTypeTabBar></App>"#.into());
        assert_eq!(tabs(&xml).unwrap().tabs[1][0], "Favorites");
        assert!(
            tabs(&Value::String(
                xml.as_str().unwrap().replace("Favorites", "Read")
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
