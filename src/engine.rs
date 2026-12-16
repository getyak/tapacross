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
pub struct Pending(std::sync::Mutex<Option<Ticket>>);
pub struct LiveText {
    text: String,
    reserved: Option<Draft>,
}
struct Ticket {
    id: String,
    tx: oneshot::Sender<Option<LiveText>>,
    offline: Option<String>,
    approved: Vec<Draft>,
}
impl Pending {
    pub fn begin(&self, id: String) -> Result<oneshot::Receiver<Option<LiveText>>> {
        ensure!(
            id.len() == 36 && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'),
            "bad turn id"
        );
        let (tx, rx) = oneshot::channel();
        *self.0.lock().unwrap() = Some(Ticket {
            id,
            tx,
            offline: None,
            approved: Vec::new(),
        });
        Ok(rx)
    }
    pub fn finish(&self, id: &str, confirm: bool) -> bool {
        self.release(id, confirm, None)
    }
    pub fn transcript(&self, id: &str, text: String, early: bool) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let reserved = if early {
            let mut slot = self.0.lock().unwrap();
            let Some(t) = slot.as_mut().filter(|t| t.id == id) else {
                return false;
            };
            let Some(index) = t.approved.iter().position(|d| d.text == text) else {
                return false;
            };
            Some(t.approved.swap_remove(index))
        } else {
            None
        };
        self.release(id, true, Some(LiveText { text, reserved }))
    }
    fn release(&self, id: &str, confirm: bool, text: Option<LiveText>) -> bool {
        let mut slot = self.0.lock().unwrap();
        if slot.as_ref().is_some_and(|t| t.id == id) {
            let tx = slot.take().unwrap().tx;
            return !confirm || tx.send(text).is_ok();
        }
        false
    }
    fn reserve(&self, id: &str, plan: Draft) -> bool {
        let mut slot = self.0.lock().unwrap();
        let Some(t) = slot.as_mut().filter(|t| t.id == id) else {
            return false;
        };
        t.approved.retain(|other| other.text != plan.text);
        t.approved.push(plan);
        true
    }
    fn remember(&self, id: &str, result: &str) {
        if let Some(t) = self.0.lock().unwrap().as_mut().filter(|t| t.id == id) {
            t.offline = Some(result.to_owned());
        }
    }
    fn agrees(&self, id: &str, text: &str) -> bool {
        fn normalized(text: &str) -> String {
            text.trim().trim_end_matches(['。', '.']).to_lowercase()
        }
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .filter(|t| t.id == id)
            .and_then(|t| t.offline.as_deref())
            .is_some_and(|offline| !offline.is_empty() && normalized(offline) == normalized(text))
    }
    fn cancel(&self) {
        self.0.lock().unwrap().take();
    }
}
fn animated_feed(id: &str) -> bool {
    matches!(id, "com.zhiliaoapp.musically" | "com.ss.iphone.ugc.Aweme")
}
enum Observation {
    NativeTabs,
    VideoFrame,
}
struct Evidence {
    at: Instant,
    page: Value,
}
pub(crate) struct Draft {
    turn: String,
    text: String,
    bundle: String,
    epoch: u64,
    profiles: Arc<Vec<Profile>>,
    plan: crate::live::Plan,
}
impl Draft {
    fn matches(
        &self,
        turn: &str,
        text: &str,
        bundle: &str,
        epoch: u64,
        profiles: &Arc<Vec<Profile>>,
    ) -> bool {
        self.turn == turn
            && self.text == text
            && self.bundle == bundle
            && self.epoch == epoch
            && Arc::ptr_eq(&self.profiles, profiles)
    }
}
pub struct Engine {
    draft: std::sync::Mutex<Option<Draft>>,
    pub(crate) workspace: Arc<crate::workspace::Workspace>,
    pub(crate) live: crate::live::Router,
    pub(crate) last_local: Mutex<Option<Value>>,
    pub phone: Arc<Phone>,
    vision: crate::mac::Desktop,
    pub(crate) subtitles: Mutex<Option<(String, String, String)>>,
    pub(crate) desktop: crate::mac::Desktop,
    pub(crate) agent: crate::agent::Agent,
    pub profiles: Vec<Profile>,
    catalog: crate::apps::Catalog,
    pub active: std::sync::atomic::AtomicUsize,
    pub feed: Feed,
    pub pending: Pending,
    // Only one worker can write. Stop never needs to wait for the worker.
    busy: Mutex<()>,

