use super::*;
use gtk::Orientation::{Horizontal, Vertical};

impl App {
    fn comments_window(self: &Rc<Self>) -> &gtk::Window {
        self.now.comments.get_or_init(|| {
            let w = gtk::Window::new(gtk::WindowType::Toplevel);
            w.set_title("Soranix Comments");
            w.set_widget_name("native");
            w.set_decorated(false);
            w.set_keep_above(self.cfg.borrow().on_top);
            w.set_skip_taskbar_hint(true);
            w.set_default_size(370, 300);
            let weak = Rc::downgrade(self);
            w.connect_delete_event(|w, _| {
                w.hide();
                glib::Propagation::Stop
            });
            w.connect_hide(move |_| {
                if let Some(a) = weak.upgrade() {
                    a.sync_now();
                }
            });
            let weak = Rc::downgrade(self);
            w.connect_configure_event(move |w, _| {
                if let Some(a) = weak.upgrade() {
                    let (x, y) = w.position();
                    let (width, height) = w.size();
                    a.now.geometry.set(Some((x, y, width, height)))
                }
                false
            });
            w
        })
    }
    pub(super) fn comments(self: &Rc<Self>, overlay: bool) {
        let t = self.p.borrow().queue.current().cloned();
        let Some(t) = t.filter(|t| matches!(t.service, 5 | YT)) else {
            if let Some(w) = self.now.comments.get() {
                w.hide()
            }
            self.status("Play a YouTube Music or SoundCloud track first");
            return;
        };
        let generation = self.play_id.get();
        let a = self.clone();
        let s = self.services.clone();
        let sc = t.service == 5;
        let id = t.id.clone();
        if !overlay {
            self.show_comments(&t, None);
        }
        self.services.task(
            async move {
                if sc {
                    s.dispatch(5, "comments", vec![json!(id)])
                        .await
                        .unwrap_or_default()
                } else {
                    soranix_core::yt_comments::YtCommentsClient::new(s.client.clone())
                        .yt_comments(&id, None)
                        .await
                }
            },
            move |v| {
                if generation != a.play_id.get() {
                    return;
                }
                a.comments_feed.replace(
                    v["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| r["text"].as_str())
                        .take(50)
                        .map(|s| s.chars().take(100).collect())
                        .collect(),
                );
                if !overlay && a.now.comments.get().is_some_and(|w| w.is_visible()) {
                    a.show_comments(&t, Some(v))
                }
            },
        );
    }
    fn show_replies(self: &Rc<Self>, ctx: Value, token: String) {
        let dialog = gtk::Dialog::with_buttons(
            Some("Replies"),
            Some(self.comments_window()),
            gtk::DialogFlags::DESTROY_WITH_PARENT,
            &[("Close", gtk::ResponseType::Close)],
        );
        dialog.set_widget_name("native");
        classic_responses(&dialog);
        dialog.set_default_size(370, 300);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        let label = gtk::Label::new(Some("Loading replies…"));
        label.set_line_wrap(true);
        label.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_max_width_chars(40);
        label.set_selectable(true);
        label.set_valign(gtk::Align::Start);
        scroll.add(&label);
        dialog.content_area().pack_start(&scroll, true, true, 0);
        dialog.connect_response(|w, _| w.close());
        dialog.show_all();
        let client = self.services.client.clone();
        self.services.task(
            async move {
                soranix_core::yt_comments::YtCommentsClient::new(client)
                    .yt_comments_more(&ctx, &token, None)
                    .await
            },
            move |data| {
                let text = data["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|v| {
                        format!(
                            "{}\n{}",
                            v["user"].as_str().unwrap_or(""),
                            v["text"].as_str().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                label.set_text(if text.is_empty() {
                    "No replies available"
                } else {
                    &text
                });
            },
        );
    }
    fn show_comments(self: &Rc<Self>, t: &Track, result: Option<Value>) {
        let w = self.comments_window();
        if let Some(child) = w.child() {
            w.remove(&child)
        }
        let outer = gtk::Box::new(Vertical, 4);
        outer.set_border_width(6);
        let top = gtk::Box::new(Horizontal, 3);
        let title = gtk::EventBox::new();
        title.add(&gtk::Label::new(Some("══════   SORANIX COMMENTS   ══════")));
        let weak = w.downgrade();
        title.connect_button_press_event(move |_, e| {
            if let Some(w) = weak.upgrade() {
                let (x, y) = e.root();
                w.begin_move_drag(1, x as i32, y as i32, e.time())
            }
            glib::Propagation::Stop
        });
        top.pack_start(&title, true, true, 0);
        let weak = w.downgrade();
        top.pack_end(
            &button("×", move || {
                if let Some(w) = weak.upgrade() {
                    w.hide()
                }
            }),
            false,
            false,
            0,
        );
        outer.pack_start(&top, false, false, 0);
        let data = result.as_ref().unwrap_or(&Value::Null);
        let rows = data["items"].as_array().map_or(&[][..], Vec::as_slice);
        let status = if result.is_none() {
            "Loading comments…".to_string()
        } else if data.is_null() {
            "Could not load comments".into()
        } else if data["disabled"] == true {
            "Comments disabled".into()
        } else {
            format!("{} Comments", rows.len())
        };
        let heading = gtk::Label::new(Some(&format!("{status}    ·    {}", t.title)));
        heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
        heading.set_xalign(0.);
        outer.pack_start(&heading, false, false, 1);
        if t.service == 5 {
            let form = gtk::Box::new(Horizontal, 3);
            let entry = gtk::Entry::new();
            entry.set_placeholder_text(Some("Add a SoundCloud comment…"));
            form.pack_start(&entry, true, true, 0);
            let a = self.clone();
            let id = t.id.clone();
            let generation = self.play_id.get();
            form.pack_end(
                &button("Comment", move || {
                    let text = entry.text().to_string();
                    if text.trim().is_empty() || generation != a.play_id.get() {
                        return;
                    }
                    let svc = a.services.clone();
                    let app = a.clone();
                    let id = id.clone();
                    let ms = a.p.borrow().time().0 / 1000000;
                    a.services.task(
                        async move {
                            svc.dispatch(5, "postComment", vec![json!(id), json!(text), json!(ms)])
                                .await
                        },
                        move |r| {
                            if generation != app.play_id.get() {
                                return;
                            }
                            if r.is_ok() {
                                if app.now.comments.get().is_some_and(|w| w.is_visible()) {
                                    app.comments(false)
                                }
                            } else {
                                app.status("Could not post. Check your SoundCloud session.")
                            }
                        },
                    );
                }),
                false,
                false,
                0,
            );
            outer.pack_start(&form, false, false, 0);
        }
        let sc = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        sc.set_widget_name("comments");
        sc.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        let list = gtk::Box::new(Vertical, 8);
        list.set_border_width(7);
        for r in rows {
            let user = glib::markup_escape_text(r["user"].as_str().unwrap_or(""));
            let body = glib::markup_escape_text(r["text"].as_str().unwrap_or(""));
            let time = glib::markup_escape_text(
                r["time"]
                    .as_str()
                    .or_else(|| r["at"].as_str())
                    .unwrap_or(""),
            );
            let label = gtk::Label::new(None);
            label.set_widget_name("message");
            let likes = glib::markup_escape_text(r["likes"].as_str().unwrap_or_default());
            let mut meta = String::new();
            if !likes.is_empty() {
                meta.push_str(&format!("\n<small>♥ {likes}</small>"));
            }
            if let Some(token) = r["replyToken"].as_str().filter(|t| !t.is_empty()) {
                let replies = glib::markup_escape_text(r["replies"].as_str().unwrap_or_default());
                if meta.is_empty() {
                    meta.push('\n')
                }
                meta.push_str(&format!(
                    "  <a href=\"replies\"><small>{replies} Replies ▾</small></a>"
                ));
                let token = token.to_owned();
                let ctx = data["ctx"].clone();
                let weak = Rc::downgrade(self);
                label.connect_activate_link(move |_, _| {
                    if let Some(a) = weak.upgrade() {
                        a.show_replies(ctx.clone(), token.clone())
                    }
                    glib::Propagation::Stop
                });
            }
            label.set_markup(&format!(
                "<b>{user}</b>  <small>{time}</small>\n{body}{meta}"
            ));
            label.set_line_wrap(true);
            label.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
            label.set_max_width_chars(32);
            label.set_selectable(true);
            label.set_xalign(0.);
            list.pack_start(&label, false, false, 2);
        }
        sc.add(&list);
        outer.pack_start(&sc, true, true, 0);
        let footer = gtk::Box::new(Horizontal, 4);
        let filter = gtk::Entry::new();
        filter.set_placeholder_text(Some("Filter comments"));
        filter.connect_changed(move |e| {
            let q = e.text().to_lowercase();
            for row in list.children() {
                if let Ok(l) = row.downcast::<gtk::Label>() {
                    l.set_visible(l.text().to_lowercase().contains(&q))
                }
            }
        });
        footer.pack_start(&filter, true, true, 0);
        footer.pack_start(
            &button("Theme", move || {
                sc.set_widget_name(if sc.widget_name() == "comments-alt" {
                    "comments"
                } else {
                    "comments-alt"
                })
            }),
            false,
            false,
            0,
        );
        let weak = w.downgrade();
        footer.pack_start(
            &button("Hide", move || {
                if let Some(w) = weak.upgrade() {
                    w.hide()
                }
            }),
            false,
            false,
            0,
        );
        let grip = gtk::EventBox::new();
        grip.add(&gtk::Label::new(Some("◢")));
        let weak = w.downgrade();
        grip.connect_button_press_event(move |_, e| {
            if let Some(w) = weak.upgrade() {
                let (x, y) = e.root();
                w.begin_resize_drag(
                    gtk::gdk::WindowEdge::SouthEast,
                    1,
                    x as i32,
                    y as i32,
                    e.time(),
                )
            }
            glib::Propagation::Stop
        });
        footer.pack_end(&grip, false, false, 0);
        outer.pack_end(&footer, false, false, 0);
        w.add(&outer);
        if !w.is_visible() {
            let (x, y) = self.windows[6].position();
            let (x, y, width, height) = self.now.geometry.get().unwrap_or((x, y - 302, 370, 300));
            let screen = workarea();
            w.resize(width, height);
            w.move_(
                x.clamp(screen.x(), screen.x() + (screen.width() - width).max(0)),
                y.clamp(screen.y(), screen.y() + (screen.height() - height).max(0)),
            );
        }
        w.show_all();
        self.sync_now();
    }
}
