// SPDX-License-Identifier: GPL-2.0-only
//
// `charsiu serve`, started and watched. The app is only a front end: the
// model, the NPU and the HTTP server are charsiu's, on 127.0.0.1 and a port
// the server picks itself (--port 0) and announces on stderr.
//
// One process at a time can use the NPU. When a charsiu service is on at the
// usual port (`charsiu serve`, or the NPU page of Rockchip Tools), a second
// server would wait for it without an end, so the app uses that one: it takes
// requests in turn. When the service ends, the app starts its own.

use crate::http::{greeting, Greeting};
use crate::parse::{classify, Line};
use crate::proc::{self, Proc};
use serde::Serialize;
use std::collections::VecDeque;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

const LOG_LINES: usize = 200;
/// where `charsiu serve` listens when nobody says otherwise
const SERVICE: u16 = 11434;

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// "stopped", "starting", "loading", "ready", "failed"
    pub state: String,
    pub port: Option<u16>,
    /// the model asked for (a path), if the app chose one
    pub model: Option<String>,
    /// the server is a service somebody else started, not this app's
    pub shared: bool,
    /// what the server says it serves (GET /health)
    pub served: Option<String>,
    pub context: Option<u64>,
    pub staged: Option<u32>,
    pub total: Option<u32>,
    /// "unknown", "on", "off"
    pub npu: String,
    pub devices: Option<u32>,
    /// why the NPU is not used: "admin", "driver"
    pub npu_problem: Option<String>,
    /// why the backend failed: "not_installed", "no_model", "model_missing",
    /// "not_built", "exited", "spawn"
    pub problem: Option<String>,
    pub detail: Option<String>,
}

struct Inner {
    proc: Option<Proc>,
    snap: Snapshot,
    log: VecDeque<String>,
    generation: u64,
    asked: Asked,
    /// when the server was last started again after something ended it
    revived: Option<Instant>,
}

/// What the page asked for, to start again with.
#[derive(Clone, Default)]
struct Asked {
    charsiu: String,
    model: Option<String>,
    accurate: Option<bool>,
}

#[derive(Clone)]
pub struct Backend(Arc<Mutex<Inner>>);

impl Default for Backend {
    fn default() -> Self {
        Backend(Arc::new(Mutex::new(Inner {
            proc: None,
            snap: Snapshot {
                state: "stopped".into(),
                npu: "unknown".into(),
                ..Default::default()
            },
            log: VecDeque::new(),
            generation: 0,
            asked: Asked::default(),
            revived: None,
        })))
    }
}

impl Backend {
    pub fn snapshot(&self) -> Snapshot {
        self.0.lock().unwrap().snap.clone()
    }

    pub fn log(&self) -> Vec<String> {
        self.0.lock().unwrap().log.iter().cloned().collect()
    }

    pub fn port(&self) -> Option<u16> {
        let g = self.0.lock().unwrap();
        // a server that has said its port answers, whatever a late staging
        // heartbeat says; only a stopped or failed one does not
        let live = g.snap.state != "failed" && g.snap.state != "stopped";
        live.then_some(g.snap.port).flatten()
    }

    /// A reply came back: the server is ready, whatever the stderr said.
    pub fn answered(&self, app: &AppHandle) {
        let mut g = self.0.lock().unwrap();
        if g.snap.port.is_some() && g.snap.state != "ready" && g.snap.state != "failed" {
            g.snap.state = "ready".into();
            Self::emit(app, &g.snap);
        }
    }

    fn emit(app: &AppHandle, s: &Snapshot) {
        let _ = app.emit("backend", s.clone());
    }

    pub fn stop(&self, app: &AppHandle) {
        let p = {
            let mut g = self.0.lock().unwrap();
            g.generation += 1;
            g.snap = Snapshot {
                state: "stopped".into(),
                npu: "unknown".into(),
                ..Default::default()
            };
            Self::emit(app, &g.snap);
            g.proc.take()
        };
        // killing waits for the child; not under the lock
        drop(p);
    }

