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
async fn observing_a_panel_does_not_release_or_replace_a_ticket() {
    let pending = Pending::default();
    let id = "00000000-0000-0000-0000-000000000000";
    let mut rx = pending.begin(id.into()).unwrap();
    pending.signal_panel("old", "wrong");
    pending.signal_panel(id, "show discussion");
    assert_eq!(
        pending.panel_candidate(id).await.as_deref(),
        Some("show discussion")
    );
    assert!(matches!(
        rx.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    assert!(pending.finish(id, false));
    assert!(pending.panel_candidate(id).await.is_none());
    assert!(rx.await.is_err());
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
async fn local_offer_is_revocable_and_never_dispatches_itself() {
    let p = Pending::default();
    let id = "00000000-0000-0000-0000-000000000000";
    let mut rx = p.begin(id.into()).unwrap();
    let mut d = Draft {
        turn: "a".into(),
        text: "open example".into(),
        bundle: "clock".into(),
        profiles: Arc::new(vec![]),
        epoch: 1,
        plan: crate::live::Plan::Home,
    };
    p.remember(id, &d.text);
    p.offer_open(id, &d);
    assert!(
        p.0.lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .open
            .borrow()
            .is_none()
    );
    d.plan = crate::live::Plan::Open("example".into());
    p.offer_open(id, &d);
    assert_eq!(p.open_candidate("a", id).await, Some(d.text));
    assert_eq!(p.open_candidate("other", id).await, None);
    assert!(matches!(
        rx.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    assert!(p.finish(id, false));
    assert!(rx.await.is_err());
    assert!(!p.finish(id, true));
    let _rx = p.begin(id.into()).unwrap();
    let (result, _) = tokio::join!(p.open_candidate("a", id), async { p.cancel() });
    assert_eq!(result, None);
}
#[tokio::test]
async fn single_stream_is_scoped_to_one_turn_and_ticket() {
    use crate::live::Plan;
    let p = Pending::default();
    let key = "00000000-0000-0000-0000-000000000003";
    let rx = p.begin_mode(key.into(), Some("turn".into())).unwrap();
    assert!(p.stream_only(key, "turn"));
    assert!(!p.stream_only("other", "turn"));
    assert!(!p.stream_only(key, "other"));
    assert!(single_stream_plan(&Plan::Open("app".into())));
    assert!(single_stream_plan(&Plan::Comments("app".into())));
    assert!(!single_stream_plan(&Plan::Home));
    assert!(!p.transcript(key, "unreserved".into(), true));
    assert!(p.transcript(key, "final".into(), false));
    assert!(!p.finish(key, true));
    assert_eq!(rx.await.unwrap().unwrap().text, "final");
    let _rx = p.begin(key.into()).unwrap();
    assert!(!p.stream_only(key, "turn"));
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