    pub(crate) epoch: AtomicU64,
}

fn wav_sections(mut bytes: &[u8]) -> Result<Vec<&[u8]>> {
    let mut sections = vec![];
    while !bytes.is_empty() {
        ensure!(
            bytes.len() >= 44 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE",
            "无效录音"
        );
        let n = u32::from_le_bytes(bytes[4..8].try_into()?) as usize + 8;
        ensure!((44..=512000).contains(&n) && n <= bytes.len(), "音频不完整");
        sections.push(&bytes[..n]);
        bytes = &bytes[n..];
    }
    Ok(sections)
}
fn ms(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}
impl Engine {
    pub fn attach() -> Result<Arc<Self>> {
        let phone = Arc::new(Phone::attach()?);
        let profiles = Profile::load()?;
        let catalog = crate::apps::Catalog::default();
        catalog.snapshot(&phone, &profiles);
        let feed = frames::stream(phone.clone());
        Ok(Arc::new(Self {
            workspace: Default::default(),
            live: crate::live::Router::attach(),
            last_local: Default::default(),
            phone,
            desktop: Default::default(),
            vision: Default::default(),
            subtitles: Default::default(),
            profiles,
            catalog,
            active: std::sync::atomic::AtomicUsize::new(0),
            feed,
            busy: Mutex::new(()),
            agent: Default::default(),
            pending: Pending::default(),
            draft: Default::default(),
            epoch: AtomicU64::new(0),
        }))
    }
    pub fn stop(&self) -> u64 {
        self.pending.cancel();
        self.draft.lock().unwrap().take();
        self.feed.sleep();
        let epoch = self.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        self.agent.interrupt(epoch);
        epoch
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
        self.inspect_foreground().await
    }
    async fn inspect_foreground(&self) -> Result<Value> {
        self.phone.unlocked().await?;
        let (id, mut name) = self.phone.active().await?;
        let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
        if let Some(index) = profiles.iter().position(|p| p.bundle == id) {
            let p = &profiles[index];
            name = p.names[0].clone();
            if !p.tabs.is_empty() {
                self.active.store(index, Ordering::SeqCst);
            }
        }
        Ok(json!({"phone":name,"bundle":id}))
    }

    pub async fn run(&self, query: String, audio: Option<Vec<u8>>) -> Result<Value> {
        self.process(query, audio, None, None).await
    }
    // A provisional transcript can trigger real reads and local model work.
    // It has no route to the agent, local_turn or a write-capable phone tool.
    pub async fn preview(&self, turn: String, text: String) -> Result<Value> {
        use crate::live::Plan;
        ensure!(turn.len() == 36 && !text.trim().is_empty(), "invalid draft");
        let epoch = self.epoch.load(Ordering::SeqCst);
        let phone = self.environment().await?;
        let bundle = phone["bundle"].as_str().context("没有前台应用")?.to_owned();
        let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
        let Some(plan) = self.live.route(&text, &profiles, Some(&bundle)).await else {
            return Ok(json!({"prepared":false}));
        };
        self.check(epoch)?;
        let mut read = None;
        match &plan {
            Plan::Current => read = phone["phone"].as_str().map(str::to_owned),
            Plan::Tabs(_) => {
                if let Ok(page) = self
                    .prepare_observation(epoch, &bundle, Observation::NativeTabs)
                    .await
                    && let Ok(profile) = crate::context::tabs(&page.page)
                {
                    read = Some(
                        profile
                            .tabs
                            .iter()
                            .map(|t| t[0].as_str())
                            .collect::<Vec<_>>()
                            .join("、"),
                    );
                }
            }
            Plan::Show | Plan::Swipe(..) => self.feed.wake(),
            _ => (),
        }
        self.check(epoch)?;
        *self.draft.lock().unwrap() = Some(Draft {
            turn,
            text,
            bundle,
            epoch,
            profiles,
            plan,
        });
        Ok(json!({"prepared":true,"read":read}))
    }

