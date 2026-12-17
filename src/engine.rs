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
    stream_turn: Option<String>,
    id: String,
    tx: oneshot::Sender<Option<LiveText>>,
    offline: Option<String>,
    approved: Vec<Draft>,
    panel: tokio::sync::watch::Sender<Option<String>>,
    draft_ready: tokio::sync::watch::Sender<bool>,
    open: tokio::sync::watch::Sender<Option<(String, String)>>,
}
impl Pending {
    pub fn begin(&self, id: String) -> Result<oneshot::Receiver<Option<LiveText>>> {
        self.begin_mode(id, None)
    }
    pub fn begin_mode(
        &self,
        id: String,
        stream_turn: Option<String>,
    ) -> Result<oneshot::Receiver<Option<LiveText>>> {
        ensure!(
            id.len() == 36 && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'),
            "bad turn id"
        );
        let (tx, rx) = oneshot::channel();
        *self.0.lock().unwrap() = Some(Ticket {
            stream_turn,
            id,
            tx,
            offline: None,
            approved: Vec::new(),
            panel: tokio::sync::watch::channel(None).0,
            draft_ready: tokio::sync::watch::channel(false).0,
            open: tokio::sync::watch::channel(None).0,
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
    // The candidate is private to one revocable silence ticket. Subscribers
    // disappear on cancellation, replacement, or cloud completion.
    fn offer_open(&self, id: &str, draft: &Draft) {
        if !matches!(
            draft.plan,
            crate::live::Plan::Open(_) | crate::live::Plan::Comments(_)
        ) {
            return;
        }
        let slot = self.0.lock().unwrap();
        if let Some(t) = slot
            .as_ref()
            .filter(|t| t.id == id && t.offline.as_ref() == Some(&draft.text))
        {
            t.open
                .send_replace(Some((draft.turn.clone(), draft.text.clone())));
        }
    }
    pub async fn open_candidate(&self, turn: &str, id: &str) -> Option<String> {
        let mut signal = self
            .0
            .lock()
            .unwrap()
            .as_ref()
            .filter(|t| t.id == id)?
            .open
            .subscribe();
        let value = signal.wait_for(Option::is_some).await.ok()?;
        value
            .as_ref()
            .filter(|(owner, _)| owner == turn)
            .map(|(_, text)| text.clone())
    }
    pub async fn draft_ready(&self, id: &str) -> Option<bool> {
        let mut rx = self
            .0
            .lock()
            .unwrap()
            .as_ref()
            .filter(|t| t.id == id)?
            .draft_ready
            .subscribe();
        rx.wait_for(|v| *v).await.ok().map(|v| *v)
    }
    // A readiness notification is never authorization to click.
    fn signal_panel(&self, id: &str, text: &str) {
        if let Some(t) = self.0.lock().unwrap().as_ref().filter(|t| t.id == id) {
            t.panel.send_replace(Some(text.into()));
        }
    }
    pub async fn panel_candidate(&self, id: &str) -> Option<String> {
        let mut signal = self
            .0
            .lock()
            .unwrap()
            .as_ref()
            .filter(|t| t.id == id)?
            .panel
            .subscribe();
        signal.wait_for(Option::is_some).await.ok()?.clone()
    }
    fn remember(&self, id: &str, result: &str) {
        if let Some(t) = self.0.lock().unwrap().as_mut().filter(|t| t.id == id) {
            t.offline = Some(result.to_owned());
        }
    }
    fn stream_only(&self, id: &str, turn: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|t| t.id == id && t.stream_turn.as_deref() == Some(turn))
    }
    fn agrees(&self, id: &str, text: &str) -> bool {
        fn normalized(text: &str) -> String {
            text.trim()
                .trim_end_matches(['。', '.'])
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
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
fn single_stream_plan(plan: &crate::live::Plan) -> bool {
    matches!(
        plan,
        crate::live::Plan::Open(_) | crate::live::Plan::Comments(_)
    )
}
mod activation;
mod mobile;
mod navigation;
mod reply;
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
    pub timing: crate::timing::Timeline,
    draft: std::sync::Mutex<Option<Draft>>,
    reply: Mutex<Option<reply::DraftReceipt>>,
    preview_scene: Mutex<Option<Evidence>>,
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
    panel: crate::panel::Tracker,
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
            "Invalid recording"
        );
        let n = u32::from_le_bytes(bytes[4..8].try_into()?) as usize + 8;
        ensure!(
            (44..=512000).contains(&n) && n <= bytes.len(),
            "Incomplete audio"
        );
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
            timing: Default::default(),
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
            panel: crate::panel::Tracker::follow(feed.clone()),
            feed,
            busy: Mutex::new(()),
            agent: Default::default(),
            pending: Pending::default(),
            draft: Default::default(),
            reply: Default::default(),
            preview_scene: Default::default(),
            epoch: AtomicU64::new(0),
        }))
    }
    pub fn stop(&self) -> u64 {
        self.pending.cancel();
        self.draft.lock().unwrap().take();
        if let Ok(mut scene) = self.preview_scene.try_lock() {
            scene.take();
        }
        self.feed.sleep();
        let epoch = self.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        self.agent.interrupt(epoch);
        epoch
    }
    fn check(&self, epoch: u64) -> Result<()> {
        ensure!(
            self.epoch.load(Ordering::SeqCst) == epoch,
            "Cancelled. No further actions."
        );
        self.phone.permit()
    }
    pub fn tracking_controls(&self) -> bool {
        self.panel.recent().and_then(|s| s.point).is_some()
    }
    pub fn selected(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }
    async fn layout(&self, profile: &Profile) -> Result<Layout> {
        profile.layout(&self.phone.tree().await?)
    }

    pub async fn environment(&self) -> Result<Value> {
        ensure!(self.busy.try_lock().is_ok(), "Device busy");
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
        let bundle = phone["bundle"]
            .as_str()
            .context("No active app")?
            .to_owned();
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
        let single = self.pending.stream_only(id, &turn);
        if !single && !self.pending.agrees(id, &text) {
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
        // Only catalog-grounded launches and tracked, reversible controls
        // can use a stable single-stream draft. Never forward partial speech
        // to the general agent or a text-entry tool.
        if single && !single_stream_plan(&plan) {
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
                    anyhow::bail!("No transcript. Try again.");
                }
                anyhow::bail!("Part of the request was unclear. No action taken.");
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
        let started = Instant::now();
        let single = self.pending.stream_only(id, &turn);
        // Constructing this future does no work. The single-stream arm
        // never polls it unless the client explicitly requests fallback.
        let offline = self.recognize_wav(&wav);
        let accept = async {
            tokio::time::timeout(Duration::from_secs(5), rx)
                .await
                .context("Voice confirmation timed out")?
                .context("Partial speech discarded")
        };
        tokio::pin!(offline, accept);
        let mut local_asr_ms = None;
        // Speculate on a unique app or tracked discussion control. No action and no
        // general agent call until Swift confirms the end of the utterance.
        let (result, transcript, draft) = tokio::select! {
            item = &mut accept => (item?, None, None),
            local = &mut offline, if !single => {
                local_asr_ms = Some(ms(started));
                let prepare = async {
                    let text = local.as_ref().ok()?;
                    self.pending.remember(id, text);
                    let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
                    let panel = self.panel.recent().and_then(|s|s.point).is_some();
                    if !panel && !crate::live::has_target(text, &profiles) {return None;}
                    let phone = self.environment().await.ok()?;
                    let bundle = phone["bundle"].as_str()?.to_owned();
                    let plan = self.live.route(text, &profiles, Some(&bundle)).await?;
                    match &plan {
                        crate::live::Plan::Open(_) => (),
                        crate::live::Plan::Comments(_) if panel && self.panel.recent().and_then(|s| s.point).is_some() => {
                            self.pending.signal_panel(id,text);
                        }
                        _ => return None,
                    }
                    self.check(observed).ok()?;
                    let draft = Draft {turn:turn.clone(), text:text.clone(), bundle, epoch:observed, profiles, plan};
                    self.pending.offer_open(id, &draft);
                    Some(draft)
                };
                let (result,draft) = tokio::select! {
                    item = &mut accept => (item?, None),
                    draft = prepare => (accept.await?, draft),
                };
                (result, Some(local), draft)
            }
        };
        let released = ms(started);
        let (text, source, reserved) = match result {
            Some(item) => (item.text, "gpt-live-transcribe", item.reserved),
            None => {
                let text = match transcript {
                    Some(local) => local?,
                    None => {
                        let text = offline.await?;
                        local_asr_ms = Some(ms(started));
                        text
                    }
                };
                (text, "SenseVoice", draft)
            }
        };
        ensure!(
            observed == self.epoch.load(Ordering::SeqCst),
            "Request cancelled"
        );
        let mut reply = self
            .process(text, None, None, Some((&turn, reserved.as_ref())))
            .await?;
        reply["speech"] = json!(true);
        reply["transcriber"] = json!(source);
        reply["stream_only"] = json!(single);
        reply["stream_early"] = json!(single && reserved.is_some());
        reply["early_agreement"] =
            json!(!single && reserved.is_some() && source == "gpt-live-transcribe");
        reply["local_open"] = json!(
            reserved
                .as_ref()
                .is_some_and(|d| matches!(d.plan, crate::live::Plan::Open(_)))
                && source == "SenseVoice"
        );
        reply["offline_asr_ms"] = json!(local_asr_ms);
        reply["prepare_to_release_ms"] = json!(released);
        Ok(reply)
    }

    pub async fn process(
        &self,
        query: String,
        audio: Option<Vec<u8>>,
        confirmation: Option<(&str, oneshot::Receiver<Option<LiveText>>)>,
        live_turn: Option<(&str, Option<&Draft>)>,
    ) -> Result<Value> {
        let start = Instant::now();
        let observed = self.epoch.load(Ordering::SeqCst);
        let speech = audio.is_some();
        let local_id = confirmation.as_ref().map(|(id, _)| *id);
        let reused = std::sync::atomic::AtomicBool::new(false);
        let listen = async {
            let q = match audio {
                Some(wav) => self.recognize_wav(&wav).await?,
                None => query,
            };
            ensure!(!q.trim().is_empty(), "Speech unclear");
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
                } else if self.tracking_controls() {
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
                Some(Plan::Reply(..)) => {
                    if let Some(id) = local_id
                        && let Some(ticket) = self
                            .pending
                            .0
                            .lock()
                            .unwrap()
                            .as_ref()
                            .filter(|t| t.id == id)
                    {
                        ticket.draft_ready.send_replace(true);
                    }
                    None
                }
                Some(Plan::Comments(_)) => {
                    if self.panel.locate().await.is_none() {
                        plan = None;
                    } else if let Some(id) = local_id {
                        self.pending.signal_panel(id, &q);
                    }
                    None
                }
                Some(Plan::Tabs(_) | Plan::Tab(..)) => preflight,
                Some(Plan::Swipe(id, _)) => {
                    // Other apps can also present a feed. Only pay for OCR
                    // there once the model actually requests a swipe.
                    let evidence = if preflight.is_some() {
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
            if let Some((_, rx)) = confirmation {
                tokio::time::timeout(Duration::from_secs(2), rx)
                    .await
                    .context("Voice confirmation timed out")?
                    .context("Partial speech discarded")?;
            }
            Ok::<_, anyhow::Error>(())
        };
        let desktop = tokio::time::timeout(Duration::from_millis(180), self.desktop.run("front"));
        // A revoked ticket drops speculative work immediately. Recognition
        // errors still wait for confirmation so a pause cannot submit a prefix.
        // Start the desktop read in parallel, but a phone-only decision
        // never depends on it. The generic agent can still consume the result.
        let committed = async {
            let (prepared, ()) =
                tokio::try_join!(async { Ok::<_, anyhow::Error>(prepare.await) }, accept)?;
            prepared
        };
        tokio::pin!(committed, desktop);
        let (prepared, desktop_result) = tokio::select! {
            prepared = &mut committed => (prepared?, None),
            mac = &mut desktop => (committed.await?, Some(mac)),
        };
        let (q, asr, mut plan, route_ms, phone, evidence) = prepared;
        let mac = match desktop_result {
            Some(result) => result.ok().and_then(Result::ok),
            None if plan.is_none() => desktop.await.ok().and_then(Result::ok),
            None => None,
        };
        if live_turn.is_some_and(|(_, reserved)| reserved.is_some()) {
            ensure!(
                reused.load(Ordering::Relaxed) && plan.is_some(),
                "Screen or request changed. Early action cancelled."
            );
        }
        let mut ambiguous_mac = None;
        if let Some(crate::live::Plan::Open(id)) = plan.clone() {
            let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
            if let Some(name) = crate::live::duplicate_mac_name(&q, &id, &profiles) {
                ambiguous_mac = Some(name);
                plan = None;
            }
        }
        let epoch = self
            .epoch
            .compare_exchange(observed, observed + 1, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| anyhow::anyhow!("Newer request received"))?
            + 1;
        self.agent.interrupt(epoch);
        let ready = ms(start);
        let fallback = if plan.is_some() {
            Value::Null
        } else if phone["bundle"].is_null() {
            json!("no_foreground")
        } else if crate::live::has_target(&q, &self.catalog.snapshot(&self.phone, &self.profiles)) {
            json!("requires_planner")
        } else {
            json!("no_unique_local_action")
        };
        let mut reply = if let Some(plan) = plan {
            let result = self.local_turn(epoch, plan, evidence).await;
            let mut last = self.last_local.lock().await;
            if self.epoch.load(Ordering::SeqCst) != epoch {
                return Ok(json!({"superseded":true,"target":"Previous request interrupted"}));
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
            let mut state = json!({"speaker_context":"Respect device continuity. If phone is the current device and a requested app is missing, do not switch to a desktop equivalent. Verify installed names and ask which device if uncertain.","mac":mac.map(|v|v["target"].clone()),"iphone":phone["phone"]});
            let profiles = self.catalog.snapshot(&self.phone, &self.profiles);
            if let Some(name) = &ambiguous_mac {
                state["device_ambiguity"] = json!(format!(
                    "{name} is installed on both this Mac and the iPhone. Do not open either device yet; ask which one the user means."
                ));
            }
            let names = crate::context::speech_names(&profiles, &q);
            if !names.is_empty() {
                state["iPhoneSimilar installed app names"] = json!(names)
            }
            if let Some(prev) = self.last_local.lock().await.take() {
                state["previous_local_turn"] = prev;
            }
            self.agent.turn(self, epoch, &q, state).await?
        };
        if live_turn.is_some() {
            reply["reused_draft"] = json!(reused.load(Ordering::Relaxed));
        }
        reply["fallback"] = fallback;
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
        ensure!(self.phone.foreground().await? == *id, "Active app changed");
        if matches!(kind, Observation::VideoFrame) {
            let f = frames::fresh(&mut self.feed.clone()).await?;
            let at = f.at;
            let page = self.recognize(id, f).await?;
            Ok(Evidence { at, page })
        } else {
            let page = self.phone.tree().await?;
            ensure!(crate::context::root(&page)?.0 == *id, "Active app changed");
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
            .local_progress(epoch, "acting", "Using iPhone", None);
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
            Plan::Reply(id, n) => ("reply", self.draft_reply(epoch, &id, n).await?),
            Plan::Comments(id) => ("comments", self.open_comments(epoch, &id, start).await?),
            Plan::Swipe(id, next) => (
                "swipe",
                self.local_swipe(
                    epoch,
                    &id,
                    next,
                    evidence.context("Read the video frame again")?,
                    start,
                )
                .await?,
            ),
            Plan::Current => {
                self.check(epoch)?;
                let current = self.environment().await?;
                (
                    "current",
                    json!({"target":format!("iPhone Current app is {}",current["phone"].as_str().unwrap_or_default()),"bundle":current["bundle"],"verified":true}),
                )
            }
            Plan::Show => {
                self.check(epoch)?;
                self.phone.unlocked().await?;
                frames::fresh(&mut self.feed.clone()).await?;
                self.check(epoch)?;
                (
                    "show",
                    json!({"target":"iPhone preview ready","mirror":true,"verified":true}),
                )
            }
            Plan::Hide => (
                "hide",
                json!({"target":"Hide iPhone mirror","mirror":false,"verified":true}),
            ),
        };
        let elapsed = ms(start);
        let text = r["target"].as_str().context("Missing result")?;
        self.agent
            .local_progress(epoch, "done", text, r["mirror"].as_bool());
        Ok(
            json!({"receipt":r["receipt"],"draft":r["draft"],"key":r["key"],"editor_ms":r["editor_ms"],"compose_ms":r["compose_ms"],"draft_ms":r["draft_ms"],"model":MODEL,"target":text,"answer":text,"agent_ms":elapsed,"verified":r["verified"],"mirror":r["mirror"],
            "events":[{"tool":"iphone","op":op,"bundle":r["bundle"],"app":r["opened"],"verified":r["verified"],"first_ms":0,
                "scene_ms":r["scene_ms"],"queue_ms":r["queue_ms"],"stable_ms":r["stable_ms"],"dispatch_ms":r["dispatch_ms"],"sent_ms":r["sent_ms"],"visible_ms":r["visible_ms"],"noop":r["noop"],"first_seen_ms":r["first_seen_ms"],"result_ms":elapsed,"target":text}]}),
        )
    }
}

#[cfg(test)]
mod tests;
