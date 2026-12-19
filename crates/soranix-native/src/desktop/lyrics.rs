use super::*;

#[derive(Default)]
pub struct Timing {
    lines: RefCell<Vec<(i64, String)>>,
    current: Cell<Option<usize>>,
    offset: Cell<i32>,
    fill: Cell<usize>,
    transition: Cell<u8>,
    center: Cell<i32>,
    previous: Cell<i32>,
    pub(super) revision: Cell<u64>,
    pub(super) scroll: RefCell<Option<gtk::Adjustment>>,
    timer: RefCell<Option<gtk::TickCallbackId>>,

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
        self.timing.fill.set(usize::MAX);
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
    pub fn set_lyrics(self: &Rc<Self>, raw: &str) {
        if let Some(timer) = self.timing.timer.take() {
            timer.remove();
        }
        let t = &self.timing;
        t.revision.set(t.revision.get().wrapping_add(1));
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
            let weak = Rc::downgrade(self);
            t.timer
                .replace(Some(self.lyrics_text.add_tick_callback(move |_, _| {
                    let Some(app) = weak.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    if app.lyrics_text.is_mapped() && app.p.borrow().state() == State::Playing {
                        app.tick_lyrics();
                    }
                    glib::ControlFlow::Continue
                })));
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
        let ms = (self.p.borrow().time().0 / 1_000_000) as i64 + i64::from(t.offset.get());
        let idx = lines.partition_point(|l| l.0 <= ms);
        let (start, text) = idx
            .checked_sub(1)
            .map(|i| (lines[i].0, lines[i].1.as_str()))
            .unwrap_or((0, "● ● ●"));
        let elapsed = (ms - start).max(0);
        let gap = lines.get(idx).map(|l| l.0 - start);
        let fill = fill_index(text, elapsed, gap);
        let changed = t.current.replace(Some(idx)) != Some(idx);
        let phase = if idx == 0 {
            1.0
        } else {
            transition(elapsed, gap)
        };
        let fade = (phase * 100.).round() as u8;
        let fading = t.transition.replace(fade) != fade;
        if t.fill.replace(fill) != fill || changed || fading {
            let ink = self
                .lyrics_text
                .style_context()
                .color(gtk::StateFlags::NORMAL);
            let paper = self.lyrics_theme() == "Paper";
            let highlight = |amount: f64| {
                let channel = |v: f64| {
                    let target = if paper { 0.0 } else { 1.0 };
                    ((v + (target - v) * amount * 0.4) * 255.).round() as u8
                };
                format!(
                    "#{:02x}{:02x}{:02x}",
                    channel(ink.red()),
                    channel(ink.green()),
                    channel(ink.blue())
                )
            };
            let lit_color = highlight(1.);
            let previous_color = highlight(1. - phase);
            // Keep a bounded window of lines, including padding at both ends.
            let mut markup = String::new();
            let mut bytes = 0;
            for row in -6..=6 {
                let line = idx as isize + row;
                let value = if line == 0 {
                    "● ● ●"
                } else {
                    lines.get((line - 1) as usize).map_or("", |l| l.1.as_str())
                };
                if row == -1 {
                    t.previous.set(bytes);
                }
                if row == 0 {
                    t.center.set(bytes);
                }
                // Cross-fade both lines while the viewport travels between them.
                let (alpha, emphasis) = match row {
                    -1 => (100 - (fade * 2 / 5) * 2, 100 - fade),
                    0 => (90 + fade / 10, fade),
                    1 => (50 + fade * 2 / 5, 0),
                    n if n < 0 => (18, 0),
                    _ => (48, 0),
                };
                let size = 100 + emphasis / 7;
                let weight = 400 + u16::from(emphasis) * 3;
                let split = if row == 0 {
                    fill
                } else if row == -1 && fade < 100 {
                    value.len()
                } else {
                    0
                };
                let lit_color = if row == -1 {
                    &previous_color
                } else {
                    &lit_color
                };
                let (lit, rest) = value.split_at(split);
                markup.push_str(&format!(
                    r#"<span size="{size}%" weight="{weight}" alpha="{alpha}%"><span foreground="{lit_color}">{}</span>{}</span>"#,
                    glib::markup_escape_text(lit), glib::markup_escape_text(rest)
                ));
                // A shorter spacer keeps the line pitch near the original 28px.
                markup.push_str("\n<span size=\"65%\"> </span>\n");
                bytes += value.len() as i32 + 3;
            }
            self.lyrics_text.set_markup(&markup);
        }
        if let (Some(adj), Some(layout)) = (t.scroll.borrow().as_ref(), self.lyrics_text.layout()) {
            let middle = |index| {
                let pos = layout.index_to_pos(index);
                (pos.y() + pos.height() / 2) as f64 / gtk::pango::SCALE as f64
            };
            // The text window shifts by one row at each timestamp. Start at the
            // previous line's new location and ease to the current line.
            let mut y = middle(t.center.get());
            if phase < 1.0 {
                y += (middle(t.previous.get()) - y) * (1.0 - phase);
            }
            let target = y + self.lyrics_text.layout_offsets().1 as f64 - adj.page_size() / 2.;
            if (target - adj.value()).abs() > 0.5 {
                adj.set_value(target);
            }
        }
    }
}

impl Timing {
    pub(super) fn active_line(&self) -> Option<String> {
        let i = self.current.get()?.checked_sub(1)?;
        Some(self.lines.borrow().get(i)?.1.clone())
    }
}

