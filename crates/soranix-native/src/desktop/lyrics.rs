use super::*;

#[derive(Default)]
pub struct Timing {
    lines: RefCell<Vec<(i64, String)>>,
    current: Cell<Option<usize>>,
    offset: Cell<i32>,

    badge: gtk::Label,
    delay: gtk::Label,
}
fn timestamp(tag: &str) -> Option<i64> {
    let (m, s) = tag.split_once(':')?;
    let (s, f) = s.split_once('.').unwrap_or((s, ""));
    if !f.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let minutes = m.parse::<u32>().ok()?;
    let seconds = s.parse::<u8>().ok()?;
    if seconds >= 60 {
        return None;
    }
    let ms = f
        .bytes()
        .chain([b'0'; 3])
        .take(3)
        .fold(0, |v, b| v * 10 + (b - b'0') as i64);
    Some(i64::from(minutes) * 60000 + i64::from(seconds) * 1000 + ms)
}
fn parse(raw: &str) -> Vec<(i64, String)> {
    let mut lines = vec![];
    for line in raw.lines() {
        let mut text = line.trim();
        let mut times = vec![];
        while let Some((tag, rest)) = text.strip_prefix('[').and_then(|s| s.split_once(']')) {
            let Some(ms) = timestamp(tag) else { break };
            times.push(ms);
            text = rest.trim_start();
            if times.len() == 16 {
                break;
            }
        }
        for ms in times {
            lines.push((ms, text.to_owned()))
        }
    }
    lines.sort_by_key(|l| l.0);
    lines
}
const THEMES: [&str; 11] = [
    "Default", "Player", "Sunset", "Neon", "Paper", "Ocean", "Amber", "Karaoke", "Clean", "Fire",
    "Skin",
];
impl App {
    fn lyrics_theme(&self) -> &'static str {
        let cfg = self.cfg.borrow();
        THEMES
            .into_iter()
            .find(|name| *name == cfg.lyrics_theme && (*name != "Skin" || !self.p.borrow().classic))
            .unwrap_or("Default")
    }
    pub(super) fn apply_lyrics_theme(&self) {
        let name = self.lyrics_theme();
        self.lyrics_text
            .set_widget_name(if name == "Default" { "lyrics" } else { name });
    }

    pub fn timing_controls(self: &Rc<Self>, f: &gtk::Fixed) {
        let t = &self.timing;
        for l in [&t.badge, &t.delay] {
            l.set_widget_name("timer")
        }
        put(f, &t.badge, 404, 31, 68, 24);
        put(f, &t.delay, 41, 468, 55, 24);
        for (name, x, delta) in [("◀", 6, -100), ("▶", 160, 100), ("Sync", 101, 0)] {
            let a = self.clone();
            let b = button(name, move || {
                let t = &a.timing;
                t.offset.set(if delta == 0 {
                    0
                } else {
                    (t.offset.get() + delta).clamp(-30000, 30000)
                });
                t.delay
                    .set_text(&format!("{:.1}s", t.offset.get() as f64 / 1000.));
                a.tick_lyrics();
            });
            b.set_tooltip_text(Some(if delta == 0 {
                "Reset lyrics timing"
            } else {
                "Shift lyrics by 0.1 seconds"
            }));
            put(f, &b, x, 468, if delta == 0 { 54 } else { 30 }, 24);
        }
        let a = self.clone();
        put(
            f,
            &button("Theme", move || {
                let menu = popup::popup();
                let selected = a.lyrics_theme();
                for name in THEMES {
                    if name == "Skin" && a.p.borrow().classic {
                        continue;
                    }
                    let app = a.clone();
                    popup::check(&menu, name, selected == name, move || {
                        app.cfg.borrow_mut().lyrics_theme = name.into();
                        app.apply_lyrics_theme();
                        app.save();
                    });
                }
                popup::show(menu);
            }),
            196,
            468,
            68,
            24,
        );
        let a = self.clone();
        put(
            f,
            &button("Search", move || a.search_lyrics()),
            270,
            468,
            70,
            24,
        );
        self.apply_lyrics_theme();
        self.set_lyrics("");
    }
    pub fn set_lyrics(&self, raw: &str) {
        let t = &self.timing;
        let lines = parse(raw);
        t.current.set(None);
        t.offset.set(0);
        t.delay.set_text("0.0s");
        if lines.is_empty() {
            t.badge.set_text(if raw.is_empty() { "—" } else { "PLAIN" });
            self.lyrics_text.set_text(if raw.is_empty() {
                "No lyrics found"
            } else {
                raw
            });
        } else {
            t.badge.set_text("SYNCED");
        }
        t.lines.replace(lines);
        self.tick_lyrics();
    }
    pub fn tick_lyrics(&self) {
        let t = &self.timing;
        let lines = t.lines.borrow();
        if lines.is_empty() {
            return;
        }
        let delay = t.offset.get();
        let ms = (self.p.borrow().a.time().0 / 1_000_000) as i64 + delay as i64;
        let idx = lines.partition_point(|l| l.0 <= ms);
        if t.current.replace(Some(idx)) == Some(idx) {
            return;
        }
        let mut buffer = String::new();
        for j in [idx.checked_sub(2), idx.checked_sub(1), Some(idx)] {
            let active = j.is_some() && j == idx.checked_sub(1);
            let txt = j.and_then(|i| lines.get(i)).map_or("", |l| l.1.as_str());
            let size = if active { "large" } else { "medium" };
            let weight = if active { "bold" } else { "normal" };
            let alpha = if active { "100%" } else { "60%" };
            buffer.push_str(&format!(
                r#"<span size="{size}" weight="{weight}" alpha="{alpha}">{}</span>"#,
                glib::markup_escape_text(txt)
            ));
            buffer.push('\n');
        }
        self.lyrics_text.set_markup(buffer.trim_end_matches('\n'));
    }
}
#[test]
fn sync_tags_are_sorted_and_fractional_seconds_preserved() {
    assert_eq!(
        parse("[ar:Test]\n[01:02.015][00:01.2] A\n[00:03.45] B\n[99:90] C"),
        vec![(1200, "A".into()), (3450, "B".into()), (62015, "A".into())]
    );
}

