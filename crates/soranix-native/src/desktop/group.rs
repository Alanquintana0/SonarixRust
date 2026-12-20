use super::*;
use gtk::gdk::WindowState;
#[derive(Default)]
pub(super) struct WindowGroup {
    pub visible: RefCell<Option<Vec<bool>>>,
    comments: Cell<bool>,
    background: Cell<bool>,
    raising: Cell<bool>,
    last_raise: Cell<Option<std::time::Instant>>,
}
impl App {
    fn raise_group(&self, focused: usize) {
        if self.group.background.get() || self.group.raising.get() {
            return;
        }
        if let Some(last) = self.group.last_raise.get() {
            if last.elapsed() < Duration::from_millis(250) {
                return;
            }
        }
        self.group.raising.set(true);
        self.group.last_raise.set(Some(std::time::Instant::now()));
        let ts = gtk::current_event_time();
        for (i, w) in self.windows.iter().enumerate() {
            if i != focused && w.is_visible() {
                w.present_with_time(ts);
                if let Some(gw) = w.window() {
                    gw.raise();
                }
            }
        }
        if let Some(w) = self.now.comments.get() {
            if w.is_visible() {
                w.present_with_time(ts);
                if let Some(gw) = w.window() {
                    gw.raise();
                }
            }
        }
        if let Some(w) = self.windows.get(focused) {
            if w.is_visible() {
                w.present_with_time(ts);
                if let Some(gw) = w.window() {
                    gw.raise();
                }
            }
        }
        self.group.raising.set(false);
    }
    fn park_panels(&self) {
        if self.group.visible.borrow().is_some() {
            return;
        }
        self.group
            .visible
            .replace(Some(self.windows.iter().map(|w| w.is_visible()).collect()));
        for w in &self.windows[1..] {
            w.hide()
        }
        if let Some(w) = self.now.comments.get() {
            self.group.comments.set(w.is_visible());
            w.hide()
        }
    }
    pub(super) fn minimize_group(&self) {
        self.park_panels();
        self.windows[0].iconify()
    }
    pub(super) fn background(&self) {
        self.group.background.set(true);
        self.park_panels();
        self.windows[0].hide()
    }
    pub(super) fn restore_group(&self) {
        self.group.background.set(false);
        let main = &self.windows[0];
        main.show();
        main.deiconify();
        self.restore_panels();
        self.raise_group(0);
        main.present();
    }
    fn restore_panels(&self) {
        if self.group.background.get() {
            return;
        }
        let Some(snapshot) = self.group.visible.take() else {
            return;
        };
        for (w, visible) in self.windows.iter().zip(snapshot).skip(1) {
            if visible {
                w.show();
                w.deiconify();
                w.present()
            }
        }
        if self.group.comments.replace(false) {
            if let Some(w) = self.now.comments.get() {
                w.show();
                w.present()
            }
        }
        self.sync_now();
    }
    pub(super) fn connect_window_group(self: &Rc<Self>) {
        let main = &self.windows[0];
        if main.display().type_().name() == "GdkWaylandDisplay" {
            for w in &self.windows[1..] {
                w.set_transient_for(Some(main));
            }
        }
        let weak = Rc::downgrade(self);
        main.connect_window_state_event(move |_, e| {
            if e.changed_mask().contains(WindowState::ICONIFIED) {
                if let Some(a) = weak.upgrade() {
                    if e.new_window_state().contains(WindowState::ICONIFIED) {
                        a.park_panels()
                    } else {
                        a.restore_panels();
                        a.raise_group(0);
                    }
                }
            }
            glib::Propagation::Proceed
        });
        // Raising the taskbar item or any Soranix window brings all visible
        // panels above other apps without stealing focus from the clicked window.
        for (i, win) in self.windows.iter().enumerate() {
            let weak = Rc::downgrade(self);
            win.connect_is_active_notify(move |w| {
                if w.is_active() {
                    if let Some(a) = weak.upgrade() {
                        if i == 0 {
                            a.restore_panels();
                        }
                        a.raise_group(i);
                    }
                }
            });
        }
    }
    pub(super) fn tray_lost(&self) {
        if self.group.background.get() {
            self.restore_group();
            self.minimize_group()
        }
    }
}