    // End-of-speech agreement is only an optimization for grounded local
    // tools. It never authorizes a free-form agent request from a partial.
    pub async fn agrees(&self, turn: String, id: &str, text: String) -> bool {
        if !self.pending.agrees(id, &text) {
            return false;
        }
        let epoch = self.epoch.load(Ordering::SeqCst);
        let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
        let Ok(phone) = self.environment().await else {
            return false;
        };
        let Some(bundle) = phone["bundle"].as_str() else {
            return false;
        };
        let reuse = self
            .draft
            .lock()
            .unwrap()
            .as_ref()
            .filter(|d| d.matches(&turn, &text, bundle, epoch, &profiles))
            .map(|d| d.plan.clone());
        let plan = if let Some(p) = reuse {
            p
        } else {
            let Some(p) = self.live.route(&text, &profiles, Some(bundle)).await else {
                return false;
            };
            p
        };
        if self.check(epoch).is_err() {
            return false;
        }
        // Bind this plan to its one-shot ticket. A slow preview may still write
        // into the speculative cache, but it cannot replace a confirmed plan.
        self.pending.reserve(
            id,
            Draft {
                turn,
                text,
                bundle: bundle.into(),
                epoch,
                profiles,
                plan,
            },
        )
    }
    async fn recognize_wav(&self, wav: &[u8]) -> Result<String> {
        let mut transcript = String::new();
        let sections = wav_sections(wav)?;
        for chunk in &sections {
            let part = self.phone.transcribe(chunk.to_vec()).await?;
            if part.is_empty() {
                if sections.len() == 1 {
                    anyhow::bail!("语音没识别出文字，请再说一次");
                }
                anyhow::bail!("有一段语音没听清，整句未执行");
            }
            transcript.push_str(&part);
        }
        Ok(transcript)
    }

    // Keep the offline result in reserve while waiting for the cloud final.
    // No second dispatch if a late completion arrives after fallback.
    pub async fn live_audio(
        &self,
        turn: String,
        id: &str,
        wav: Vec<u8>,
        rx: oneshot::Receiver<Option<LiveText>>,
    ) -> Result<Value> {
        let observed = self.epoch.load(Ordering::SeqCst);
        let offline = self.recognize_wav(&wav);
        let accept = async {
            tokio::time::timeout(Duration::from_secs(5), rx)
                .await
                .context("语音确认超时")?
                .context("已撤回半句")
        };
        tokio::pin!(offline, accept);
        let (text, source, reserved) = tokio::select! {
            final_text=&mut accept=>match final_text? {
                Some(item)=>(item.text,"gpt-live-transcribe",item.reserved),
                None=>(offline.await?,"SenseVoice",None),
            },
            local=&mut offline=>{
                if let Ok(text)=&local{self.pending.remember(id,text);}
                match accept.await? {
                    Some(item)=>(item.text,"gpt-live-transcribe",item.reserved),
                    None=>(local?,"SenseVoice",None),
                }
            }
        };
        ensure!(observed == self.epoch.load(Ordering::SeqCst), "指令已取消");
        let mut reply = self
            .process(text, None, None, Some((&turn, reserved.as_ref())))
            .await?;
        reply["speech"] = json!(true);
        reply["transcriber"] = json!(source);
        reply["early_agreement"] = json!(reserved.is_some());
        Ok(reply)
    }