    pub fn start(
        &self,
        app: &AppHandle,
        charsiu: &str,
        model: Option<String>,
        accurate: Option<bool>,
    ) {
        self.stop(app);
        let mut g = self.0.lock().unwrap();
        g.log.clear();
        let gen = g.generation;
        g.snap.model = model.clone();
        g.asked = Asked {
            charsiu: charsiu.to_string(),
            model: model.clone(),
            accurate,
        };
        drop(g);
        if let Greeting::Charsiu { model, context } = greeting(SERVICE, Duration::from_secs(2)) {
            self.share(gen, app, model, context);
            return;
        }
        let mut g = self.0.lock().unwrap();
        if g.generation != gen {
            return;
        }
        let front = match proc::charsiu_path(charsiu) {
            Ok(p) => p,
            Err(e) => {
                g.snap.state = "failed".into();
                g.snap.problem = Some("not_installed".into());
                g.snap.detail = Some(e);
                Self::emit(app, &g.snap);
                return;
            }
        };
        let mut c = proc::command(&front, &["serve", "--host", "127.0.0.1", "--port", "0"]);
        if let Some(m) = &model {
            c.env("CHARSIU_MODEL", m);
        }
        // the RK3576's choice between speed and accuracy; charsiu.ps1 reads it
        // over [npu] accurate in config.ini. None: config.ini and charsiu's
        // own list of models decide.
        if let Some(a) = accurate {
            c.env("CHARSIU_ACCURATE", if a { "1" } else { "0" });
        }
        push_log(
            &mut g.log,
            format!("$ {} serve --host 127.0.0.1 --port 0", front.display()),
        );
        let mut p = match Proc::spawn(c) {
            Ok(p) => p,
            Err(e) => {
                g.snap.state = "failed".into();
                g.snap.problem = Some("spawn".into());
                g.snap.detail = Some(format!("{}: {e}", front.display()));
                Self::emit(app, &g.snap);
                return;
            }
        };
        let err = p.child.stderr.take();
        let out = p.child.stdout.take();
        g.proc = Some(p);
        g.snap.state = "starting".into();
        Self::emit(app, &g.snap);
        drop(g);

        if let Some(o) = out {
            let me = self.clone();
            let app = app.clone();
            std::thread::spawn(move || me.read(o, gen, &app, false));
        }
        if let Some(e) = err {
            let me = self.clone();
            let app = app.clone();
            std::thread::spawn(move || me.read(e, gen, &app, true));
        }
    }

    /// Use the service, and watch it: with its end the app's own server starts.
    fn share(&self, gen: u64, app: &AppHandle, model: String, context: Option<u64>) {
        {
            let mut g = self.0.lock().unwrap();
            if g.generation != gen {
                return;
            }
            push_log(
                &mut g.log,
                format!("using the charsiu service on port {SERVICE} (model {model})"),
            );
            shared(&mut g.snap, model, context);
            Self::emit(app, &g.snap);
        }
        let me = self.clone();
        let app = app.clone();
        std::thread::spawn(move || {
            let mut gone = 0;
            while gone < 2 {
                std::thread::sleep(Duration::from_secs(2));
                if !me.is_now(gen) {
                    return;
                }
                // one question at a time, however long an answer before it
                // takes: a full queue of them would look like no server
                match greeting(SERVICE, Duration::from_secs(900)) {
                    Greeting::Charsiu { model, context } => {
                        gone = 0;
                        let mut g = me.0.lock().unwrap();
                        if g.generation == gen && g.snap.served.as_deref() != Some(&model) {
                            shared(&mut g.snap, model, context);
                            Self::emit(&app, &g.snap);
                        }
                    }
                    _ => gone += 1,
                }
            }
            me.again(gen, &app);
        });
    }

