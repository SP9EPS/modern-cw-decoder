//! What stands on the list of callsigns after a change of the way of listening and after a Start in the middle of a word (T67.69).

use super::*;
use crate::models::ModeChoice;
use crate::workspace::Workspace;
use cw_engine::Engine;

/// The state of the window with an engine of its settings, without a window and without waiting: the same calls as `cw_engine::worker`.
struct Run {
    state: AppState,
    engine: Engine,
    app: CwApp,
    status_s: f64,
}

impl Run {
    fn new(area: &str, mode: &str) -> Run {
        let mut s = Settings::default();
        s.normalize_workspaces();
        s.switch_workspace(match area {
            "contest" => Workspace::Contest,
            _ => Workspace::Ragchew,
        });
        let mut app = CwApp::with_settings(s, PathBuf::from("/nonexistent/s.json"));
        app.mode = way(mode);
        let mut cfg = app.engine_config(8000);
        // the readings do not depend on the load of the computer
        if let Some(second) = cfg.context.as_mut().and_then(|c| c.second.as_mut()) {
            second.at_once = 0;
        }
        Run {
            state: std::mem::take(&mut app.state),
            engine: Engine::new(cfg).unwrap(),
            app,
            status_s: 0.5,
        }
    }

    fn take(&mut self, ev: &mut Vec<EngineEvent>) {
        ev.drain(..).for_each(|e| self.state.apply(e));
    }

    fn change(&mut self, mode: &str) {
        self.app.mode = way(mode);
        let mut ev = Vec::new();
        self.engine.end_here();
        self.engine.set_mode(self.app.engine_mode(), &mut ev);
        self.take(&mut ev);
    }

    fn hear(&mut self, sound: &[f32]) {
        let mut ev = Vec::new();
        for b in sound.chunks(800) {
            self.engine.push_audio(b, &mut ev);
            self.engine.settle_context(&mut ev);
            let t = self.engine.stream_time_s();
            if t >= self.status_s {
                self.status_s += 0.5;
                ev.push(EngineEvent::Status {
                    stream_time_s: t,
                    channels: self.engine.channels_shown(),
                    recording_s: None,
                    input_peak_dbfs: -20.0,
                });
            }
            self.take(&mut ev);
        }
    }

    /// The text of every channel that is on the screen since the last change: Hz, the letters as they were read first, and the time of the last letter of a
    /// first word without its beginning.
    fn texts(&self) -> Vec<serde_json::Value> {
        let of = |c: &crate::state::ChannelView| {
            let tokens: Vec<u8> = c.chars.iter().map(|x| x.token).collect();
            let text = cw_core::token::decode(&tokens);
            serde_json::json!([c.freq_hz.round(), text, c.cut_start_s])
        };
        let open = self.state.channels.iter().filter(|c| !c.closed);
        open.map(of).collect()
    }

    /// The list, the newest first.
    fn list(&self) -> Vec<String> {
        self.state.calls.iter().map(|c| c.text.clone()).collect()
    }
}

fn way(mode: &str) -> ModeChoice {
    match mode {
        "many" => ModeChoice::Multi,
        _ => ModeChoice::Single,
    }
}

/// The plans of `docs/results/t6769/scenes.py`: `CUT_PLANS=DIR` with the sounds and plans.json; one line of JSON for each, to `CUT_OUT`.
#[test]
#[ignore = "a measurement (release): run it alone with --ignored --nocapture"]
fn lists_of_the_plans() {
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let dir = PathBuf::from(std::env::var("CUT_PLANS").unwrap());
    let plans: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("plans.json")).unwrap()).unwrap();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let lines = std::sync::Mutex::new(vec![String::new(); plans.len()]);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(p) = plans.get(k) else { break };
                let s = |name: &str| p[name].as_str().unwrap();
                let (sound, rate) = read_wav(&dir.join(format!("{}.wav", s("wav")))).unwrap();
                assert_eq!(rate, 8000);
                let from = p["from"].as_f64().unwrap();
                let at = |t: f64| (((t - from) * 8000.0) as usize).min(sound.len());
                let sound = &sound[(from * 8000.0) as usize..];
                let mut run = Run::new(s("area"), s("mode"));
                let (mut upto, mut before) = (0, Vec::new());
                for c in p["changes"].as_array().unwrap() {
                    let t = at(c[0].as_f64().unwrap());
                    run.hear(&sound[upto..t]);
                    upto = t;
                    before = run.list();
                    run.change(c[1].as_str().unwrap());
                }
                run.hear(&sound[upto..at(p["at"].as_f64().unwrap())]);
                let line = serde_json::json!({"set": s("set"), "area": s("area"), "from": from, "changes": p["changes"], "before": before, "list": run.list(), "texts": run.texts()});
                lines.lock().unwrap()[k] = line.to_string();
            });
        }
    });
    let text = lines.into_inner().unwrap().join("\n") + "\n";
    std::fs::write(std::env::var("CUT_OUT").unwrap(), text).unwrap();
}
