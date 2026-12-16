// The panel acknowledges delivery on the next poll. Reconnecting after a lost
// response must not lose a draft or execute the underlying action again.
use crate::engine::Engine;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Notify;

#[derive(Default)]
struct State {
    seq: u64,
    pending: VecDeque<Value>,
    jobs: BTreeMap<String, Job>,
    next: u64,
    quiet: bool,
}
struct Job {
    text: String,
    phase: &'static str,
    answer: String,
    worker: Option<Arc<Engine>>,
    run: u64,
}
#[derive(Default)]
pub struct Workspace {
    state: Mutex<State>,
    wake: Notify,
    pub worker: bool,
}
impl Workspace {
    pub fn emit(&self, mut v: Value) -> Value {
        let mut s = self.state.lock().unwrap();
        s.seq += 1;
        v["seq"] = json!(s.seq);
        v["quiet"] = json!(s.quiet);
        if v["op"] == "jobs" {
            s.pending.retain(|event| event["op"] != "jobs");
        }
        s.pending.push_back(v);
        self.wake.notify_one();
        json!({"queued":s.seq,"target":"已交给 Mac 展示","verified":false})
    }
    fn read(&self, ack: u64) -> Option<Value> {
        let mut s = self.state.lock().unwrap();
        if ack <= s.seq {
            s.pending.retain(|e| e["seq"].as_u64().unwrap() > ack);
        }
        (!s.pending.is_empty()).then(|| json!({"events":s.pending}))
    }
    pub async fn poll(&self, ack: u64) -> Value {
        loop {
            let ready = self.wake.notified();
            if let Some(v) = self.read(ack) {
                return v;
            }
            if tokio::time::timeout(Duration::from_secs(18), ready)
                .await
                .is_err()
            {
                return json!({"events":[]});
            }
        }
    }
    pub fn display(&self, name: &str, args: &Value, epoch: u64) -> Result<Value> {
        ensure!(!self.worker, "后台任务直接返回结果，主会话负责展示");
        let mut v = args.clone();
        ensure!(v.is_object(), "需要参数");
        v["epoch"] = json!(epoch);
        match name {
            "say" => v["op"] = json!("status"),
            "draw" => v["op"] = json!("draw"),
            _ => ensure!(
                matches!(
                    v["op"].as_str(),
                    Some(
                        "read"
                            | "draft"
                            | "update"
                            | "annotate"
                            | "focus"
                            | "preview"
                            | "hide"
                            | "choice"
                            | "board"
                            | "clear"
                            | "dismiss"
                            | "mode"
                    )
                ),
                "未知展示方式"
            ),
        }
        if v["op"] == "mode" {
            self.state.lock().unwrap().quiet = v["quiet"].as_bool().context("需要 quiet")?;
        }
        if v["op"] == "choice" {
            ensure!(
                v["choices"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string)),
                "缺少选项"
            )
        }
        if v["op"] == "annotate" {
            ensure!(
                v["anchor"].as_str().is_some_and(|a| !a.trim().is_empty()),
                "需要定位的原文"
            )
        }
        if v["op"] == "draw" || v["op"] == "focus" || v.get("marks").is_some() {
            let shapes = v["marks"].as_array().context("缺少 marks")?;
            ensure!(!shapes.is_empty(), "没有图形");
            for m in shapes {
                match m["kind"].as_str().unwrap_or_default() {
                    "clear" => continue,
                    "erase" => {
                        ensure!(m["id"].is_string(), "擦除需要 id");
                        continue;
                    }
                    "box" | "highlight" | "circle" | "ellipse" | "line" | "arrow" | "stroke"
                    | "step" | "label" | "card" | "text" | "pen" | "marker" | "answer" => (),
                    _ => bail!("未知图形"),
                }
                let p = m["points"].as_array().context("需要坐标")?;
                let label = matches!(
                    m["kind"].as_str(),
                    Some("card" | "step" | "text" | "label" | "answer")
                );
                ensure!(
                    p.len() >= if label { 2 } else { 4 }
                        && p.len() % 2 == 0
                        && p.iter()
                            .all(|n| n.as_f64().is_some_and(|x| (0.0..=1000.0).contains(&x))),
                    "需要 0..1000 的成对坐标"
                );
                if label {
                    ensure!(m["text"].is_string(), "需要文字")
                }
            }
        }
        Ok(self.emit(v))
    }
    fn list(&self) -> Value {
        let s = self.state.lock().unwrap();
        let jobs: Vec<_> = s
            .jobs
            .iter()
            .rev()
            .map(|(id, j)| {
                let status = j
                    .worker
                    .as_ref()
                    .map(|w| w.agent.status())
                    .unwrap_or(Value::Null);
                let label = match j.phase {
                    "running" => status["message"]
                        .as_str()
                        .filter(|a| !a.is_empty())
                        .unwrap_or("正在执行"),
                    "done" => "已完成",
                    "stopped" => "已停止，继续前会核对现场",
                    _ => "未完成",
                };
                json!({"id":id,"text":j.text,"status":label,"phase":j.phase,"answer":j.answer})
            })
            .collect();
        json!({"op":"jobs","jobs":jobs,"target":"后台任务","verified":true})
    }
    pub fn cancel(&self) {
        let mut s = self.state.lock().unwrap();
        for job in s.jobs.values_mut().filter(|j| j.phase == "running") {
            job.phase = "stopped";
            if let Some(w) = job.worker.take() {
                w.stop();
            }
        }
        s.pending.clear();
        drop(s);
        self.emit(self.list());
    }
    pub fn task(self: &Arc<Self>, args: &Value) -> Result<Value> {
        ensure!(!self.worker, "在当前后台会话中直接完成任务");
        let op = args["op"].as_str().context("缺少 op")?;
        if op == "status" {
            let mut list = self.list();
            if let Some(id) = args["id"].as_str() {
                let row = list["jobs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["id"] == id)
                    .context("任务不存在")?;
                list["jobs"] = json!([row]);
            }
            return Ok(list);
        }
        let text = args["text"].as_str().unwrap_or_default().trim();
        let mut s = self.state.lock().unwrap();
        let id = if op == "delegate" {
            ensure!(!text.is_empty(), "缺少任务目标");

            s.next += 1;
            let id = format!("t{}", s.next);
            s.jobs.insert(
                id.clone(),
                Job {
                    text: text.to_string(),
                    worker: None,
                    phase: "new",
                    answer: String::new(),
                    run: 0,
                },
            );
            id
        } else {
            args["id"].as_str().context("需要任务编号")?.to_owned()
        };
        let j = s.jobs.get_mut(&id).context("任务不存在")?;
        if op == "stop" {
            if j.phase == "running" {
                j.phase = "stopped";
                if let Some(w) = j.worker.take() {
                    w.stop();
                }
            }
        } else {
            ensure!(matches!(op, "delegate" | "resume" | "add"), "未知任务操作");
            if op == "add" {
                ensure!(!text.is_empty(), "需要补充说明");
                j.text.push('\n');
                j.text.push_str(text);
            } else {
                ensure!(
                    j.phase != "running" && j.phase != "done",
                    "任务正在执行或已完成"
                );
            }
            if let Some(w) = j.worker.take() {
                w.stop();
            }
            let mut worker = match Engine::attach() {
                Ok(w) => w,
                Err(err) => {
                    j.phase = "error";
                    j.answer = err.to_string();
                    drop(s);
                    self.emit(self.list());
                    return Err(err);
                }
            };
            let e = Arc::get_mut(&mut worker).unwrap();
            Arc::get_mut(&mut e.workspace).unwrap().worker = true;
            j.worker = Some(worker.clone());
            j.phase = "running";
            j.run += 1;
            let run = j.run;
            let query = format!(
                "后台工作。直接执行并返回结果，不调用展示或任务工具。先核对现场和已完成动作，禁止重复结果未知的写入。任务：{}\n上次结果：{}",
                j.text, j.answer
            );

            let ws = self.clone();
            let key = id.clone();
            tokio::spawn(async move {
                let op = worker.run(query, None);
                tokio::pin!(op);
                let result = loop {
                    if !ws.current(&key, run) {
                        return;
                    }
                    tokio::select! {
                        r=&mut op=>break r,
                        _=tokio::time::sleep(Duration::from_secs(1))=>{ws.emit(ws.list());}
                    }
                };
                ws.finish(&key, run, result);
            });
        }
        drop(s);
        self.emit(self.list());
        Ok(json!({"id":id,"target":format!("后台任务 {id} · {op}"),"verified":true}))
    }
    fn current(&self, id: &str, run: u64) -> bool {
        self.state
            .lock()
            .unwrap()
            .jobs
            .get(id)
            .is_some_and(|j| j.run == run && j.phase == "running")
    }
    fn finish(&self, id: &str, run: u64, r: Result<Value>) {
        let mut s = self.state.lock().unwrap();
        let Some(j) = s.jobs.get_mut(id) else { return };
        if j.run != run || j.phase != "running" {
            return;
        }
        j.worker = None;
        match r {
            Ok(v) => {
                j.phase = "done";
                j.answer = v["answer"].as_str().unwrap_or("请核对现场").to_string();
            }
            Err(e) => {
                j.phase = "error";
                j.answer = e.to_string();
            }
        }
        let done = json!({"op":"result","source":format!("后台任务 · {id}"),"title":j.text,"text":j.answer});
        drop(s);
        self.emit(self.list());
        self.emit(done);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delivery_ack_and_cancel() {
        let w = Workspace::default();
        w.emit(json!({"op":"read"}));
        w.emit(json!({"op":"draft"}));
        assert_eq!(w.read(0), w.read(0));
        assert_eq!(w.read(1).unwrap()["events"][0]["op"], "draft");
        assert!(w.read(2).is_none());
        w.cancel();
        assert_eq!(w.read(2).unwrap()["events"][0]["op"], "jobs");
    }
    #[test]
    fn drawing_validation() {
        let w = Workspace::default();
        for p in [
            json!([1, 2, 3]),
            json!([1, -1, 3, 4]),
            json!([1, 2, 3, 4000]),
        ] {
            assert!(
                w.display("draw", &json!({"marks":[{"kind":"arrow","points":p}]}), 1)
                    .is_err()
            )
        }
        assert!(
            w.display(
                "draw",
                &json!({"marks":[{"kind":"pen","points":[1,2,3,4]}]}),
                1
            )
            .is_ok()
        );
        assert!(w.display("present", &json!({"op":"choice"}), 1).is_err());
    }
}
