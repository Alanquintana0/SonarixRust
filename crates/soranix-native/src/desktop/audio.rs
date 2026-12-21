use super::queue::Track;
use gstreamer::{self as gst, prelude::*, ClockTime, State};

pub struct Audio {
    pub wave: std::sync::Arc<std::sync::Mutex<Vec<f32>>>,
    pub appsrc: std::sync::Arc<std::sync::Mutex<Option<gst::Element>>>,
    pub player: gst::Element,
    pub state: State,
    pub eq: Option<gst::Element>,
    pub balance: Option<gst::Element>,
}
impl Audio {
    pub fn new(test: bool) -> Result<Self, Box<dyn std::error::Error>> {
        let player = gst::ElementFactory::make("playbin").build()?;
        player.set_property_from_str("flags", "audio+soft-volume+buffering");
        let appsrc = std::sync::Arc::new(std::sync::Mutex::new(None));
        let appsrc_setup = appsrc.clone();
        player.connect("source-setup", false, move |values| {
            if let Ok(src) = values[1].get::<gst::Element>() {
                if src.find_property("user-agent").is_some() {
                    src.set_property(
                        "user-agent",
                        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
                    );
                }
                if src.factory().is_some_and(|f| f.name() == "appsrc") {
                    let caps = gst::Caps::builder("audio/x-raw")
                        .field("format", "F32LE")
                        .field("layout", "interleaved")
                        .field("rate", 44100i32)
                        .field("channels", 2i32)
                        .build();
                    src.set_property("caps", &caps);
                    src.set_property_from_str("format", "time");
                    src.set_property_from_str("stream-type", "stream");
                    src.set_property("is-live", false);
                    src.set_property("block", true);
                    src.set_property("max-bytes", 352_800u64);
                    *appsrc_setup.lock().unwrap() = Some(src);
                }
            }
            None
        });
        if test {
            let sink = gst::ElementFactory::make("fakesink")
                .property("sync", true)
                .build()?;
            player.set_property("audio-sink", sink);
        }
        let eq = gst::ElementFactory::make("equalizer-10bands").build().ok();
        let spectrum = gst::ElementFactory::make("spectrum")
            .property("bands", 256u32)
            .property("threshold", -100i32)
            .property("interval", 80000000u64)
            .build()
            .ok();
        let balance = gst::ElementFactory::make("audiopanorama").build().ok();
        if eq.is_some() || balance.is_some() || spectrum.is_some() {
            let bin = gst::Bin::new();
            let mut elements = vec![gst::ElementFactory::make("audioconvert").build()?];
            elements.extend(
                eq.iter()
                    .chain(balance.iter())
                    .chain(spectrum.iter())
                    .cloned(),
            );
            bin.add_many(&elements)?;
            gst::Element::link_many(&elements)?;
            for (element, name) in [(&elements[0], "sink"), (elements.last().unwrap(), "src")] {
                let pad = element.static_pad(name).ok_or("Missing audio filter pad")?;
                bin.add_pad(&gst::GhostPad::with_target(&pad)?)?;
            }
            player.set_property("audio-filter", bin);
        }
        let wave = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        if let Some(pad) = spectrum.and_then(|s| s.static_pad("sink")) {
            let samples = wave.clone();
            pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
                if let Some(buffer) = info.buffer() {
                    if let (Some(caps), Ok(map)) = (pad.current_caps(), buffer.map_readable()) {
                        if let Some(fmt) = caps.structure(0) {
                            let channels =
                                fmt.get::<i32>("channels").unwrap_or(1).clamp(1, 64) as usize;
                            if let Ok(mut target) = samples.try_lock() {
                                target.clear();
                                match fmt.get::<&str>("format").unwrap_or("") {
                                    "F32LE" => target.extend(
                                        map.chunks_exact(4 * channels).take(512).map(|b| {
                                            f32::from_le_bytes(b[..4].try_into().unwrap())
                                                .clamp(-1., 1.)
                                        }),
                                    ),
                                    "S16LE" => {
                                        target.extend(map.chunks_exact(2 * channels).take(512).map(
                                            |b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.,
                                        ))
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                gst::PadProbeReturn::Ok
            });
        }
        Ok(Self {
            wave,
            appsrc,
            player,
            state: State::Null,
            eq,
            balance,
        })
    }
    pub fn set(&mut self, state: State) -> Result<(), gst::StateChangeError> {
        if state == State::Null {
            let old = self.appsrc.lock().unwrap().take();
            if let Some(src) = old {
                let _ = src.emit_by_name::<gst::FlowReturn>("end-of-stream", &[]);
            }
        }
        self.player.set_state(state)?;
        self.state = state;
        Ok(())
    }
    pub fn load(&mut self, track: &Track) -> Result<(), gst::StateChangeError> {
        self.set(State::Null)?;
        self.player.set_property("uri", track.uri.as_str());
        self.set(State::Playing)
    }
    pub fn load_pcm(
        &mut self,
    ) -> Result<std::sync::Arc<std::sync::Mutex<Option<gst::Element>>>, gst::StateChangeError> {
        self.set(State::Null)?;
        *self.appsrc.lock().unwrap() = None;
        self.player.set_property("uri", "appsrc://");
        self.set(State::Playing)?;
        Ok(self.appsrc.clone())
    }
    pub fn flush_pcm(&self) {
        if let Some(src) = self.appsrc.lock().unwrap().clone() {
            src.send_event(gst::event::FlushStart::new());
            src.send_event(gst::event::FlushStop::new(true));
        }
    }
    pub fn volume(&self, v: f64) {
        self.player.set_property("volume", v)
    }
    pub fn time(&self) -> (u64, u64) {
        let pos = self
            .player
            .query_position::<ClockTime>()
            .unwrap_or_default();
        let len = self
            .player
            .query_duration::<ClockTime>()
            .unwrap_or_default();
        (pos.nseconds(), len.nseconds().max(1))
    }
    pub fn seek(&self, f: f64) -> bool {
        let len = self.time().1;
        len > 1
            && self
                .player
                .seek_simple(
                    gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
                    ClockTime::from_nseconds((len as f64 * f.clamp(0., 1.)) as u64),
                )
                .is_ok()
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        let _ = self.set(State::Null);
    }
}

#[test]
fn local_playback_with_silent_sink() {
    use std::io::Write;
    gst::init().unwrap();
    let mut file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
    // Two seconds of mono 8 kHz, signed 16-bit PCM.
    file.write_all(b"RIFF").unwrap();
    file.write_all(&32036_u32.to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt ").unwrap();
    for n in [16u32, 0x10001, 8000, 16000, 0x100002] {
        file.write_all(&n.to_le_bytes()).unwrap();
    }
    file.write_all(b"data").unwrap();
    file.write_all(&32000_u32.to_le_bytes()).unwrap();
    file.write_all(&[0; 32000]).unwrap();
    let mut a = Audio::new(true).unwrap();
    a.load(&Track::file(file.path()).unwrap()).unwrap();
    a.player.state(ClockTime::from_seconds(5)).0.unwrap();
    assert_eq!(a.time().1, 2_000_000_000);
    a.set(State::Paused).unwrap();
    a.player.state(ClockTime::from_seconds(5)).0.unwrap();
    assert!(a.seek(0.5));
    a.volume(0.25);
    assert!((a.player.property::<f64>("volume") - 0.25).abs() < 0.001);
    a.set(State::Playing).unwrap();
    let msg = a
        .player
        .bus()
        .unwrap()
        .timed_pop_filtered(
            ClockTime::from_seconds(5),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        )
        .unwrap();
    assert_eq!(msg.type_(), gst::MessageType::Eos);
}

#[test]
fn pcm_appsrc_playback_with_silent_sink() {
    gst::init().unwrap();
    let mut a = Audio::new(true).unwrap();
    let slot = a.load_pcm().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let src = loop {
        if let Some(el) = slot.lock().unwrap().clone() {
            break el;
        }
        assert!(std::time::Instant::now() < deadline, "appsrc was not set up");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let mut buf = gst::Buffer::with_size(4096 * 4 * 2).unwrap();
    {
        let mut map = buf.get_mut().unwrap().map_writable().unwrap();
        map.as_mut_slice().fill(0);
    }
    let flow = src.emit_by_name::<gst::FlowReturn>("push-buffer", &[&buf]);
    assert_eq!(flow, gst::FlowReturn::Ok);
    let eos_flow = src.emit_by_name::<gst::FlowReturn>("end-of-stream", &[]);
    assert_eq!(eos_flow, gst::FlowReturn::Ok);
    let msg = a
        .player
        .bus()
        .unwrap()
        .timed_pop_filtered(
            ClockTime::from_seconds(5),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        )
        .unwrap();
    assert_eq!(msg.type_(), gst::MessageType::Eos);
}

// Match the classic analyzer's logarithmic spacing, release and peak hold.
#[derive(Default)]
pub(super) struct MiniMeter {
    pub bars: [f32; 19],
    pub peaks: [f32; 19],
}
impl MiniMeter {
    pub fn update(&mut self, db: &[f32; 256]) {
        let edge = |i: usize| (2. * (179_f64 / 2.).powf(i as f64 / 19.)).floor() as usize;
        for i in 0..19 {
            let lo = edge(i);
            let hi = edge(i + 1).max(lo + 1);
            let level = db[lo..hi].iter().copied().fold(-100., f32::max);
            let target = ((level + 100.) / 70. * 255. / 230.).clamp(0., 1.);
            self.bars[i] = target.max(self.bars[i] - 0.06);
            self.peaks[i] = self.bars[i].max(self.peaks[i] - 0.012);
        }
    }
}

#[test]
fn mini_meter_releases_peaks_more_slowly_than_bars() {
    let mut meter = MiniMeter::default();
    let mut db = [-100.; 256];
    db[50] = -24.;
    meter.update(&db);
    let i = meter.bars.iter().position(|v| *v == 1.).unwrap();
    assert_eq!(meter.bars.iter().filter(|v| **v > 0.).count(), 1);
    meter.update(&[-100.; 256]);
    assert!(meter.peaks[i] > meter.bars[i]);
    for _ in 0..100 {
        meter.update(&[-100.; 256])
    }
    assert_eq!(meter.peaks, [0.; 19]);
}
