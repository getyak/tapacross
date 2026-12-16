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
    for e in json["events"]
        .as_array()
        .context("Unsupported caption format")?
    {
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
    ensure!(!lines.is_empty(), "Empty captions");
    Ok(lines)
}
// Request exact and regional human-language tags in one pass. Exclude
// auto-translated tracks such as en-fr and en-en-US.
fn track_selector(lang: &str) -> String {
    if lang.contains('-') {
        return lang.to_owned();
    }
    format!("{lang},{lang}-[A-Z]{{2}}")
}

fn caption_file(dir: &std::path::Path, lang: &str) -> Result<PathBuf> {
    let exact = dir.join(format!("captions.{lang}.json3"));
    if exact.is_file() || lang.contains('-') {
        return Ok(exact);
    }
    let prefix = format!("captions.{lang}-");
    let mut tracks = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let file = item?;
        let name = file.file_name();
        let Some(region) = name
            .to_str()
            .and_then(|s| s.strip_prefix(&prefix))
            .and_then(|s| s.strip_suffix(".json3"))
        else {
            continue;
        };
        if region.len() == 2
            && region.bytes().all(|b| b.is_ascii_uppercase())
            && file.file_type()?.is_file()
        {
            tracks.push(file.path());
        }
    }
    tracks.sort();
    Ok(tracks.into_iter().next().unwrap_or(exact))
}

pub async fn captions(id: &str, language: &str) -> Result<String> {
    ensure!(
        id.len() == 11
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "Invalid video ID"
    );
    ensure!(
        !language.is_empty()
            && language
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "Invalid subtitle language"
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
            &track_selector(language),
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
        .context("Install yt-dlp")?;
    let path = caption_file(&dir.0, language)?;
    ensure!(
        ok.success() && path.is_file(),
        "Could not obtain {language} captions. Try another language. Never summarize from the title alone."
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
            let id = r["id"].as_str().context("No video page")?.to_owned();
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
            ensure!(now["id"] == id, "Video changed. Summary cancelled.");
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
    fn regional_subtitles_match_base_language_only() {
        let tmp = super::Temp(
            std::env::temp_dir().join(format!("tapacross-captions-{}", std::process::id())),
        );
        std::fs::create_dir(&tmp.0).unwrap();
        let add = |name: &str| std::fs::write(tmp.0.join(name), b"sample").unwrap();
        let track = |lang| super::caption_file(&tmp.0, lang).unwrap();
        add("captions.en-en-US.json3");
        add("captions.en-fr.json3");
        assert!(!track("en").exists());
        add("captions.en-US.json3");
        assert!(track("en").ends_with("captions.en-US.json3"));
        assert!(!track("en-GB").exists());
        add("captions.en.json3");
        assert!(track("en").ends_with("captions.en.json3"));
        assert_eq!(super::track_selector("en"), "en,en-[A-Z]{2}");
        assert_eq!(super::track_selector("en-GB"), "en-GB");
    }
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