impl App {
    fn search_lyrics(self: &Rc<Self>) {
        let Some(t) = self.p.borrow().queue.current().cloned() else {
            return;
        };
        let id = self.play_id.get();
        let Some(args) = self.prompt_with_values(
            "Search LRCLIB",
            &["Song title", "Artist"],
            false,
            &[&t.title, &t.artist],
        ) else {
            return;
        };
        if id != self.play_id.get() {
            return;
        }
        let a = self.clone();
        let client = self.services.client.clone();
        self.status("Searching LRCLIB…");
        self.services.task(
            async move {
                super::catalog::request(
                    client
                        .get("https://lrclib.net/api/search")
                        .timeout(Duration::from_secs(12))
                        .query(&[("track_name", &args[0]), ("artist_name", &args[1])]),
                )
                .await
            },
            move |result| {
                if id != a.play_id.get() {
                    return;
                }
                let Ok(v) = result else {
                    a.status("Could not reach LRCLIB");
                    return;
                };
                let best = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| {
                        let text = ["syncedLyrics", "plainLyrics"]
                            .iter()
                            .filter_map(|key| r[key].as_str())
                            .find(|s| !s.trim().is_empty())?;
                        let distance = (r["duration"].as_f64().unwrap_or_default() * 1000.0) as u64;
                        Some((distance.abs_diff(t.dur), text))
                    })
                    .min_by_key(|(delta, _)| *delta);
                if let Some((_, text)) = best {
                    a.set_lyrics(text);
                    a.status("Lyrics from LRCLIB")
                } else {
                    a.status("No lyrics found on LRCLIB")
                }
            },
        );
    }
}
