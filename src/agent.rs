// One live ChatGPT session per controller. User utterances go to the model
// unchanged; only tool arguments (never the user's prose) are dispatched.
use crate::engine::Engine;
use anyhow::{Context, Result, bail, ensure};
use futures_util::{StreamExt, stream::FuturesUnordered};
use serde_json::{Value, json};
use std::{
    collections::HashMap, path::PathBuf, process::Stdio, sync::atomic::Ordering, time::Instant,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdout, Command},
    sync::{Mutex, watch},
};

const INSTRUCTIONS: &str = include_str!("prompts/agent.md");

pub(crate) fn registry() -> Value {
    let phone = json!({"type":"object","properties":{
    "op":{"type":"string","enum":["show","hide","current","apps","open","collection","reply","submit_reply","read","screen","press","flick","tap","type","keys","swipe","tabs","tab","next","previous","down","up","home"]},
    "x":{"type":"integer","description":"press/flick normalized 0..999, from screen OCR"},
    "y":{"type":"integer","description":"press/flick normalized 0..999 from top"},
    "toY":{"type":"integer","description":"flick destination in normalized units"},
    "receipt":{"type":"string","description":"Opaque identifier returned by a verified draft."},
    "key":{"type":"string","description":"Row key returned by read for a repeated or custom tap target."},
    "arg":{"type":"string","description":"For swipe use up (next video), down, panelUp (more comments), panelDown. legacy app name for open (prefer app); tab name for tab; unique label or distinctive substring for tap; literal input for type"},
    "app":{"type":"string","description":"For open, pass the exact installed display name or bundle ID here. For tab, set clock or App Store to navigate there directly. For tap/type/swipe give current bundle or app name."}
 },"required":["op"],"additionalProperties":false});
    let mac = json!({"type":"object","properties":{
   "op":{"type":"string","enum":["front","open","read","page","click","type","screen","clickPoint","typeText","pressKey","browserNext","browserPrevious","pageDown","pageUp","draft","downloads","hideCalculator"]},
   "arg":{"type":"string","description":"Installed .app name for open; literal text for type, typeText or draft; exact observed control label for click; \"x,y\" (0..1000, top-left) from OCR for clickPoint; key name for pressKey (return, escape, tab, space, down, up, left, right, backspace)."},
   "app":{"type":"string","description":"For open, installed Mac application name. For click, type, clickPoint, typeText and pressKey, foreground bundle from read"}
 },"required":["op"],"additionalProperties":false});
    let web = json!({"type":"object","properties":{
    "op":{"type":"string","enum":["open","tabs","switch","read","click","fill","press","back","down","up"]},
    "arg":{"type":"string","description":"URL for open, tab id for switch, accessible name for click or fill, key for press"},
    "role":{"type":"string","description":"Role from the browser snapshot for click or fill"},
    "text":{"type":"string","description":"Value for fill"}
 },"required":["op"],"additionalProperties":false});
    let string = json!({"type":"string"});
    let mark = json!({"type":"object","properties":{
        "id":string,"kind":{"type":"string","enum":["box","highlight","circle","ellipse","line","arrow","stroke","step","label","card","text","pen","marker","answer","erase","clear"]},
        "points":{"type":"array","items":{"type":"number"}},"color":string,"width":{"type":"number"},"text":string,"straight":{"type":"boolean"},"speed":{"type":"number"},"keep":{"type":"boolean"},"icon":string
    },"required":["kind"],"additionalProperties":false});
    let display = json!({"type":"object","properties":{
        "op":{"type":"string","enum":["read","draft","annotate","update","focus","preview","choice","board","hide","dismiss","clear","mode"]},
        "target":{"type":"string","enum":["mac","phone","board"]},"quiet":{"type":"boolean"},"id":string,"title":string,"text":string,"source":string,"anchor":string,"choices":{"type":"array","items":string},"marks":{"type":"array","items":mark}
    },"required":["op"],"additionalProperties":false});
    let mut draw = display.clone();
    draw["required"] = json!(["marks"]);
    draw["properties"].as_object_mut().unwrap().remove("op");
    let find = json!({"type":"object","properties":{"device":{"type":"string","enum":["computer","iphone","browser"]},"query":string,"op":{"type":"string","enum":["front","current","screen","page","read"]}},"required":["device"],"additionalProperties":false});
    json!([
       {"type":"function","name":"present","description":"Mac reading panel. Show a note draft, reading, choices, board, preview, focus (highlight phone via marks) or a margin annotation on a unique Mac text anchor. Reuse id to update. Use mode with quiet to silence automatic presentation. No writes to disk.","inputSchema":display},
       {"type":"function","name":"draw","description":"Draw on Mac, phone mirror or board. Top-left normalized 0..1000, flat pairs: corners or endpoints, label origin, or pen samples. Same mark id replaces. erase by id. icon is SF Symbol.","inputSchema":draw},
       {"type":"function","name":"say","description":"Show brief progress without opening windows.","inputSchema":{"type":"object","properties":{"text":string},"required":["text"],"additionalProperties":false}},
       {"type":"function","name":"task","description":"Delegate a self-contained goal, inspect status, add instructions, stop or resume by id. Do not repeat an uncertain write.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["delegate","status","add","stop","resume"]},"text":string,"id":string},"required":["op"],"additionalProperties":false}},
       {"type":"function","name":"find","description":"Look up visible text. Returns current evidence and literal match.","inputSchema":find},
       {"type":"function","name":"check","description":"Re-observe to check a literal query after an action. A match only verifies visibility.","inputSchema":find},
       {"type":"function","name":"act","description":"Plan device actions. By default depend on the preceding action. Set after to [] for independent actions or an array of earlier zero-based indices. Dependencies must verify first.","inputSchema":{"type":"object","properties":{"steps":{"type":"array","items":{"type":"object","properties":{"iphone":phone,"computer":mac,"browser":web,"after":{"type":"array","items":{"type":"integer"}}},"additionalProperties":false}}},"required":["steps"],"additionalProperties":false}},
       {"type":"function","name":"youtube","description":"Use the existing Mac browser window for YouTube. open homepage, search keywords, videos lists selectable links, watch opens a listed id in the same browser, current checks video, captions reads timestamped subtitles and shows your final summary in a sidebar, comments scrolls then reads the page. Read captions from the selected watch page.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["open","search","videos","watch","current","captions","comments"]},"arg":{"type":"string","description":"query for search, listed video ID for watch, optional language code for captions (en by default)"}},"required":["op"],"additionalProperties":false}},
       {"type":"function","name":"iphone","description":"USB iPhone. Open via {op:open,app:installed name or bundle ID}. apps lists names and corresponding bundle_ids. If lookup fails, use the exact installed name before reporting failure. show opens its live mirror and checks the screen. current reads app and selected tab. read returns live [key,role,label,x,y] in device points or OCR. screen gives local OCR [text,x,y] normalized 0..1000. Use press/flick ONLY with normalized coordinates from screen and current app. swipe up goes to next video. Gestures return after.ocr. Count each successful dispatch once. Do not repeat gestures to verify. Use collection for visible rows. For replies prefer reply with a fresh row key and app. Omit arg to compose locally or supply literal text. It fills a draft only. Use submit_reply only when authorized with the returned receipt, same app, target key and exact verified draft as arg. After any uncertain result never replay through another tool. Missing UI labels? use screen. tabs lists navigation. tab directly selects a tab. down/up scroll.","inputSchema":phone},
       {"type":"function","name":"computer","description":"Mac foreground, applications and accessibility controls. page reads the actual current browser tab the user is looking at, including its body text. read finds controls, click presses a named control, type inserts text into focus. If read returns controls_empty, its ocr field lists [text,x,y] centres (top-left 0..1000) from a window screenshot; use clickPoint with arg \"x,y\", typeText for focused text, and pressKey after checking fresh OCR. screen captures and OCRs the front window explicitly. This is the expected path for WeChat / apps without an Accessibility tree. Operate existing front browser tabs via browserNext/browserPrevious.","inputSchema":mac},
       {"type":"function","name":"browser","description":"Dedicated persistent Chrome workspace only. Use computer.page for the user’s current browser tab. Open public pages, read their accessibility tree, follow links, fill forms and use tabs.","inputSchema":web},
       {"type":"function","name":"pause_listening","description":"Stop the current voice session when the user asks to turn off listening. Not for stopping actions on a device.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
       {"type":"function","name":"together","description":"Perform independent computer and iPhone actions concurrently and return both results.","inputSchema":{"type":"object","properties":{"computer":mac,"iphone":phone},"required":["computer","iphone"],"additionalProperties":false}}
    ])
}

struct Pipe {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
}
impl Pipe {
    fn spawn(c: &mut Command) -> Result<Self> {
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let lines = BufReader::new(child.stdout.take().context("No output")?).lines();
        Ok(Self { child, lines })
    }
    async fn send(&mut self, data: Value) -> Result<()> {
        let mut buf = serde_json::to_vec(&data)?;
        buf.push(b'\n');
        self.child
            .stdin
            .as_mut()
            .context("Session closed")?
            .write_all(&buf)
            .await?;
        Ok(())
    }
    async fn next(&mut self) -> Result<Value> {
        let line = self
            .lines
            .next_line()
            .await?
            .context("Agent disconnected")?;
        Ok(serde_json::from_str(&line)?)
    }
}
fn home() -> Result<PathBuf> {
    Ok(PathBuf::from(std::env::var_os("HOME").context("HOME")?))
}
fn model() -> String {
    std::env::var("SIDEHAND_MODEL").unwrap_or_else(|_| "gpt-6.1-terra".into())
}
fn tier() -> String {
    std::env::var("SIDEHAND_TIER").unwrap_or_else(|_| "priority".into())
}
struct Chat {
    pipe: Pipe,
    id: u64,
    thread: String,
    model: String,
}
impl Chat {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        self.pipe
            .send(json!({"id":self.id,"method":method,"params":params}))
            .await?;
        loop {
            let v = self.pipe.next().await?;
            if v.get("method").is_some() && v.get("id").is_some() {
                self.reject(&v).await?;
                continue;
            }
            if v["id"] == self.id {
                if v.get("error").is_some() {
                    bail!(
                        "ChatGPT {} failed · {}",
                        method,
                        v["error"]["message"].as_str().unwrap_or("Check sign-in")
                    )
                }
                return Ok(v["result"].clone());
            }
        }
    }
    async fn reject(&mut self, v: &Value) -> Result<()> {
        self.pipe.send(json!({"id":v["id"],"error":{"code":-32601,"message":"No active Sidehand tool call"}})).await
    }
    async fn open() -> Result<Self> {
        let dir = home()?.join(".cache/sidehand/session");
        std::fs::create_dir_all(&dir)?;
        let local = home()?.join(".local/bin/codex");
        let mut cmd = Command::new(if local.exists() {
            local
        } else {
            PathBuf::from("codex")
        });
        cmd.current_dir(&dir).args([
            "app-server",
            "--stdio",
            "-c",
            "mcp_servers={}",
            "--disable",
            "apps",
            "--disable",
            "plugins",
            "--disable",
            "multi_agent",
            "-c",
            "web_search=\"disabled\"",
        ]);
        // Config tables merge. An empty mcp_servers table by itself still
        // starts the user's IDE, plugin and database bridges on every launch.
        let config = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or(home()?.join(".codex"))
            .join("config.toml");
        if let Ok(text) = std::fs::read_to_string(config) {
            for line in text.lines() {
                if let Some(key) = line
                    .trim()
                    .strip_prefix("[mcp_servers.")
                    .and_then(|k| k.strip_suffix(']'))
                    && !key.is_empty()
                    && key
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
                {
                    cmd.arg("-c")
                        .arg(format!("mcp_servers.{key}.enabled=false"));
                }
            }
        }
        cmd.args([
            "-c",
            "features.skip_host_skill_discovery=true",
            "-c",
            "model_reasoning_effort=\"low\"",
        ]);
        let mut c = Self {
            pipe: Pipe::spawn(&mut cmd)
                .context("Install Codex and sign in with ChatGPT to continue")?,
            id: 0,
            thread: String::new(),
            model: model(),
        };
        c.request("initialize",json!({"clientInfo":{"name":"sidehand","title":"TapAcross","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}})).await?;
        c.pipe.send(json!({"method":"initialized"})).await?;
        let start=c.request("thread/start",json!({"ephemeral":true,"environments":[],"model":c.model,"serviceTier":tier(),"approvalPolicy":"never","sandbox":"read-only","baseInstructions":INSTRUCTIONS,"dynamicTools":registry()})).await?;
        c.thread = start["thread"]["id"].as_str().context("No session")?.into();
        c.model = start["model"].as_str().context("No model")?.into();
        Ok(c)
    }
    async fn begin(&mut self, input: &str) -> Result<String> {
        let v=self.request("turn/start",json!({"threadId":self.thread,"input":[{"type":"text","text":input}],"effort":"low","serviceTier":tier()})).await?;
        Ok(v["turn"]["id"].as_str().context("Missing turn ID")?.into())
    }
    async fn cancel(&mut self, id: &str) -> Result<()> {
        self.id += 1;
        self.pipe.send(json!({"id":self.id,"method":"turn/interrupt","params":{"threadId":self.thread,"turnId":id}})).await
    }
}
pub struct Agent {
    chat: Mutex<Option<Chat>>,
    browser: Mutex<Option<Pipe>>,
    focus: Mutex<()>,
    stop: watch::Sender<u64>,
    state: watch::Sender<Value>,
}
impl Default for Agent {
    fn default() -> Self {
        Self {
            chat: Mutex::new(None),
            browser: Mutex::new(None),
            focus: Mutex::new(()),
            stop: watch::channel(0).0,
            state: watch::channel(json!({"phase":"idle","model":model()})).0,
        }
    }
}
impl Agent {
    pub(crate) fn cancellation(&self) -> watch::Receiver<u64> {
        self.stop.subscribe()
    }
    pub fn interrupt(&self, epoch: u64) {
        self.stop.send_if_modified(|n| {
            if *n < epoch {
                *n = epoch;
                true
            } else {
                false
            }
        });
        self.progress(epoch, "idle", "", None);
    }
    pub fn status(&self) -> Value {
        self.state.borrow().clone()
    }
    pub(crate) fn progress(&self, epoch: u64, phase: &str, message: &str, mirror: Option<bool>) {
        if *self.stop.borrow() == epoch {
            self.state.send_replace(json!({"epoch":epoch,"phase":phase,"message":message,"mirror":mirror,"model":model()}));
        }
    }
    pub(crate) fn switching(&self, epoch: u64, message: &str) {
        if *self.stop.borrow() == epoch {
            self.state.send_if_modified(|status| {
                if status["phase"] != "acting" || status["epoch"] != epoch {
                    return false;
                }
                status["message"] = json!(message);
                true
            });
        }
    }
    pub(crate) fn local_progress(
        &self,
        epoch: u64,
        phase: &str,
        message: &str,
        mirror: Option<bool>,
    ) {
        if *self.stop.borrow() == epoch {
            self.state.send_replace(json!({"epoch":epoch,"phase":phase,"message":message,"mirror":mirror,"model":crate::live::MODEL}));
        }
    }
    pub async fn warm(&self) -> Result<()> {
        let mut slot = self.chat.lock().await;
        if slot.is_some() || *self.stop.borrow() != 0 {
            return Ok(());
        }
        self.progress(0, "loading", "Connecting to ChatGPT", None);
        // Prepare the process and thread only. A synthetic model turn here used
        // to hold the chat lock for the entire first generation.
        *slot = Some(Chat::open().await?);
        self.progress(0, "ready", "Ready", None);
        Ok(())
    }
    pub async fn reset(&self) {
        self.chat.lock().await.take();
    }
    async fn web(&self, args: &Value) -> Result<Value> {
        let mut slot = self.browser.lock().await;
        let mut worker = if let Some(pipe) = slot.take() {
            pipe
        } else {
            let mut cmd = Command::new("node");
            cmd.arg("-e")
                .arg(include_str!("../scripts/browser.cjs"))
                .current_dir(home()?.join(".cache/sidehand"));
            Pipe::spawn(&mut cmd)?
        };
        worker.send(args.clone()).await?;
        let r = worker.next().await?;
        *slot = Some(worker);
        ensure!(
            r.get("error").is_none(),
            "{}",
            r["error"].as_str().unwrap_or("Browser tool failed")
        );
        Ok(r)
    }
    pub(crate) async fn device(
        &self,
        e: &Engine,
        epoch: u64,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        ensure!(e.epoch.load(Ordering::SeqCst) == epoch, "Cancelled");
        // Real foreground input shares a keyboard. Dedicated headless browser
        // requests use their own serialized worker. USB has its own lock.
        let _focus = if matches!(name, "computer" | "youtube" | "together") && !is_read(name, args)
        {
            let guard = self.focus.lock().await;
            ensure!(e.epoch.load(Ordering::SeqCst) == epoch, "Cancelled");
            Some(guard)
        } else {
            None
        };
        match name {
            "task" => e.workspace.task(args),
            "say" | "draw" | "present" => e.workspace.display(name, args, epoch),
            "find" | "check" => {
                let device = args["device"].as_str().context("Missing device")?;
                ensure!(
                    matches!(device, "computer" | "iphone" | "browser"),
                    "Invalid device"
                );
                let op = args["op"].as_str().unwrap_or("read");
                ensure!(
                    matches!(op, "front" | "page" | "screen" | "read" | "current"),
                    "Read-only operation required"
                );
                let data = Box::pin(self.device(e, epoch, device, &json!({"op":op}))).await?;
                let matched = args["query"]
                    .as_str()
                    .filter(|q| !q.is_empty())
                    .map(|q| matches_text(&data, &q.to_lowercase()));
                Ok(
                    json!({"target":"Current observation","evidence":data,"matched":matched,"verified":matched==Some(true)}),
                )
            }
            "act" => {
                let steps = args["steps"].as_array().context("Missing steps")?;
                let graph = dependencies(steps)?;
                let mut launched = vec![false; steps.len()];
                let mut results = vec![Value::Null; steps.len()];
                let mut tasks = FuturesUnordered::new();
                let mut remaining = steps.len();
                while remaining > 0 {
                    for (i, (device, call, requires)) in graph.iter().enumerate() {
                        if launched[i] || requires.iter().any(|&k| results[k].is_null()) {
                            continue;
                        }
                        launched[i] = true;
                        if requires.iter().any(|&k| results[k]["verified"] != true) {
                            results[i] = json!({"verified":false,"skipped":"dependency"});
                            remaining -= 1;
                            continue;
                        }
                        tasks.push(async move {
                            (
                                i,
                                outcome(Box::pin(self.device(e, epoch, device, call)).await),
                            )
                        });
                    }
                    if let Some((i, result)) = tasks.next().await {
                        results[i] = result;
                        remaining -= 1;
                    }
                }
                Ok(
                    json!({"target":"Device actions","steps":results,"verified":results.iter().all(|r|r["verified"]==true),"mirror":results.iter().rev().find_map(|r|r["mirror"].as_bool())}),
                )
            }
            "pause_listening" => {
                Ok(json!({"target":"Requested voice stop","stopped":true,"verified":false}))
            }
            "computer" => e.computer(args).await,
            "iphone" if args["op"] == "hide" => {
                Ok(json!({"mirror":false,"target":"Hide mirror","verified":true}))
            }
            "iphone" => e.mobile(epoch, args).await,
            "youtube" => e.youtube(args).await,
            "browser" => self.web(args).await,
            "together" => {
                let (mac, phone) = tokio::join!(
                    e.computer(&args["computer"]),
                    e.mobile(epoch, &args["iphone"])
                );
                let (mac, phone) = (outcome(mac), outcome(phone));
                Ok(
                    json!({"verified":mac["verified"]==true&&phone["verified"]==true,"target":format!("{} · {}",label(&mac),label(&phone)),"mirror":phone["mirror"],"computer":mac,"iphone":phone}),
                )
            }
            _ => bail!("Unknown tool"),
        }
    }
    pub async fn turn(&self, e: &Engine, epoch: u64, q: &str, state: Value) -> Result<Value> {
        self.progress(epoch, "thinking", "Thinking", None);
        let mut cancel = self.stop.subscribe();
        let mut slot = self.chat.lock().await;
        ensure!(*cancel.borrow_and_update() == epoch, "Superseded");
        let mut c = match slot.take() {
            Some(c) => c,
            None => Chat::open().await?,
        };
        let start = Instant::now();
        let id = c
            .begin(&format!(
                "Device context (observations only) {state}\nUser request: {q}"
            ))
            .await?;
        let mut calls = HashMap::<String, Value>::new();
        // Pending reads share a result until a mutation barrier. Writes only
        // share by call ID. Dropping this set cancels all uncommitted work.
        let mut running = FuturesUnordered::new();
        let mut barrier = 0u64;
        let mut pending = HashMap::<String, Vec<(String, Value)>>::new();
        let mut owners = HashMap::<String, String>::new();
        let mut records = vec![];
        let mut answer = String::new();
        let mut mirror = None;
        let mut stopped = false;
        let mut presented = false;
        let mut sidebar = Value::Null;
        loop {
            if *cancel.borrow() != epoch {
                c.cancel(&id).await?;
                *slot = Some(c);
                return Ok(json!({"superseded":true,"target":"Previous request interrupted"}));
            }
            let v = tokio::select! {biased;
                _=cancel.changed()=>continue,
                Some(Completed{group,tool,args,first,result:r})=running.next(), if !running.is_empty()=>{
                    let elapsed=start.elapsed().as_millis();
                    presented |= matches!(tool.as_str(),"present"|"draw") && r["queued"].is_number();
                    stopped |= r["stopped"]==true;
                    if tool=="youtube" && r["transcript"].is_string(){sidebar=json!({"title":r["target"],"id":r["id"],"language":args["arg"]});}
                    if let Some(show)=r["mirror"].as_bool(){mirror=Some(show)}
                    let desc=label(&r);
                    self.progress(epoch,"observed",&desc,mirror);
                    let mut record=json!({"tool":tool,"op":args["op"],"target":desc,"verified":r["verified"]==true,"first_ms":first,"dispatch_ms":r["dispatch_ms"],"result_ms":elapsed});
                    if args["op"]=="open" && matches!(tool.as_str(),"iphone"|"computer") {
                        record["app"]=json!(crate::apps::fields(&args).next());
                        record["bundle"]=r["bundle"].clone();
                    }
                    records.push(record);
                    let result=json!({"success":r.get("error").is_none(),"contentItems":[{"type":"inputText","text":r.to_string()}]});
                    for (key,rpc) in pending.remove(&group).unwrap_or_default(){
                        owners.remove(&key);
                        calls.insert(key,result.clone());
                        c.pipe.send(json!({"id":rpc,"result":result})).await?;
                    }
                    continue
                },
                msg=c.pipe.next()=>msg?,
            };
            let p = &v["params"];
            match v["method"].as_str().unwrap_or_default() {
                "item/tool/call" if p["turnId"] == id && p["threadId"] == c.thread => {
                    let key = p["callId"]
                        .as_str()
                        .context("Missing tool call ID")?
                        .to_owned();
                    if let Some(prev) = calls.get(&key) {
                        c.pipe.send(json!({"id":v["id"],"result":prev})).await?;
                        continue;
                    }
                    let tool = p["tool"].as_str().unwrap_or_default().to_owned();
                    let args = p["arguments"].clone();
                    let group = owners
                        .entry(key.clone())
                        .or_insert_with(|| group_key(&mut barrier, &key, &tool, &args))
                        .clone();
                    let waiters = pending.entry(group.clone()).or_default();
                    waiters.push((key, v["id"].clone()));
                    if waiters.len() > 1 {
                        continue;
                    }
                    let first = start.elapsed().as_millis();
                    self.progress(
                        epoch,
                        "acting",
                        match tool.as_str() {
                            "iphone" => "Using iPhone",
                            "browser" => "Using browser",
                            "computer" => "Using Mac",
                            _ => "Working",
                        },
                        mirror,
                    );
                    running.push(async move {
                        let result = outcome(self.device(e, epoch, &tool, &args).await);
                        Completed {
                            group,
                            tool,
                            args,
                            first,
                            result,
                        }
                    });
                }
                "item/agentMessage/delta" if p["turnId"] == id => {
                    if let Some(delta) = p["delta"].as_str() {
                        answer.push_str(delta);
                        self.progress(epoch, "responding", &answer, mirror);
                    }
                }
                "item/completed" if p["turnId"] == id && p["item"]["type"] == "agentMessage" => {
                    answer = p["item"]["text"].as_str().unwrap_or_default().to_string();
                }
                "turn/completed" if p["turn"]["id"] == id => {
                    if p["turn"]["status"] != "completed" {
                        let message = p["turn"]["error"]["message"]
                            .as_str()
                            .unwrap_or("Model disconnected");
                        bail!("ChatGPT · {message}. Check completed actions")
                    }
                    break;
                }
                _ if v.get("id").is_some() && v.get("method").is_some() => c.reject(&v).await?,
                _ => (),
            }
        }
        let actual = c.model.clone();
        *slot = Some(c);
        let verified = !records.is_empty() && records.iter().all(|r| r["verified"] == true);
        if answer.is_empty() {
            answer = records
                .last()
                .map(label)
                .unwrap_or_else(|| "No response".into());
        }
        self.progress(epoch, "done", &answer, mirror);
        Ok(
            json!({"target":answer,"answer":answer,"verified":verified,"model":actual,"stopped":stopped,"presented":presented,"sidebar":sidebar,"mirror":mirror,"events":records,"agent_ms":start.elapsed().as_millis()}),
        )
    }
}
type Step<'a> = (&'a str, &'a Value, Vec<usize>);
// Validate the entire graph before starting any action. Backward indices
// make cycles impossible. Missing edges preserve ordered legacy batches.
fn dependencies(steps: &[Value]) -> Result<Vec<Step<'_>>> {
    ensure!(!steps.is_empty(), "No action");
    steps
        .iter()
        .enumerate()
        .map(|(i, step)| {
            let obj = step.as_object().context("Action required")?;
            let mut calls = obj.iter().filter(|(k, _)| k.as_str() != "after");
            let (device, call) = calls.next().context("Missing device")?;
            ensure!(
                calls.next().is_none()
                    && matches!(device.as_str(), "computer" | "iphone" | "browser")
                    && call["op"].is_string(),
                "Choose one device and action per step"
            );
            let mut deps = vec![];
            if let Some(after) = obj.get("after") {
                for d in after.as_array().context("after must be an array")? {
                    let n = d.as_u64().context("Dependencies must be indices")?;
                    ensure!(n < i as u64, "Dependencies must refer to earlier steps");
                    deps.push(n as usize);
                }
            } else if i > 0 {
                deps.push(i - 1)
            }
            Ok((device.as_str(), call, deps))
        })
        .collect()
}
#[test]
fn ordered_or_explicit_dependencies() {
    let v = json!([{"iphone":{"op":"current"}},{"computer":{"op":"front"},"after":[]},{"browser":{"op":"read"},"after":[0,1]},{"iphone":{"op":"read"}}]);
    let g = dependencies(v.as_array().unwrap()).unwrap();
    assert!(g[1].2.is_empty());
    assert_eq!(g[2].2, [0, 1]);
    assert_eq!(g[3].2, [2]);
    assert!(dependencies(&[json!({"iphone":{"op":"read"},"after":[0]})]).is_err());
}
struct Completed {
    group: String,
    tool: String,
    args: Value,
    first: u128,
    result: Value,
}
fn is_read(tool: &str, args: &Value) -> bool {
    matches!(
        (tool, args["op"].as_str().unwrap_or_default()),
        ("computer", "front" | "page" | "read")
            | (
                "iphone",
                "read" | "screen" | "apps" | "current" | "collection"
            )
            | ("browser", "read" | "tabs")
            | ("youtube", "current" | "captions")
            | ("check" | "find", _)
    )
}
fn group_key(barrier: &mut u64, id: &str, tool: &str, args: &Value) -> String {
    if is_read(tool, args) {
        format!("read:{barrier}:{tool}:{args}")
    } else {
        *barrier += 1;
        format!("write:{id}")
    }
}
#[test]
fn read_coalescing_ends_at_a_write() {
    let mut b = 0;
    let r = json!({"op":"screen"});
    let a = group_key(&mut b, "1", "iphone", &r);
    assert_eq!(a, group_key(&mut b, "2", "iphone", &r));
    group_key(&mut b, "3", "iphone", &json!({"op":"tap"}));
    assert_ne!(a, group_key(&mut b, "4", "iphone", &r));
}
fn matches_text(value: &Value, query: &str) -> bool {
    match value {
        Value::String(s) => s.to_lowercase().contains(query),
        Value::Array(a) => a.iter().any(|v| matches_text(v, query)),
        Value::Object(o) => o.iter().any(|(k, v)| {
            !matches!(k.as_str(), "target" | "bundle" | "error") && matches_text(v, query)
        }),
        _ => false,
    }
}
fn outcome(v: Result<Value>) -> Value {
    v.unwrap_or_else(|err| json!({"error":err.to_string(),"verified":false}))
}
fn label(v: &Value) -> String {
    ["target", "opened", "error"]
        .iter()
        .find_map(|k| v[k].as_str())
        .unwrap_or("Receipt received")
        .into()
}
impl Engine {
    async fn computer(&self, args: &Value) -> Result<Value> {
        let arg = args["arg"].as_str().unwrap_or_default();
        let op = args["op"].as_str().context("Missing Mac operation")?;
        let cmd = match op {
            "front" | "browserNext" | "browserPrevious" | "pageDown" | "pageUp" | "downloads"
            | "hideCalculator" => op.into(),
            "draft" => format!("draft {}", serde_json::to_string(arg)?),
            "open" => {
                let mut supplied = crate::apps::fields(args);
                let arg = supplied.next().context("Missing Mac app name")?;
                ensure!(
                    !arg.is_empty() && !arg.contains(['\n', '\r', '/']),
                    "Invalid app name"
                );
                let name = arg.to_lowercase().replace(' ', "");
                ensure!(
                    supplied.all(|other| other.to_lowercase().replace(' ', "") == name),
                    "Conflicting targets. No app opened."
                );
                match name.as_str() {
                    "calculator" | "finder" | "chrome" | "safari" | "clock" | "textedit" => name,
                    "appstore" => "store".into(),
                    _ => format!("launch {name}"),
                }
            }
            "read" | "page" | "click" | "type" | "screen" | "clickPoint" | "typeText" | "pressKey" => {
                format!("ax {}", serde_json::to_string(args)?)
            }
            _ => bail!("Unknown Mac tool"),
        };
        self.desktop.run(&cmd).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calls_are_structured_and_cover_devices() {
        let tools = registry();
        for name in [
            "computer",
            "youtube",
            "browser",
            "iphone",
            "together",
            "pause_listening",
            "act",
            "find",
            "check",
            "say",
            "draw",
            "present",
            "task",
        ] {
            assert!(tools.as_array().unwrap().iter().any(|t| t["name"] == name
                && t["type"] == "function"
                && t["inputSchema"]["additionalProperties"] == false));
        }
    }
    #[tokio::test]
    async fn late_warmup_never_overwrites_user_progress() {
        let a = Agent::default();
        a.interrupt(1);
        a.progress(1, "acting", "foreground", None);
        a.warm().await.unwrap();
        assert_eq!(a.status()["message"], "foreground");
        assert!(a.chat.lock().await.is_none());
    }
    #[tokio::test]
    async fn previous_turn_cannot_publish_progress() {
        let a = Agent::default();
        a.interrupt(2);
        a.interrupt(1);
        a.progress(2, "acting", "new", Some(false));
        a.progress(1, "observed", "old", Some(true));
        let s = a.status();
        assert_eq!(s["message"], "new");
        assert_eq!(s["mirror"], false);
    }
}
