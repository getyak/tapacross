use crate::{
    frames::{self, Feed},
    intent::{Action, CLOCK, Layout, Profile},
    phone::Phone,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, oneshot};

// A speculative request may read the phone, but only a matching end of
// utterance can release it. Dropping either end cancels the reservation.
#[derive(Default)]
pub struct Pending(std::sync::Mutex<Option<(String, oneshot::Sender<()>)>>);
impl Pending {
    pub fn begin(&self, id: String) -> Result<oneshot::Receiver<()>> {
        ensure!(
            id.len() == 36 && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'),
            "bad turn id"
        );
        let (tx, rx) = oneshot::channel();
        *self.0.lock().unwrap() = Some((id, tx));
        Ok(rx)
    }
    pub fn finish(&self, id: &str, confirm: bool) -> bool {
        let mut slot = self.0.lock().unwrap();
        if slot.as_ref().is_some_and(|(key, _)| key == id) {
            let (_, tx) = slot.take().unwrap();
            return !confirm || tx.send(()).is_ok();
        }
        false
    }
    fn cancel(&self) {
        self.0.lock().unwrap().take();
    }
}
pub struct Engine {
    pub phone: Arc<Phone>,
    pub profiles: Vec<Profile>,
    pub active: std::sync::atomic::AtomicUsize,
    pub feed: Feed,
    pub pending: Pending,
    // Only one worker can write. Stop never needs to wait for the worker.
    busy: Mutex<()>,
    epoch: AtomicU64,
}

fn ms(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}
impl Engine {
    pub fn attach() -> Result<Arc<Self>> {
        let phone = Arc::new(Phone::attach()?);
        let profiles = Profile::load()?;
        let feed = frames::stream(phone.clone());
        Ok(Arc::new(Self {
            phone,
            profiles,
            active: std::sync::atomic::AtomicUsize::new(0),
            feed,
            busy: Mutex::new(()),
            pending: Pending::default(),
            epoch: AtomicU64::new(0),
        }))
    }
    pub fn stop(&self) -> u64 {
        self.pending.cancel();
        self.feed.sleep();
        self.epoch.fetch_add(1, Ordering::SeqCst) + 1
    }
    fn check(&self, epoch: u64) -> Result<()> {
        ensure!(
            self.epoch.load(Ordering::SeqCst) == epoch,
            "已取消，未下发后续动作"
        );
        self.phone.permit()
    }
    pub fn selected(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }
    async fn layout(&self, profile: &Profile) -> Result<Layout> {
        profile.layout(&self.phone.tree().await?)
    }

