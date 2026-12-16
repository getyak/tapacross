use super::*;

impl Engine {
    // Activation is never replayed, even after an ambiguous transport error.
    // Once the animation window passes, reduce polling and re-read the actual
    // foreground for one WDA transport window. Stop still preempts every read.
    pub(super) async fn wait_for_app(
        &self,
        bundle: &str,
        epoch: u64,
        start: Instant,
        name: &str,
    ) -> Result<u64> {
        let mut seen = None;
        let wait = Instant::now();
        let mut reconciling = false;
        loop {
            self.check(epoch)?;
            let state = self.phone.active_ids().await;
            self.check(epoch)?;
            if let Ok(ids) = &state
                && ids.iter().any(|id| id == bundle)
            {
                let first = *seen.get_or_insert_with(|| {
                    self.agent.switching(epoch, &format!("Switching to {name}"));
                    ms(start)
                });
                if ids.len() == 1 {
                    return Ok(first);
                }
            }
            if !reconciling && wait.elapsed() >= Duration::from_secs(3) {
                self.agent
                    .switching(epoch, &format!("Checking {name} is open"));
                reconciling = true;
            }
            if wait.elapsed() >= Duration::from_secs(3) + crate::phone::RPC_TIMEOUT {
                let reason = match state {
                    Err(_) => "Phone status unavailable",
                    Ok(ids) if ids.len() > 1 => "Several apps or a dialog still visible",
                    _ => "Target app not exclusively in front",
                };
                anyhow::bail!(
                    "{name} switch unconfirmed. {reason}. Check the phone before continuing. Do not repeat."
                );
            }
            let interval = if reconciling { 250 } else { 55 };
            tokio::time::sleep(Duration::from_millis(interval)).await;
        }
    }
    pub(super) async fn navigate(
        &self,
        profile: &Profile,
        op: Action,
        before: Result<Value>,
        mut read_ms: u64,
        epoch: u64,
        start: Instant,
    ) -> Result<Value> {
        use crate::context;
        self.check(epoch)?;
        if op == Action::Open {
            let mut sent = None;
            let mut dispatch = None;
            let mut first_seen = None;
            if self.phone.foreground().await? != profile.bundle {
                self.check(epoch)?;
                sent = Some(ms(start));
                let ack = self.phone.activate(&profile.bundle).await;
                dispatch = ack.is_ok().then(|| ms(start));
                first_seen = Some(
                    self.wait_for_app(&profile.bundle, epoch, start, &profile.names[0])
                        .await?,
                );
            }
            return Ok(
                json!({"verified":true,"verified_ms":ms(start),"opened":profile.names[0],"sent_ms":sent,"dispatch_ms":dispatch,"first_seen_ms":first_seen,"bundle":profile.bundle,"target":format!("Opened {}",profile.names[0])}),
            );
        }
        if op == Action::Home {
            self.phone.home().await?;
            let dispatch = ms(start);
            let first_seen = self
                .wait_for_app("com.apple.springboard", epoch, start, "Home Screen")
                .await?;
            return Ok(
                json!({"target":"Home Screen","dispatch_ms":dispatch,"first_seen_ms":first_seen,"ambient":true,"verified":true,"verified_ms":ms(start)}),
            );
        }
        let mut raw = before?;
        if ms(start).saturating_sub(read_ms) > 215 {
            raw = self.phone.tree().await?;
            read_ms = ms(start);
        }
        let (bundle, title) = context::root(&raw)?;
        let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
        let actual = profiles.iter().find(|p| p.bundle == bundle);
        match op {
            Action::Options => {
                let live = context::tabs(&raw)?;
                let selected = actual.filter(|p| !p.tabs.is_empty()).unwrap_or(&live);
                let layout = selected.layout(&raw)?;
                let labels = layout
                    .tabs
                    .iter()
                    .map(|b| selected.tabs[b.id][0].as_str())
                    .collect::<Vec<_>>()
                    .join("、");
                return Ok(
                    json!({"target":labels,"ambient":true,"verified":true,"verified_ms":ms(start)}),
                );
            }
            Action::Current => {
                let name = actual.map_or(title, |p| p.names[0].clone());
                let live = context::tabs(&raw).ok();
                let selected = actual
                    .filter(|p| !p.tabs.is_empty())
                    .or(live.as_ref())
                    .and_then(|p| {
                        p.layout(&raw).ok().and_then(|l| {
                            l.tabs
                                .iter()
                                .find(|b| b.selected)
                                .map(|b| p.tabs[b.id][0].clone())
                        })
                    });
                let target = selected.map_or(name.clone(), |s| format!("{name} · {s}"));
                return Ok(
                    json!({"target":target,"ambient":true,"verified":true,"verified_ms":ms(start)}),
                );
            }
            Action::Scroll(down) => {
                let (id, w, h, rows) = context::viewport(&raw)?;
                self.check(epoch)?;
                ensure!(
                    self.phone.foreground().await? == id,
                    "App changed. Scroll cancelled."
                );
                self.check(epoch)?;
                self.phone.scroll(w, h, down).await?;
                let (after, _, _, new) = context::viewport(&self.phone.tree().await?)?;
                ensure!(
                    id == after && rows != new,
                    "Scroll requested. Page change unverified."
                );
                return Ok(
                    json!({"target":if down{"Read down"}else{"Read up"},"ambient":true,"verified":true,"verified_ms":ms(start)}),
                );
            }
            Action::VisibleTab(_) | Action::Next | Action::Previous => {
                let live = context::tabs(&raw)?;
                let selected = if let Some(p) = actual.filter(|p| !p.tabs.is_empty()) {
                    p
                } else {
                    &live
                };
                let act = if let Action::VisibleTab(label) = op {
                    let tab = selected
                        .tabs
                        .iter()
                        .position(|v| v.iter().any(|s| s.to_lowercase().replace(' ', "") == label))
                        .context("Tab missing from the current tab bar")?;
                    Action::Tab(tab)
                } else {
                    op
                };
                let mut r = self
                    .step(selected, act, selected.layout(&raw), read_ms, epoch, start)
                    .await?;
                r["ambient"] = json!(true);
                return Ok(r);
            }
            _ => {}
        }
        if profile.bundle != bundle && matches!(op, Action::Tab(_)) {
            self.check(epoch)?;
            self.phone.activate(&profile.bundle).await?;
            let until = Instant::now() + Duration::from_secs(3);
            loop {
                self.check(epoch)?;
                raw = self.phone.tree().await?;
                if profile.layout(&raw).is_ok() {
                    break;
                }
                ensure!(Instant::now() < until, "Cannot verify tabs");
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
            read_ms = ms(start);
        }
        self.step(profile, op, profile.layout(&raw), read_ms, epoch, start)
            .await
    }
    pub(super) async fn step(
        &self,
        profile: &Profile,
        action: Action,
        before: Result<Layout>,
        mut read_ms: u64,
        epoch: u64,
        start: Instant,
    ) -> Result<Value> {
        let mut feed = self.feed.clone();
        self.check(epoch)?;
        let frame = frames::fresh(&mut feed).await?;
        let mut layout = before?;
        if ms(start) - read_ms > 220 {
            layout = self.layout(profile).await?;
            read_ms = ms(start);
        }
        let target = layout.target(&action)?;
        let name = &profile.tabs[target.id][0];
        if target.selected {
            return Ok(json!({"target":name,"verified":true,"noop":true,"verified_ms":ms(start)}));
        }
        let frame = if frame.at.elapsed() > Duration::from_millis(250) {
            frames::fresh(&mut feed).await?
        } else {
            frame
        };
        ensure!(
            ms(start).saturating_sub(read_ms) < 350,
            "Stale frame. Check again."
        );
        let (x, y) = (
            target.x as f64 / layout.width as f64,
            target.y as f64 / layout.height as f64,
        );
        let probe = profile.bundle == CLOCK;
        let mut resynced = false;
        if probe {
            let cur = layout
                .tabs
                .iter()
                .find(|t| t.selected)
                .context("selection missing")?;
            let agrees = |f: &frames::Frame| {
                frames::highlight(&f.jpeg, x, y) == Some(false)
                    && frames::highlight(
                        &f.jpeg,
                        cur.x as f64 / layout.width as f64,
                        cur.y as f64 / layout.height as f64,
                    ) == Some(true)
            };
            if !agrees(&frame) {
                // A system snapshot sometimes leads the 10 Hz stream. Recheck only reads.
                self.check(epoch)?;
                // The opening animation can lag the accessibility tree by
                // several frames. Wait for agreement without sending a tap.
                let deadline = Instant::now() + Duration::from_millis(850);
                let mut seq = frame.seq;
                loop {
                    self.check(epoch)?;
                    let new = frames::newer(&mut feed, seq).await?;
                    if agrees(&new) {
                        break;
                    }
                    ensure!(
                        Instant::now() < deadline,
                        "Selection and screen disagree. Tap cancelled."
                    );
                    seq = new.seq;
                }
                let latest = self.layout(profile).await?;
                ensure!(latest == layout, "Page changed. Tap cancelled.");
                resynced = true;
            }
        }
        self.check(epoch)?;
        let issued = Instant::now();
        let sent_ms = ms(start);
        let visual = async {
            if !probe {
                return None;
            }
            let mut streak = 0;
            let mut first = None;
            while feed.rx.changed().await.is_ok() {
                let f = feed.rx.borrow_and_update().clone()?;
                if f.at < issued {
                    continue;
                }
                if frames::highlight(&f.jpeg, x, y) == Some(true) {
                    if streak == 0 {
                        first = Some(ms(start))
                    }
                    streak += 1;
                    if streak >= 2 {
                        return first;
                    }
                } else {
                    streak = 0;
                }
            }
            None
        };
        let execute = async {
            self.phone
                .tap(target.x, target.y)
                .await
                .context("Result unknown. Check phone. Do not tap again.")?;
            let ack = ms(start);
            let after = self
                .layout(profile)
                .await
                .context("Tap sent. Result unverified.")?;
            ensure!(
                after
                    .tabs
                    .iter()
                    .any(|tab| tab.selected && tab.id == target.id),
                "Target not selected. Stopped."
            );
            Ok::<_, anyhow::Error>((ack, ms(start)))
        };
        tokio::pin!(visual);
        tokio::pin!(execute);
        let (visible, (ack, verified)) = tokio::select! {
            biased;
            v=&mut visual=>(v,execute.await?),
            checked=&mut execute=>(None,checked?),
        };
        Ok(json!({"target":name,"read_ms":read_ms,"resynced":resynced,
            "sent_ms":sent_ms,"visible_ms":visible,"ack_ms":ack,"verified_ms":verified,
            "total_ms":ms(start),"verified":true,"stop_after_dispatch":self.epoch.load(Ordering::SeqCst)!=epoch}))
    }
}
