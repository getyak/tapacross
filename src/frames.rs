// Only keep the newest USB frame. The installed iPhone Use bridge owns USB framing.
use crate::phone::Phone;
use anyhow::{Context, Result, ensure};
use axum::body::Bytes;
use std::{
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::Command,
    sync::watch,
    time::timeout,
};

#[derive(Clone)]
pub struct Frame {
    pub jpeg: Bytes,
    pub at: Instant,
    pub seq: u64,
}
#[derive(Clone)]
pub struct Feed {
    pub rx: watch::Receiver<Option<Frame>>,
    lease: watch::Sender<Option<Instant>>,
}
impl Feed {
    pub fn wake(&self) {
        self.lease
            .send_replace(Some(Instant::now() + Duration::from_secs(3)));
    }
    pub fn sleep(&self) {
        self.lease.send_replace(None);
    }
}
fn live(lease: &watch::Receiver<Option<Instant>>) -> bool {
    lease.borrow().is_some_and(|until| Instant::now() < until)
}

async fn read_one<R: tokio::io::AsyncBufRead + Unpin>(rd: &mut R) -> Result<Bytes> {
    let mut size = None;
    for _ in 0..12 {
        let mut line = String::new();
        ensure!(rd.take(1024).read_line(&mut line).await? > 0, "USB closed");
        if let Some(n) = line.trim().strip_prefix("Content-Length:") {
            size = Some(n.trim().parse::<usize>()?);
        }
        if line.trim().is_empty() && size.is_some() {
            break;
        }
    }
    let size = size.context("no JPEG size")?;
    ensure!((4..=8_000_000).contains(&size), "invalid frame length");
    let mut data = vec![0; size];
    rd.read_exact(&mut data).await?;
    ensure!(
        data.starts_with(&[255, 216]) && data.ends_with(&[255, 217]),
        "truncated frame"
    );
    Ok(data.into())
}

pub fn stream(p: Arc<Phone>) -> Feed {
    let (tx, rx) = watch::channel(None);
    let (lease, mut request) = watch::channel(None);
    tokio::spawn(async move {
        let mut seq = 0;
        while !tx.is_closed() {
            while !live(&request) {
                if request.changed().await.is_err() {
                    return;
                }
            }
            if p.permit().is_ok() {
                let _ = pump(&p, &tx, &mut seq, &request).await;
            }
            tx.send_replace(None);
            if live(&request) {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    });
    Feed { rx, lease }
}

async fn pump(
    p: &Phone,
    tx: &watch::Sender<Option<Frame>>,
    seq: &mut u64,
    lease: &watch::Receiver<Option<Instant>>,
) -> Result<()> {
    let cfg = p.read("config.json")?;
    let mut child = Command::new("node")
        .arg(p.dir.join("runtime/forward/screen-stream.mjs"))
        .arg(cfg["udid"].as_str().context("no configured phone")?)
        .arg(
            cfg["mjpeg_device_port"]
                .as_u64()
                .unwrap_or(9100)
                .to_string(),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut rd = BufReader::new(child.stdout.take().context("no USB feed")?);
    while !tx.is_closed() {
        let jpeg = timeout(Duration::from_secs(3), read_one(&mut rd)).await??;
        if !live(lease) {
            break;
        }
        p.permit()?;
        *seq += 1;
        tx.send_replace(Some(Frame {
            jpeg,
            at: Instant::now(),
            seq: *seq,
        }));
    }
    Ok(())
}
pub async fn fresh(feed: &mut Feed) -> Result<Frame> {
    feed.wake();
    timeout(Duration::from_secs(3), async {
        loop {
            if let Some(f) = feed
                .rx
                .borrow_and_update()
                .as_ref()
                .filter(|f| f.at.elapsed() < Duration::from_millis(350))
            {
                return Ok(f.clone());
            }
            feed.rx.changed().await.context("camera closed")?;
        }
    })
    .await
    .context("no live USB frames")?
}

pub async fn newer(feed: &mut Feed, seq: u64) -> Result<Frame> {
    timeout(Duration::from_millis(250), async {
        loop {
            feed.rx.changed().await.context("preview closed")?;
            let next = feed
                .rx
                .borrow_and_update()
                .clone()
                .context("preview paused")?;
            if next.seq > seq && next.at.elapsed() < Duration::from_millis(150) {
                return Ok(next);
            }
        }
    })
    .await
    .context("no newer frame, tap cancelled")?
}

// A visual signal only. WDA must still confirm the selected tab afterwards.
pub fn highlight(jpeg: &[u8], x: f64, y: f64) -> Option<bool> {
    use jpeg_decoder::{Decoder, PixelFormat};
    let mut decoder = Decoder::new(jpeg);
    decoder.set_max_decoding_buffer_size(48_000_000);
    decoder.scale(290, 480).ok()?;
    let pixels = decoder.decode().ok()?;
    let info = decoder.info()?;
    if info.pixel_format != PixelFormat::RGB24 {
        return None;
    }
    let (w, h) = (info.width as usize, info.height as usize);
    let (cx, cy) = ((x * w as f64) as usize, (y * h as f64) as usize);
    let mut orange = 0;
    let mut count = 0;
    for j in cy.saturating_sub(h / 40)..(cy + h / 40).min(h) {
        for i in cx.saturating_sub(w / 14)..(cx + w / 14).min(w) {
            let k = (j * w + i) * 3;
            let (r, g, b) = (pixels[k] as i32, pixels[k + 1] as i32, pixels[k + 2] as i32);
            if r > 105 && r - g > 26 && g - b > 24 {
                orange += 1
            }
            count += 1;
        }
    }
    Some(count > 0 && orange * 100 > count * 3)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn no_reuse_of_old_frames() {
        let (tx, rx) = watch::channel(None);
        let (lease, _) = watch::channel(None);
        let mut f = Feed { rx, lease };
        let sample = |seq| {
            Some(Frame {
                jpeg: Bytes::new(),
                at: Instant::now(),
                seq,
            })
        };
        tx.send_replace(sample(4));
        let worker = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            tx.send_replace(sample(5));
        });
        assert_eq!(newer(&mut f, 4).await.unwrap().seq, 5);
        worker.await.unwrap();
        assert!(newer(&mut f, 5).await.is_err());
    }
    #[tokio::test]
    async fn framing() {
        let mut rd = &b"\r\n--BoundaryString\r\nContent-Length: 4\r\n\r\n\xff\xd8\xff\xd9"[..];
        assert_eq!(read_one(&mut rd).await.unwrap().len(), 4);
        for data in [
            &b"Content-Length: 99999999\r\n\r\n"[..],
            b"Content-Length: 100\r\n\r\nabc",
            b"Content-Length: 4\r\n\r\nnope",
        ] {
            let mut bad = data;
            assert!(read_one(&mut bad).await.is_err());
        }
    }
}
