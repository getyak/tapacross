use anyhow::{Context, Result, bail, ensure};
use reqwest::Client;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::PathBuf,
    time::Duration,
};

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
            .timeout(Duration::from_secs(6))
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
    pub async fn active(&self) -> Result<(String, String)> {
        let info = self.rpc("/wda/activeAppInfo", None, false).await?;
        let id = info["bundleId"].as_str().context("前台应用未知")?;
        Ok((
            id.to_owned(),
            info["name"].as_str().unwrap_or(id).to_owned(),
        ))
    }
    pub async fn home(&self) -> Result<()> {
        self.rpc("/wda/homescreen", Some(json!({})), false).await?;
        Ok(())
    }
    pub async fn scroll(&self, w: u32, h: u32, down: bool) -> Result<()> {
        let (a, b) = if down {
            (h * 7 / 10, h * 3 / 10)
        } else {
            (h * 3 / 10, h * 7 / 10)
        };
        self.rpc("/actions",Some(json!({"actions":[{"type":"pointer","id":"scroll","parameters":{"pointerType":"touch"},"actions":[
           {"type":"pointerMove","duration":0,"origin":"viewport","x":w/2,"y":a},
           {"type":"pointerDown","button":0},{"type":"pointerMove","origin":"viewport","x":w/2,"y":b,"duration":240},{"type":"pointerUp","button":0}
        ]}]})),true).await?;
        Ok(())
    }
    pub async fn foreground(&self) -> Result<String> {
        self.rpc("/wda/activeAppInfo", None, false).await?["bundleId"]
            .as_str()
            .map(String::from)
            .context("no active app")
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