    pub async fn process(
        &self,
        query: String,
        audio: Option<Vec<u8>>,
        confirmation: Option<oneshot::Receiver<Option<LiveText>>>,
        live_turn: Option<(&str, Option<&Draft>)>,
    ) -> Result<Value> {
        let start = Instant::now();
        let observed = self.epoch.load(Ordering::SeqCst);
        let speech = audio.is_some();
        let reused = std::sync::atomic::AtomicBool::new(false);
        let listen = async {
            let q = match audio {
                Some(wav) => self.recognize_wav(&wav).await?,
                None => query,
            };
            ensure!(!q.trim().is_empty(), "没有听清");
            Ok::<_, anyhow::Error>((q, ms(start)))
        };
        let prepare = async {
            use crate::live::Plan;
            let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
            let (tx, rx) = oneshot::channel();
            let sense = async {
                let inspect = async {
                    if live_turn.is_some() {
                        let _guard = self.busy.lock().await;
                        self.inspect_foreground().await
                    } else {
                        self.environment().await
                    }
                };
                let phone = tokio::time::timeout(Duration::from_millis(450), inspect)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                let bundle = phone["bundle"].as_str().map(str::to_owned);
                let _ = tx.send(phone);
                let id = bundle?;
                // Do not request an XCTest snapshot on an animated surface.
                // The local frame reader can run while the model votes.
                let kind = if profiles
                    .iter()
                    .any(|p| p.bundle == id && !p.tabs.is_empty())
                {
                    Observation::NativeTabs
                } else if animated_feed(&id) {
                    Observation::VideoFrame
                } else {
                    return None;
                };
                self.prepare_observation(observed, &id, kind).await.ok()
            };
            let decide = async {
                let (q, asr) = listen.await?;
                let phone = rx.await.unwrap_or_default();
                let then = Instant::now();
                let cached = live_turn.and_then(|(id, reserved)| {
                    let bundle = phone["bundle"].as_str()?;
                    if let Some(d) = reserved {
                        return d
                            .matches(id, &q, bundle, observed, &profiles)
                            .then(|| d.plan.clone());
                    }
                    self.draft
                        .lock()
                        .unwrap()
                        .take()
                        .filter(|d| d.matches(id, &q, bundle, observed, &profiles))
                        .map(|d| d.plan)
                });
                let plan = if let Some(p) = cached {
                    reused.store(true, Ordering::Relaxed);
                    Some(p)
                } else {
                    self.live
                        .route(&q, &profiles, phone["bundle"].as_str())
                        .await
                };
                Ok::<_, anyhow::Error>((q, asr, plan, ms(then), phone))
            };
            tokio::pin!(sense, decide);
            let (decision, preflight) = tokio::select! {
                page=&mut sense=>(decide.await,page),
                decision=&mut decide=>{
                    let page=if matches!(&decision,Ok((_,_,Some(Plan::Tabs(_)|Plan::Tab(..)|Plan::Swipe(..)),_,_))) {sense.await}else{None};
                    (decision,page)
                }
            };
            let (q, asr, mut plan, route_ms, phone) = decision?;
            let evidence = match &plan {
                Some(Plan::Tabs(_) | Plan::Tab(..)) => preflight,
                Some(Plan::Swipe(id, _)) => {
                    // Other apps can also present a feed. Only pay for OCR
                    // there once the model actually requests a swipe.
                    let evidence = if animated_feed(id) {
                        preflight
                    } else {
                        self.prepare_observation(observed, id, Observation::VideoFrame)
                            .await
                            .ok()
                    };
                    if !evidence
                        .as_ref()
                        .is_some_and(|e| crate::transition::feed(&e.page))
                    {
                        plan = None;
                    }
                    evidence
                }
                _ => None,
            };
            Ok::<_, anyhow::Error>((q, asr, plan, route_ms, phone, evidence))
        };
        let accept = async {
            if let Some(rx) = confirmation {
                tokio::time::timeout(Duration::from_secs(2), rx)
                    .await
                    .context("语音确认超时")?
                    .context("已撤回半句")?;
            }
            Ok::<_, anyhow::Error>(())
        };
        let desktop = tokio::time::timeout(Duration::from_millis(180), self.desktop.run("front"));
        // A revoked ticket drops speculative work immediately. Recognition
        // errors still wait for confirmation so a pause cannot submit a prefix.
        let (prepared, (), mac) = tokio::try_join!(
            async { Ok::<_, anyhow::Error>(prepare.await) },
            accept,
            async { Ok::<_, anyhow::Error>(desktop.await) }
        )?;
        let (q, asr, plan, route_ms, phone, evidence) = prepared?;
        if live_turn.is_some_and(|(_, reserved)| reserved.is_some()) {
            ensure!(
                reused.load(Ordering::Relaxed) && plan.is_some(),
                "当前画面或指令已变化，未提前执行"
            );
        }
        let epoch = self
            .epoch
            .compare_exchange(observed, observed + 1, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| anyhow::anyhow!("已有更新的指令"))?
            + 1;
        self.agent.interrupt(epoch);
        let ready = ms(start);
        let mut reply = if let Some(plan) = plan {
            let result = self.local_turn(epoch, plan, evidence).await;
            let mut last = self.last_local.lock().await;
            if self.epoch.load(Ordering::SeqCst) != epoch {
                return Ok(json!({"superseded":true,"target":"上一句已中断"}));
            }
            match result {
                Ok(r) => {
                    *last = Some(json!({"request":q,"result":r["answer"]}));
                    r
                }
                Err(err) => {
                    self.agent
                        .local_progress(epoch, "done", &err.to_string(), None);
                    return Err(err);
                }
            }
        } else {
            let mut state = json!({"mac":mac.ok().and_then(Result::ok).map(|v|v["target"].clone()),"iphone":phone["phone"]});
            let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
            let names = crate::context::speech_names(&profiles, &q);
            if !names.is_empty() {
                state["iPhone已安装的近音应用名"] = json!(names)
            }
            if let Some(prev) = self.last_local.lock().await.take() {
                state["previous_local_turn"] = prev;
            }
            self.agent.turn(self, epoch, &q, state).await?
        };
        if live_turn.is_some() {
            reply["reused_draft"] = json!(reused.load(Ordering::Relaxed));
        }
        reply["route_ms"] = json!(route_ms);
        reply["ready_ms"] = json!(ready);
        reply["command"] = json!(q);
        reply["epoch"] = json!(epoch);
        reply["profile"] = json!(self.selected());
        reply["speech"] = json!(speech);
        reply["asr_ms"] = json!(if speech { asr } else { 0 });
        reply["total_ms"] = json!(ms(start));
        if reply["verified"] == true
            && let Some(last) = reply["events"].as_array().and_then(|v| v.last())
            && let Some(t) = last["result_ms"].as_u64()
        {
            reply["verified_ms"] = json!(ready + t);
        }
        Ok(reply)
    }

