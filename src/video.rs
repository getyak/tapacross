use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::PathBuf, process::Stdio};
use tokio::process::Command;

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn transcript(raw: &[u8]) -> Result<String> {
    let json: Value = serde_json::from_slice(raw)?;
    let mut lines = String::new();
    for e in json["events"].as_array().context("字幕格式不支持")? {
        let Some(segs) = e["segs"].as_array() else {
            continue;
        };
        let words: String = segs.iter().filter_map(|s| s["utf8"].as_str()).collect();
        let text = words.trim();
        if !text.is_empty() {
            let t = e["tStartMs"].as_u64().unwrap_or(0) / 1000;
            lines.push_str(&format!("{}:{:02} {}\n", t / 60, t % 60, text));
        }
    }
    ensure!(!lines.is_empty(), "字幕为空");
    Ok(lines)
}
pub async fn captions(id: &str, language: &str) -> Result<String> {
    ensure!(
        id.len() == 11
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "无效视频 ID"
    );
    ensure!(
        !language.is_empty()
            && language
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "无效字幕语言"
    );
    let mut root = std::env::temp_dir();
    root.push(format!(
        "sidehand-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = Temp(root);
    let local = PathBuf::from(std::env::var_os("HOME").context("HOME")?).join(".local/bin/yt-dlp");
    let binary = if local.exists() {
        local
    } else {
        "yt-dlp".into()
    };
    let ok = Command::new(binary)
        .current_dir(&dir.0)
        .args([
            "--ignore-config",
            "--skip-download",
            "--no-playlist",
            "--write-subs",
            "--write-auto-subs",
            "--sub-langs",
            language,
            "--sub-format",
            "json3",
            "--socket-timeout",
            "10",
            "--retries",
            "0",
            "-o",
            "captions.%(ext)s",
        ])
        .arg(format!("https://www.youtube.com/watch?v={id}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status()
        .await
        .context("需要安装 yt-dlp")?;
    let path = dir.0.join(format!("captions.{language}.json3"));
    ensure!(
        ok.success() && path.is_file(),
        "未取得 {language} 字幕。可换语言，不能只根据标题总结视频"
    );
    transcript(&std::fs::read(path)?)
}
impl crate::engine::Engine {
    pub async fn youtube(&self, args: &Value) -> Result<Value> {
        let mut a = args.clone();
        a["surface"] = json!("youtube");
        let cmd = format!("ax {}", serde_json::to_string(&a)?);
        let mut r = self.desktop.run(&cmd).await?;
        if a["op"] == "captions" {
            let id = r["id"].as_str().context("不是视频页")?.to_owned();
            let lang = a["arg"].as_str().filter(|v| !v.is_empty()).unwrap_or("en");
            let mut cache = self.subtitles.lock().await;
            let hit = cache.as_ref().filter(|(v, l, _)| v == &id && l == lang);
            r["cached"] = json!(hit.is_some());
            let body = match hit {
                Some((_, _, text)) => text.clone(),
                None => captions(&id, lang).await?,
            };
            let now = self
                .desktop
                .run(r#"ax {"surface":"youtube","op":"current"}"#)
                .await?;
            ensure!(now["id"] == id, "视频已切换，本次摘要已取消");
            r["target"] = now["target"].clone();
            *cache = Some((id, lang.to_string(), body.clone()));
            r["transcript"] = Value::String(body);
        }
        Ok(r)
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn reads_timed_captions() {
        assert_eq!(
            super::transcript(
                br#"{"events":[{},{"tStartMs":73500,"segs":[{"utf8":"air "},{"utf8":"flow"}]}]}"#
            )
            .unwrap(),
            "1:13 air flow\n"
        );
        assert!(super::transcript(br#"{"events":[]}"#).is_err());
    }
}
