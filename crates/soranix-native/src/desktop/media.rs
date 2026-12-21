// Match by the canonical track link, never by an arbitrary active browser.
use super::*;
use gtk::{gio, glib::Variant};
use std::collections::HashMap;
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
type Dict = HashMap<String, Variant>;
#[derive(Clone)]
pub struct External {
    track: Track,
    bus: String,
    state: State,
    pos: u64,
    len: u64,
}
impl Player {
    pub fn time(&self) -> (u64, u64) {
        if let Some(clock) = &self.librespot_clock {
            let c = clock.lock().unwrap();
            if c.active {
                return c.current_time_ns();
            }
        }
        self.external
            .as_ref()
            .map(|e| (e.pos, e.len.max(1)))
            .unwrap_or_else(|| self.a.time())
    }
    pub fn state(&self) -> State {
        self.external
            .as_ref()
            .map(|e| e.state)
            .unwrap_or(self.a.state)
    }
}
async fn call(
    c: &gio::DBusConnection,
    bus: &str,
    interface: &str,
    method: &str,
    args: Option<&Variant>,
) -> Option<Variant> {
    let path = if interface == "org.freedesktop.DBus" {
        "/org/freedesktop/DBus"
    } else {
        PATH
    };
    c.call_future(
        Some(bus),
        path,
        interface,
        method,
        args,
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        1200,
    )
    .await
    .ok()
}
fn metadata(track: &Track, bus: &str, props: &Dict) -> Option<External> {
    let tags = props.get("Metadata")?.get::<Dict>()?;
    let mut found = catalog::link(tags.get("xesam:url")?.str()?)?;
    if track.key() != found.key() {
        return None;
    }
    found.title = tags
        .get("xesam:title")
        .and_then(|v| v.str())
        .unwrap_or(&track.title)
        .to_owned();
    found.artist = tags
        .get("xesam:artist")
        .and_then(|v| v.get::<Vec<String>>())
        .map(|a| a.join(", "))
        .unwrap_or_else(|| track.artist.clone());
    let state = match props.get("PlaybackStatus")?.str()? {
        "Playing" => State::Playing,
        "Paused" => State::Paused,
        _ => State::Null,
    };
    let nanos = |v: Option<&Variant>| {
        v.and_then(|v| v.get::<i64>())
            .map(|v| (v.max(0) as u64).saturating_mul(1000))
    };
    let pos = nanos(props.get("Position")).unwrap_or(0);
    let len =
        nanos(tags.get("mpris:length")).unwrap_or_else(|| track.dur.saturating_mul(1_000_000));
    found.dur = len / 1_000_000;
    Some(External {
        track: found,
        bus: bus.into(),
        state,
        pos,
        len,
    })
}
async fn read(c: &gio::DBusConnection, bus: &str, track: &Track) -> Option<External> {
    let r = call(
        c,
        bus,
        "org.freedesktop.DBus.Properties",
        "GetAll",
        Some(&(PLAYER,).to_variant()),
    )
    .await?;
    metadata(track, bus, &r.try_child_value(0)?.get::<Dict>()?)
}
async fn find(c: &gio::DBusConnection, track: &Track) -> Option<External> {
    let names = call(
        c,
        "org.freedesktop.DBus",
        "org.freedesktop.DBus",
        "ListNames",
        None,
    )
    .await?
    .try_child_value(0)?
    .get::<Vec<String>>()?;
    for name in names
        .into_iter()
        .filter(|s| s.starts_with("org.mpris.MediaPlayer2."))
        .take(24)
    {
        if let Some(player) = read(c, &name, track).await {
            return Some(player);
        }
    }
    None
}
async fn send(player: External, action: &str, seek: Option<f64>) -> bool {
    let Ok(c) = gio::bus_get_future(gio::BusType::Session).await else {
        return false;
    };
    let Some(current) = read(&c, &player.bus, &player.track).await else {
        return false;
    };
    if action == "Volume" {
        let args = (
            PLAYER,
            "Volume",
            seek.unwrap_or_default().clamp(0., 1.).to_variant(),
        )
            .to_variant();
        return call(
            &c,
            &player.bus,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some(&args),
        )
        .await
        .is_some();
    }
    let args = if let Some(f) = seek {
        if current.len == 0 {
            return false;
        }
        let offset = ((current.len as f64 * f.clamp(0., 1.) - current.pos as f64) / 1000.) as i64;
        Some((offset,).to_variant())
    } else {
        None
    };
    call(&c, &player.bus, PLAYER, action, args.as_ref())
        .await
        .is_some()
}
pub async fn has_mpris_spotify() -> bool {
    let Ok(c) = gio::bus_get_future(gio::BusType::Session).await else {
        return false;
    };
    let Some(r) = call(
        &c,
        "org.freedesktop.DBus",
        "org.freedesktop.DBus",
        "ListNames",
        None,
    )
    .await
    else {
        return false;
    };
    r.try_child_value(0)
        .and_then(|v| v.get::<Vec<String>>())
        .is_some_and(|names| {
            names
                .iter()
                .any(|s| s.starts_with("org.mpris.MediaPlayer2.spotify"))
        })
}
impl App {
    pub fn external_command(self: &Rc<Self>, action: &'static str, seek: Option<f64>) -> bool {
        let Some(player) = self.p.borrow().external.clone() else {
            return false;
        };
        let a = self.clone();
        let id = self.play_id.get();
        let serial = seek.map(|_| {
            let n = a.media_serial.get().wrapping_add(1);
            a.media_serial.set(n);
            n
        });
        glib::MainContext::default().spawn_local(async move {
            if let Some(n) = serial {
                glib::timeout_future(Duration::from_millis(85)).await;
                if id != a.play_id.get() || n != a.media_serial.get() {
                    return;
                }
            }
            if !send(player, action, seek).await && a.play_id.get() == id {
                a.status("Control unavailable in the external player");
            }
        });
        true
    }
    pub fn attach_external_mpris(self: &Rc<Self>, track: Track) {
        let a = self.clone();
        let id = self.play_id.get();
        glib::MainContext::default().spawn_local(async move {
            let Ok(c) = gio::bus_get_future(gio::BusType::Session).await else {
                return;
            };
            let mut player = None;
            for _ in 0..10 {
                if a.play_id.get() != id {
                    return;
                }
                player = find(&c, &track).await;
                if player.is_some() {
                    break;
                }
                glib::timeout_future(Duration::from_secs(1)).await;
            }
            if a.play_id.get() != id {
                return;
            }
            let Some(mut current) = player else {
                return;
            };
            let bus = current.bus.clone();
            a.song.set_text(&current.track.title);
            a.artist.set_text(&current.track.artist);
            while a.play_id.get() == id {
                a.p.borrow_mut().external = Some(current);
                a.views[0].queue_draw();
                a.views[2].queue_draw();
                glib::timeout_future(Duration::from_secs(1)).await;
                if a.play_id.get() != id {
                    return;
                }
                let Some(next) = read(&c, &bus, &track).await else {
                    if a.play_id.get() == id {
                        a.p.borrow_mut().external = None;
                        a.redraw();
                    }
                    return;
                };
                current = next;
            }
        });
    }
    pub fn open_external(self: &Rc<Self>, track: Track) {
        let a = self.clone();
        let id = self.play_id.get();
        self.status("Looking for the track in your desktop players…");
        glib::MainContext::default().spawn_local(async move {
            let bus = gio::bus_get_future(gio::BusType::Session).await.ok();
            let mut player = if let Some(c) = &bus {
                find(c, &track).await
            } else {
                None
            };
            if a.play_id.get() != id {
                return;
            }
            if let Some(e) = player.as_ref() {
                if e.state != State::Playing {
                    let _ = send(e.clone(), "Play", None).await;
                }
            } else {
                let link = if track.service == SP
                    && gio::AppInfo::default_for_uri_scheme("spotify").is_some()
                {
                    format!("spotify:track:{}", track.id)
                } else {
                    track.uri.to_string()
                };
                if !catalog::open(&link) {
                    a.status("Unable to launch the external player");
                    return;
                }
                a.status("Start playback in the external player");
            }
            let Some(c) = bus else { return };
            for _ in 0..12 {
                if player.is_some() {
                    break;
                }
                glib::timeout_future(Duration::from_secs(1)).await;
                if a.play_id.get() != id {
                    return;
                }
                player = find(&c, &track).await;
            }
            if a.play_id.get() != id {
                return;
            }
            let Some(mut current) = player else {
                a.status("External player did not expose this track to Linux media controls");
                return;
            };
            let bus = current.bus.clone();
            a.song.set_text(&current.track.title);
            a.artist.set_text(&current.track.artist);
            a.status("Connected to external player");
            {
                let mut p = a.p.borrow_mut();
                if let Some(index) = p.queue.index() {
                    p.queue.tracks[index] = current.track.clone();
                }
            }
            a.lib.replace_link_metadata(&current.track);
            a.refresh_queue();
            while a.play_id.get() == id {
                a.p.borrow_mut().external = Some(current);
                a.views[0].queue_draw();
                a.views[2].queue_draw();
                glib::timeout_future(Duration::from_secs(1)).await;
                if a.play_id.get() != id {
                    return;
                }
                let Some(next) = read(&c, &bus, &track).await else {
                    if a.play_id.get() == id {
                        a.p.borrow_mut().external = None;
                        a.status("External track changed or player closed");
                        a.redraw();
                    }
                    return;
                };
                current = next;
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_controls_matching_track() {
    let t = catalog::link("https://youtu.be/abcdefghijk").unwrap();
    let tags = Dict::from([
        ("xesam:url".into(), t.uri.as_str().to_variant()),
        ("mpris:length".into(), 12345i64.to_variant()),
    ]);
    let props = Dict::from([
        ("Metadata".into(), tags.to_variant()),
        ("PlaybackStatus".into(), "Playing".to_variant()),
    ]);
    assert_eq!(metadata(&t, "test", &props).unwrap().len, 12345000);
    let different = catalog::link("https://youtu.be/ABCDEFGHIJK").unwrap();
    assert!(metadata(&different, "test", &props).is_none());
}
}
