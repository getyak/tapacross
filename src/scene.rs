// Text and geometry belong to a single observation. Only semantic identity
// survives a list reflow. Never carry coordinates into the next observation.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone)]
pub struct Row {
    pub key: String,
    pub author: String,
    pub body: String,
    pub x: u32,
    pub y: u32,
}
#[derive(Default, Debug)]
pub struct Scene {
    pub rows: Vec<Row>,
    lines: Vec<(String, u32, u32)>,
    fields: Vec<String>,
    send: Vec<(u32, u32)>,
    pub keyboard: bool,
}
fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
fn reply_label(s: &str) -> bool {
    matches!(norm(s).as_str(), "reply" | "回复" | "回覆" | "respond")
}
fn send_label(s: &str) -> bool {
    matches!(
        norm(s).as_str(),
        "send" | "post" | "发送" | "傳送" | "發送" | "发布"
    )
}
fn fingerprint(value: impl Hash) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    format!("{:016x}", h.finish())
}
fn recipient(s: &str, author: &str) -> bool {
    let name = norm(author);
    !name.is_empty()
        && ["replyingto", "replyto", "回复", "回覆"]
            .iter()
            .any(|p| norm(s).strip_prefix(p) == Some(name.as_str()))
}
impl Scene {
    pub fn from_tree(raw: &Value, id: &str) -> Result<Self> {
        ensure!(crate::context::root(raw)?.0 == id, "Foreground changed");
        let doc = crate::context::screen(raw)?;
        ensure!(
            !doc.descendants()
                .any(|n| n.has_tag_name("XCUIElementTypeAlert")
                    || n.has_tag_name("XCUIElementTypeSheet")),
            "Dialog present"
        );
        let mut s = Self {
            keyboard: doc.descendants().any(|n| {
                n.has_tag_name("XCUIElementTypeKeyboard")
                    || n.attribute("traits")
                        .is_some_and(|t| t.contains("KeyboardKey"))
            }),
            ..Default::default()
        };
        for n in crate::context::visible_nodes(&doc) {
            if n.ancestors().any(|v| {
                v.has_tag_name("XCUIElementTypeKeyboard")
                    || v.attribute("traits")
                        .is_some_and(|t| t.contains("KeyboardKey"))
            }) {
                continue;
            }
            let role = n.tag_name().name().trim_start_matches("XCUIElementType");
            let dim = |k: &str| {
                n.attribute(k)
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or_default()
            };
            let x = dim("x") + dim("width") / 2;
            let y = dim("y") + dim("height") / 2;
            if matches!(role, "TextField" | "TextView" | "SearchField") {
                let value = n.attribute("value").unwrap_or("");
                s.fields
                    .push(if Some(value) == n.attribute("placeholderValue") {
                        String::new()
                    } else {
                        value.to_owned()
                    });
                continue;
            }
            if !matches!(role, "StaticText" | "Button" | "Link") {
                continue;
            }
            let label = n.attribute("label").unwrap_or("").trim();
            if label.is_empty() || label.contains('\n') && role == "Other" {
                continue;
            }
            if n.attribute("enabled") == Some("false") && role == "Button" {
                continue;
            }
            if send_label(label) && role == "Button" {
                s.send.push((x, y))
            }
            s.lines.push((label.into(), x, y));
        }
        s.index(id);
        Ok(s)
    }
    // Normalized pixel coordinates. A timestamp may share one OCR box with
    // the Reply control. Never treat a count or "view replies" as that control.
    pub fn from_ocr(raw: &Value, id: &str) -> Self {
        let mut s = Self::default();
        for item in raw["ocr"].as_array().into_iter().flatten() {
            if let (Some(v), Some(x), Some(y)) =
                (item[0].as_str(), item[1].as_u64(), item[2].as_u64())
                && x < 1000
                && y < 1000
            {
                s.lines.push((v.trim().into(), x as u32, y as u32));
            }
        }
        s.lines.sort_by_key(|v| v.2);
        let mut last = 0;
        for (line, x, y) in &s.lines {
            let label = line.trim();
            let merged = label.split_whitespace().collect::<Vec<_>>();
            let control = if reply_label(label) {
                *x
            } else if merged
                .first()
                .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                && merged.iter().any(|w| reply_label(w))
            {
                let word = raw["reply_controls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|v| v[1].as_u64().is_some_and(|py| py.abs_diff(*y as u64) < 10))
                    .and_then(|v| v[0].as_u64())
                    .filter(|x| *x < 1000);
                match word {
                    Some(px) => px as u32,
                    None if merged.len() == 2 && raw.get("reply_controls").is_none() => *x,
                    _ => break,
                }
            } else {
                continue;
            };
            // Group adjacent text lines above the action. Keep a wrapped
            // body together. A missing row cannot renumber the following one.
            let mut group = Vec::new();
            let mut lower = *y;
            for (v, mid, h) in s.lines.iter().rev() {
                if *h <= last + 10 {
                    break;
                }
                if h + 10 >= *y || *mid <= 100 || *mid > 855 || !v.chars().any(char::is_alphabetic)
                {
                    continue;
                }
                let t = v.to_lowercase();
                if t == "translate"
                    || t.starts_with("view ")
                    || t.contains("comment(s)")
                    || t.contains("comment（s）")
                    || t.contains("comments")
                    || t.ends_with("...")
                    || t.ends_with('…')
                {
                    break;
                }
                if lower.saturating_sub(*h) > if group.is_empty() { 64 } else { 39 } {
                    break;
                }
                if lower.saturating_sub(*h) < 11 {
                    continue;
                }
                group.push(v.as_str());
                lower = *h;
            }
            let Some(author) = group.pop() else { break };
            if group.is_empty() || norm(author).is_empty() || author.chars().any(char::is_control) {
                break;
            }
            last = *y;
            group.reverse();
            let body = group.join(" ");
            let key = fingerprint((id, "pixels", author, &body));
            s.rows.push(Row {
                key,
                author: author.into(),
                body,
                x: control,
                y: *y,
            });
        }
        s
    }
    pub fn has_keyboard(&self) -> bool {
        self.lines
            .iter()
            .filter(|(s, _, _)| s.len() == 1 && s.chars().all(|c| c.is_ascii_alphabetic()))
            .count()
            >= 6
    }
    pub fn visual_editor(&self, row: &Row) -> Option<u32> {
        if !self.has_keyboard() {
            return None;
        }
        let mut hits = self
            .lines
            .iter()
            .filter(|(v, _, _)| recipient(v, &row.author));
        let pos = hits.next()?.2;
        (hits.next().is_none()).then_some(pos)
    }
    pub fn visual_text(&self, y: u32, text: &str) -> bool {
        let compact = |v: &str| {
            v.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .map(|c| match c {
                    '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap(),
                    _ => c,
                })
                .collect::<String>()
        };
        self.lines
            .iter()
            .filter(|(s, _, h)| y.abs_diff(*h) < 50 && compact(s) == compact(text))
            .count()
            == 1
    }
    fn index(&mut self, id: &str) {
        self.lines.sort_by_key(|(_, x, y)| (*y, *x));
        self.lines.dedup();
        let mut text: Vec<&str> = vec![];
        let mut parent = None;
        for (label, x, y) in &self.lines {
            if reply_label(label) {
                if text.len() >= 2 {
                    let author = text[text.len() - 2];
                    let body = text[text.len() - 1];
                    let scope = parent.get_or_insert_with(|| {
                        text[..text.len() - 2]
                            .iter()
                            .rev()
                            .find(|v| !v.chars().any(|c| c.is_numeric()))
                            .copied()
                            .unwrap_or("")
                    });
                    let key = fingerprint((id, *scope, author, body));
                    self.rows.push(Row {
                        key,
                        author: author.into(),
                        body: body.into(),
                        x: *x,
                        y: *y,
                    });
                }
                text.clear();
            } else if !send_label(label) && label.chars().any(|c| c.is_alphabetic()) {
                text.push(label);
            }
        }
    }
    pub fn listing(&self) -> Value {
        json!(
            self.rows
                .iter()
                .map(|r| json!({"key":r.key,"author":r.author,"body":r.body}))
                .collect::<Vec<_>>()
        )
    }
    pub fn resolve(&self, key: &str) -> Result<&Row> {
        let mut rows = self.rows.iter().filter(|r| r.key == key);
        let r = rows.next().context("Original comment no longer visible")?;
        ensure!(
            rows.next().is_none(),
            "Duplicate comments. Cannot distinguish them."
        );
        Ok(r)
    }
    pub fn editor(&self, row: &Row, expected: &str) -> bool {
        let author = norm(&row.author);
        if author.is_empty()
            || self.fields.len() != 1
            || self.fields[0] != expected
            || (!self.keyboard && expected.is_empty())
        {
            return false;
        }
        let matches = self
            .lines
            .iter()
            .filter(|(v, _, _)| {
                let text = norm(v);
                ["replyingto", "replyto", "回复", "回覆"]
                    .iter()
                    .any(|p| text.strip_prefix(p) == Some(author.as_str()))
            })
            .count();
        matches == 1
            && self
                .lines
                .iter()
                .filter(|(v, _, _)| v == &row.author)
                .count()
                == 1
            && self
                .lines
                .windows(2)
                .any(|pair| pair[0].0 == row.author && pair[1].0 == row.body)
    }
    pub fn send_button(&self) -> Result<(u32, u32)> {
        ensure!(self.send.len() == 1, "No unique send button");
        Ok(self.send[0])
    }
    pub fn occurrences(&self, text: &str) -> usize {
        self.lines.iter().filter(|(s, _, _)| s == text).count()
    }
    pub fn posted(&self, r: &Row, text: &str, prior: usize) -> bool {
        let Ok(cur) = self.resolve(&r.key) else {
            return false;
        };
        let next = self.rows.iter().find(|v| v.y > cur.y);
        let end = next
            .and_then(|v| {
                self.lines
                    .iter()
                    .find(|(s, _, y)| s == &v.author && *y > cur.y)
                    .map(|t| t.2)
            })
            .unwrap_or(u32::MAX);
        !self.keyboard
            && self.occurrences(text) == prior + 1
            && self
                .lines
                .iter()
                .any(|(s, _, y)| s == text && *y > cur.y && *y < end)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn page(order: &[(&str, &str)]) -> Scene {
        let mut s = Scene::default();
        s.lines.push(("Topic".into(), 40, 10));
        for (i, (a, b)) in order.iter().enumerate() {
            let y = i as u32 * 100 + 40;
            s.lines.extend([
                (a.to_string(), 40, y),
                (b.to_string(), 40, y + 20),
                ("Reply".into(), 40, y + 40),
            ])
        }
        s.index("demo");
        s
    }
    #[test]
    fn reflow_and_duplicate() {
        let a = ("Alex", "Which path?");
        let b = ("Kai", "When?");
        let s = page(&[a, b]);
        let key = &s.rows[0].key;
        assert_eq!(page(&[b, a]).resolve(key).unwrap().y, 180);
        assert!(page(&[a, a]).resolve(key).is_err());
        assert!(page(&[b]).resolve(key).is_err());
        let mut other = page(&[a]);
        other.lines[0].0 = "Other topic".into();
        other.rows.clear();
        other.index("demo");
        assert!(other.resolve(key).is_err());
    }
    #[test]
    fn exact_recipient_and_draft() {
        let mut s = page(&[("Al", "Which path?")]);
        s.keyboard = true;
        s.fields.push("Hi there".into());
        s.lines.push(("Replying to Alex".into(), 30, 300));
        assert!(!s.editor(&s.rows[0], "Hi there"));
        s.lines.last_mut().unwrap().0 = "Replying to Al".into();
        assert!(s.editor(&s.rows[0], "Hi there"));
        assert!(!s.editor(&s.rows[0], "Hi"));
        assert!(!s.editor(&s.rows[0], ""));
    }
}

#[test]
fn optical_reply_requires_recipient_and_matches_width() {
    let scene = Scene::from_ocr(
        &json!({"ocr":[["Kai",230,430],["Which path?",320,451],["3d Reply",255,490],["Ana",210,535],["Thanks",240,560],["4h",165,589],["Reply",250,590]]}),
        "demo",
    );
    assert_eq!(scene.rows.len(), 2);
    assert_eq!(scene.rows[1].author, "Ana");
    let mut editor = Scene::default();
    editor.lines.push(("Replying to Kai".into(), 320, 456));
    assert!(editor.visual_editor(&scene.rows[0]).is_none());
    for k in 'a'..='g' {
        editor.lines.push((k.to_string(), 200, 690))
    }
    assert_eq!(editor.visual_editor(&scene.rows[0]), Some(456));
    assert!(editor.visual_editor(&scene.rows[1]).is_none());
    editor.lines.push(("Hello？".into(), 310, 465));
    assert!(editor.visual_text(456, "Hello?"));
    assert!(!editor.visual_text(456, "Hello!"));
}
#[test]
fn wrapped_rows_and_word_coordinates() {
    let page = json!({"ocr":[["42 comment(s)",220,175],["Share your thoughts...",360,210],["Kai",200,255],["A long",260,281],["comment",247,308],["3h ago Somewhere Reply Translate",511,337],["Lin",220,391],["Hello",300,415],["Reply",267,448]],"reply_controls":[[623,338],[267,448]]});
    let scene = Scene::from_ocr(&page, "example");
    assert_eq!(scene.rows.len(), 2);
    assert_eq!(scene.rows[0].x, 623);
    assert_eq!(scene.rows[0].body, "A long comment");
    assert_eq!(scene.rows[1].author, "Lin");
}
