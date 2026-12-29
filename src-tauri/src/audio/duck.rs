#![cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]

#[cfg(target_os = "windows")]
use windows::core::{Interface, GUID};
#[cfg(target_os = "windows")]
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioSessionControl2, IAudioSessionManager2, ISimpleAudioVolume,
    IMMDeviceEnumerator, MMDeviceEnumerator,
};
#[cfg(target_os = "windows")]
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

pub const DUCK_GAIN: f32 = 0.2;

pub fn should_duck(session_pid: Option<u32>, own_pid: u32) -> bool {
    match session_pid {
        Some(pid) if pid == own_pid => false,
        Some(_) => true,
        None => false,
    }
}

pub fn ducked_volume(current: f32) -> f32 {
    (current * DUCK_GAIN).clamp(0.0, 1.0)
}

pub struct AudioDucker {
    #[cfg(target_os = "windows")]
    saved: Vec<SavedSession>,
}

#[cfg(target_os = "windows")]
struct SavedSession {
    volume: windows::Win32::Media::Audio::ISimpleAudioVolume,
    level: f32,
}

impl AudioDucker {
    pub fn duck_others() -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        {
            duck_windows()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(Self {})
        }
    }
}

impl Drop for AudioDucker {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        {
            for session in &self.saved {
                unsafe {
                    let _ = session.volume.SetMasterVolume(session.level, std::ptr::null());
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn duck_windows() -> Result<AudioDucker, String> {
    const EVENT: GUID = GUID::from_u128(0x3b6c_4c1e_8a2d_4e7a_9f1b_2c5d_8e0a_6b41);
    let own = std::process::id();
    unsafe {
        crate::platform::init_com();
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|err| format!("Audio device enumerator failed: {err}"))?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|err| format!("No default playback device: {err}"))?;
        let manager: IAudioSessionManager2 = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|err| format!("Audio session manager failed: {err}"))?;
        let sessions = manager
            .GetSessionEnumerator()
            .map_err(|err| format!("Could not list audio sessions: {err}"))?;
        let count = sessions.GetCount().unwrap_or(0);
        let mut saved = Vec::new();
        for index in 0..count {
            let Ok(control) = sessions.GetSession(index) else {
                continue;
            };
            let pid = control.cast::<IAudioSessionControl2>().ok().and_then(|session| session.GetProcessId().ok());
            if !should_duck(pid, own) {
                continue;
            }
            let Ok(volume) = control.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            let Ok(level) = volume.GetMasterVolume() else {
                continue;
            };
            let lowered = ducked_volume(level);
            if volume.SetMasterVolume(lowered, &EVENT).is_ok() {
                saved.push(SavedSession { volume, level });
            }
        }
        Ok(AudioDucker { saved })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duck_policy_skips_our_process_and_unknown_sessions() {
        assert!(!should_duck(Some(42), 42));
        assert!(should_duck(Some(7), 42));
        assert!(should_duck(Some(0), 42));
        assert!(!should_duck(None, 42));
    }

    #[test]
    fn volume_is_lowered_and_clamped() {
        assert!((ducked_volume(1.0) - 0.2).abs() < f32::EPSILON);
        assert_eq!(ducked_volume(0.0), 0.0);
        assert_eq!(ducked_volume(-1.0), 0.0);
        assert!((ducked_volume(0.5) - 0.1).abs() < 0.0001);
    }
}
