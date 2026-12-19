use super::*;
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use libappindicator::{AppIndicator, AppIndicatorStatus};
use soranix_core::api_server::{ChannelPageAsker, LocalApiManager, API_PORT};
pub(super) struct Desktop {
    tray: RefCell<Option<AppIndicator>>,
    keys: RefCell<Option<GlobalHotKeyManager>>,
    pub api: Arc<LocalApiManager>,
    ask: Arc<ChannelPageAsker>,
}
impl Desktop {
    pub fn new() -> Self {
        let ask = ChannelPageAsker::new(Duration::from_secs(3));
        let api = LocalApiManager::new(
            root(),
            env!("CARGO_PKG_VERSION"),
            API_PORT,
            ask.clone(),
            Arc::new(|s| {
                let s = s.to_owned();
                glib::idle_add_once(move || {
                    gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).set_text(&s)
                });
            }),
        );
        Self {
            tray: Default::default(),
            keys: Default::default(),
            api,
            ask,
        }
    }
}
fn keys() -> [HotKey; 5] {
    [
        Code::Space,
        Code::ArrowLeft,
        Code::ArrowRight,
        Code::ArrowUp,
        Code::ArrowDown,
    ]
    .map(|k| HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), k))
}
impl App {
    pub(super) fn connect_desktop(self: &Rc<Self>) {
        self.monitor_calls();
        let (tx, mut rx) = tokio::sync::mpsc::channel(32);
        let sender = tx.clone();
        self.desktop.ask.set_sender(Arc::new(move |id, cmd, value| {
            let _ = sender.try_send((Some(id), cmd, value));
        }));
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                if let Some(i) = keys().iter().position(|k| k.id() == event.id()) {
                    let _ = tx.try_send((
                        None,
                        ["toggle", "prev", "next", "up", "down"][i].into(),
                        None,
                    ));
                }
            }
        }));
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            while let Some((id, cmd, value)) = rx.recv().await {
                let Some(a) = weak.upgrade() else { break };
                if id.is_none() && !a.cfg.borrow().hotkeys {
                    continue;
                }
                let reply = a.command(&cmd, value);
                if let Some(id) = id {
                    a.desktop.ask.answer(id, reply);
                }
            }
        });
        let api = self.desktop.api.clone();
        self.services.rt.spawn(async move {
            api.start_if_enabled().await;
        });
        if self.cfg.borrow().tray {
            self.set_tray(true)
        }
        if self.cfg.borrow().hotkeys {
            self.set_keys(true)
        }
    }
    pub(super) fn api_op(self: &Rc<Self>, op: &'static str) {
        let api = self.desktop.api.clone();
        let a = self.clone();
        self.services.task(
            async move { api.handle(op).await },
            move |result| match result {
                Ok(v) if !v.error.is_empty() => a.info("Local API", &v.error),
                Ok(v) => a.status(if v.running { &v.url } else { "Local API off" }),
                Err(e) => a.info("Local API", &e.to_string()),
            },
        );
    }
    fn command(self: &Rc<Self>, cmd: &str, value: Option<Value>) -> Value {
        let p = self.p.borrow();
        let state = p.state();
        let vol = p.vol;
        if cmd == "status" {
            let t = p
                .queue
                .current()
                .map(|t| json!({"title":t.title,"artists":t.artist,"album":t.album}));
            let (pos, len) = p.time();
            return json!({"status":{"version":env!("CARGO_PKG_VERSION"),"ready":true,"state":match state{State::Playing=>"playing",State::Paused=>"paused",_=>"stopped"},"track":t,"position_ms":pos/1000000,"duration_ms":len/1000000,"volume":(vol*100.).round(),"shuffle":p.queue.shuffle,"repeat":p.queue.repeat}});
        }
        let empty = p.queue.current().is_none();
        drop(p);
        match cmd {
            "up" => self.set_volume(vol + 0.05),
            "down" => self.set_volume(vol - 0.05),
            "volume" => {
                if let Some(v) = value.and_then(|v| v.as_f64()) {
                    self.set_volume(v / 100.)
                } else {
                    return json!({"error":"bad_volume"});
                }
            }
            "stop" => self.stop(),
            "pause" => {
                if state == State::Playing {
                    self.pause()
                }
            }
            "play" if state == State::Playing => (),
            "toggle" if state == State::Playing => self.pause(),
            "toggle" | "play" if empty => return json!({"error":"nothing_to_play"}),
            "toggle" | "play" => self.transport(1),
            "prev" => self.transport(0),
            "next" => self.transport(4),
            _ => return json!({"error":"unsupported"}),
        }
        json!({})
    }
    pub(super) fn set_keys(&self, on: bool) {
        self.cfg.borrow_mut().hotkeys = false;
        if let Some(manager) = self.desktop.keys.take() {
            let _ = manager.unregister_all(&keys());
        }
        if !on {
            return;
        }
        if std::env::var_os("DISPLAY").is_none() {
            self.info("Global hotkeys", "Requires X11");
            return;
        }
        match GlobalHotKeyManager::new().and_then(|m| {
            m.register_all(&keys())?;
            Ok(m)
        }) {
            Ok(m) => {
                self.desktop.keys.replace(Some(m));
                self.cfg.borrow_mut().hotkeys = true;
            }
            Err(e) => self.info("Global hotkeys", &e.to_string()),
        }
    }
    pub(super) fn set_tray(self: &Rc<Self>, on: bool) {
        self.cfg.borrow_mut().tray = false;
        if on && self.desktop.tray.borrow().is_none() {
            if std::panic::catch_unwind(|| std::sync::LazyLock::force(&libappindicator::LIB))
                .is_err()
            {
                self.info("Tray", "Install libayatana-appindicator3 to use the tray.");
                return;
            }
            let mut i = AppIndicator::new("Soranix", "audio-x-generic");
            let mut m = popup::popup();
            for label in ["Show Soranix", "Play / Pause", "Next", "Exit"] {
                let a = self.clone();
                popup::add(&m, label, move || match label {
                    "Show Soranix" => {
                        for w in &a.windows {
                            if w.is_visible() {
                                w.present()
                            }
                        }
                        a.windows[0].present()
                    }
                    "Exit" => a.exit(),
                    "Next" => a.transport(4),
                    _ => {
                        a.command("toggle", None);
                    }
                });
            }
            m.show_all();
            i.set_menu(&mut m);
            self.desktop.tray.replace(Some(i));
        }
        if let Some(i) = self.desktop.tray.borrow_mut().as_mut() {
            i.set_status(if on {
                AppIndicatorStatus::Active
            } else {
                AppIndicatorStatus::Passive
            });
        }
        self.cfg.borrow_mut().tray = on;
    }
    pub(super) fn close_player(&self) {
        if self.cfg.borrow().tray {
            for w in &self.windows {
                if w.is_visible() {
                    w.iconify()
                }
            }
        } else {
            self.exit()
        }
    }
}

