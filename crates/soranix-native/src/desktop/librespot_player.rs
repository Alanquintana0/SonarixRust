// Native Spotify Premium audio streaming via librespot, feeding decoded F32LE
// PCM into Soranix's GStreamer playbin (appsrc://) so EQ, balance, soft-volume,
// spectrum analyzer, oscilloscope, and all 17 visualizers work natively.
use gstreamer::{self as gst, prelude::*};
use librespot_core::{
    authentication::Credentials, cache::Cache, config::SessionConfig, session::Session, SpotifyUri,
};
use librespot_playback::{
    audio_backend::{Sink, SinkError, SinkResult},
    config::{Bitrate, PlayerConfig},
    convert::Converter,
    decoder::AudioPacket,
    mixer::NoOpVolume,
    player::{Player, PlayerEvent},
};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub(super) struct LibrespotClock {
    pub active: bool,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub updated_at: Instant,
}

impl Default for LibrespotClock {
    fn default() -> Self {
        Self {
            active: false,
            playing: false,
            position_ms: 0,
            duration_ms: 0,
            updated_at: Instant::now(),
        }
    }
}

impl LibrespotClock {
    pub fn current_time_ns(&self) -> (u64, u64) {
        let mut pos = self.position_ms;
        if self.playing {
            pos = pos.saturating_add(self.updated_at.elapsed().as_millis() as u64);
        }
        if self.duration_ms > 0 {
            pos = pos.min(self.duration_ms);
        }
        (
            pos.saturating_mul(1_000_000),
            self.duration_ms.max(1).saturating_mul(1_000_000),
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum LibrespotUiEvent {
    EndOfTrack(u64),
    Unavailable(u64),
    Playing(u64),
    Paused(u64),
}

struct GstPcmSink {
    appsrc_slot: Arc<Mutex<Option<gst::Element>>>,
    stop_flag: Arc<AtomicBool>,
}

impl GstPcmSink {
    fn new(appsrc_slot: Arc<Mutex<Option<gst::Element>>>, stop_flag: Arc<AtomicBool>) -> Self {
        Self {
            appsrc_slot,
            stop_flag,
        }
    }
}

impl Sink for GstPcmSink {
    fn start(&mut self) -> SinkResult<()> {
        self.stop_flag.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn stop(&mut self) -> SinkResult<()> {
        self.stop_flag.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        if self.stop_flag.load(Ordering::SeqCst) {
            return Ok(());
        }
        let samples = match packet {
            AudioPacket::Samples(s) => s,
            AudioPacket::Raw(_) => return Ok(()),
        };
        if samples.is_empty() {
            return Ok(());
        }
        let f32s = converter.f64_to_f32(&samples);
        let mut bytes = Vec::with_capacity(f32s.len() * 4);
        for s in f32s {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let src = loop {
            if self.stop_flag.load(Ordering::SeqCst) {
                return Ok(());
            }
            if let Some(el) = self.appsrc_slot.lock().unwrap().clone() {
                break el;
            }
            if Instant::now() >= deadline {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let mut buf = gst::Buffer::with_size(bytes.len())
            .map_err(|e| SinkError::OnWrite(e.to_string()))?;
        {
            let buf_ref = buf
                .get_mut()
                .ok_or_else(|| SinkError::OnWrite("Buffer not writable".into()))?;
            let mut map = buf_ref
                .map_writable()
                .map_err(|e| SinkError::OnWrite(e.to_string()))?;
            map.as_mut_slice().copy_from_slice(&bytes);
        }
        let flow = src.emit_by_name::<gst::FlowReturn>("push-buffer", &[&buf]);
        match flow {
            gst::FlowReturn::Ok | gst::FlowReturn::Flushing | gst::FlowReturn::Eos => Ok(()),
            other => Err(SinkError::OnWrite(format!("appsrc push failed: {other:?}"))),
        }
    }
}

type UiCallback = Box<dyn Fn(LibrespotUiEvent) + Send + Sync>;

pub(super) struct LibrespotEngine {
    appsrc_slot: Arc<Mutex<Option<gst::Element>>>,
    stop_flag: Arc<AtomicBool>,
    pub clock: Arc<Mutex<LibrespotClock>>,
    active_play_id: Arc<AtomicU64>,
    connect_lock: tokio::sync::Mutex<()>,
    session: Mutex<Option<Session>>,
    player: Mutex<Option<Arc<Player>>>,
    ui_cb: Arc<Mutex<Option<UiCallback>>>,
}

impl LibrespotEngine {
    pub fn new(appsrc_slot: Arc<Mutex<Option<gst::Element>>>) -> Self {
        Self {
            appsrc_slot,
            stop_flag: Arc::new(AtomicBool::new(false)),
            clock: Arc::new(Mutex::new(LibrespotClock::default())),
            active_play_id: Arc::new(AtomicU64::new(0)),
            connect_lock: tokio::sync::Mutex::new(()),
            session: Mutex::new(None),
            player: Mutex::new(None),
            ui_cb: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_active(&self) -> bool {
        self.clock.lock().unwrap().active
    }

    pub fn set_ui_callback(&self, cb: impl Fn(LibrespotUiEvent) + Send + Sync + 'static) {
        *self.ui_cb.lock().unwrap() = Some(Box::new(cb));
    }

    pub async fn ensure_connected(
        &self,
        access_token: &str,
        cache_dir: &Path,
    ) -> std::result::Result<bool, String> {
        let _guard = self.connect_lock.lock().await;
        if let Some(existing) = self.session.lock().unwrap().clone() {
            if !existing.is_invalid() && self.player.lock().unwrap().is_some() {
                return Ok(existing.get_user_attribute("type").as_deref() == Some("premium"));
            }
        }
        let cache = Cache::new(Some(cache_dir), None::<&Path>, None::<&Path>, None).ok();
        let mut connected_session: Option<Session> = None;

        if !access_token.is_empty() {
            let s = Session::new(SessionConfig::default(), cache.clone());
            match s
                .connect(Credentials::with_access_token(access_token), true)
                .await
            {
                Ok(()) => connected_session = Some(s),
                Err(e) => {
                    s.shutdown();
                    if let Some(cached) = cache.as_ref().and_then(Cache::credentials) {
                        let s2 = Session::new(SessionConfig::default(), cache.clone());
                        if s2.connect(cached, true).await.is_ok() {
                            connected_session = Some(s2);
                        } else {
                            s2.shutdown();
                            return Err(format!("librespot login failed: {e}"));
                        }
                    } else {
                        return Err(format!("librespot login failed: {e}"));
                    }
                }
            }
        } else if let Some(cached) = cache.as_ref().and_then(Cache::credentials) {
            let s = Session::new(SessionConfig::default(), cache.clone());
            s.connect(cached, true)
                .await
                .map_err(|e| format!("librespot cached login failed: {e}"))?;
            connected_session = Some(s);
        }

        let Some(session) = connected_session else {
            return Err("No Spotify credentials available for librespot".into());
        };
        let is_premium = session.get_user_attribute("type").as_deref() == Some("premium");
        if !is_premium {
            session.shutdown();
            return Ok(false);
        }

        let player_config = PlayerConfig {
            bitrate: Bitrate::Bitrate320,
            position_update_interval: Some(Duration::from_millis(500)),
            ..PlayerConfig::default()
        };
        let appsrc_clone = self.appsrc_slot.clone();
        let stop_clone = self.stop_flag.clone();
        let player = Player::new(
            player_config,
            session.clone(),
            Box::new(NoOpVolume),
            move || Box::new(GstPcmSink::new(appsrc_clone.clone(), stop_clone.clone())),
        );

        let mut events = player.get_player_event_channel();
        let clock = self.clock.clone();
        let active_pid = self.active_play_id.clone();
        let ui_cb = self.ui_cb.clone();
        tokio::spawn(async move {
            let emit = |ev: LibrespotUiEvent| {
                if let Some(cb) = ui_cb.lock().unwrap().as_ref() {
                    cb(ev);
                }
            };
            while let Some(ev) = events.recv().await {
                match ev {
                    PlayerEvent::Playing { position_ms, .. }
                    | PlayerEvent::PositionCorrection { position_ms, .. }
                    | PlayerEvent::PositionChanged { position_ms, .. }
                    | PlayerEvent::Seeked { position_ms, .. } => {
                        let was_playing = {
                            let mut c = clock.lock().unwrap();
                            let prev = c.playing;
                            c.playing = true;
                            c.position_ms = position_ms as u64;
                            c.updated_at = Instant::now();
                            prev
                        };
                        if !was_playing {
                            emit(LibrespotUiEvent::Playing(active_pid.load(Ordering::SeqCst)));
                        }
                    }
                    PlayerEvent::Paused { position_ms, .. } => {
                        {
                            let mut c = clock.lock().unwrap();
                            c.playing = false;
                            c.position_ms = position_ms as u64;
                            c.updated_at = Instant::now();
                        }
                        emit(LibrespotUiEvent::Paused(active_pid.load(Ordering::SeqCst)));
                    }
                    PlayerEvent::EndOfTrack { .. } => {
                        {
                            let mut c = clock.lock().unwrap();
                            c.playing = false;
                        }
                        emit(LibrespotUiEvent::EndOfTrack(
                            active_pid.load(Ordering::SeqCst),
                        ));
                    }
                    PlayerEvent::Unavailable { .. } => {
                        {
                            let mut c = clock.lock().unwrap();
                            c.active = false;
                            c.playing = false;
                        }
                        emit(LibrespotUiEvent::Unavailable(
                            active_pid.load(Ordering::SeqCst),
                        ));
                    }
                    _ => {}
                }
            }
        });

        *self.session.lock().unwrap() = Some(session);
        *self.player.lock().unwrap() = Some(player);
        Ok(true)
    }

    pub fn load_track(
        &self,
        uri_str: &str,
        duration_ms: u64,
        play_id: u64,
    ) -> std::result::Result<(), String> {
        let uri = SpotifyUri::from_uri(uri_str).map_err(|e| format!("Invalid Spotify URI: {e}"))?;
        let player = self
            .player
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "librespot player not initialized".to_string())?;
        self.stop_flag.store(false, Ordering::SeqCst);
        self.active_play_id.store(play_id, Ordering::SeqCst);
        {
            let mut c = self.clock.lock().unwrap();
            c.active = true;
            c.playing = false;
            c.position_ms = 0;
            c.duration_ms = duration_ms;
            c.updated_at = Instant::now();
        }
        player.load(uri, true, 0);
        Ok(())
    }

    pub fn pause(&self) {
        if let Some(p) = self.player.lock().unwrap().clone() {
            p.pause();
        }
        let mut c = self.clock.lock().unwrap();
        if c.playing {
            c.position_ms = c
                .position_ms
                .saturating_add(c.updated_at.elapsed().as_millis() as u64);
            c.playing = false;
            c.updated_at = Instant::now();
        }
    }

    pub fn resume(&self) {
        self.stop_flag.store(false, Ordering::SeqCst);
        if let Some(p) = self.player.lock().unwrap().clone() {
            p.play();
        }
        let mut c = self.clock.lock().unwrap();
        c.playing = true;
        c.updated_at = Instant::now();
    }

    pub fn seek(&self, pos_ms: u32) {
        if let Some(p) = self.player.lock().unwrap().clone() {
            p.seek(pos_ms);
        }
        let mut c = self.clock.lock().unwrap();
        c.position_ms = pos_ms as u64;
        c.updated_at = Instant::now();
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(p) = self.player.lock().unwrap().clone() {
            p.stop();
        }
        let mut c = self.clock.lock().unwrap();
        c.active = false;
        c.playing = false;
        c.position_ms = 0;
        c.updated_at = Instant::now();
    }

    pub fn disconnect(&self, cache_dir: &Path) {
        self.stop();
        self.player.lock().unwrap().take();
        if let Some(s) = self.session.lock().unwrap().take() {
            s.shutdown();
        }
        let _ = std::fs::remove_file(cache_dir.join("credentials.json"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_interpolates_and_clamps_to_duration() {
        let mut c = LibrespotClock {
            active: true,
            playing: false,
            position_ms: 12_345,
            duration_ms: 20_000,
            updated_at: Instant::now() - Duration::from_secs(5),
        };
        assert_eq!(c.current_time_ns(), (12_345_000_000, 20_000_000_000));

        c.playing = true;
        let (pos, len) = c.current_time_ns();
        assert_eq!(len, 20_000_000_000);
        assert!(pos >= 17_000_000_000 && pos <= 20_000_000_000);

        c.updated_at = Instant::now() - Duration::from_secs(30);
        assert_eq!(c.current_time_ns(), (20_000_000_000, 20_000_000_000));
    }

    #[test]
    fn spotify_uri_parsing_supports_tracks_and_episodes() {
        assert!(SpotifyUri::from_uri("spotify:track:4iV5W9uYEdYUVa79Axb7Rh").is_ok());
        assert!(SpotifyUri::from_uri("spotify:episode:512ojhOuo1ktJprKbVcKyQ").is_ok());
        assert!(SpotifyUri::from_uri("https://example.com/bad").is_err());
    }
}
