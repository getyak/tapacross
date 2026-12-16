use super::*;
use crate::{
    effect,
    scene::{Row, Scene},
};
use anyhow::bail;
pub(super) struct DraftReceipt {
    token: String,
    bundle: String,
    row: Row,
    body: String,
    prior: usize,
}
impl DraftReceipt {
    fn matches(&self, app: &str, call: &Value) -> bool {
        call["receipt"] == self.token
            && self.bundle == app
            && call["key"] == self.row.key
            && call["arg"] == self.body
    }
}
fn pixel_discussion(page: &Value) -> bool {
    page["ocr"].as_array().is_some_and(|rows| {
        rows.iter().any(|r| {
            let t = r[0].as_str().unwrap_or_default().to_lowercase();
            let y = r[2].as_u64().unwrap_or_default();
            (t.chars().any(|c| c.is_ascii_digit())
                && (t.contains("comments")
                    || t.contains("comment(s)")
                    || t.contains("comment（s）")
                    || t.contains("评论")
                    || t.contains("留言"))
                && (y > 260
                    // A header can also belong to a native list. Require
                    // reply actions grouped with visible row metadata.
                    || page["reply_controls"].as_array().is_some_and(|controls| {
                        controls.iter().any(|p| p[1].as_u64().is_some_and(|control_y| {
                            rows.iter().any(|line| {
                                line[2].as_u64().is_some_and(|v| v.abs_diff(control_y) < 10)
                                && line[0].as_str().is_some_and(|s| s.trim().starts_with(|c:char| c.is_ascii_digit()))
                            })
                        }))
                    }) && !Scene::from_ocr(page, "").has_keyboard()))
                || y > 700
                    && [
                        "add comment",
                        "write a comment",
                        "说点什么",
                        "添加评论",
                        "写下你的评论",
                        "留下评论",
                    ]
                    .iter()
                    .any(|p| t.starts_with(p))
        })
    })
}
impl Engine {
    // Start OCR at speech onset. Only scene classification can skip work.
    // Coordinates for a write must always come from a new observation.
    pub fn prime_scene(self: &Arc<Self>) {
        let e = self.clone();
        tokio::spawn(async move {
            let epoch = e.epoch.load(Ordering::SeqCst);
            let Ok(mut slot) = e.preview_scene.try_lock() else {
                return;
            };
            *slot = None;
            if e.phone.unlocked().await.is_err() {
                return;
            }
            let Ok(id) = e.phone.foreground().await else {
                return;
            };
            let at = Instant::now();
            if let Ok(page) = e.screen(&id).await
                && e.check(epoch).is_ok()
            {
                *slot = Some(Evidence { at, page });
            }
        });
    }
    // A full XCTest tree can starve the USB command queue on a moving
    // video, even after the comment sheet hides the tracked button.
    pub(super) async fn visual_surface(&self, id: &str, op: &str) -> bool {
        let Ok(page) = self.screen(id).await else {
            return false;
        };
        pixel_discussion(&page)
            || crate::transition::feed(&page)
            || matches!(op, "read" | "type" | "keys") && Scene::from_ocr(&page, id).has_keyboard()
    }
    async fn classification(&self, id: &str) -> Result<Value> {
        if let Ok(mut slot) = self.preview_scene.try_lock()
            && let Some(e) = slot.take()
            && e.at.elapsed() < Duration::from_secs(5)
            && e.page["bundle"] == id
        {
            return Ok(e.page);
        }
        self.screen(id).await
    }

