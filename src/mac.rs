use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
    sync::Mutex,
};
struct Worker {
    process: Child,
    output: BufReader<ChildStdout>,
}
impl Worker {
    fn launch() -> Result<Self> {
        let exe = std::env::current_exe()?;
        let embedded = exe.with_file_name("Sidehand");
        let path = if embedded.is_file() {
            embedded
        } else {
            exe.with_file_name("Sidehand.app")
                .join("Contents/MacOS/Sidehand")
        };
        let mut process = Command::new(path)
            .arg("--worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("请先运行 scripts/native.sh")?;
        let output = BufReader::new(process.stdout.take().context("no output")?);
        Ok(Self { process, output })
    }
    async fn request(&mut self, command: &str) -> Result<Value> {
        let mut line = String::new();
        self.process
            .stdin
            .as_mut()
            .context("worker offline")?
            .write_all(format!("{command}\n").as_bytes())
            .await?;
        self.output.read_line(&mut line).await?;
        Ok(serde_json::from_str(&line)?)
    }
}
#[derive(Default)]
pub struct Desktop(Mutex<Option<Worker>>);
impl Desktop {
    pub async fn run(&self, cmd: &str) -> Result<Value> {
        let mut guard = self.0.try_lock().context("Mac 正在执行其他操作")?;
        // Dropping an unfinished request destroys its pipe, so the next turn
        // can never consume a late response or replay the previous action.
        let mut worker = match guard.take() {
            Some(w) => w,
            None => Worker::launch()?,
        };
        let seconds = if cmd.starts_with("ax ") && cmd.contains(r#""surface":"youtube""#) {
            10
        } else {
            5
        };
        let reply = tokio::time::timeout(Duration::from_secs(seconds), worker.request(cmd))
            .await
            .context("Mac 操作超时，请核对前台窗口")??;
        *guard = Some(worker);
        ensure!(
            reply["verified"] == true,
            "{}",
            reply["error"].as_str().unwrap_or("Mac 未确认")
        );
        Ok(reply)
    }
}