    pub async fn run(&self, query: String, audio: Option<Vec<u8>>) -> Result<Value> {
        self.process(query, audio, None).await
    }
    pub async fn process(
        &self,
        query: String,
        audio: Option<Vec<u8>>,
        confirmation: Option<oneshot::Receiver<()>>,
    ) -> Result<Value> {
        let start = Instant::now();
        let epoch = self.epoch.load(Ordering::SeqCst);
        if audio.is_none() && self.profiles[0].parse(&query).ok() == Some(Action::Stop) {
            return Ok(json!({"stopped":true,"epoch":self.stop()}));
        }
        self.feed.wake();
        let speech = audio.is_some();
        let initial = self.selected();
        let interpret = async {
            let q = if let Some(wav) = audio {
                self.phone.transcribe(wav).await?
            } else {
                query
            };
            let action = crate::intent::plan(&self.profiles, &q, initial)
                .with_context(|| format!("未识别为导航指令：{q}"))?;
            Ok::<_, anyhow::Error>((q, action, ms(start)))
        };
        let inspect = async {
            let gate = self.busy.try_lock().context("上一条还在执行，没有排队")?;
            let lock = self.phone.lock()?;
            self.phone.unlocked().await?;
            let before = self.layout(&self.profiles[initial]).await;
            Ok::<_, anyhow::Error>((gate, lock, before, ms(start)))
        };
        let work = async { tokio::join!(interpret, inspect) };
        tokio::pin!(work);
        let (intent, guard) = if let Some(rx) = confirmation {
            let allow = async {
                tokio::time::timeout(Duration::from_millis(500), rx)
                    .await
                    .context("语音确认已超时")?
                    .context("已丢弃未说完的指令")
            };
            tokio::pin!(allow);
            tokio::select! {
                ready=&mut work=>{allow.await?;ready},
                release=&mut allow=>{release?;work.await}
            }
        } else {
            work.await
        };
        let (q, action, asr_ms) = intent?;
        if action == [(initial, Action::Stop)] {
            self.stop();
            return Ok(json!({"stopped":true}));
        }
        let (_gate, _lock, before, read_ms) = guard?;
        let mut state = Some((before, read_ms));
        let mut reports = Vec::new();
        for (index, op) in action {
            let profile = &self.profiles[index];
            self.check(epoch)?;
            let (before, read_ms) = if let Some(value) = state.take() {
                value
            } else {
                self.phone.unlocked().await?;
                let mut snapshot = self.layout(profile).await;
                if reports
                    .last()
                    .is_some_and(|r: &Value| r.get("opened").is_some())
                {
                    let deadline = Instant::now() + Duration::from_secs(2);
                    while snapshot.is_err() && Instant::now() < deadline {
                        self.check(epoch)?;
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        snapshot = self.layout(profile).await;
                    }
                }
                (snapshot, ms(start))
            };
            let result = self
                .step(profile, op, before, read_ms, epoch, start)
                .await?;
            self.active.store(index, Ordering::SeqCst);
            reports.push(result);
            if epoch != self.epoch.load(Ordering::SeqCst) {
                return Ok(json!({"stopped":true,"completed":reports}));
            }
        }
        let mut last = reports.last().context("empty command")?.clone();
        last["profile"] = json!(self.selected());
        last["command"] = json!(q);
        last["asr_ms"] = json!(asr_ms);
        last["speech"] = json!(speech);
        last["total_ms"] = json!(ms(start));
        if reports.len() > 1 {
            last["steps"] = json!(reports);
        }
        Ok(last)
    }
    async fn step(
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
        if action == Action::Open {
            if self.phone.foreground().await? != profile.bundle {
                self.check(epoch)?;
                self.phone.activate(&profile.bundle).await?;
                let deadline = Instant::now() + Duration::from_secs(3);
                while self.phone.foreground().await? != profile.bundle && Instant::now() < deadline
                {
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
            }
            ensure!(
                self.phone.foreground().await? == profile.bundle,
                "app did not become active"
            );
            return Ok(json!({"verified":true,"verified_ms":ms(start),"opened":profile.names[0]}));
        }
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
            "画面已过期，请重新确认"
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
                let new = frames::newer(&mut feed, frame.seq).await?;
                ensure!(agrees(&new), "画面与选中项不一致，未点击");
                let latest = self.layout(profile).await?;
                ensure!(latest == layout, "页面已变化，未点击");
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
                .context("操作结果未知，请检查手机，不要重复点击")?;
            let ack = ms(start);
            let after = self
                .layout(profile)
                .await
                .context("点击已发出，未能核实结果")?;
            ensure!(
                after
                    .tabs
                    .iter()
                    .any(|tab| tab.selected && tab.id == target.id),
                "目标未选中，已停止"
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

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn only_matching_confirmation_can_release_a_turn() {
        let p = Pending::default();
        let a = "00000000-0000-0000-0000-000000000000";
        let b = "00000000-0000-0000-0000-000000000001";
        let old = p.begin(a.into()).unwrap();
        let mut new = p.begin(b.into()).unwrap();
        assert!(old.await.is_err());
        assert!(!p.finish(a, true));
        assert_eq!(new.try_recv(), Err(oneshot::error::TryRecvError::Empty));
        assert!(p.finish(b, true));
        new.await.unwrap();
        assert!(!p.finish(b, true));
        let dropped = p.begin(a.into()).unwrap();
        assert!(p.finish(a, false));
        assert!(dropped.await.is_err());
        let stopped = p.begin(b.into()).unwrap();
        p.cancel();
        assert!(stopped.await.is_err());
    }
}
