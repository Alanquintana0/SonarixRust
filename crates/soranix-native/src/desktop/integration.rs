use super::*;
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
#[cfg(target_os = "linux")]
use libappindicator::{AppIndicator, AppIndicatorStatus};
use soranix_core::api_server::{ChannelPageAsker, LocalApiManager, API_PORT};
pub(super) struct Desktop {
    #[cfg(target_os = "linux")]
    tray: RefCell<Option<AppIndicator>>,
    legacy_icon: RefCell<Option<glib::Object>>,
    #[cfg(target_os = "linux")]
    watcher: Cell<bool>,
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
            #[cfg(target_os = "linux")]
            tray: Default::default(),
            legacy_icon: Default::default(),
            #[cfg(target_os = "linux")]
            watcher: Cell::new(false),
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
        self.watch_tray();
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
        #[cfg(target_os = "linux")]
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
    fn watch_tray(self: &Rc<Self>) {
        #[cfg(target_os = "linux")]
        {
            let weak = Rc::downgrade(self);
            let gone = weak.clone();
            gtk::gio::bus_watch_name(
                gtk::gio::BusType::Session,
                "org.kde.StatusNotifierWatcher",
                gtk::gio::BusNameWatcherFlags::NONE,
                move |_, _, _| {
                    if let Some(a) = weak.upgrade() {
                        a.desktop.watcher.set(true);
                        a.refresh_icon()
                    }
                },
                move |_, _| {
                    if let Some(a) = gone.upgrade() {
                        a.desktop.watcher.set(false);
                        a.refresh_icon();
                        if !a.icon_available() {
                            a.tray_lost()
                        }
                    }
                },
            );
        }
        self.refresh_icon();
    }
    fn tray_menu(self: &Rc<Self>) -> gtk::Menu {
        let m = popup::popup();
        for label in [
            "Show Soranix",
            "Play / Pause",
            "Previous",
            "Next",
            "Stop",
            "Exit",
        ] {
            let weak = Rc::downgrade(self);
            popup::add(&m, label, move || {
                let Some(a) = weak.upgrade() else { return };
                match label {
                    "Show Soranix" => a.restore_group(),
                    "Exit" => a.exit(),
                    "Previous" => a.transport(0),
                    "Next" => a.transport(4),
                    "Stop" => a.transport(3),
                    _ => {
                        a.command("toggle", None);
                    }
                }
            });
        }
        m.show_all();
        m
    }
    fn refresh_icon(self: &Rc<Self>) {
        let on = self.cfg.borrow().tray;
        let d = &self.desktop;
        #[cfg(target_os = "linux")]
        let modern = {
            if on && d.watcher.get() && d.tray.borrow().is_none() {
                if std::panic::catch_unwind(|| std::sync::LazyLock::force(&libappindicator::LIB))
                    .is_ok()
                {
                    let mut i = AppIndicator::new("soranix-native", "audio-x-generic");
                    let icon = root().join("soranix.png");
                    if soranix_core::storage::write_private_file(
                        &icon,
                        include_bytes!("../../assets/icons/icon-64.png"),
                    )
                    .is_ok()
                    {
                        i.set_icon_full(&icon.to_string_lossy(), "Soranix");
                    }
                    i.set_title("Soranix");
                    i.set_menu(&mut self.tray_menu());
                    d.tray.replace(Some(i));
                }
            }
            let modern = on && d.watcher.get() && d.tray.borrow().is_some();
            if let Some(i) = d.tray.borrow_mut().as_mut() {
                i.set_status(if modern {
                    AppIndicatorStatus::Active
                } else {
                    AppIndicatorStatus::Passive
                })
            }
            modern
        };
        #[cfg(not(target_os = "linux"))]
        let modern = false;
        let legacy = on
            && !modern
            && gtk::gdk::Display::default().is_some_and(|d| {
                let name = d.type_().name();
                name.contains("X11") || name.contains("Win32")
            });
        if legacy && d.legacy_icon.borrow().is_none() {
            if let Some(pix) = skin::decode(include_bytes!("../../assets/icons/icon-64.png"), 128) {
                // GtkStatusIcon was omitted from gtk-rs. Register its GTK3 type on
                // the GTK main thread and use GObject properties and signals.
                let ty: glib::Type =
                    unsafe { glib::translate::from_glib(gtk::ffi::gtk_status_icon_get_type()) };
                let icon = glib::Object::builder_with_type(ty)
                    .property("pixbuf", pix)
                    .property("title", "Soranix")
                    .property("tooltip-text", "Soranix")
                    .build();
                let weak = Rc::downgrade(self);
                icon.connect_local("activate", false, move |_| {
                    if let Some(a) = weak.upgrade() {
                        a.restore_group()
                    }
                    None
                });
                let menu = self.tray_menu();
                icon.connect_local("popup-menu", false, move |args| {
                    menu.popup_easy(
                        args[1].get::<u32>().unwrap_or(3),
                        args[2].get::<u32>().unwrap_or_default(),
                    );
                    None
                });
                let weak = Rc::downgrade(self);
                icon.connect_notify_local(Some("embedded"), move |i, _| {
                    if !i.property::<bool>("embedded") {
                        if let Some(a) = weak.upgrade() {
                            #[cfg(target_os = "linux")]
                            let has_watcher = a.desktop.watcher.get();
                            #[cfg(not(target_os = "linux"))]
                            let has_watcher = false;
                            if !has_watcher {
                                a.tray_lost()
                            }
                        }
                    }
                });
                d.legacy_icon.replace(Some(icon));
            }
        }
        if let Some(icon) = d.legacy_icon.borrow().as_ref() {
            icon.set_property("visible", legacy)
        }
    }
    fn icon_available(&self) -> bool {
        #[cfg(target_os = "linux")]
        if self.desktop.watcher.get() && self.desktop.tray.borrow().is_some() {
            return true;
        }
        self.desktop
            .legacy_icon
            .borrow()
            .as_ref()
            .is_some_and(|i| i.property::<bool>("embedded"))
    }
    pub(super) fn set_tray(self: &Rc<Self>, on: bool) {
        self.cfg.borrow_mut().tray = on;
        self.refresh_icon();
    }
    pub(super) fn close_player(&self) {
        if !self.cfg.borrow().tray {
            self.exit()
        } else if self.icon_available() {
            self.background()
        } else {
            self.minimize_group()
        }
    }
}

// Read playback roles only. Never open the microphone or change other apps' gains.
impl App {
    fn monitor_calls(self: &Rc<Self>) {
        #[cfg(target_os = "linux")]
        {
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
        #[cfg(not(target_os = "linux"))]
        {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local(Duration::from_secs(2), move || {
                let Some(a) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if a.cfg.borrow().duck != 0 {
                    a.cfg.borrow_mut().duck = 0;
                    a.status("Call detection requires Linux PulseAudio/PipeWire");
                }
                glib::ControlFlow::Continue
            });
        }
    }
}
