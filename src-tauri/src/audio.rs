use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use soranix_core::audio_math::{channels, next_gain};
use tauri::{AppHandle, Manager};

pub struct AudioControlState {
    pan: AtomicI32,
    duck: AtomicI32,
    current_gain_bits: AtomicU64,
    voice_at: Mutex<Option<Instant>>,
}

impl AudioControlState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            pan: AtomicI32::new(0),
            duck: AtomicI32::new(0),
            current_gain_bits: AtomicU64::new(1.0_f64.to_bits()),
            voice_at: Mutex::new(None),
        })
    }

    pub fn set_balance(&self, v: f64) {
        let clamped = v.round().clamp(-100.0, 100.0) as i32;
        self.pan.store(clamped, Ordering::Relaxed);
    }

    pub fn set_duck(&self, v: f64) {
        let clamped = v.round().clamp(0.0, 100.0) as i32;
        self.duck.store(clamped, Ordering::Relaxed);
    }

    pub fn mark_voice_active(&self) {
        *self.voice_at.lock().unwrap() = Some(Instant::now());
    }

    pub fn current_mix(&self) -> (f64, f64) {
        let pan = self.pan.load(Ordering::Relaxed) as f64;
        let gain = f64::from_bits(self.current_gain_bits.load(Ordering::Relaxed));
        channels(pan, gain)
    }

    pub fn step_duck_gain(&self) -> (f64, f64, bool) {
        let duck = self.duck.load(Ordering::Relaxed) as f64;
        let active = if duck > 0.0 {
            self.voice_at
                .lock()
                .unwrap()
                .is_some_and(|t| t.elapsed() < Duration::from_millis(800))
        } else {
            false
        };
        let target = if active { 1.0 - duck / 100.0 } else { 1.0 };
        let cur = f64::from_bits(self.current_gain_bits.load(Ordering::Relaxed));
        let next = next_gain(cur, target);
        let changed = (next - cur).abs() > 0.001;
        if changed {
            self.current_gain_bits.store(next.to_bits(), Ordering::Relaxed);
        }
        let (l, r) = channels(self.pan.load(Ordering::Relaxed) as f64, next);
        (l, r, changed)
    }
}

pub fn push_eq_mix(app: &AppHandle, l: f64, r: f64, seconds: f64) {
    let js = format!("window.__sxEq && window.__sxEq.setMix({l:.4}, {r:.4}, {seconds:.3});");
    for label in ["main", "ytm"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.eval(&js);
        }
    }
}

