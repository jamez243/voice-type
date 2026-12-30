#[cfg(target_os = "windows")]
use super::wav::encode_wav_f32_mono;
#[cfg(target_os = "windows")]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(target_os = "windows")]
use cpal::SampleFormat;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
#[cfg(target_os = "windows")]
use std::sync::Mutex;
#[cfg(target_os = "windows")]
use std::thread;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Windows can hang for good while it opens or closes a microphone. Waiting
/// longer than this would stop dictation until a restart.
const PATIENCE: Duration = Duration::from_secs(5);
const STUCK: &str = "The microphone did not respond. If this keeps happening, restart Windows.";

/// The thread's result, or None if it is still busy after `patience`. It is
/// then left alone and ends by itself once Windows answers.
fn join_within<T>(thread: JoinHandle<T>, patience: Duration) -> Option<std::thread::Result<T>> {
    let until = Instant::now() + patience;
    while !thread.is_finished() {
        if Instant::now() >= until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Some(thread.join())
}

pub struct MicCapture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<Vec<u8>, String>>>,
    level: Arc<AtomicU32>,
    opened: String,
}

impl MicCapture {
    pub fn start(device_name: Option<&str>) -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        {
            start_windows(device_name)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = device_name;
            Err("Microphone capture is available on Windows.".into())
        }
    }

    pub fn level(&self) -> f32 {
        level_from_bits(self.level.load(Ordering::Relaxed))
    }

    pub fn opened_device(&self) -> &str {
        &self.opened
    }

    pub fn stop(mut self) -> Result<Vec<u8>, String> {
        self.stop.store(true, Ordering::Relaxed);
        match self.thread.take() {
            Some(thread) => join_within(thread, PATIENCE)
                .ok_or_else(|| STUCK.to_string())?
                .map_err(|_| "Microphone thread stopped unexpectedly.".to_string())?,
            None => Err("Microphone capture is available on Windows.".into()),
        }
    }
}

impl Drop for MicCapture {
    fn drop(&mut self) {
        // The thread closes the microphone by itself. Nothing needs to wait for it.
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take();
    }
}

/// Read-only level meter. Failures stay silent so an exclusive-mode mic
/// does not stop Bridge or Offline dictation.
pub struct MicMeter {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    level: Arc<AtomicU32>,
}

impl MicMeter {
    pub fn start(device_name: Option<&str>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        #[cfg(target_os = "windows")]
        {
            let stop_thread = stop.clone();
            let level_thread = level.clone();
            let requested = device_name.map(str::to_string);
            let thread = thread::spawn(move || {
                let _ = run_meter(requested.as_deref(), stop_thread, level_thread);
            });
            Self {
                stop,
                thread: Some(thread),
                level,
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = device_name;
            Self {
                stop,
                thread: None,
                level,
            }
        }
    }

    pub fn level(&self) -> f32 {
        level_from_bits(self.level.load(Ordering::Relaxed))
    }
}

impl Drop for MicMeter {
    fn drop(&mut self) {
        // The thread closes the microphone by itself. Nothing needs to wait for it.
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take();
    }
}

pub fn list_input_devices() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        list_windows_devices()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

#[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
pub fn unique_sorted_names(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = names
        .into_iter()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then(a.cmp(b)));
    names.dedup();
    names
}

#[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
pub fn rms_level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|sample| sample * sample).sum();
    (sum / samples.len() as f32).sqrt().clamp(0.0, 1.0)
}

/// Speech RMS is usually well below 1.0. Scale it so the HUD bars move.
#[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
pub fn display_level(rms: f32) -> f32 {
    (rms * 3.5).clamp(0.0, 1.0)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn store_level(slot: &AtomicU32, samples: &[f32]) {
    let level = display_level(rms_level(samples));
    slot.store(level.to_bits(), Ordering::Relaxed);
}

fn level_from_bits(bits: u32) -> f32 {
    f32::from_bits(bits).clamp(0.0, 1.0)
}

/// cpal makes one Windows audio object, keeps it for good, and lets COM go when
/// the thread that made it ends. Windows may then unload the code behind that
/// object, and the next use crashes. This keeps COM up until Voice Type quits.
#[cfg(target_os = "windows")]
fn audio_host() -> cpal::Host {
    static KEEP_COM: std::sync::Once = std::sync::Once::new();
    KEEP_COM.call_once(|| {
        if let Err(err) = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() } {
            crate::log::warn(format!("Windows could not keep COM loaded: {err}"));
        }
    });
    cpal::default_host()
}