    async fn current_scene(&self, epoch: u64, id: &str) -> Result<Scene> {
        self.check(epoch)?;
        ensure!(self.phone.foreground().await? == id, "Page changed");
        let raw = self.phone.tree().await?;
        self.check(epoch)?;
        Scene::from_tree(&raw, id)
    }
    // Pixel-only surfaces may hide the row behind a keyboard. Bind two
    // observations, require an empty recipient placeholder, and draft only.
    async fn visual_reply(
        &self,
        epoch: u64,
        id: &str,
        lock: &std::fs::File,
        initial: Row,
        arg: Option<&str>,
        start: Instant,
    ) -> Result<Value> {
        use crate::phone::Gesture;
        let compose = async {
            let body = match arg {
                Some(s) => s.to_owned(),
                None => self
                    .live
                    .compose(&initial.body)
                    .await
                    .context("Could not generate draft")?,
            };
            ensure!(
                !body.trim().is_empty() && !body.chars().any(char::is_control),
                "Use a single line"
            );
            self.check(epoch)?;
            self.show_draft(epoch, &initial, &body);
            Ok::<_, anyhow::Error>((body, ms(start)))
        };
        let focus = async {
            let fresh = self.screen(id).await?;
            ensure!(pixel_discussion(&fresh), "Comment sheet closed");
            let scene = Scene::from_ocr(&fresh, id);
            ensure!(!scene.has_keyboard(), "Check the existing draft first");
            let row = scene.resolve(&initial.key)?;
            ensure!(
                scene
                    .rows
                    .iter()
                    .filter(|r| r.author == initial.author)
                    .count()
                    == 1,
                "Multiple authors share this name"
            );
            self.check(epoch)?;
            let sent = ms(start);
            self.phone
                .gesture(lock.try_clone()?, id.into(), Gesture::Press(row.x, row.y))
                .await?;
            let pos = tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    self.check(epoch)?;
                    let Ok(page) = self.screen(id).await else {
                        continue;
                    };
                    let scene = Scene::from_ocr(&page, id);
                    if let Some(y) = scene.visual_editor(row) {
                        return Ok::<_, anyhow::Error>(y);
                    }
                }
            })
            .await
            .context("Recipient unverified. Nothing typed.")??;
            Ok::<_, anyhow::Error>((sent, ms(start), pos))
        };
        let (focused, composed) = tokio::join!(focus, compose);
        let (body, compose_ms) = composed?;
        let (sent, editor_ms, y) = focused?;
        if ms(start).saturating_sub(editor_ms) > 45 {
            ensure!(
                Scene::from_ocr(&self.screen(id).await?, id).visual_editor(&initial) == Some(y),
                "Recipient or draft changed"
            );
        }
        self.check(epoch)?;
        self.phone
            .gesture(lock.try_clone()?, id.into(), Gesture::Type(body.clone()))
            .await
            .context("Input state unknown. Do not retry.")?;
        let verified = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                self.check(epoch)?;
                let Ok(page) = self.screen(id).await else {
                    continue;
                };
                if Scene::from_ocr(&page, id).visual_text(y, &body) {
                    return Ok::<_, anyhow::Error>(true);
                }
            }
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false);
        Ok(
            json!({"target":if verified{"Draft verified. Not sent."}else{"Input attempted. Check the draft before continuing. Do not retry."},"sent":false,"verified":verified,"source":"pixels","bundle":id,"key":initial.key,"draft":body,"sent_ms":sent,"editor_ms":editor_ms,"compose_ms":compose_ms,"draft_ms":verified.then(||ms(start))}),
        )
    }
    fn show_draft(&self, epoch: u64, row: &Row, body: &str) {
        let _=self.workspace.display("present",&json!({"op":"draft","title":format!("Reply to {}",row.author),"text":body,"source":"iPhone"}),epoch);
    }
    pub(super) async fn row_action(
        &self,
        epoch: u64,
        id: &str,
        call: &Value,
        ordinal: Option<usize>,
        lock: &std::fs::File,
        start: Instant,
    ) -> Result<Value> {
        ensure!(call["app"] == id, "Check the app again");
        if call["op"] == "submit_reply" {
            let mut guard = self.reply.lock().await;
            let d = guard
                .as_ref()
                .filter(|d| d.matches(id, call))
                .context("Receipt, recipient or text mismatch. Not sent.")?;
            let scene = self.current_scene(epoch, id).await?;
            ensure!(
                scene.editor(&d.row, &d.body),
                "Draft or recipient changed. Not sent."
            );
            let (x, y) = scene.send_button()?;
            ensure!(self.phone.foreground().await? == id, "Foreground changed");
            let claim = effect::Claim::begin(&effect::directory()?, &d.token)?;
            self.check(epoch)?;
            let draft = guard.take().unwrap();
            drop(guard);
            // A failed transport can still have delivered the press. Observe only.
            let _ack = self.phone.tap(x, y).await;
            let verified = tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    let Ok(after) = self.current_scene(epoch, id).await else {
                        return false;
                    };
                    if after.posted(&draft.row, &draft.body, draft.prior) {
                        return true;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap_or(false);
            if verified {
                claim
                    .verified()
                    .context("Reply observed but receipt not saved. Do not resend.")?
            }
            return Ok(
                json!({"target":if verified{"New reply verified"}else{"Delivery unknown. Do not resend."},"verified":verified,"uncertain":!verified,"sent":true,"receipt":draft.token}),
            );
        }
        // Detect a discussion surface from the current frame, not the app name.
        // Avoid a full AX snapshot when an animated background is still playing.
        let page = self
            .classification(id)
            .await
            .context("Reconnect the phone for video")?;
        if pixel_discussion(&page) {
            let vision = Scene::from_ocr(&page, id);
            if call["op"] == "collection" {
                return Ok(
                    json!({"target":"Visible candidates","bundle":id,"rows":vision.listing(),"source":"pixels","verified":false}),
                );
            }
            ensure!(!vision.has_keyboard(), "Check the existing draft first");
            let key = match ordinal {
                Some(n) => &vision.rows.get(n).context("Target not visible")?.key,
                None => call["key"].as_str().context("Missing comment key")?,
            };
            let row = vision.resolve(key)?.clone();
            return self
                .visual_reply(epoch, id, lock, row, call["arg"].as_str(), start)
                .await;
        }
        ensure!(
            !Scene::from_ocr(&page, id).has_keyboard() && !crate::transition::feed(&page),
            "Open comments and dismiss the keyboard. Draft unchanged."
        );
        let scene = self.current_scene(epoch, id).await?;
        if call["op"] == "collection" {
            return Ok(
                json!({"target":"Visible comments","bundle":id,"rows":scene.listing(),"verified":!scene.rows.is_empty()}),
            );
        }
        ensure!(!scene.keyboard, "Check the existing draft first");
        let key = match ordinal {
            Some(n) => &scene.rows.get(n).context("No unique visible row")?.key,
            None => call["key"].as_str().context("Missing comment key")?,
        };
        let row = scene.resolve(key)?.clone();
        let compose = async {
            let text = match call.get("arg").and_then(Value::as_str) {
                Some(s) => s.to_owned(),
                None => self
                    .live
                    .compose(&row.body)
                    .await
                    .context("Incomplete draft")?,
            };
            ensure!(
                !text.trim().is_empty() && !text.chars().any(char::is_control),
                "Use a single line"
            );
            self.check(epoch)?;
            self.show_draft(epoch, &row, &text);
            Ok::<_, anyhow::Error>((text, ms(start)))
        };
        let focus = async {
            // resolve() above uses this operation's fresh tree, never coordinates
            // from a planning turn. Check foreground again before the tap.
            let found = &row;
            ensure!(self.phone.foreground().await? == id, "Foreground changed");
            self.check(epoch)?;
            let dispatch = ms(start);
            self.phone
                .tap(found.x, found.y)
                .await
                .context("Click unconfirmed. Check the phone.")?;
            let opened = tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    let s = self.current_scene(epoch, id).await?;
                    if s.editor(&row, "") {
                        return Ok::<_, anyhow::Error>(s);
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .context("Could not verify recipient and empty field. Nothing entered.")??;
            Ok::<_, anyhow::Error>((dispatch, ms(start), opened))
        };
        let (focused, composed) = tokio::join!(focus, compose);
        let (body, compose_ms) = composed?;
        self.check(epoch)?;

        let (dispatch, editor_ms, opened) = focused?;
        if ms(start).saturating_sub(editor_ms) > 45 {
            let current = self.current_scene(epoch, id).await?;
            ensure!(
                current.editor(&row, ""),
                "Target or draft changed. Nothing entered."
            );
        }
        ensure!(self.phone.foreground().await? == id, "Foreground changed");
        let token = effect::token()?;
        self.check(epoch)?;
        self.phone
            .type_text(&body)
            .await
            .context("Check the phone. Do not type again.")?;

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let after = self.current_scene(epoch, id).await?;

                if after.editor(&row, &body) {
                    return Ok::<_, anyhow::Error>(());
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .context("Input attempted. Draft unverified. Do not retry.")??;
        *self.reply.lock().await = Some(DraftReceipt {
            token: token.clone(),
            bundle: id.into(),
            row: row.clone(),
            body: body.clone(),
            prior: opened.occurrences(&body),
        });
        Ok(
            json!({"target":format!("Draft for  {}  (not sent)",row.author),"verified":true,"bundle":id,"key":row.key,"receipt":token,"draft":body,"sent":false,"sent_ms":dispatch,"scene_ms":dispatch,"editor_ms":editor_ms,"compose_ms":compose_ms,"draft_ms":ms(start)}),
        )
    }
    pub(super) async fn draft_reply(&self, epoch: u64, id: &str, n: usize) -> Result<Value> {
        let start = Instant::now();
        let _busy = self.busy.lock().await;
        let queue = ms(start);
        let _lock = self.phone.lock()?;
        self.check(epoch)?;
        self.phone.unlocked().await?;
        if self.phone.foreground().await? != id {
            bail!("Active app changed")
        }
        let mut result = self
            .row_action(
                epoch,
                id,
                &json!({"op":"reply","app":id}),
                Some(n),
                &_lock,
                start,
            )
            .await?;
        result["queue_ms"] = json!(queue);
        Ok(result)
    }
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires the offline ThreadLab app in front on a dedicated test iPhone"]
async fn thread_lab() -> Result<()> {
    let engine = Engine::attach()?;
    let id = "com.getyak.tapacross.threadlab";
    let apps = engine.catalog.snapshot(&engine.phone, &engine.profiles);
    let reset = json!({"app":id,"op":"tap","arg":"Reset"});
    ensure!(engine.phone.foreground().await? == id, "wrong foreground");
    engine.mobile(0, &reset).await?;
    let route = engine
        .live
        .route("帮我回复第一条评论", &apps, Some(id))
        .await;
    eprintln!("plan {route:?}");
    let rows = engine
        .mobile(0, &json!({"app":id,"op":"collection"}))
        .await?;

    assert_eq!(rows["rows"][0]["author"], "Morgan");
    let r = engine.draft_reply(0, id, 0).await?;
    eprintln!(
        "editor={} compose={} draft={}",
        r["editor_ms"], r["compose_ms"], r["draft_ms"]
    );
    let send = json!({"app":id,"op":"submit_reply","key":r["key"],"arg":r["draft"],"receipt":r["receipt"]});
    let mut wrong = send.clone();
    wrong["arg"] = json!("a different text");
    assert!(engine.mobile(0, &wrong).await.is_err());
    let result = engine.mobile(0, &send).await?;

    assert_eq!(result["verified"], true);
    assert!(engine.mobile(0, &send).await.is_err());
    assert!(matches!(route, Some(crate::live::Plan::Reply(_, 0))));
    let key = rows["rows"][1]["key"].clone();
    engine.mobile(0, &reset).await?;
    engine
        .mobile(0, &json!({"app":id,"op":"tap","arg":"Reorder"}))
        .await?;
    let literal = json!({"app":id,"op":"reply","key":key,"arg":"How cold was it?"});
    let answer = engine.mobile(0, &literal).await?;
    assert!(answer["target"].as_str().unwrap().contains("Jamie"));
    assert_eq!(answer["draft"], literal["arg"]);
    assert!(engine.mobile(0, &literal).await.is_err());
    engine.mobile(0, &reset).await?;
    assert!(engine.mobile(0,&json!({"app":id,"op":"submit_reply","key":key,"arg":literal["arg"],"receipt":answer["receipt"]})).await.is_err());
    Ok(())
}

#[test]
fn top_count_requires_reply_metadata_even_when_the_native_list_grows() {
    let mut page =
        json!({"ocr":[["3 comments",177,160],["Reply",110,260]],"reply_controls":[[110,260]]});
    assert!(!pixel_discussion(&page));
    page["ocr"].as_array_mut().unwrap().extend([
        json!(["Replying to Kai", 230, 874]),
        json!(["My draft", 200, 916]),
        json!(["Send", 900, 920]),
    ]);
    assert!(!pixel_discussion(&page));
    page["ocr"].as_array_mut().unwrap().truncate(2);
    page["ocr"]
        .as_array_mut()
        .unwrap()
        .push(json!(["Reply", 109, 555]));
    page["reply_controls"]
        .as_array_mut()
        .unwrap()
        .push(json!([109, 555]));
    assert!(!pixel_discussion(&page));
    page["ocr"]
        .as_array_mut()
        .unwrap()
        .push(json!(["1h Reply Translate", 400, 760]));
    page["reply_controls"]
        .as_array_mut()
        .unwrap()
        .push(json!([350, 760]));
    assert!(pixel_discussion(&page));
    for (i, k) in "asdfghjkl".chars().enumerate() {
        page["ocr"]
            .as_array_mut()
            .unwrap()
            .push(json!([k.to_string(), i * 95, 810]));
    }
    assert!(!pixel_discussion(&page));
}
