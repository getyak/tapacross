use anyhow::{Context, Result, bail, ensure};
use reqwest::Client;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::PathBuf,
    time::Duration,
};

pub const RPC_TIMEOUT: Duration = Duration::from_secs(6);

pub enum Gesture {
    Press(u32, u32),
    Flick(u32, u32, u32, u32),
    Type(String),
}

pub struct Phone {
    pub dir: PathBuf,
    pub http: Client,
    origin: String,
    session: String,
    sense: tokio::sync::OnceCell<bool>,
}

impl Phone {
    pub fn attach() -> Result<Self> {
        let dir = PathBuf::from(std::env::var("HOME")?).join(".local/share/iphone-use");
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(RPC_TIMEOUT)
            .build()?;
        let credentials = || -> Result<(String, String)> {
            let cfg: Value = serde_json::from_slice(
                &fs::read(dir.join("config.json"))
                    .context("Install iPhone Use and run READY first")?,
            )?;
            let origin = format!(
                "http://127.0.0.1:{}",
                cfg["local_port"].as_u64().context("missing port")?
            );
            let persisted: Value = serde_json::from_slice(&fs::read(dir.join("session.json"))?)?;
            let session = persisted["session_id"]
                .as_str()
                .context("missing WDA session")?
                .to_owned();
            ensure!(
                !session.is_empty()
                    && session
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                "invalid session"
            );
            Ok((origin, session))
        };
        let (origin, session) = credentials().unwrap_or_default();
        let p = Self {
            dir,
            http,
            origin,
            session,
            sense: Default::default(),
        };

        Ok(p)
    }
    pub fn read(&self, file: &str) -> Result<Value> {
        Ok(serde_json::from_slice(&fs::read(self.dir.join(file))?)?)
    }
    pub fn permit(&self) -> Result<()> {
        ensure!(
            !self.session.is_empty(),
            "iPhone 未连接，运行 READY 后重新启动"
        );
        let s = self.read("session.json")?;
        ensure!(
            s["url"] == self.origin && s["session_id"] == self.session,
            "session changed, restart after READY"
        );
        ensure!(
            self.read("screen-state.json")?["paused"] == false,
            "preview paused"
        );
        Ok(())
    }
    pub fn lock(&self) -> Result<File> {
        let f = File::options()
            .read(true)
            .write(true)
            .open(self.dir.join("operation.lock"))?;
        f.try_lock().context("iPhone Use is busy")?;
        self.permit()?;
        Ok(f)
    }
    async fn rpc(&self, path: &str, body: Option<Value>, session: bool) -> Result<Value> {
        self.permit()?;
        let url = if session {
            format!("{}/session/{}{}", self.origin, self.session, path)
        } else {
            format!("{}{}", self.origin, path)
        };
        let req = if let Some(b) = body {
            self.http.post(url).json(&b)
        } else {
            self.http.get(url)
        };
        let res = req
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("WDA transport failure, check device before retry"))?;
        ensure!(
            res.status().is_success(),
            "WDA rejected {} ({}), inspect phone",
            path,
            res.status()
        );
        let mut v: Value = res
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("invalid WDA response"))?;
        ensure!(
            v.get("value").is_some() && v["value"]["error"].is_null(),
            "WDA command failed"
        );
        Ok(v["value"].take())
    }
    pub async fn unlocked(&self) -> Result<()> {
        ensure!(
            self.rpc("/wda/locked", None, false).await? == false,
            "unlock the phone"
        );
        Ok(())
    }
    pub async fn active_ids(&self) -> Result<Vec<String>> {
        // activeAppInfo reads XCUIApplication.identifier, which forces
        // a full snapshot and can block the single WDA queue on video feeds.
        let apps = self.rpc("/wda/apps/list", None, true).await?;
        let ids: Vec<_> = apps
            .as_array()
            .context("没有前台应用")?
            .iter()
            .filter_map(|a| a["bundleId"].as_str())
            .filter(|s| !s.is_empty() && s.contains('.'))
            .map(str::to_owned)
            .collect();
        Ok(ids)
    }
    pub async fn active(&self) -> Result<(String, String)> {
        let ids = self.active_ids().await?;
        ensure!(ids.len() == 1, "前台不唯一，等系统浮层关闭后再操作");
        Ok((ids[0].to_owned(), ids[0].to_owned()))
    }
    pub async fn home(&self) -> Result<()> {
        self.rpc("/wda/homescreen", Some(json!({})), false).await?;
        Ok(())
    }
    pub async fn scroll(&self, w: u32, h: u32, down: bool) -> Result<()> {
        self.swipe(
            w,
            if down { h * 7 / 10 } else { h * 3 / 10 },
            if down { h * 3 / 10 } else { h * 7 / 10 },
            240,
        )
        .await
    }
    pub async fn swipe(&self, w: u32, a: u32, b: u32, duration: u32) -> Result<()> {
        self.rpc("/actions",Some(json!({"actions":[{"type":"pointer","id":"scroll","parameters":{"pointerType":"touch"},"actions":[
           {"type":"pointerMove","duration":0,"origin":"viewport","x":w/2,"y":a},
           {"type":"pointerDown","button":0},{"type":"pointerMove","origin":"viewport","x":w/2,"y":b,"duration":duration},{"type":"pointerUp","button":0}
        ]}]})),true).await?;
        Ok(())
    }
    pub async fn foreground(&self) -> Result<String> {
        Ok(self.active().await?.0)
    }
    pub async fn activate(&self, bundle: &str) -> Result<()> {
        self.rpc("/wda/apps/activate", Some(json!({"bundleId":bundle})), true)
            .await?;
        Ok(())
    }
    pub async fn tree(&self) -> Result<Value> {
        self.rpc(
            "/source?format=xml&excluded_attributes=visible,accessible",
            None,
            true,
        )
        .await
    }
    // Keep the operation lock even when a cancelled turn drops its receiver.
    // WDA settings belong to the session, not to a single HTTP request.
    pub async fn gesture(
        self: &std::sync::Arc<Self>,
        lock: File,
        app: String,
        gesture: Gesture,
    ) -> Result<()> {
        let phone = self.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let _guard = lock;
            let result = async {
                let path = "/appium/settings";
                let old = phone.rpc(path, None, true).await?["snapshotMaxDepth"]
                    .as_u64()
                    .context("无法读取 WDA 深度")?;
                let depth =
                    |d| phone.rpc(path, Some(json!({"settings":{"snapshotMaxDepth":d}})), true);
                let action = async {
                    if old != 1 {
                        depth(1).await?;
                    }
                    let size = phone.rpc("/window/size", None, true).await?;
                    let w = size["width"].as_u64().context("缺少屏幕宽度")? as u32;
                    let h = size["height"].as_u64().context("缺少屏幕高度")? as u32;
                    ensure!(phone.foreground().await? == app, "应用已切换，未操作");
                    ensure!(!tx.is_closed(), "手势已取消");
                    let point = |n: u32, s: u32| n * s / 1000;
                    match gesture {
                        Gesture::Press(x, y) => phone.tap(point(x, w), point(y, h)).await,
                        Gesture::Flick(x, y, end, d) => {
                            phone
                                .swipe(2 * point(x, w), point(y, h), point(end, h), d)
                                .await
                        }
                        Gesture::Type(text) => phone.type_text(&text).await,
                    }
                }
                .await;
                if old != 1 {
                    depth(old)
                        .await
                        .context("无法恢复 WDA 快照深度，先核对手机，勿重复操作")?;
                }
                action
            }
            .await;
            drop(_guard);
            let _ = tx.send(result);
        });
        rx.await?
    }
    pub async fn type_text(&self, text: &str) -> Result<()> {
        self.rpc("/wda/keys", Some(json!({"value":[text]})), true)
            .await?;
        Ok(())
    }
    pub async fn tap(&self, x: u32, y: u32) -> Result<()> {
        self.rpc("/actions",Some(json!({"actions":[{"type":"pointer","id":"touch","parameters":{"pointerType":"touch"},"actions":[
              {"type":"pointerMove","duration":0,"origin":"viewport","x":x,"y":y},
              {"type":"pointerDown","button":0},{"type":"pause","duration":34},{"type":"pointerUp","button":0}
            ]}]})),true)
            .await?;
        Ok(())
    }
    pub async fn sensevoice(&self) -> Result<bool> {
        let enabled = self
            .sense
            .get_or_try_init(|| async {
                let r = self.http.get("http://127.0.0.1:18281/").send().await?;
                Ok::<bool, anyhow::Error>(
                    r.headers()
                        .get("x-sidehand-engine")
                        .is_some_and(|v| v == "sensevoice"),
                )
            })
            .await?;
        Ok(*enabled)
    }
    pub async fn transcribe(&self, wav: Vec<u8>) -> Result<String> {
        ensure!(
            wav.len() >= 44
                && wav.len() <= 512000
                && &wav[0..4] == b"RIFF"
                && &wav[8..12] == b"WAVE",
            "expected short PCM WAV"
        );
        use reqwest::multipart::{Form, Part};
        let request = self.http.post("http://127.0.0.1:18281/inference");
        let request = if self.sensevoice().await? {
            request.header("Content-Type", "audio/wav").body(wav)
        } else {
            request.multipart(
                Form::new()
                    .part("file", Part::bytes(wav).file_name("voice.wav"))
                    .text("response_format", "json")
                    .text("temperature", "0"),
            )
        };
        let resp = request
            .send()
            .await
            .context("local speech server unavailable")?;
        if !resp.status().is_success() {
            bail!("speech server rejected recording")
        }
        let v: Value = resp.json().await?;
        Ok(v["text"]
            .as_str()
            .context("no transcript")?
            .trim()
            .to_owned())
    }
}