// Read playback roles only. Never open the microphone or change other apps' gains.
impl App {
    fn monitor_calls(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_secs(2), move || {
            let Some(a) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if a.cfg.borrow().duck != 0
                && a.p.borrow().a.state == State::Playing
                && !a.duck_check.replace(true)
            {
                let b = a.clone();
                a.services.task(tokio::task::spawn_blocking(||{
 let output=std::process::Command::new("/usr/bin/pactl").args(["-f","json","list","sink-inputs"]).output().ok()?;
 let rows:Value=serde_json::from_slice(&output.stdout).ok()?;
 Some(rows.as_array()?.iter().any(|v|v["properties"]["media.role"]=="phone"&&v["corked"]==false&&v["mute"]==false))
 }),move|result|{
 b.duck_check.set(false);
 let level=match result{
 Ok(Some(true))=>b.cfg.borrow().duck.min(100),
 Ok(Some(false))=>0,
 _=>{b.cfg.borrow_mut().duck=0;b.status("Call detection requires pactl and a PulseAudio-compatible server");0}
 };
 let mut p=b.p.borrow_mut();let gain=1.-f64::from(level)/100.;
 if p.attenuation!=gain{p.attenuation=gain;p.apply()}
 });
            }
            glib::ControlFlow::Continue
        });
    }
}