    async fn prepare_observation(
        &self,
        epoch: u64,
        id: &str,
        kind: Observation,
    ) -> Result<Evidence> {
        let _gate = self.busy.try_lock()?;
        self.check(epoch)?;
        let _lock = self.phone.lock()?;
        ensure!(self.phone.foreground().await? == *id, "应用已切换");
        if matches!(kind, Observation::VideoFrame) {
            let f = frames::fresh(&mut self.feed.clone()).await?;
            let at = f.at;
            let page = self.recognize(id, f).await?;
            Ok(Evidence { at, page })
        } else {
            let page = self.phone.tree().await?;
            ensure!(crate::context::root(&page)?.0 == *id, "应用已切换");
            Ok(Evidence {
                page,
                at: Instant::now(),
            })
        }
    }

    async fn local_turn(
        &self,
        epoch: u64,
        plan: crate::live::Plan,
        evidence: Option<Evidence>,
    ) -> Result<Value> {
        use crate::live::{MODEL, Plan};
        let start = Instant::now();
        self.agent
            .local_progress(epoch, "acting", "正在操作 iPhone", None);
        let (op, r) = match plan {
            Plan::Open(id) => (
                "open",
                self.mobile(epoch, &json!({"op":"open","app":id})).await?,
            ),
            Plan::Home => ("home", self.mobile(epoch, &json!({"op":"home"})).await?),
            Plan::Tabs(id) => (
                "tabs",
                self.local_tabs(epoch, &id, None, evidence, start).await?,
            ),
            Plan::Tab(id, label) => (
                "tab",
                self.local_tabs(epoch, &id, Some(label), evidence, start)
                    .await?,
            ),
            Plan::Swipe(id, next) => (
                "swipe",
                self.local_swipe(epoch, &id, next, evidence.context("请重读视频画面")?, start)
                    .await?,
            ),
            Plan::Current => {
                self.check(epoch)?;
                let current = self.environment().await?;
                (
                    "current",
                    json!({"target":format!("iPhone 当前是{}",current["phone"].as_str().unwrap_or_default()),"bundle":current["bundle"],"verified":true}),
                )
            }
            Plan::Show => {
                self.check(epoch)?;
                self.phone.unlocked().await?;
                frames::fresh(&mut self.feed.clone()).await?;
                self.check(epoch)?;
                (
                    "show",
                    json!({"target":"手机画面已就绪","mirror":true,"verified":true}),
                )
            }
            Plan::Hide => (
                "hide",
                json!({"target":"收起手机镜像","mirror":false,"verified":true}),
            ),
        };
        let elapsed = ms(start);
        let text = r["target"].as_str().context("缺少操作结果")?;
        self.agent
            .local_progress(epoch, "done", text, r["mirror"].as_bool());
        Ok(
            json!({"model":MODEL,"target":text,"answer":text,"agent_ms":elapsed,"verified":r["verified"],"mirror":r["mirror"],
            "events":[{"tool":"iphone","op":op,"bundle":r["bundle"],"app":r["opened"],"verified":r["verified"],"first_ms":0,
                "dispatch_ms":r["dispatch_ms"],"sent_ms":r["sent_ms"],"visible_ms":r["visible_ms"],"noop":r["noop"],"first_seen_ms":r["first_seen_ms"],"result_ms":elapsed,"target":text}]}),
        )
    }

