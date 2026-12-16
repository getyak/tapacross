use super::*;

impl Engine {
    pub(super) async fn screen(&self, id: &str) -> Result<Value> {
        let mut feed = self.feed.clone();
        feed.wake();
        let previous = feed.rx.borrow().as_ref().map(|f| f.seq);
        let f = match previous {
            Some(seq) => frames::newer(&mut feed, seq).await?,
            None => frames::fresh(&mut feed).await?,
        };
        self.recognize(id, f).await
    }
    pub(super) async fn recognize(&self, id: &str, f: frames::Frame) -> Result<Value> {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        self.phone.permit()?;
        let mut r = self
            .vision
            .run(&format!("vision {}", STANDARD.encode(f.jpeg)))
            .await?;
        ensure!(
            self.phone.foreground().await? == id,
            "Screen changed. Read again."
        );
        r["bundle"] = json!(id);
        r["seq"] = json!(f.seq);
        Ok(r)
    }
    pub(crate) async fn mobile(&self, epoch: u64, call: &Value) -> Result<Value> {
        let start = Instant::now();
        let _gate = self.busy.lock().await;
        let queue_ms = ms(start);
        self.check(epoch)?;
        let _lock = self.phone.lock()?;
        self.phone.unlocked().await?;
        let op = call["op"].as_str().context("Missing phone operation")?;
        let arg = call["arg"].as_str().unwrap_or_default();
        let key = |s: &str| s.to_lowercase().replace(' ', "");
        let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
        let lookup = |name: &str| crate::apps::lookup(&profiles, name);
        if op == "apps" {
            let names: Vec<_> = profiles.iter().map(|p| &p.names[0]).collect();
            let bundles: Vec<_> = profiles.iter().map(|p| &p.bundle).collect();
            return Ok(
                json!({"target":"iPhone apps","apps":names,"bundle_ids":bundles,"usage":"Use op=open and app=exact name or corresponding bundle_ids entry (same index).","verified":true}),
            );
        }
        if op == "show" {
            self.feed.wake();
        }
        // Animated feeds can block XCTest for a minute on a full UI snapshot.
        // Prefer bounded-cost local vision for these surfaces.
        if !matches!(op, "open" | "home") {
            use crate::phone::Gesture;
            let id = self.phone.foreground().await?;
            if matches!(op, "collection" | "reply" | "submit_reply") {
                return self.row_action(epoch, &id, call, None, &_lock, start).await;
            }
            let video = self.tracking_controls()
                || matches!(op, "read" | "type" | "current" | "show" | "tap" | "keys")
                    && self.visual_surface(&id, op).await;
            if op == "screen" || (video && matches!(op, "show" | "current" | "read" | "tabs")) {
                let mut r = self.screen(&id).await?;
                if op == "show" {
                    r["mirror"] = json!(true);
                }
                return Ok(r);
            }
            if op == "keys" && !video {
                let app = call["app"].as_str().unwrap_or_default();
                ensure!(
                    app == id || lookup(app).is_ok_and(|i| profiles[i].bundle == id),
                    "Specify the active app"
                );
                ensure!(
                    !arg.is_empty() && arg.chars().all(|c| c.is_ascii_alphabetic() || c == ' '),
                    "Use the English keyboard with letters and spaces only"
                );
                let mut page = self.phone.tree().await?;
                for c in arg.chars() {
                    let mut shifted = false;
                    loop {
                        ensure!(
                            crate::context::root(&page)?.0 == id,
                            "App changed. Check draft."
                        );
                        let (x, y, shift) = crate::context::key_point(&page, c)?;
                        ensure!(!shift || !shifted, "Keyboard unchanged. Check draft.");
                        ensure!(self.phone.foreground().await? == id, "Active app changed");
                        self.check(epoch)?;
                        self.phone.tap(x, y).await?;
                        page = self
                            .phone
                            .tree()
                            .await
                            .context("Check existing text. Do not repeat input.")?;
                        if !shift {
                            break;
                        }
                        shifted = true;
                    }
                }
                return Ok(
                    json!({"target":"Keyboard input","verified":crate::context::contains_input(&page,arg),"sent":true,"note":"Use screen Check the draft and recipient"}),
                );
            }
            if matches!(op, "press" | "flick" | "swipe") || video {
                let app = call["app"].as_str().unwrap_or_default();
                ensure!(
                    app == id
                        || lookup(app).is_ok_and(|i| profiles[i].bundle == id)
                        || (app.is_empty() && matches!(op, "next" | "previous" | "up" | "down")),
                    "Specify the active app, read screen first"
                );
                let coord = |key: &str| -> Result<u32> {
                    Ok(call[key]
                        .as_u64()
                        .filter(|n| *n < 1000)
                        .context("Expected screen coordinates in thousandths")?
                        as u32)
                };
                let gesture = match op {
                    "press" => Gesture::Press(coord("x")?, coord("y")?),
                    "flick" => Gesture::Flick(coord("x")?, coord("y")?, coord("toY")?, 165),
                    "type" => {
                        ensure!(
                            !arg.trim().is_empty() && !arg.contains(['\r', '\n']),
                            "Draft only. Verify before submitting separately."
                        );
                        Gesture::Type(arg.to_owned())
                    }
                    "next" | "down" => Gesture::Flick(450, 750, 250, 165),
                    "previous" | "up" => Gesture::Flick(450, 250, 750, 165),
                    "swipe" => match arg {
                        "up" => Gesture::Flick(450, 750, 250, 165),
                        "down" => Gesture::Flick(450, 250, 750, 165),
                        "panelUp" => Gesture::Flick(450, 810, 550, 235),
                        "panelDown" => Gesture::Flick(450, 550, 810, 235),
                        _ => anyhow::bail!("unknown swipe"),
                    },
                    _ => anyhow::bail!("For dynamic views use screen then press to tap"),
                };
                self.check(epoch)?;
                // Open the stream concurrently with the gesture. The model gets
                // a post-action observation without a second inference round.
                self.feed.wake();
                self.phone.gesture(_lock, id.clone(), gesture).await?;
                let dispatch = ms(start);
                self.check(epoch)?;
                let _observation = self
                    .phone
                    .lock()
                    .context("Gesture dispatched. Cannot verify. Do not repeat.")?;
                let after = self.screen(&id).await;
                let mut receipt = json!({"target":"Gesture dispatched once","bundle":id,"sent":true,"verified":false,"dispatch_ms":dispatch,"note":"Use the attached screen to check the result. Reobserve if uncertain. Never repeat the gesture."});
                match after {
                    Ok(r) => {
                        receipt["after"] = r;
                    }
                    Err(e) => {
                        receipt["observation_error"] = json!(e.to_string());
                    }
                }
                return Ok(receipt);
            }
        }
        let mut index = self.selected();
        let action = match op {
            "show" | "current" => Action::Current,
            "home" => Action::Home,
            "open" => {
                index = crate::apps::open(&profiles, call)?;
                Action::Open
            }
            "tabs" => Action::Options,
            "tab" => {
                if let Some(app) = call["app"].as_str().filter(|s| !s.is_empty()) {
                    index = lookup(app)?;
                    if let Some(tab) = profiles[index]
                        .tabs
                        .iter()
                        .position(|names| names.iter().any(|n| key(n) == key(arg)))
                    {
                        Action::Tab(tab)
                    } else {
                        ensure!(
                            self.phone.foreground().await? == profiles[index].bundle,
                            "Open the target app before reading tabs"
                        );
                        Action::VisibleTab(key(arg))
                    }
                } else {
                    Action::VisibleTab(key(arg))
                }
            }
            "next" => Action::Next,
            "previous" => Action::Previous,
            "down" => Action::Scroll(true),
            "up" => Action::Scroll(false),
            "read" | "tap" | "type" => {
                let raw = self.phone.tree().await?;
                let (id, name) = crate::context::root(&raw)?;
                if op == "read" {
                    let labels = crate::context::elements(&raw)?;
                    return Ok(
                        json!({"target":name,"bundle":id,"elements":labels,"verified":true}),
                    );
                }
                ensure!(!arg.trim().is_empty(), "Missing text");
                ensure!(
                    call["app"].as_str().is_some_and(|a| a == id
                        || a == name
                        || lookup(a).is_ok_and(|i| profiles[i].bundle == id)),
                    "Check the foreground first. Use app to specify the current bundle"
                );
                let target = if op == "tap" {
                    Some(crate::context::point(&raw, arg, call["key"].as_str())?)
                } else {
                    crate::context::editable(&raw)?;
                    None
                };
                ensure!(
                    self.phone.foreground().await? == id,
                    "App changed. No action taken."
                );
                self.check(epoch)?;
                if let Some((x, y)) = target {
                    self.phone.tap(x, y).await?
                } else {
                    self.phone.type_text(arg).await?
                }
                let after = self
                    .phone
                    .tree()
                    .await
                    .context("Dispatched. Observe again. Do not repeat.")?;
                let (_, now) = crate::context::root(&after)?;
                let changed = if op == "type" {
                    crate::context::contains_input(&after, arg)
                } else {
                    raw != after
                };
                return Ok(
                    json!({"target":now,"sent":true,"verified":changed,"elements":crate::context::elements(&after).ok(),"check":"Dispatched. Check the page. Do not repeat."}),
                );
            }
            _ => anyhow::bail!("Unknown iPhone tool"),
        };
        let before = if matches!(action, Action::Open | Action::Home) {
            Ok(Value::Null)
        } else {
            self.phone.tree().await
        };
        let profile = &profiles[index];
        let mut r = self
            .navigate(profile, action, before, ms(start), epoch, start)
            .await?;
        r["queue_ms"] = json!(queue_ms);
        if !profile.tabs.is_empty() && r.get("ambient").is_none() {
            self.active.store(index, Ordering::SeqCst);
        }
        if op == "show" {
            r["mirror"] = json!(true);
        }
        Ok(r)
    }
}
