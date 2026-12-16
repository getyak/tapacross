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
    desktop: crate::mac::Desktop,
    pub profiles: Vec<Profile>,
    pub active: std::sync::atomic::AtomicUsize,
    pub feed: Feed,
    pub pending: Pending,
    // Only one worker can write. Stop never needs to wait for the worker.
    busy: Mutex<()>,
    dispatched: AtomicU64,
    epoch: AtomicU64,
}

fn ms(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}
impl Engine {
    pub fn attach() -> Result<Arc<Self>> {
        let phone = Arc::new(Phone::attach()?);
        let mut profiles = Profile::load()?;
        if std::env::var_os("VELOTAP_PROFILE").is_none() {
            for p in crate::context::installed(&phone).unwrap_or_default() {
                if !profiles.iter().any(|other| other.bundle == p.bundle) {
                    profiles.push(p)
                }
            }
        }
        let feed = frames::stream(phone.clone());
        Ok(Arc::new(Self {
            phone,
            desktop: Default::default(),
            profiles,
            active: std::sync::atomic::AtomicUsize::new(0),
            feed,
            busy: Mutex::new(()),
            dispatched: AtomicU64::new(0),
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

    pub async fn environment(&self) -> Result<Value> {
        ensure!(self.busy.try_lock().is_ok(), "正在操作");
        self.phone.unlocked().await?;
        let (id, mut name) = self.phone.active().await?;
        if let Some(index) = self.profiles.iter().position(|p| p.bundle == id) {
            let p = &self.profiles[index];
            name = p.names[0].clone();
            if !p.tabs.is_empty() {
                self.active.store(index, Ordering::SeqCst);
            }
        }
        Ok(json!({"phone":name,"bundle":id}))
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
        let speech = audio.is_some();
        let initial = self.selected();
        let parse = |q: &str| {
            crate::router::plan(&self.profiles, q, initial)
                .with_context(|| format!("未识别为可执行指令：{q}"))
        };
        let text_plan = if speech { None } else { Some(parse(&query)?) };
        let inspect_phone = text_plan.as_ref().is_none_or(|p| p[0].phone.is_some());
        let skip_tree = text_plan
            .as_ref()
            .is_some_and(|p| matches!(p[0].phone, Some((_, Action::Open))));
        let interpret = async {
            let (q, action) = if let Some(wav) = audio {
                let q = self.phone.transcribe(wav).await?;
                let plan = parse(&q)?;
                ensure!(
                    !plan.iter().any(|x| x
                        .mac
                        .as_deref()
                        .is_some_and(|cmd| cmd.starts_with("draft "))),
                    "新建本地文件请用文字输入"
                );
                (q, plan)
            } else {
                (query, text_plan.context("没有指令")?)
            };
            Ok::<_, anyhow::Error>((q, action, ms(start)))
        };
        let speculative = confirmation.is_some();
        let seen = self.dispatched.load(Ordering::SeqCst);
        let inspect = async {
            ensure!(inspect_phone, "no phone requested");
            // A cancelled hypothesis may still be unwinding. Defer the first
            // read until confirmation, never queue or retry a write.
            let gate = match self.busy.try_lock() {
                Ok(g) => g,
                Err(_) if speculative => return Ok(None),
                Err(_) => anyhow::bail!("上一条还在执行，没有排队"),
            };
            let lock = self.phone.lock()?;
            self.feed.wake();
            self.phone.unlocked().await?;
            let before = if skip_tree {
                Ok(Value::Null)
            } else {
                self.phone.tree().await
            };
            Ok::<_, anyhow::Error>(Some((gate, lock, before, ms(start))))
        };
        let work = async {
            tokio::pin!(interpret, inspect);
            tokio::select! {
                info=&mut inspect=>(interpret.await,info),
                intent=&mut interpret=>{
                    let needs_phone=intent.as_ref().is_ok_and(|(_,stages,_)| matches!(stages[0].phone,Some((_,ref op)) if *op!=Action::Stop));
                    let guard=if needs_phone{inspect.await}else{Err(anyhow::anyhow!("no phone requested"))};
                    (intent,guard)
                }
            }
        };
        tokio::pin!(work);
        let (intent, guard) = if let Some(rx) = confirmation {
            let allow = async {
                tokio::time::timeout(Duration::from_secs(1), rx)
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
        if matches!(action[0].phone, Some((_, Action::Stop))) {
            self.stop();
            return Ok(json!({"stopped":true}));
        }
        let mut reports: Vec<Value> = Vec::new();
        let mut guard = if action[0].phone.is_some() {
            guard?
        } else {
            None
        };
        let mut first_stage = true;
        let mut opened = false;
        for stage in action {
            ensure!(self.epoch.load(Ordering::SeqCst) == epoch, "已取消");
            let first = guard.take();
            let mobile = async {
                let Some((index, op)) = stage.phone else {
                    return Ok::<_, anyhow::Error>(None);
                };
                let profile = &self.profiles[index];
                self.check(epoch)?;
                let (_gate, _lock, before, read_ms) = if let Some(previous) = first {
                    previous
                } else {
                    let gate = self.busy.try_lock().context("手机正在操作")?;
                    ensure!(
                        !first_stage || seen == self.dispatched.load(Ordering::SeqCst),
                        "上一条指令已更改页面，请重新确认"
                    );
                    let lock = self.phone.lock()?;
                    self.feed.wake();
                    self.phone.unlocked().await?;
                    let mut snapshot = if op == Action::Open {
                        Ok(Value::Null)
                    } else {
                        self.phone.tree().await
                    };
                    if opened {
                        let deadline = Instant::now() + Duration::from_secs(2);
                        while snapshot.as_ref().is_err() && Instant::now() < deadline {
                            self.check(epoch)?;
                            tokio::time::sleep(Duration::from_millis(55)).await;
                            snapshot = self.phone.tree().await;
                        }
                    }
                    (gate, lock, snapshot, ms(start))
                };
                self.dispatched.fetch_add(1, Ordering::SeqCst);
                let mut r = self
                    .navigate(profile, op, before, read_ms, epoch, start)
                    .await?;
                r["device"] = json!("iPhone");
                if !profile.tabs.is_empty() && r.get("ambient").is_none() {
                    self.active.store(index, Ordering::SeqCst);
                }
                Ok(Some(r))
            };
            let computer = async {
                let Some(cmd) = stage.mac else {
                    return Ok::<_, anyhow::Error>(None);
                };
                ensure!(self.epoch.load(Ordering::SeqCst) == epoch, "已取消");
                let mut r = self.desktop.run(&cmd).await?;
                r["device"] = json!("Mac");
                r["verified_ms"] = json!(ms(start));
                Ok(Some(r))
            };
            let (phone, mac) = tokio::join!(mobile, computer);
            first_stage = false;
            let mut errors = vec![];
            for (device, outcome) in [("Mac", mac), ("iPhone", phone)] {
                match outcome {
                    Ok(Some(r)) => {
                        if device == "iPhone" {
                            opened = r.get("opened").is_some()
                        }
                        reports.push(r)
                    }
                    Ok(None) => {}
                    Err(e) => errors.push(format!("{device} · {e}")),
                }
            }
            if !errors.is_empty() {
                let done = reports
                    .iter()
                    .filter_map(|r| r["target"].as_str().or(r["opened"].as_str()))
                    .collect::<Vec<_>>()
                    .join("、");
                if !done.is_empty() {
                    errors.push(format!("已完成 {done}"))
                }
                anyhow::bail!("{}", errors.join(" / "))
            }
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
        last["verified_ms"] = json!(
            reports
                .iter()
                .filter_map(|r| r["verified_ms"].as_u64())
                .max()
        );
        if reports.len() > 1 {
            last["steps"] = json!(reports);
        }
        Ok(last)
    }
    async fn navigate(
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
            if self.phone.foreground().await? != profile.bundle {
                self.check(epoch)?;
                self.phone.activate(&profile.bundle).await?;
                let deadline = Instant::now() + Duration::from_secs(3);
                while self.phone.foreground().await? != profile.bundle {
                    ensure!(Instant::now() < deadline, "未能核实前台应用");
                    self.check(epoch)?;
                    tokio::time::sleep(Duration::from_millis(70)).await;
                }
            }
            return Ok(json!({"verified":true,"verified_ms":ms(start),"opened":profile.names[0]}));
        }
        let mut raw = before?;
        if ms(start).saturating_sub(read_ms) > 215 {
            raw = self.phone.tree().await?;
            read_ms = ms(start);
        }
        let (bundle, title) = context::root(&raw)?;
        let actual = self.profiles.iter().find(|p| p.bundle == bundle);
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
            Action::Home => {
                self.check(epoch)?;
                self.phone.home().await?;
                let until = Instant::now() + Duration::from_secs(2);
                while self.phone.foreground().await? != "com.apple.springboard" {
                    ensure!(Instant::now() < until, "主屏幕未确认");
                    tokio::time::sleep(Duration::from_millis(60)).await;
                }
                return Ok(
                    json!({"target":"主屏幕","ambient":true,"verified":true,"verified_ms":ms(start)}),
                );
            }
            Action::Scroll(down) => {
                let (id, w, h, rows) = context::viewport(&raw)?;
                self.check(epoch)?;
                ensure!(self.phone.foreground().await? == id, "应用已切换，未滚动");
                self.check(epoch)?;
                self.phone.scroll(w, h, down).await?;
                let (after, _, _, new) = context::viewport(&self.phone.tree().await?)?;
                ensure!(id == after && rows != new, "已发送滚动，页面变化未确认");
                return Ok(
                    json!({"target":if down{"向下阅读"}else{"向上阅读"},"ambient":true,"verified":true,"verified_ms":ms(start)}),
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
                        .context("当前底栏没有这个标签")?;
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
                ensure!(Instant::now() < until, "未能确认应用底栏");
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
            read_ms = ms(start);
        }
        self.step(profile, op, profile.layout(&raw), read_ms, epoch, start)
            .await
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
                    ensure!(Instant::now() < deadline, "画面与选中项不一致，未点击");
                    seq = new.seq;
                }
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
