// SPDX-License-Identifier: GPL-2.0-only
//
// `charsiu serve`, started and watched. The app is only a front end: the
// model, the NPU and the HTTP server are charsiu's, on 127.0.0.1 and a port
// the server picks itself (--port 0) and announces on stderr.

use crate::parse::{classify, Line};
use crate::proc::{self, Proc};
use serde::Serialize;
use std::collections::VecDeque;
use std::io::Read;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};

const LOG_LINES: usize = 200;

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// "stopped", "starting", "loading", "ready", "failed"
    pub state: String,
    pub port: Option<u16>,
    /// the model asked for (a path), if the app chose one
    pub model: Option<String>,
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
    /// charsiu is making the model's int4 step table: tokens read and how
    /// many, 0 of 0 when there is no count
    pub calibrating: Option<(u32, u32)>,
    /// the model has no such table and runs on "int8", "cpu" or "plain" int4
    pub no_table: Option<String>,
    /// the free memory made charsiu run it on the "cpu", some "layers" there,
    /// or at "worse" quality
    pub memory: Option<String>,
    /// a model in charsiu's list that is this one and better at int4
    pub better: Option<String>,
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

    pub fn start(&self, app: &AppHandle, charsiu: &str, model: Option<String>) {
        self.stop(app);
        let mut g = self.0.lock().unwrap();
        g.log.clear();
        let gen = g.generation;
        g.snap.model = model.clone();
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
        // charsiu's Windows front door (woa-rockchip-npu 816c731) sets the
        // RK3576's int4 default, CHARSIU_NPU_W4V=1, on every board; the RK3588
        // backend then refuses the NPU ("int4 needs CHARSIU_NPU3588_W4=1")
        // and answers on the CPU. Until the front door picks per SoC, ask
        // for w8a8 on an RK3588 unless the user chose otherwise.
        if crate::npu::is_rk3588() && std::env::var_os("CHARSIU_NPU_W4V").is_none() {
            c.env("CHARSIU_NPU_W4V", "0");
            push_log(
                &mut g.log,
                "RK3588: CHARSIU_NPU_W4V=0 (w8a8 on the NPU)".into(),
            );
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
            s.calibrating = None;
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
        Line::Calibrating { done, total } => {
            if !ready {
                s.state = "loading".into();
            }
            s.calibrating = Some((done, total));
        }
        Line::NoTable(runs) => {
            s.calibrating = None;
            s.no_table = (!runs.is_empty()).then(|| runs.to_string());
            if runs == "cpu" {
                s.npu = "off".into();
            }
        }
        Line::Memory(how) => {
            // the CPU alone outranks the rest, layers outrank quality
            let keep = matches!(
                (s.memory.as_deref(), how),
                (Some("cpu"), _) | (Some("layers"), "worse")
            );
            if !keep {
                s.memory = Some(how.into());
            }
            if how == "cpu" {
                s.npu = "off".into();
            }
        }
        Line::Better(name) => s.better = Some(name),
        Line::NpuOff => s.npu = "off".into(),
        Line::AdminNeeded => s.npu_problem = Some("admin".into()),
        Line::DriverMissing => s.npu_problem = Some("driver".into()),
        Line::NoModel => s.problem = Some("no_model".into()),
        Line::ModelMissing => s.problem = Some("model_missing".into()),
        Line::NotBuilt => s.problem = Some("not_built".into()),
    }
    None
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
    fn a_step_table_is_made_then_the_model_loads() {
        let mut s = starting();
        feed(
            &mut s,
            &[
                "charsiu: q.gguf has no int4 step table; making one now, once.",
                "  reading calibration text: 128/399 tokens ",
            ],
        );
        assert_eq!(s.state, "loading");
        assert_eq!(s.calibrating, Some((128, 399)));
        feed(
            &mut s,
            &["charsiu: int4 steps calibrated in 511.0 s", "staging 197"],
        );
        assert_eq!(s.calibrating, None);
        assert_eq!(s.no_table, None);
    }

    #[test]
    fn no_table_and_no_memory_is_the_cpu() {
        let mut s = starting();
        feed(
            &mut s,
            &[
                "charsiu: no int4 step table, and int8 weights take about 2361 MB; 1800 MB are free: this model runs on the CPU",
                "charsiu_serve: ready on http://127.0.0.1:40000  (model m.gguf, ctx 2048)",
            ],
        );
        assert_eq!(s.no_table.as_deref(), Some("cpu"));
        assert_eq!(s.npu, "off");
    }

    #[test]
    fn too_little_memory_is_not_a_missing_driver() {
        let mut s = starting();
        feed(
            &mut s,
            &[
                "charsiu: there is not enough free memory for this model at its better quality, so its answers may be worse.",
                "charsiu: this model is too big for the NPU here (needs 1.9 GB, 700 MB free), so it runs on the CPU, which is much slower.",
                "charsiu_serve: ready on http://127.0.0.1:40000  (model m.gguf, ctx 2048)",
            ],
        );
        assert_eq!(s.memory.as_deref(), Some("cpu"));
        assert_eq!(s.npu, "off");
        assert_eq!(s.npu_problem, None);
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