    /// The app's own server waits for the NPU: when a service has it and is
    /// ready, use that.
    fn wait_for_service(&self, gen: u64, app: &AppHandle) {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            {
                let g = self.0.lock().unwrap();
                if g.generation != gen || g.snap.npu_problem.as_deref() != Some("busy") {
                    return;
                }
            }
            if let Greeting::Charsiu { .. } = greeting(SERVICE, Duration::from_secs(30)) {
                self.again(gen, app);
                return;
            }
        }
    }

    /// An update takes charsiu away for some seconds and puts a new one there.
    fn revive(&self, gen: u64, app: &AppHandle) {
        let charsiu = self.0.lock().unwrap().asked.charsiu.clone();
        for i in 0..60 {
            std::thread::sleep(Duration::from_secs(1));
            if !self.is_now(gen) {
                return;
            }
            let there = proc::charsiu_path(&charsiu).is_ok_and(|p| {
                // npu\charsiu.ps1, or npu\bin\charsiu.cmd
                p.ancestors()
                    .skip(1)
                    .take(2)
                    .any(|d| d.join("charsiu_serve.exe").is_file())
            });
            if i >= 7 && there {
                break;
            }
        }
        self.again(gen, app);
    }

    fn is_now(&self, gen: u64) -> bool {
        self.0.lock().unwrap().generation == gen
    }

    fn again(&self, gen: u64, app: &AppHandle) {
        let asked = {
            let g = self.0.lock().unwrap();
            if g.generation != gen {
                return;
            }
            g.asked.clone()
        };
        self.start(app, &asked.charsiu, asked.model, asked.accurate);
    }

    /// Read one of the child's outputs line by line. The stderr reader also
    /// notices the end: EOF there means the server is gone.
    fn read(&self, mut r: impl Read, gen: u64, app: &AppHandle, is_err: bool) {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            let n = match r.read(&mut tmp) {
                Ok(0) | Err(_) => 0,
                Ok(n) => n,
            };
            if n == 0 {
                if !buf.is_empty() {
                    let l = String::from_utf8_lossy(&buf).to_string();
                    self.line(&l, gen, app);
                }
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            while let Some(i) = buf.iter().position(|&b| b == b'\n' || b == b'\r') {
                let l: Vec<u8> = buf.drain(..=i).collect();
                let l = String::from_utf8_lossy(&l[..l.len() - 1]).to_string();
                if !l.trim().is_empty() {
                    self.line(&l, gen, app);
                }
            }
        }
        if is_err {
            self.ended(gen, app);
        }
    }

    fn line(&self, l: &str, gen: u64, app: &AppHandle) {
        let mut g = self.0.lock().unwrap();
        if g.generation != gen {
            return;
        }
        push_log(&mut g.log, l.to_string());
        let Some(ev) = classify(l) else { return };
        if ev == Line::NpuBusy {
            let me = self.clone();
            let app = app.clone();
            std::thread::spawn(move || me.wait_for_service(gen, &app));
        }
        if let Some(port) = apply(&mut g.snap, ev) {
            let me = self.clone();
            let app = app.clone();
            std::thread::spawn(move || me.health(port, gen, &app));
        }
        Self::emit(app, &g.snap);
    }

    fn health(&self, port: u16, gen: u64, app: &AppHandle) {
        let Ok(v) = crate::http::get_json(port, "/health") else {
            return;
        };
        let mut g = self.0.lock().unwrap();
        if g.generation != gen {
            return;
        }
        g.snap.served = v["model"].as_str().map(str::to_string);
        g.snap.context = v["context"].as_u64();
        // the server answers: it is ready, whatever the stderr said last
        if g.snap.state == "starting" || g.snap.state == "loading" {
            g.snap.state = "ready".into();
            g.snap.port = Some(port);
        }
        Self::emit(app, &g.snap);
    }

    fn ended(&self, gen: u64, app: &AppHandle) {
        // give the process a moment to be reapable, for its exit code
        let mut code = None;
        for _ in 0..40 {
            {
                let mut g = self.0.lock().unwrap();
                if g.generation != gen {
                    return;
                }
                if let Some(p) = g.proc.as_mut() {
                    if let Ok(Some(st)) = p.child.try_wait() {
                        code = Some(st.code());
                        break;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let mut g = self.0.lock().unwrap();
        if g.generation != gen {
            return;
        }
        g.proc.take();
        if was_ended(code.flatten()) && g.snap.port.is_some() && may_revive(g.revived) {
            g.revived = Some(Instant::now());
            push_log(
                &mut g.log,
                "something ended charsiu serve, as an update of Rockchip Tools does; starting it again".into(),
            );
            g.snap.state = "starting".into();
            g.snap.port = None;
            Self::emit(app, &g.snap);
            drop(g);
            self.revive(gen, app);
            return;
        }
        let tail: Vec<String> = g.log.iter().rev().take(6).rev().cloned().collect();
        let s = &mut g.snap;
        s.state = "failed".into();
        s.port = None;
        if s.problem.is_none() {
            s.problem = Some("exited".into());
        }
        let how = match code.flatten() {
            Some(c) => format!("charsiu serve exited with code {c}"),
            None => "charsiu serve stopped".to_string(),
        };
        s.detail = Some(format!("{how}\n{}", tail.join("\n")));
        Self::emit(app, &g.snap);
    }
}

fn push_log(log: &mut VecDeque<String>, l: String) {
    if log.len() >= LOG_LINES {
        log.pop_front();
    }
    log.push_back(l);
}

/// What one stderr line does to the state. Returns the port when the server
/// has just said it is listening, so the caller can ask it for /health.
///
/// READY IS FINAL FOR A RUNNING SERVER. charsiu stages the NPU tensors with a
/// heartbeat every sixteenth, so the last heartbeat for 113 tensors is 112 and
/// nothing closes it; and an older charsiu_serve staged on the first request,
/// after "ready". Either way a staging line after the ready line only moves
/// the counters: it must never take the state back to loading, which disabled
/// Send after the first reply on the board (0.1.0).
pub fn apply(s: &mut Snapshot, ev: Line) -> Option<u16> {
    let ready = s.state == "ready";
    match ev {
        Line::Ready { port, .. } => {
            s.state = "ready".into();
            s.port = Some(port);
            free(s);
            if let Some(t) = s.total {
                s.staged = Some(t);
            }
            if s.npu == "unknown" {
                // a server that staged nothing and said nothing ran on the CPU
                s.npu = if s.total.is_some() || s.devices.is_some() {
                    "on"
                } else {
                    "off"
                }
                .into();
            }
            return Some(port);
        }
        Line::Staging { total } => {
            if !ready {
                s.state = "loading".into();
            }
            s.total = Some(total);
            s.staged = Some(0);
        }
        Line::Staged { done } => {
            if !ready {
                s.state = "loading".into();
            }
            s.staged = Some(done);
        }
        Line::NpuOn { devices } => {
            s.npu = "on".into();
            s.devices = Some(devices);
        }
        Line::NpuOff => s.npu = "off".into(),
        Line::AdminNeeded => s.npu_problem = Some("admin".into()),
        Line::DriverMissing => s.npu_problem = Some("driver".into()),
        Line::NpuBusy => s.npu_problem = Some("busy".into()),
        Line::NpuFree => free(s),
        Line::NoModel => s.problem = Some("no_model".into()),
        Line::ModelMissing => s.problem = Some("model_missing".into()),
        Line::NotBuilt => s.problem = Some("not_built".into()),
    }
    None
}

/// Windows: ended from outside, with the code that .NET's Kill gives. A crash
/// has another one, and its message stays on the screen.
fn was_ended(code: Option<i32>) -> bool {
    cfg!(windows) && code == Some(-1)
}

/// Not again and again: what ends it each time has to be seen.
fn may_revive(last: Option<Instant>) -> bool {
    match last {
        Some(t) => t.elapsed() > Duration::from_secs(120),
        None => true,
    }
}

/// A service answers for the app. Whether it uses the NPU it does not say.
fn shared(s: &mut Snapshot, model: String, context: Option<u64>) {
    s.state = "ready".into();
    s.port = Some(SERVICE);
    s.shared = true;
    s.served = Some(model);
    s.context = context;
}

/// Nothing else has the NPU any more.
fn free(s: &mut Snapshot) {
    if s.npu_problem.as_deref() == Some("busy") {
        s.npu_problem = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(s: &mut Snapshot, lines: &[&str]) {
        for l in lines {
            if let Some(ev) = classify(l) {
                apply(s, ev);
            }
        }
    }

    fn starting() -> Snapshot {
        Snapshot {
            state: "starting".into(),
            npu: "unknown".into(),
            ..Default::default()
        }
    }

    #[test]
    fn last_heartbeat_then_ready_is_ready() {
        let mut s = starting();
        feed(
            &mut s,
            &[
                "charsiu NPU: staging 113",
                "charsiu NPU: 112 tensors staged",
                "charsiu_serve: ready on http://127.0.0.1:51234  (model m.gguf, ctx 2048)",
            ],
        );
        assert_eq!(s.state, "ready");
        assert_eq!(s.port, Some(51234));
        assert_eq!(s.staged, Some(113));
    }

    #[test]
    fn it_is_started_again_once_in_two_minutes() {
        assert!(may_revive(None));
        assert!(!may_revive(Some(Instant::now())));
        assert!(!was_ended(Some(0xC0000005u32 as i32)));
        assert!(!was_ended(None));
    }

    #[test]
    fn a_busy_npu_is_said_until_it_is_free() {
        let mut s = starting();
        feed(
            &mut s,
            &["charsiu: the NPU is in use by another charsiu; waiting for it to finish (Ctrl-C to give up)"],
        );
        assert_eq!(
            (s.state.as_str(), s.npu_problem.as_deref()),
            ("starting", Some("busy"))
        );
        feed(&mut s, &["charsiu: the NPU is free; going on"]);
        assert_eq!(s.npu_problem, None);
    }

    #[test]
    fn staging_after_ready_stays_ready() {
        let mut s = starting();
        feed(
            &mut s,
            &[
                "charsiu_serve: ready on http://127.0.0.1:40000  (model m.gguf, ctx 2048)",
                "charsiu NPU: staging 113",
                "charsiu NPU: 112 tensors staged",
            ],
        );
        assert_eq!(s.state, "ready");
        assert_eq!(s.port, Some(40000));
        assert_eq!(s.staged, Some(112));
    }

    #[test]
    fn staging_before_ready_is_loading() {
        let mut s = starting();
        feed(
            &mut s,
            &["charsiu NPU: staging 113", "charsiu NPU: 16 tensors staged"],
        );
        assert_eq!(s.state, "loading");
        assert_eq!(s.staged, Some(16));
        assert_eq!(s.total, Some(113));
    }
}