pub fn start_audio_workers(app: AppHandle, audio: Arc<AudioControlState>) {
    #[cfg(target_os = "linux")]
    {
        let audio_mon = Arc::clone(&audio);
        std::thread::spawn(move || loop {
            if audio_mon.duck.load(Ordering::Relaxed) > 0 {
                if let Ok(out) = std::process::Command::new("pactl")
                    .args(["list", "sink-inputs"])
                    .output()
                {
                    let txt = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
                    if soranix_core::audio_math::VOICE_APPS
                        .iter()
                        .any(|app_name| txt.contains(app_name))
                    {
                        if let Some(idx) = find_active_voice_sink_input(&txt) {
                            if probe_parec_voice(&idx) {
                                audio_mon.mark_voice_active();
                            }
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(250));
            } else {
                std::thread::sleep(Duration::from_millis(1000));
            }
        });
    }

    let app_loop = app.clone();
    let audio_loop = Arc::clone(&audio);
    std::thread::spawn(move || loop {
        let (_l, _r, changed) = audio_loop.step_duck_gain();
        if changed {
            let (l, r) = audio_loop.current_mix();
            push_eq_mix(&app_loop, l, r, 0.08);
        }
        let duck_on = audio_loop.duck.load(Ordering::Relaxed) > 0;
        std::thread::sleep(Duration::from_millis(if duck_on { 50 } else { 500 }));
    });

    #[cfg(windows)]
    start_windows_wasapi_worker(app, audio);
}

#[cfg(target_os = "linux")]
fn find_active_voice_sink_input(pactl_out: &str) -> Option<String> {
    let mut current_id = None;
    let mut is_voice = false;
    let mut corked = false;
    for line in pactl_out.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("sink input #") {
            if is_voice && !corked {
                if let Some(id) = current_id {
                    return Some(id);
                }
            }
            current_id = Some(rest.trim().to_string());
            is_voice = false;
            corked = false;
        } else if t.starts_with("corked:") {
            corked = t.contains("yes");
        } else if (t.contains("application.process.binary") || t.contains("application.name"))
            && soranix_core::audio_math::VOICE_APPS
                .iter()
                .any(|v| t.contains(v))
        {
            is_voice = true;
        }
    }
    if is_voice && !corked {
        current_id
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn probe_parec_voice(sink_input_id: &str) -> bool {
    use std::io::Read;
    let Ok(mut child) = std::process::Command::new("parec")
        .args([
            &format!("--monitor-stream={sink_input_id}"),
            "--format=s16le",
            "--rate=8000",
            "--channels=1",
            "--latency-msec=100",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    let mut buf = [0u8; 1600];
    let mut active = false;
    if let Some(ref mut stdout) = child.stdout {
        if let Ok(n) = stdout.read(&mut buf) {
            for pair in buf[..n].as_chunks::<2>().0 {
                let sample = i16::from_le_bytes([pair[0], pair[1]]);
                if sample.abs() > 655 {
                    active = true;
                    break;
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    active
}

#[cfg(windows)]
fn start_windows_wasapi_worker(_app: AppHandle, audio: Arc<AudioControlState>) {
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::Media::Audio::{
        eMultimedia, eRender, IAudioSessionControl2, IAudioSessionEnumerator,
        IAudioSessionManager2, IChannelAudioVolume, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::core::{Interface, PWSTR};

    let me_exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        loop {
            if let Ok(enumerator) =
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
            {
                if let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) {
                    if let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) {
                        if let Ok(list) = mgr.GetSessionEnumerator() {
                            apply_sessions(
                                &list,
                                &audio,
                                &me_exe,
                                |pid| -> Option<String> {
                                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                                        .ok()?;
                                    let mut buf = [0u16; 512];
                                    let mut len = buf.len() as u32;
                                    let ok = QueryFullProcessImageNameW(
                                        h,
                                        PROCESS_NAME_WIN32,
                                        PWSTR(buf.as_mut_ptr()),
                                        &mut len,
                                    )
                                    .is_ok();
                                    let _ = windows::Win32::Foundation::CloseHandle(h);
                                    if ok {
                                        Some(
                                            String::from_utf16_lossy(&buf[..len as usize])
                                                .to_ascii_lowercase(),
                                        )
                                    } else {
                                        None
                                    }
                                },
                                |ctl2: &IAudioSessionControl2| {
                                    if let Ok(meter) = ctl2.cast::<IAudioMeterInformation>() {
                                        if let Ok(peak) = meter.GetPeakValue() {
                                            return peak > 0.02;
                                        }
                                    }
                                    false
                                },
                                |ctl2: &IAudioSessionControl2, l: f32, r: f32| {
                                    if let Ok(ch) = ctl2.cast::<IChannelAudioVolume>() {
                                        if let Ok(count) = ch.GetChannelCount() {
                                            if count >= 2 {
                                                let _ = ch.SetChannelVolume(0, l, std::ptr::null());
                                                let _ = ch.SetChannelVolume(1, r, std::ptr::null());
                                            }
                                        }
                                    }
                                },
                            );
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        unsafe fn apply_sessions<F1, F2, F3>(
            list: &IAudioSessionEnumerator,
            audio: &AudioControlState,
            me_exe: &str,
            exe_of: F1,
            is_peaking: F2,
            set_lr: F3,
        ) where
            F1: Fn(u32) -> Option<String>,
            F2: Fn(&IAudioSessionControl2) -> bool,
            F3: Fn(&IAudioSessionControl2, f32, f32),
        {
            let Ok(count) = list.GetCount() else { return };
            let (l, r) = audio.current_mix();
            for idx in 0..count {
                let Ok(ctl) = list.GetSession(idx) else { continue };
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                let Ok(pid) = ctl2.GetProcessId() else { continue };
                if pid == 0 {
                    continue;
                }
                let Some(path) = exe_of(pid) else { continue };
                if path == me_exe {
                    set_lr(&ctl2, l as f32, r as f32);
                } else if let Some(stem) = std::path::Path::new(&path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                {
                    if soranix_core::audio_math::is_voice_app_name(stem) && is_peaking(&ctl2) {
                        audio.mark_voice_active();
                    }
                }
            }
        }
    });
}