    async fn local_tabs(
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
        ensure!(self.phone.foreground().await? == id, "应用已切换，未操作");
        let freshness = Duration::from_millis(if label.is_some() { 215 } else { 550 });
        let raw = match evidence {
            Some(e) if e.at.elapsed() < freshness => e.page,
            _ => self.phone.tree().await?,
        };
        ensure!(crate::context::root(&raw)?.0 == id, "应用已切换，未操作");
        let apps = self.catalog.snapshot(&self.phone, &self.profiles);
        let profile = apps.iter().find(|p| p.bundle == id).context("底栏已变化")?;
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

    async fn local_swipe(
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
        ensure!(self.phone.foreground().await? == id, "应用已切换，未翻页");
        // A cold Vision worker may finish after the captured frame expired.
        // Refresh the observation in that case. No gesture has been sent yet.
        let before = if before.at.elapsed() >= Duration::from_millis(850) {
            let frame = frames::fresh(&mut self.feed.clone()).await?;
            let at = frame.at;
            let page = self.recognize(id, frame).await?;
            ensure!(
                at.elapsed() < Duration::from_millis(850) && crate::transition::feed(&page),
                "未能确认视频画面，未翻页"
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
        let label = if next {
            "下一个视频"
        } else {
            "上一个视频"
        };
        let sent = ms(start);
        let request = self.phone.gesture(lock, id.into(), gesture);
        tokio::pin!(request);
        let mut stop = self.agent.cancellation();
        self.check(epoch)?;
        tokio::select! {
            biased;
            _=stop.changed()=>anyhow::bail!("手势已中断，请核对画面"),
            ack=&mut request=>ack.context("手势结果未知，请先查看画面，勿重复操作")?
        }
        let dispatch = ms(start);
        self.check(epoch)?;
        self.agent.switching(epoch, "手势已下发，正在核对视频");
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
            json!({"bundle":id,"sent_ms":sent,"dispatch_ms":dispatch,"verified":verified,"target":if verified{format!("已切换到{label}")}else{"已滑动一次，未能确认视频切换".into()}}),
        )
    }

    async fn screen(&self, id: &str) -> Result<Value> {
        let mut feed = self.feed.clone();
        feed.wake();
        let previous = feed.rx.borrow().as_ref().map(|f| f.seq);
        let f = match previous {
            Some(seq) => frames::newer(&mut feed, seq).await?,
            None => frames::fresh(&mut feed).await?,
        };
        self.recognize(id, f).await
    }
    async fn recognize(&self, id: &str, f: frames::Frame) -> Result<Value> {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        self.phone.permit()?;
        let mut r = self
            .vision
            .run(&format!("vision {}", STANDARD.encode(f.jpeg)))
            .await?;
        ensure!(self.phone.foreground().await? == id, "画面已切换，请重读");
        r["bundle"] = json!(id);
        r["seq"] = json!(f.seq);
        Ok(r)
    }
    pub(crate) async fn mobile(&self, epoch: u64, call: &Value) -> Result<Value> {
        let start = Instant::now();
        let _gate = self.busy.lock().await;
        self.check(epoch)?;
        let _lock = self.phone.lock()?;
        self.phone.unlocked().await?;
        let op = call["op"].as_str().context("缺少手机操作")?;
        let arg = call["arg"].as_str().unwrap_or_default();
        let key = |s: &str| s.to_lowercase().replace(' ', "");
        let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
        let lookup = |name: &str| crate::apps::lookup(&profiles, name);
        if op == "apps" {
            let names: Vec<_> = profiles.iter().map(|p| &p.names[0]).collect();
            let bundles: Vec<_> = profiles.iter().map(|p| &p.bundle).collect();
            return Ok(
                json!({"target":"iPhone 应用","apps":names,"bundle_ids":bundles,"usage":"Use op=open and app=exact name or corresponding bundle_ids entry (same index).","verified":true}),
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
            let video = animated_feed(&id);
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
                    "请指定当前应用"
                );
                ensure!(
                    !arg.is_empty() && arg.chars().all(|c| c.is_ascii_alphabetic() || c == ' '),
                    "需要英文键盘，只输入字母和空格"
                );
                let mut page = self.phone.tree().await?;
                for c in arg.chars() {
                    let mut shifted = false;
                    loop {
                        ensure!(crate::context::root(&page)?.0 == id, "应用已变更，检查草稿");
                        let (x, y, shift) = crate::context::key_point(&page, c)?;
                        ensure!(!shift || !shifted, "键盘未切换，请检查草稿");
                        ensure!(self.phone.foreground().await? == id, "应用已切换");
                        self.check(epoch)?;
                        self.phone.tap(x, y).await?;
                        page = self
                            .phone
                            .tree()
                            .await
                            .context("请核对已输入部分，不要重复输入")?;
                        if !shift {
                            break;
                        }
                        shifted = true;
                    }
                }
                return Ok(
                    json!({"target":"键盘输入","verified":crate::context::contains_input(&page,arg),"sent":true,"note":"请用 screen 检查草稿和回复对象"}),
                );
            }
            if matches!(op, "press" | "flick" | "swipe") || video {
                let app = call["app"].as_str().unwrap_or_default();
                ensure!(
                    app == id
                        || lookup(app).is_ok_and(|i| profiles[i].bundle == id)
                        || (app.is_empty() && matches!(op, "next" | "previous" | "up" | "down")),
                    "请指定当前 app，先读取画面"
                );
                let coord = |key: &str| -> Result<u32> {
                    Ok(call[key]
                        .as_u64()
                        .filter(|n| *n < 1000)
                        .context("需要 screen 返回的千分比坐标")? as u32)
                };
                let gesture = match op {
                    "press" => Gesture::Press(coord("x")?, coord("y")?),
                    "flick" => Gesture::Flick(coord("x")?, coord("y")?, coord("toY")?, 165),
                    "type" => {
                        ensure!(
                            !arg.trim().is_empty() && !arg.contains(['\r', '\n']),
                            "仅输入草稿，请单独核对后提交"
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
                    _ => anyhow::bail!("动态页面请使用 screen 读取后用 press 点击"),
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
                    .context("手势已执行，暂时无法核对，请勿重复")?;
                let after = self.screen(&id).await;
                let mut receipt = json!({"target":"已执行一次手势","bundle":id,"sent":true,"verified":false,"dispatch_ms":dispatch,"note":"已完成一次操作。请依据随附的新画面回答。若效果不明，只复查画面，不重复手势。"});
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
                            "先打开目标应用，再读底栏"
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
                ensure!(!arg.trim().is_empty(), "缺少文字");
                ensure!(
                    call["app"].as_str().is_some_and(|a| a == id
                        || a == name
                        || lookup(a).is_ok_and(|i| profiles[i].bundle == id)),
                    "请先读取前台应用，用 app 指定当前 bundle"
                );
                let target = if op == "tap" {
                    Some(crate::context::point(&raw, arg, call["key"].as_str())?)
                } else {
                    crate::context::editable(&raw)?;
                    None
                };
                ensure!(self.phone.foreground().await? == id, "应用已切换，未操作");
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
                    .context("已发送，需重新观察，不要再次执行")?;
                let (_, now) = crate::context::root(&after)?;
                let changed = if op == "type" {
                    crate::context::contains_input(&after, arg)
                } else {
                    raw != after
                };
                return Ok(
                    json!({"target":now,"sent":true,"verified":changed,"elements":crate::context::elements(&after).ok(),"check":"已下发，请检查页面实际结果，不要重复操作"}),
                );
            }
            _ => anyhow::bail!("未知手机工具"),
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
        if !profile.tabs.is_empty() && r.get("ambient").is_none() {
            self.active.store(index, Ordering::SeqCst);
        }
        if op == "show" {
            r["mirror"] = json!(true);
        }
        Ok(r)
    }

    // Activation is never replayed, even after an ambiguous transport error.
    // Once the animation window passes, reduce polling and re-read the actual
    // foreground for one WDA transport window. Stop still preempts every read.
    async fn wait_for_app(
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
                    self.agent.switching(epoch, &format!("正在切换到{name}"));
                    ms(start)
                });
                if ids.len() == 1 {
                    return Ok(first);
                }
            }
            if !reconciling && wait.elapsed() >= Duration::from_secs(3) {
                self.agent
                    .switching(epoch, &format!("正在核对{name}是否已打开"));
                reconciling = true;
            }
            if wait.elapsed() >= Duration::from_secs(3) + crate::phone::RPC_TIMEOUT {
                let reason = match state {
                    Err(_) => "手机状态读取失败",
                    Ok(ids) if ids.len() > 1 => "前台仍有多个应用或弹窗",
                    _ => "目标应用未独占前台",
                };
                anyhow::bail!("{name}切换结果待确认，{reason}。请先查看手机，勿重复执行");
            }
            let interval = if reconciling { 250 } else { 55 };
            tokio::time::sleep(Duration::from_millis(interval)).await;
        }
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
            let mut dispatch = None;
            let mut first_seen = None;
            if self.phone.foreground().await? != profile.bundle {
                self.check(epoch)?;
                let ack = self.phone.activate(&profile.bundle).await;
                dispatch = ack.is_ok().then(|| ms(start));
                first_seen = Some(
                    self.wait_for_app(&profile.bundle, epoch, start, &profile.names[0])
                        .await?,
                );
            }
            return Ok(
                json!({"verified":true,"verified_ms":ms(start),"opened":profile.names[0],"dispatch_ms":dispatch,"first_seen_ms":first_seen,"bundle":profile.bundle,"target":format!("已打开{}",profile.names[0])}),
            );
        }
        if op == Action::Home {
            self.phone.home().await?;
            let dispatch = ms(start);
            let first_seen = self
                .wait_for_app("com.apple.springboard", epoch, start, "主屏幕")
                .await?;
            return Ok(
                json!({"target":"主屏幕","dispatch_ms":dispatch,"first_seen_ms":first_seen,"ambient":true,"verified":true,"verified_ms":ms(start)}),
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
    #[test]
    fn long_speech_sections_never_dispatch_a_prefix() {
        let mut block = [0; 44];
        block[..4].copy_from_slice(b"RIFF");
        block[4] = 36;
        block[8..12].copy_from_slice(b"WAVE");
        let mut pair = block.repeat(2);
        assert_eq!(wav_sections(&pair).unwrap().len(), 2);
        pair.pop();
        assert!(wav_sections(&pair).is_err());
    }
    #[test]
    fn preview_requires_same_utterance_context_and_text() {
        let p = Arc::new(vec![]);
        let d = Draft {
            turn: "u".into(),
            text: "open".into(),
            bundle: "app".into(),
            epoch: 5,
            profiles: p.clone(),
            plan: crate::live::Plan::Home,
        };
        assert!(d.matches("u", "open", "app", 5, &p));
        assert!(!d.matches("u", "open later", "app", 5, &p));
        assert!(!d.matches("u", "open", "other", 5, &p));
        assert!(!d.matches("v", "open", "app", 5, &p));
        assert!(!d.matches("u", "open", "app", 6, &p));
        assert!(!d.matches("u", "open", "app", 5, &Arc::new(vec![])));
    }
    #[tokio::test]
    async fn late_preview_cannot_replace_an_agreed_plan() {
        let p = Pending::default();
        let id = "00000000-0000-0000-0000-000000000000";
        let rx = p.begin(id.into()).unwrap();
        let draft = |text: &str| Draft {
            turn: "t".into(),
            text: text.into(),
            bundle: "a".into(),
            profiles: Arc::new(vec![]),
            epoch: 3,
            plan: crate::live::Plan::Show,
        };
        assert!(p.reserve(id, draft("original")));
        assert!(p.reserve(id, draft("late")));
        assert!(!p.transcript(id, "unknown".into(), true));
        assert!(p.transcript(id, "original".into(), true));
        assert_eq!(
            rx.await.unwrap().unwrap().reserved.unwrap().text,
            "original"
        );
    }
    #[tokio::test]
    async fn one_final_or_one_offline_result() {
        let p = Pending::default();
        let id = "00000000-0000-0000-0000-000000000000";
        let a = p.begin(id.into()).unwrap();
        p.remember(id, "Open App");
        assert!(p.agrees(id, "open App。"));
        assert!(!p.agrees(id, "open App?"));
        assert!(!p.agrees(id, "open App and send"));
        assert!(!p.agrees("another", "open app"));
        assert!(p.transcript(id, "corrected".into(), false));
        assert!(!p.finish(id, true));
        assert_eq!(
            a.await.unwrap().as_ref().map(|t| t.text.as_str()),
            Some("corrected")
        );
        let b = p.begin(id.into()).unwrap();
        assert!(p.finish(id, true));
        assert!(!p.transcript(id, "late".into(), false));
        assert!(b.await.unwrap().is_none());
    }

    #[tokio::test]
    async fn only_matching_confirmation_can_release_a_turn() {
        let p = Pending::default();
        let a = "00000000-0000-0000-0000-000000000000";
        let b = "00000000-0000-0000-0000-000000000001";
        let old = p.begin(a.into()).unwrap();
        let mut new = p.begin(b.into()).unwrap();
        assert!(old.await.is_err());
        assert!(!p.finish(a, true));
        assert!(matches!(
            new.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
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
