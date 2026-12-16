use super::*;

impl Engine {
    pub(super) async fn open_comments(
        &self,
        epoch: u64,
        id: &str,
        start: Instant,
    ) -> Result<Value> {
        let _busy = self.busy.lock().await;
        let lock = self.phone.lock()?;
        self.check(epoch)?;
        let mut panel = self.panel.clone();
        let before = panel
            .locate()
            .await
            .context("Screen changed. Locate the comments button again.")?;
        self.feed.wake();
        let (tx, rx) = oneshot::channel();
        let press = crate::phone::Gesture::Tracked(panel.clone(), before.clone(), tx);
        let tap = async {
            self.phone.gesture(lock, id.to_owned(), press).await?;
            Ok::<_, anyhow::Error>(ms(start))
        };
        let observation = async {
            let sent = rx.await.ok()?;
            let mut visible = None;
            let mut stable = None;
            let mut prior = 0u32;
            while let Some(s) = panel.next().await {
                if s.at <= sent || s.seq <= before.seq {
                    continue;
                }
                if s.size != before.size || self.check(epoch).is_err() {
                    break;
                }
                let at = s.at.duration_since(start).as_millis() as u64;
                // A dark frame of the playing video may also have a flat base.
                // Timestamp only the first frame in the verified sheet sequence.
                if s.sheet > 390 && s.point.is_none() {
                    visible.get_or_insert(at);
                    if s.sheet.abs_diff(prior) < 35 {
                        stable = Some(at);
                        break;
                    }
                    prior = s.sheet;
                } else {
                    visible = None;
                    prior = 0
                }
            }
            Some((
                sent.duration_since(start).as_millis() as u64,
                visible,
                stable,
            ))
        };
        let (ack, outcome) = tokio::join!(
            tap,
            tokio::time::timeout(Duration::from_secs(2), observation)
        );
        let dispatch = ack?;
        self.check(epoch)?;
        let (sent, visible, stable) = outcome.ok().flatten().unwrap_or_default();
        let verified = if stable.is_some() {
            let page = self.screen(id).await.ok();
            page.as_ref().is_some_and(crate::panel::is_discussion)
        } else {
            false
        };
        Ok(
            json!({"bundle":id,"sent_ms":sent,"dispatch_ms":dispatch,"visible_ms":visible,
            "stable_ms":stable,"verified":verified,"target":if verified{"Comments opened"}else{"Tapped. Check whether comments opened."}}),
        )
    }

    pub(super) async fn local_tabs(
        &self,
        epoch: u64,
        id: &str,
        label: Option<String>,
        evidence: Option<Evidence>,
        start: Instant,
    ) -> Result<Value> {
        let _gate = self.busy.lock().await;
        self.check(epoch)?;
        let _lock = self.phone.lock()?;
        self.phone.unlocked().await?;
        ensure!(
            self.phone.foreground().await? == id,
            "App changed. No action taken."
        );
        let freshness = Duration::from_millis(if label.is_some() { 215 } else { 550 });
        let raw = match evidence {
            Some(e) if e.at.elapsed() < freshness => e.page,
            _ => self.phone.tree().await?,
        };
        ensure!(
            crate::context::root(&raw)?.0 == id,
            "App changed. No action taken."
        );
        let apps = self.catalog.snapshot(&self.phone, &self.profiles);
        let profile = apps
            .iter()
            .find(|p| p.bundle == id)
            .context("Tab bar changed")?;
        let op = label
            .map(|s| Action::VisibleTab(s.to_lowercase().replace(' ', "")))
            .unwrap_or(Action::Options);
        let mut result = self
            .navigate(profile, op, Ok(raw), ms(start), epoch, start)
            .await?;
        result["bundle"] = json!(id);
        result["dispatch_ms"] = result["ack_ms"].clone();
        Ok(result)
    }

    pub(super) async fn local_swipe(
        &self,
        epoch: u64,
        id: &str,
        next: bool,
        before: Evidence,
        start: Instant,
    ) -> Result<Value> {
        use crate::phone::Gesture;
        let _gate = self.busy.lock().await;
        self.check(epoch)?;
        let lock = self.phone.lock()?;
        self.phone.unlocked().await?;
        ensure!(
            self.phone.foreground().await? == id,
            "App changed. Scroll cancelled."
        );
        // A cold Vision worker may finish after the captured frame expired.
        // Refresh the observation in that case. No gesture has been sent yet.
        let before = if before.at.elapsed() >= Duration::from_millis(850) {
            let frame = frames::fresh(&mut self.feed.clone()).await?;
            let at = frame.at;
            let page = self.recognize(id, frame).await?;
            ensure!(
                at.elapsed() < Duration::from_millis(850) && crate::transition::feed(&page),
                "Video surface unverified. Swipe cancelled."
            );
            Evidence { at, page }
        } else {
            before
        };
        self.check(epoch)?;
        let gesture = if next {
            Gesture::Flick(450, 750, 250, 145)
        } else {
            Gesture::Flick(450, 250, 750, 145)
        };
        let label = if next { "Next video" } else { "Previous video" };
        let sent = ms(start);
        let request = self.phone.gesture(lock, id.into(), gesture);
        tokio::pin!(request);
        let mut stop = self.agent.cancellation();
        self.check(epoch)?;
        tokio::select! {
            biased;
            _=stop.changed()=>anyhow::bail!("Gesture interrupted. Check screen."),
            ack=&mut request=>ack.context("Gesture state unknown. Check before continuing. Do not repeat.")?
        }
        let dispatch = ms(start);
        self.check(epoch)?;
        self.agent
            .switching(epoch, "Gesture dispatched. Checking video.");
        let mut verified = false;
        if let Ok(_lock) = self.phone.lock() {
            // A transitional frame can still contain the previous caption.
            // Observe newer frames only, never send the gesture again.
            let verify = async {
                loop {
                    self.check(epoch)?;
                    let after = self.screen(id).await?;
                    if crate::transition::changed(&before.page, &after) {
                        return Ok::<_, anyhow::Error>(true);
                    }
                }
            };
            verified = matches!(
                tokio::time::timeout(Duration::from_millis(1150), verify).await,
                Ok(Ok(true))
            );
        }
        Ok(
            json!({"bundle":id,"sent_ms":sent,"dispatch_ms":dispatch,"verified":verified,"target":if verified{format!("Switched to {label}")}else{"Swiped once. Video change unverified.".into()}}),
        )
    }
}