// Ease in and out, finishing before the next timestamp even in fast passages.
fn transition(elapsed: i64, gap: Option<i64>) -> f64 {
    let duration = gap.unwrap_or(560).clamp(1, 560);
    let x = (elapsed as f64 / duration as f64).clamp(0., 1.);
    x * x * (3. - 2. * x)
}

#[test]
fn transition_is_gentle_and_finishes_before_the_next_line() {
    assert_eq!(transition(0, None), 0.);
    assert!(transition(40, None) < 0.02);
    assert_eq!(transition(280, None), 0.5);
    assert_eq!(transition(200, Some(200)), 1.);
}

// Like the original player, estimate progress within a line without stretching
// short phrases across instrumental gaps. Split only at UTF-8 boundaries.
fn fill_index(text: &str, elapsed: i64, gap: Option<i64>) -> usize {
    let count = text.chars().filter(|c| !c.is_whitespace()).count() as i64;
    let duration = (85 * count).max(1200).min(gap.unwrap_or(i64::MAX)).max(1);
    if elapsed >= duration {
        return text.len();
    }
    text.char_indices()
        .filter(|(_, c)| !c.is_whitespace())
        .nth((elapsed * count / duration) as usize)
        .map_or(text.len(), |(i, _)| i)
}

// LRCLIB sometimes lists several studio, live and excerpt versions together.
fn best_match<'a>(rows: &'a [Value], t: &Track, artist_known: bool) -> Option<&'a str> {
    let mut candidate_artist = None;
    let mut best = None;
    for row in rows {
        let eq = |key: &str, value: &str| {
            row[key]
                .as_str()
                .is_some_and(|name| name.trim().eq_ignore_ascii_case(value.trim()))
        };
        if !eq("trackName", &t.title) {
            continue;
        }
        let delta = if t.dur == 0 {
            // Keep provider order instead of treating zero as a target duration.
            0
        } else if let Some(seconds) = row["duration"].as_f64() {
            ((seconds * 1000.) as u64).abs_diff(t.dur)
        } else {
            continue;
        };
        if delta > 5000 {
            continue;
        }
        if !artist_known {
            // Title alone is ambiguous. Require a near-exact length and one artist.
            if t.dur == 0 || delta > 2000 {
                continue;
            }
            let Some(name) = row["artistName"].as_str().filter(|s| !s.trim().is_empty()) else {
                continue;
            };
            if !eq("artistName", candidate_artist.get_or_insert(name)) {
                return None;
            }
        }
        let synced = row["syncedLyrics"]
            .as_str()
            .filter(|s| !parse(s).is_empty());
        let Some(value) = synced
            .or_else(|| row["plainLyrics"].as_str())
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        let score = (
            synced.is_none(),
            artist_known && !eq("artistName", &t.artist),
            delta,
            !t.album.is_empty() && !eq("albumName", &t.album),
        );
        if best.is_none_or(|(old, _)| score < old) {
            best = Some((score, value));
        }
    }
    best.map(|(_, text)| text)
}

pub(super) async fn public_lyrics(client: &reqwest::Client, t: &Track) -> String {
    let artist_known = !t.artist.trim().is_empty() && !(t.service == YT && ytm::missing_artist(t));
    if !t.title.trim().is_empty() && (artist_known || t.dur > 0) {
        let mut request = client
            .get("https://lrclib.net/api/search")
            .header("User-Agent", concat!("Soranix/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(8))
            .query(&[("track_name", t.title.trim())]);
        if artist_known {
            request = request.query(&[("artist_name", t.artist.trim())]);
        }
        if let Ok(Value::Array(rows)) = catalog::request(request).await {
            if let Some(text) = best_match(&rows, t, artist_known) {
                return text.into();
            }
        }
    }
    if t.service == YT {
        return ytm::lyrics(&t.id).await.unwrap_or_default();
    }
    String::new()
}

#[test]
fn match_versions_without_preferring_a_short_clip() {
    let mut t = Track::empty();
    t.title = "Ball Tongue".into();
    t.artist = "Korn".into();
    let mut rows = vec![
        json!({"trackName":"Ball Tongue","artistName":"Korn","duration":269,"plainLyrics":"plain"}),
        json!({"trackName":"Ball Tongue","artistName":"Korn","duration":269,"syncedLyrics":"[00:42.24] timed"}),
        json!({"trackName":"Ball Tongue","artistName":"Korn","duration":5,"syncedLyrics":"[00:01] clip"}),
    ];
    assert_eq!(best_match(&rows, &t, true), Some("[00:42.24] timed"));
    assert!(best_match(&rows, &t, false).is_none());
    t.dur = 269000;
    assert_eq!(best_match(&rows, &t, false), Some("[00:42.24] timed"));
    rows.push(json!({"trackName":"Ball Tongue","artistName":"Other","duration":269,"syncedLyrics":"[00:00] other"}));
    assert!(best_match(&rows, &t, false).is_none());
    t.dur = 240000;
    assert!(best_match(&rows, &t, true).is_none());
}

#[test]
fn fill_respects_multibyte_text_and_next_line() {
    assert_eq!(fill_index("á bc", 300, Some(900)), 3);
    assert_eq!(fill_index("á bc", 900, Some(900)), 5);
    assert_eq!(fill_index("test", 1200, Some(10000)), 4);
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
                    .min_by_key(|(delta, text)| {
                        (
                            t.dur != 0 && *delta > 5000,
                            parse(text).is_empty(),
                            if t.dur == 0 { 0 } else { *delta },
                        )
                    });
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
