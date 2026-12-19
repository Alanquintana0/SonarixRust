use super::*;
use gtk::gdk::WindowState;
#[derive(Default)]
pub(super) struct WindowGroup {
    pub visible: RefCell<Option<Vec<bool>>>,
    comments: Cell<bool>,
    background: Cell<bool>,
}
impl App {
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
        let weak = Rc::downgrade(self);
        main.connect_window_state_event(move |_, e| {
            if e.changed_mask().contains(WindowState::ICONIFIED) {
                if let Some(a) = weak.upgrade() {
                    if e.new_window_state().contains(WindowState::ICONIFIED) {
                        a.park_panels()
                    } else {
                        a.restore_panels()
                    }
                }
            }
            glib::Propagation::Proceed
        });
        // Some taskbars activate the player before sending the restored state.
        let weak = Rc::downgrade(self);
        main.connect_is_active_notify(move |w| {
            if w.is_active() {
                if let Some(a) = weak.upgrade() {
                    a.restore_panels()
                }
            }
        });
    }
    pub(super) fn tray_lost(&self) {
        if self.group.background.get() {
            self.restore_group();
            self.minimize_group()
        }
    }
}