#[cfg(target_os = "windows")]
fn list_windows_devices() -> Vec<String> {
    let host = audio_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    unique_sorted_names(devices.filter_map(|device| device.name().ok()))
}

#[cfg(target_os = "windows")]
fn open_input_device(requested: Option<&str>) -> Result<(cpal::Device, String), String> {
    let host = audio_host();
    let wanted = requested.map(str::trim).filter(|name| !name.is_empty());
    if let Some(wanted) = wanted {
        if let Ok(devices) = host.input_devices() {
            for device in devices {
                if device.name().ok().as_deref() == Some(wanted) {
                    let name = device.name().unwrap_or_else(|_| wanted.to_string());
                    return Ok((device, name));
                }
            }
        }
    }
    let device = host
        .default_input_device()
        .ok_or_else(|| "No microphone was found.".to_string())?;
    let name = device.name().unwrap_or_else(|_| "System default".to_string());
    Ok((device, name))
}

#[cfg(target_os = "windows")]
fn start_windows(device_name: Option<&str>) -> Result<MicCapture, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let level = Arc::new(AtomicU32::new(0));
    let level_thread = level.clone();
    let requested = device_name.map(str::to_string);
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let thread = thread::spawn(move || -> Result<Vec<u8>, String> {
        let (device, opened) = match open_input_device(requested.as_deref()) {
            Ok(found) => found,
            Err(message) => {
                let _ = ready_tx.send(Err(message.clone()));
                return Err(message);
            }
        };
        let supported = match device.default_input_config() {
            Ok(config) => config,
            Err(err) => {
                let message = format!("Could not open the microphone: {err}");
                let _ = ready_tx.send(Err(message.clone()));
                return Err(message);
            }
        };
        let sample_rate = supported.sample_rate().0;
        let channels = supported.channels() as usize;
        let config = supported.config();
        let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
        let collected = samples.clone();
        let format = supported.sample_format();
        let meter = level_thread.clone();
        let stream = match format {
            SampleFormat::F32 => device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    store_level(&meter, data);
                    push_frames(&collected, data, channels);
                },
                |err| eprintln!("microphone: {err}"),
                None,
            ),
            SampleFormat::I16 => {
                let collected = samples.clone();
                let meter = level_thread.clone();
                device.build_input_stream(
                    &config,
                    move |data: &[i16], _| {
                        let floats: Vec<f32> = data
                            .iter()
                            .map(|sample| *sample as f32 / i16::MAX as f32)
                            .collect();
                        store_level(&meter, &floats);
                        push_frames(&collected, &floats, channels);
                    },
                    |err| eprintln!("microphone: {err}"),
                    None,
                )
            }
            SampleFormat::U16 => {
                let collected = samples.clone();
                let meter = level_thread.clone();
                device.build_input_stream(
                    &config,
                    move |data: &[u16], _| {
                        let floats: Vec<f32> = data
                            .iter()
                            .map(|sample| (*sample as f32 / u16::MAX as f32) * 2.0 - 1.0)
                            .collect();
                        store_level(&meter, &floats);
                        push_frames(&collected, &floats, channels);
                    },
                    |err| eprintln!("microphone: {err}"),
                    None,
                )
            }
            other => {
                let message = format!("Unsupported microphone format: {other:?}");
                let _ = ready_tx.send(Err(message.clone()));
                return Err(message);
            }
        };
        let stream = match stream {
            Ok(stream) => stream,
            Err(err) => {
                let message = format!("Could not start the microphone: {err}");
                let _ = ready_tx.send(Err(message.clone()));
                return Err(message);
            }
        };
        if let Err(err) = stream.play() {
            let message = format!("Could not start the microphone: {err}");
            let _ = ready_tx.send(Err(message.clone()));
            return Err(message);
        }
        let _ = ready_tx.send(Ok(opened));
        while !stop_thread.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(20));
        }
        drop(stream);
        let recorded = samples.lock().unwrap_or_else(|err| err.into_inner()).clone();
        Ok(encode_wav_f32_mono(sample_rate, &recorded))
    });
    match ready_rx.recv_timeout(PATIENCE) {
        Ok(Ok(opened)) => Ok(MicCapture {
            stop,
            thread: Some(thread),
            level,
            opened,
        }),
        Ok(Err(err)) => {
            let _ = thread.join();
            Err(err)
        }
        Err(_) => {
            stop.store(true, Ordering::Relaxed);
            Err(STUCK.into())
        }
    }
}

