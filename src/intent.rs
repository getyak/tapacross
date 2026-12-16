use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CLOCK: &str = "com.apple.mobiletimer";
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub bundle: String,
    pub names: Vec<String>,
    pub tabs: Vec<Vec<String>>,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Action {
    Open,
    Tab(usize),
    Next,
    Previous,
    Current,
    Options,
    Home,
    Scroll(bool),
    VisibleTab(String),
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tab {
    pub id: usize,
    pub x: u32,
    pub y: u32,
    pub selected: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub tabs: Vec<Tab>,
}
fn clean(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && !"。，、,.!！?？".contains(*c))
        .collect()
}
impl Profile {
    pub fn load() -> Result<Vec<Self>> {
        match std::env::var("VELOTAP_PROFILE") {
            Ok(path) => Ok(vec![Self::decode(&std::fs::read_to_string(path)?)?]),
            Err(_) => Ok(vec![
                Self::decode(include_str!("../profiles/clock.json"))?,
                Self::decode(include_str!("../profiles/store.json"))?,
            ]),
        }
    }
    fn decode(data: &str) -> Result<Self> {
        let profile: Self = serde_json::from_str(data)?;
        ensure!(
            profile.bundle.contains('.')
                && profile
                    .bundle
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)),
            "bad bundle"
        );
        ensure!(
            !profile.names.is_empty()
                && profile.tabs.len() >= 2
                && profile.tabs.iter().all(|a| !a.is_empty()),
            "invalid profile"
        );
        let mut seen = std::collections::HashSet::new();
        for word in profile.names.iter().chain(profile.tabs.iter().flatten()) {
            ensure!(
                !clean(word).is_empty() && seen.insert(clean(word)),
                "empty or duplicate aliases"
            );
        }
        Ok(profile)
    }
    pub fn layout(&self, root: &Value) -> Result<Layout> {
        let xml = roxmltree::Document::parse(root.as_str().context("missing source")?)?;
        let app = xml.root_element();
        ensure!(
            app.attribute("bundleId") == Some(self.bundle.as_str()),
            "First open the target App"
        );
        let mut layout = Layout {
            width: num(app, "width")?,
            height: num(app, "height")?,
            tabs: vec![],
        };
        ensure!(
            layout.width > 0 && layout.width < layout.height,
            "portrait required"
        );
        for n in app.descendants().filter(|n| n.is_element()) {
            let kind = n.tag_name().name().trim_start_matches("XCUIElementType");
            ensure!(
                !matches!(kind, "Alert" | "Sheet" | "Keyboard" | "SecureTextField"),
                "modal or secure input on screen"
            );
            if kind != "Button"
                || n.attribute("enabled") != Some("true")
                || !n
                    .ancestors()
                    .any(|a| a.has_tag_name("XCUIElementTypeTabBar"))
            {
                continue;
            }
            let label = clean(n.attribute("label").unwrap_or(""));
            if let Some(id) = self
                .tabs
                .iter()
                .position(|names| names.iter().any(|s| clean(s) == label))
            {
                let (w, h) = (num(n, "width")?, num(n, "height")?);
                ensure!(w > 0 && h > 0, "empty target");
                let x = num(n, "x")? + w / 2;
                let y = num(n, "y")? + h / 2;
                ensure!(
                    x < layout.width && y < layout.height && y > layout.height * 2 / 3,
                    "outside tab area"
                );
                let selected = n.attribute("value") == Some("1")
                    || n.attribute("traits")
                        .unwrap_or("")
                        .split(", ")
                        .any(|v| v == "Selected");
                layout.tabs.push(Tab { id, x, y, selected });
            }
        }
        layout.tabs.sort_by_key(|t| t.x);
        ensure!(
            layout.tabs.len() >= 2 && layout.tabs.iter().filter(|t| t.selected).count() == 1,
            "no unique active tab"
        );
        for (i, t) in layout.tabs.iter().enumerate() {
            ensure!(
                layout.tabs[..i]
                    .iter()
                    .all(|a| a.id != t.id && a.x.abs_diff(t.x) > 20),
                "ambiguous tabs"
            );
        }
        Ok(layout)
    }
}
fn num(n: roxmltree::Node<'_, '_>, k: &str) -> Result<u32> {
    let v = n.attribute(k).context("missing rect")?.parse::<u32>()?;
    ensure!(v <= 10000, "invalid rectangle");
    Ok(v)
}
impl Layout {
    pub fn target(&self, act: &Action) -> Result<&Tab> {
        let idx = self
            .tabs
            .iter()
            .position(|n| n.selected)
            .context("no selection")?;
        match act {
            Action::Tab(id) => self.tabs.iter().find(|n| n.id == *id),
            Action::Next => self.tabs.get(idx + 1),
            Action::Previous => idx.checked_sub(1).and_then(|i| self.tabs.get(i)),
            _ => None,
        }
        .context("target is not on this screen")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> Profile {
        serde_json::from_str(include_str!("../profiles/clock.json")).unwrap()
    }
    fn xml() -> String {
        r#"<XCUIElementTypeApplication bundleId="com.apple.mobiletimer" width="390" height="844">
        <XCUIElementTypeButton label="Stopwatch" enabled="true" x="1" y="100" width="42" height="40"/>
        <XCUIElementTypeTabBar>
        <XCUIElementTypeButton label="Stopwatch" enabled="true" x="210" y="760" width="42" height="40"/>
        <XCUIElementTypeButton label="World Clock" enabled="true" x="30" y="760" width="42" height="40" value="1"/>
        </XCUIElementTypeTabBar></XCUIElementTypeApplication>"#.into()
    }
    #[test]
    fn geometry_comes_from_app() {
        let layout = profile().layout(&Value::String(xml())).unwrap();
        let next = layout.target(&Action::Next).unwrap();
        assert_eq!((next.id, next.x, next.y), (2, 231, 780));
        assert!(layout.target(&Action::Previous).is_err());
        assert!(layout.target(&Action::Tab(1)).is_err());
        assert!(layout.target(&Action::Tab(0)).unwrap().selected);
    }
    #[test]
    fn no_tap_when_uncertain() {
        for wrong in [
            xml().replace("mobiletimer", "other"),
            xml().replace("760", "350"),
            xml().replace("390", "1000"),
            xml().replace("value=\"1\"", ""),
            xml().replace("World Clock", "Stopwatch"),
            xml().replace("210", "31"),
            xml().replace("210", "20000"),
            xml().replace("true", "false"),
            xml().replace("210", "-20"),
            xml().replace(
                "</XCUIElementTypeTabBar>",
                "<XCUIElementTypeAlert/></XCUIElementTypeTabBar>",
            ),
            xml().replace("Stopwatch", "Unknown"),
            "<broken".into(),
        ] {
            assert!(profile().layout(&Value::String(wrong)).is_err())
        }
    }
}
