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
            .send_replace(Some(Instant::now() + Duration::from_secs(6)));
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
    timeout(Duration::from_secs(5), async {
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

pub mod panel {
    // Recognize the three apertures in a filled discussion balloon. No device,
    // app package, fixed tap point, template screenshot or user words are needed.
    use crate::frames::{Feed, Frame};
    use jpeg_decoder::{Decoder, PixelFormat};
    use std::time::{Duration, Instant};
    use tokio::sync::watch;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Point {
        pub x: u32,
        pub y: u32,
    }
    impl Point {
        fn agrees(self, other: Self) -> bool {
            self.x.abs_diff(other.x) <= 10 && self.y.abs_diff(other.y) <= 6
        }
    }
    struct Gray {
        w: usize,
        h: usize,
        p: Vec<u8>,
    }
    impl Gray {
        fn decode(jpeg: &[u8]) -> Option<Self> {
            let mut d = Decoder::new(jpeg);
            d.set_max_decoding_buffer_size(48_000_000);
            d.scale(276, 460).ok()?;
            let rgb = d.decode().ok()?;
            let info = d.info()?;
            let (w, h) = (info.width as usize, info.height as usize);
            if w < 180 || h < w || info.pixel_format != PixelFormat::RGB24 {
                return None;
            }
            let p = rgb
                .as_chunks::<3>()
                .0
                .iter()
                .map(|v| ((v[0] as u16 + 2 * v[1] as u16 + v[2] as u16) / 4) as u8)
                .collect();
            Some(Self { w, h, p })
        }

        fn icon(&self) -> Option<Point> {
            let mut hit: Option<Point> = None;
            // Derive icon scale from the spacing of three dark dots enclosed
            // by a bright shell. Require a vertical stack of adjacent controls.
            let min = (self.w / 80).max(3);
            let max = self.w / 32;
            for y in self.h / 6..self.h - self.h / 6 {
                let row = &self.p[y * self.w..(y + 1) * self.w];
                let mut dots = [0usize; 3];
                let mut start = 0;
                for (x, &lum) in row.iter().enumerate() {
                    if lum < 176 {
                        continue;
                    }
                    let width = x - start;
                    let mid = (start + x) / 2;
                    start = x + 1;
                    if !(2..=max).contains(&width) || row[mid] > 155 {
                        continue;
                    }
                    dots.rotate_left(1);
                    dots[2] = mid;
                    let [a, b, c] = dots;
                    let dist = (c - a) / 2;
                    if a == 0
                        || !(min..=max).contains(&dist)
                        || (c - b).abs_diff(b - a) > 1
                        || b < 3 * dist
                        || b + 3 * dist >= self.w
                        || (b > self.w / 4 && b < 3 * self.w / 4)
                        || row[a] > 155
                        || row[b] > 155
                        || row[c] > 155
                    {
                        continue;
                    }
                    let white = |x: usize, y: usize| self.p[y * self.w + x] > 188;
                    if !white((a + b) / 2, y)
                        || !white((b + c) / 2, y)
                        || !white(a - dist / 2, y)
                        || !white(c + dist / 2, y)
                    {
                        continue;
                    }
                    let mut shell = 0;
                    for offset in [dist * 3 / 4, dist] {
                        for yy in [y - offset, y + offset] {
                            for xx in a..=c {
                                shell += usize::from(white(xx, yy))
                            }
                        }
                    }
                    if shell * 10 < 4 * (c - a + 1) * 8 {
                        continue;
                    }
                    let group = |above: bool| {
                        (5 * dist..12 * dist).any(|dy| {
                            let yy = if above { y - dy } else { y + dy };
                            (b - dist..=b + dist).filter(|&xx| white(xx, yy)).count() * 4
                                >= (2 * dist + 1) * 3
                        })
                    };
                    if y < 12 * dist || y + 12 * dist >= self.h || !group(true) || !group(false) {
                        continue;
                    }
                    let point = Point {
                        x: (b * 1000 / self.w) as u32,
                        y: (y * 1000 / self.h) as u32,
                    };
                    if hit.is_some_and(|p| !p.agrees(point)) {
                        return None;
                    }
                    hit = Some(point);
                }
            }
            hit
        }

        // Height of a contiguous, predominantly uniform sheet growing up
        // from the lower edge. This is a transition signal, not proof of content.
        fn sheet(&self) -> u32 {
            let mut best = 0;
            for dark in [true, false] {
                let mut gaps = 0;
                let mut height = 0;
                for (i, row) in self.p.chunks_exact(self.w).rev().enumerate() {
                    let flat = row
                        .iter()
                        .filter(|&&v| if dark { v < 43 } else { v > 225 })
                        .count();
                    if flat * 5 >= self.w * 3 {
                        height = i + 1;
                        gaps = 0;
                    } else {
                        gaps += 1;
                        if gaps > self.h / 30 {
                            break;
                        }
                    }
                }
                best = best.max(height);
            }
            (best * 1000 / self.h) as u32
        }
    }

    #[derive(Clone, Debug)]
    pub struct Sample {
        pub at: Instant,
        pub seq: u64,
        pub sheet: u32,
        pub point: Option<Point>,
        pub size: (usize, usize),
    }
    impl Sample {
        fn from(frame: Frame) -> Option<Self> {
            let g = Gray::decode(&frame.jpeg)?;
            Some(Self {
                seq: frame.seq,
                at: frame.at,
                sheet: g.sheet(),
                point: g.icon(),
                size: (g.w, g.h),
            })
        }
        pub fn matches(&self, other: &Self) -> bool {
            self.size == other.size
                && self
                    .point
                    .zip(other.point)
                    .is_some_and(|(a, b)| a.agrees(b))
        }
    }
    #[derive(Clone)]
    pub struct Tracker(watch::Receiver<Option<Sample>>);
    impl Tracker {
        // No second USB connection or independent lease. A paused preview
        // clears the track and two new frames are required to re-establish it.
        pub fn follow(mut feed: Feed) -> Self {
            let (tx, rx) = watch::channel(None);
            tokio::spawn(async move {
                let mut previous: Option<Sample> = None;
                while feed.rx.changed().await.is_ok() {
                    let f = feed.rx.borrow_and_update().clone();
                    let Some(f) = f else {
                        previous = None;
                        tx.send_replace(None);
                        continue;
                    };
                    let raw = tokio::task::spawn_blocking(move || Sample::from(f))
                        .await
                        .ok()
                        .flatten();
                    let mut tracked = raw.clone();
                    if let Some(s) = tracked.as_mut()
                        && !previous.as_ref().is_some_and(|p| {
                            s.at.duration_since(p.at) < Duration::from_millis(200) && p.matches(s)
                        })
                    {
                        s.point = None;
                    }
                    previous = raw;
                    tx.send_replace(tracked);
                    if tx.is_closed() {
                        break;
                    }
                }
            });
            Self(rx)
        }
        pub fn recent(&self) -> Option<Sample> {
            self.0
                .borrow()
                .clone()
                .filter(|s| s.at.elapsed() < Duration::from_millis(140))
        }
        // Reacquire a temporarily missing track using new frames only.
        // Never extend a stale point's lifetime to survive a stalled stream.
        pub async fn locate(&self) -> Option<Sample> {
            let mut changes = self.0.clone();
            tokio::time::timeout(Duration::from_millis(250), async {
                loop {
                    let current = changes.borrow_and_update().clone();
                    if let Some(s) = current
                        && s.at.elapsed() < Duration::from_millis(140)
                        && s.point.is_some()
                    {
                        return Some(s);
                    }
                    changes.changed().await.ok()?;
                }
            })
            .await
            .ok()
            .flatten()
        }
        pub async fn next(&mut self) -> Option<Sample> {
            self.0.changed().await.ok()?;
            self.0.borrow_and_update().clone()
        }
    }

    // Read the header or composer on the new sheet. A navigation animation
    // or changing background video alone is insufficient evidence.
    pub fn is_discussion(page: &serde_json::Value) -> bool {
        page["verified"] == true
            && page["ocr"].as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    let text = row[0].as_str().unwrap_or_default().trim().to_lowercase();
                    let y = row[2].as_u64().unwrap_or_default();
                    let title = text
                        .split_whitespace()
                        .any(|s| matches!(s, "comments" | "comment"))
                        || text.ends_with("评论")
                        || text.ends_with("則留言");
                    (title && (text.chars().any(|c| c.is_ascii_digit()) || y > 740))
                        || (y > 740
                            && [
                                "add comment",
                                "说点什么",
                                "添加评论",
                                "写下你的评论",
                                "留下评论",
                            ]
                            .iter()
                            .any(|k| text.starts_with(k)))
                })
            })
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[tokio::test]
        async fn waits_for_fresh_evidence_instead_of_extending_old_coordinates() {
            let mut sample = Sample {
                at: Instant::now() - Duration::from_secs(1),
                seq: 1,
                point: Some(Point { x: 221, y: 513 }),
                sheet: 0,
                size: (320, 640),
            };
            let (tx, rx) = watch::channel(Some(sample.clone()));
            let tracker = Tracker(rx);
            let (seen, _) = tokio::join!(tracker.locate(), async {
                tokio::task::yield_now().await;
                sample.at = Instant::now();
                sample.seq = 2;
                tx.send_replace(Some(sample));
            });
            assert_eq!(seen.unwrap().seq, 2);
            tx.send_replace(None);
            drop(tx);
            assert!(tracker.locate().await.is_none());
        }
        #[test]
        fn ignores_flat_and_truncated_frames() {
            assert!(Gray::decode(&[1, 2, 3]).is_none());
            for c in [0, 125, 255] {
                let gray = Gray {
                    w: 270,
                    h: 580,
                    p: vec![c; 270 * 580],
                };
                assert!(gray.icon().is_none());
            }
        }
        #[test]
        fn distinguish_balloon_from_adjacent_controls_and_ambiguous_frames() {
            let mut g = Gray {
                w: 300,
                h: 640,
                p: vec![60; 300 * 640],
            };
            for (x, y) in [(270, 340), (28, 420)] {
                for dy in -10i32..=10 {
                    for dx in -11i32..=11 {
                        if dx * dx + dy * dy < 116
                            && !(dy.abs() <= 1 && [-6, 0, 6].iter().any(|d| (dx - d).abs() <= 1))
                        {
                            g.p[((y + dy) * 300 + x + dx) as usize] = 240;
                        }
                    }
                }
                for dy in [-45, 45] {
                    for dx in -10..=10 {
                        g.p[((y + dy) * 300 + x + dx) as usize] = 240;
                    }
                }
                if x == 270 {
                    let pos = g.icon().unwrap();
                    assert!(pos.x.abs_diff(900) < 5 && pos.y.abs_diff(531) < 5);
                }
            }
            assert!(g.icon().is_none());
        }
        #[test]
        fn screen_change_is_not_confirmation() {
            let page = |s| serde_json::json!({"verified":true,"ocr":[[s,500,320]]});
            assert!(!is_discussion(&page("42 likes")));
            assert!(is_discussion(&page("42 comments")));
            assert!(is_discussion(&page("42 条评论")));
        }
    }
}