#[cfg(target_os = "windows")]
fn run_meter(
    device_name: Option<&str>,
    stop: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
) -> Result<(), String> {
    let (device, _) = open_input_device(device_name)?;
    let supported = device
        .default_input_config()
        .map_err(|err| format!("Could not open the microphone: {err}"))?;
    let config = supported.config();
    let meter = level.clone();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => device.build_input_stream(
            &config,
            move |data: &[f32], _| store_level(&meter, data),
            |_| {},
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _| {
                let floats: Vec<f32> = data
                    .iter()
                    .map(|sample| *sample as f32 / i16::MAX as f32)
                    .collect();
                store_level(&meter, &floats);
            },
            |_| {},
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            &config,
            move |data: &[u16], _| {
                let floats: Vec<f32> = data
                    .iter()
                    .map(|sample| (*sample as f32 / u16::MAX as f32) * 2.0 - 1.0)
                    .collect();
                store_level(&meter, &floats);
            },
            |_| {},
            None,
        ),
        _ => return Err("Unsupported microphone format.".into()),
    }
    .map_err(|err| format!("Could not start the microphone: {err}"))?;
    stream
        .play()
        .map_err(|err| format!("Could not start the microphone: {err}"))?;
    while !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(20));
    }
    drop(stream);
    level.store(0, Ordering::Relaxed);
    Ok(())
}

#[cfg(target_os = "windows")]
fn push_frames(samples: &Mutex<Vec<f32>>, data: &[f32], channels: usize) {
    let mut guard = samples.lock().unwrap_or_else(|err| err.into_inner());
    if channels <= 1 {
        guard.extend_from_slice(data);
        return;
    }
    for frame in data.chunks(channels) {
        let sum: f32 = frame.iter().copied().sum();
        guard.push(sum / channels as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stuck_microphone_thread_does_not_hold_up_the_app() {
        let began = Instant::now();
        let stuck = std::thread::spawn(|| std::thread::sleep(Duration::from_secs(20)));
        assert!(join_within(stuck, Duration::from_millis(50)).is_none());
        assert!(began.elapsed() < Duration::from_secs(5));
        let done = std::thread::spawn(|| 7);
        assert_eq!(join_within(done, PATIENCE).unwrap().unwrap(), 7);
    }

    /// cpal keeps one Windows audio object for good, made on whichever thread asks first.
    #[test]
    fn microphones_can_be_listed_after_the_first_thread_has_ended() {
        for _ in 0..5 {
            assert!(std::thread::spawn(list_input_devices).join().is_ok());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn device_names_are_sorted_and_deduplicated() {
        let names = unique_sorted_names([
            "USB Mic".into(),
            "  ".into(),
            "Headset".into(),
            "USB Mic".into(),
            "array".into(),
        ]);
        assert_eq!(names, vec!["array", "Headset", "USB Mic"]);
    }

    #[test]
    fn level_helpers_clamp_silence_and_speech() {
        assert_eq!(rms_level(&[]), 0.0);
        assert_eq!(display_level(0.0), 0.0);
        assert_eq!(display_level(1.0), 1.0);
        let speech = rms_level(&[0.2, -0.2, 0.2, -0.2]);
        assert!(speech > 0.19 && speech < 0.21);
        assert!(display_level(speech) > speech);
        #[cfg(not(target_os = "windows"))]
        assert_eq!(list_input_devices(), Vec::<String>::new());
    }
}
