use crate::engine::Engine;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;
use std::{sync::Arc, time::Duration};

const ADDR: &str = "127.0.0.1:18280";
async fn guard(req: Request, next: Next) -> Response {
    let head = req.headers();
    let matches = |k: &str, val: &str| head.get(k).is_some_and(|h| h == val);
    if !matches("host", ADDR)
        || (req.uri().path().starts_with("/api/")
            && (!matches("x-velotap", "local") || !matches("origin", "http://127.0.0.1:18280")))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut res = next.run(req).await;
    for (n, v) in [
        ("cache-control", "no-store"),
        ("x-frame-options", "DENY"),
        ("x-content-type-options", "nosniff"),
        (
            "content-security-policy",
            "default-src 'self'; img-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'; object-src 'none'",
        ),
    ] {
        res.headers_mut().insert(n, HeaderValue::from_static(v));
    }
    res
}
#[derive(Deserialize)]
struct Text {
    text: String,
    #[serde(default)]
    early: bool,
}
type App = State<Arc<Engine>>;
async fn live_prepare<const SINGLE: bool>(
    State(e): App,
    Path((turn, id)): Path<(String, String)>,
    b: Bytes,
) -> Response {
    let result = async {
        let rx = e
            .pending
            .begin_mode(id.clone(), SINGLE.then(|| turn.clone()))?;
        let outcome = e.live_audio(turn, &id, b.to_vec(), rx).await;
        e.timing.finish(&id, &outcome);
        e.pending.finish(&id, false);
        outcome
    }
    .await;
    output(result)
}
fn output(r: anyhow::Result<serde_json::Value>) -> Response {
    match r {
        Ok(val) => Json(val).into_response(),
        Err(err) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error":format!("{err}")})),
        )
            .into_response(),
    }
}
async fn frame(State(e): App, headers: axum::http::HeaderMap) -> Response {
    if e.phone.permit().is_err() {
        return StatusCode::LOCKED.into_response();
    }
    e.feed.wake();
    let mut rx = e.feed.rx.clone();
    if let Some(seq) = headers
        .get("x-after-frame")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
    {
        let ready = rx
            .borrow_and_update()
            .as_ref()
            .is_some_and(|f| f.seq != seq);
        if !ready
            && tokio::time::timeout(Duration::from_millis(320), rx.changed())
                .await
                .is_err()
        {
            return StatusCode::NO_CONTENT.into_response();
        }
        if e.phone.permit().is_err() {
            return StatusCode::LOCKED.into_response();
        }
    }
    if let Some(f) = rx
        .borrow_and_update()
        .clone()
        .filter(|f| f.at.elapsed() < Duration::from_millis(350))
    {
        return (
            [
                ("content-type", "image/jpeg"),
                ("x-frame", &f.seq.to_string()),
            ],
            f.jpeg,
        )
            .into_response();
    }
    StatusCode::SERVICE_UNAVAILABLE.into_response()
}
pub async fn serve(e: Arc<Engine>) -> anyhow::Result<()> {
    let router = e.live.clone();
    tokio::spawn(async move { router.warm().await });
    let warm = e.clone();
    tokio::spawn(async move {
        if warm.agent.warm().await.is_err() {
            eprintln!("ChatGPT Warmup incomplete. Reconnecting on the next message.");
        }
    });
    let app=Router::new()
     .route("/",get(||async{Html(include_str!("../static/index.html"))}))
     .route("/app.js",get(||async{([("content-type","text/javascript")],include_str!("../static/app.js"))}))
     .route("/listen.js",get(||async{([("content-type","text/javascript")],include_str!("../static/listen.js"))}))
     .route("/style.css",get(||async{([("content-type","text/css")],include_str!("../static/style.css"))}))
     .route("/api/presentation",post(|State(e):App,Json(t):Json<serde_json::Value>|async move{Json(e.workspace.poll(t["ack"].as_u64().unwrap_or_default()).await)}))
     .route("/api/tools",post(||async{Json(crate::agent::registry())}))
     .route("/api/tool",post(|State(e):App,Json(t):Json<serde_json::Value>|async move{
        let epoch=e.epoch.load(std::sync::atomic::Ordering::SeqCst);
        let r=e.agent.device(&e,epoch,t["name"].as_str().unwrap_or_default(),&t["args"]).await;
        if let Ok(v)=&r && let Some(show)=v["mirror"].as_bool(){e.workspace.emit(json!({"op":if show{"preview"}else{"hide"}}));}
        output(r)
     }))
     .route("/api/frame",post(frame))
     .route("/api/timings",post(|State(e):App|async move{Json(e.timing.snapshot())}))
     .route("/api/timings/{id}",post(|State(e):App,Path(id):Path<String>,Json(t):Json<serde_json::Value>|async move{
        if id.len()!=36 || !id.bytes().all(|b|b.is_ascii_hexdigit()||b==b'-'){return StatusCode::BAD_REQUEST}
        e.timing.audio(&id,t); StatusCode::NO_CONTENT
     }))
     .route("/api/receipts",post(||async{output(crate::effect::unresolved().map(|n|json!({"unresolved":n})))}))
     .route("/api/status",post(|State(e):App|async move{Json(e.agent.status())}))
     .route("/api/reset",post(|State(e):App|async move{e.workspace.cancel();e.stop();e.agent.reset().await;e.last_local.lock().await.take();e.subtitles.lock().await.take();Json(json!({"reset":true}))}))
     .route("/api/desktop",post(|State(e):App|async move{output(e.desktop.run("front").await)}))
     .route("/api/context",post(|State(e):App|async move{output(e.environment().await)}))
     .route("/api/warm/scene",post(|State(e):App|async move{e.prime_scene();StatusCode::NO_CONTENT}))
     .route("/api/warm/context",post(|State(e):App|async move{
         if e.phone.permit().is_ok(){e.feed.wake();}
         StatusCode::NO_CONTENT
     }))
     .route("/api/warm",post(|State(e):App|async move{
         if e.phone.permit().is_ok(){e.feed.wake();}
         let phone=e.phone.clone();
         tokio::spawn(async move{
             if phone.sensevoice().await.unwrap_or(false){
                 let _=phone.http.post("http://127.0.0.1:18281/warm").send().await;
             }
         });
         StatusCode::NO_CONTENT
     }))
     .route("/api/info",post(|State(e):App|async move{
        let cards=e.profiles.iter().filter(|p|!p.tabs.is_empty()).map(|p| json!({"name":p.names[0],"tabs":p.tabs.iter().map(|a|&a[0]).collect::<Vec<_>>()})).collect::<Vec<_>>();
        Json(json!({"service":"sidehand","name":e.profiles[e.selected()].names[0],"profiles":cards,"active":e.selected()}))
     }))
     .route("/api/stop",post(|State(e):App|async move{e.workspace.cancel();Json(json!({"stopped":true,"epoch":e.stop()}))}))
     .route("/api/text",post(|State(e):App,Json(t):Json<Text>|async move{output(e.run(t.text,None).await)}))
     .route("/api/live/preview/{turn}",post(|State(e):App,Path(turn):Path<String>,Json(t):Json<Text>|async move{
        output(e.preview(turn,t.text).await)
     }))
     .route("/api/live/prepare/{turn}/{id}",post(live_prepare::<false>))
     .route("/api/live/single/{turn}/{id}",post(live_prepare::<true>))

     .route("/api/panel/prefix",post(|State(e):App,b:Bytes|async move{
         // The prefix may page in the local recognizer during actual speech.
         // Never forward a fragment to the agent or turn its text into a ticket.
         if b.len() <= 32_000 && e.tracking_controls()
            && e.phone.sensevoice().await.unwrap_or(false) {
             let _ = e.phone.transcribe(b.to_vec()).await;
         }
         StatusCode::NO_CONTENT
     }))
     .route("/api/panel/watch",post(|State(e):App|async move{
        if e.phone.permit().is_err(){return Json(json!({"tracking":false}))}
        e.feed.wake();
        Json(json!({"tracking":e.tracking_controls()}))
     }))
     .route("/api/draft/candidate/{id}",post(|State(e):App,Path(id):Path<String>|async move{
        Json(json!({"ready":e.pending.draft_ready(&id).await}))
     }))
     .route("/api/panel/candidate/{id}",post(|State(e):App,Path(id):Path<String>|async move{
        Json(json!({"candidate": e.pending.panel_candidate(&id).await}))
     }))
     .route("/api/live/open/{turn}/{id}",post(|State(e):App,Path((turn,id)):Path<(String,String)>|async move{
        Json(json!({"candidate":e.pending.open_candidate(&turn,&id).await}))
     }))
     .route("/api/live/agree/{turn}/{id}",post(|State(e):App,Path((turn,id)):Path<(String,String)>,Json(t):Json<Text>|async move{
        Json(json!({"agreed":e.agrees(turn,&id,t.text).await}))
     }))
     .route("/api/live/final/{id}",post(|State(e):App,Path(id):Path<String>,Json(t):Json<Text>|async move{
        Json(json!({"accepted":e.pending.transcript(&id,t.text,t.early)}))
     }))
     .route("/api/prepare/{id}",post(|State(e):App,Path(id):Path<String>,b:Bytes|async move{
        let result=async {
            let rx=e.pending.begin(id.clone())?;
            let outcome=e.process(String::new(),Some(b.to_vec()),Some((&id,rx)),None).await;
            e.timing.finish(&id,&outcome);
            e.pending.finish(&id,false);
            outcome
        }.await;
        output(result)
     }))
     .route("/api/end/{id}",post(|State(e):App,Path(id):Path<String>,b:Bytes|async move{
        Json(json!({"accepted":e.pending.finish(&id,b.as_ref()==b"confirm")}))
     }))
     .route("/api/voice",post(|State(e):App,b:Bytes|async move{output(e.run(String::new(),Some(b.to_vec())).await)}))
     .layer(DefaultBodyLimit::max(32*1024*1024))
     .layer(middleware::from_fn(guard)).with_state(e);
    let address = tokio::net::TcpListener::bind(ADDR).await?;
    eprintln!("Sidehand  http://{ADDR}  ·  Ctrl-C to disconnect");
    axum::serve(address, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
