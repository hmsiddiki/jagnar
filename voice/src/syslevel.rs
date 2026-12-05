//! The system's own level for the default microphone, in dB (docs/PLAN-VOICE-CHECK.md V4). Changed only after the
//! user said yes (the window asks); the level before is reported so it can be put back.
//! Windows: Core Audio endpoint volume. macOS: the input device's volume in decibels (CoreAudio). Linux: the sound
//! server's source volume (PipeWire or PulseAudio through pactl; PipeWire folds a card's boost into it).

/// The level now, and the range it may be set within.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub db: f32,
    pub min_db: f32,
    pub max_db: f32,
}

/// Sets the level `change_db` up (or down) from where it is, within its range; gives the level before and after.
pub fn change(change_db: f32) -> Result<(Level, Level), String> {
    let before = get()?;
    let after = set(before.db + change_db)?;
    Ok((before, after))
}

/// Sets the level (clamped to the range); gives the level after, read back.
pub fn set(db: f32) -> Result<Level, String> {
    let now = get()?;
    imp::set(db.clamp(now.min_db, now.max_db))?;
    get()
}

pub fn get() -> Result<Level, String> {
    imp::get()
}

#[cfg(target_os = "windows")]
mod imp {
    use super::Level;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eConsole,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };

    fn volume() -> Result<IAudioEndpointVolume, String> {
        unsafe {
            // Already set up on this thread (in either mode) is fine.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("audio devices: {e}"))?;
            let dev = en
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .map_err(|e| format!("no microphone: {e}"))?;
            dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                .map_err(|e| format!("microphone level: {e}"))
        }
    }

    pub fn get() -> Result<Level, String> {
        let v = volume()?;
        unsafe {
            let db = v.GetMasterVolumeLevel().map_err(|e| e.to_string())?;
            let (mut min, mut max, mut step) = (0.0f32, 0.0f32, 0.0f32);
            v.GetVolumeRange(&mut min, &mut max, &mut step)
                .map_err(|e| e.to_string())?;
            Ok(Level {
                db,
                min_db: min,
                max_db: max,
            })
        }
    }

    pub fn set(db: f32) -> Result<(), String> {
        let v = volume()?;
        unsafe {
            v.SetMasterVolumeLevel(db, std::ptr::null())
                .map_err(|e| format!("microphone level: {e}"))
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::Level;
    use std::ffi::c_void;

    #[repr(C)]
    struct Address {
        selector: u32,
        scope: u32,
        element: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Range {
        min: f64,
        max: f64,
    }

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(
            object: u32,
            address: *const Address,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: *mut u32,
            data: *mut c_void,
        ) -> i32;
        fn AudioObjectSetPropertyData(
            object: u32,
            address: *const Address,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: u32,
            data: *const c_void,
        ) -> i32;
        fn AudioObjectHasProperty(object: u32, address: *const Address) -> u8;
    }

    const fn code(s: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*s)
    }
    const SYSTEM: u32 = 1;
    const GLOBAL: u32 = code(b"glob");
    const INPUT: u32 = code(b"inpt");
    const DEFAULT_INPUT: u32 = code(b"dIn ");
    const VOLUME_DB: u32 = code(b"vold");
    const RANGE_DB: u32 = code(b"vdb#");

    fn read<T: Default>(object: u32, a: &Address) -> Result<T, String> {
        let mut v = T::default();
        let mut size = std::mem::size_of::<T>() as u32;
        let r = unsafe {
            AudioObjectGetPropertyData(
                object,
                a,
                0,
                std::ptr::null(),
                &mut size,
                &mut v as *mut T as *mut c_void,
            )
        };
        if r != 0 {
            Err(format!("microphone level: CoreAudio {r}"))
        } else {
            Ok(v)
        }
    }

    fn device() -> Result<u32, String> {
        let d: u32 = read(
            SYSTEM,
            &Address {
                selector: DEFAULT_INPUT,
                scope: GLOBAL,
                element: 0,
            },
        )?;
        if d == 0 {
            Err("no microphone".into())
        } else {
            Ok(d)
        }
    }

    /// The channels that carry a level: the main one, or else each of the first two.
    fn elements(d: u32) -> Vec<u32> {
        let has = |e| unsafe {
            AudioObjectHasProperty(
                d,
                &Address {
                    selector: VOLUME_DB,
                    scope: INPUT,
                    element: e,
                },
            ) != 0
        };
        if has(0) {
            vec![0]
        } else {
            [1, 2].into_iter().filter(|e| has(*e)).collect()
        }
    }

    pub fn get() -> Result<Level, String> {
        let d = device()?;
        let e = *elements(d)
            .first()
            .ok_or("this microphone has no level the system can set")?;
        let db: f32 = read(
            d,
            &Address {
                selector: VOLUME_DB,
                scope: INPUT,
                element: e,
            },
        )?;
        let r: Range = read(
            d,
            &Address {
                selector: RANGE_DB,
                scope: INPUT,
                element: e,
            },
        )?;
        Ok(Level {
            db,
            min_db: r.min as f32,
            max_db: r.max as f32,
        })
    }

    pub fn set(db: f32) -> Result<(), String> {
        let d = device()?;
        for e in elements(d) {
            let a = Address {
                selector: VOLUME_DB,
                scope: INPUT,
                element: e,
            };
            let r = unsafe {
                AudioObjectSetPropertyData(
                    d,
                    &a,
                    0,
                    std::ptr::null(),
                    4,
                    &db as *const f32 as *const c_void,
                )
            };
            if r != 0 {
                return Err(format!("microphone level: CoreAudio {r}"));
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::Level;
    use std::process::Command;

    /// pactl's "Volume: front-left: 39321 /  60% / -13.31 dB, ..." -> -13.31 (the first channel); "-inf" -> -96.
    pub(super) fn parse_db(out: &str) -> Option<f32> {
        let line = out
            .lines()
            .find(|l| l.trim_start().starts_with("Volume:"))?;
        let part = line.split(',').next()?;
        let db = part
            .rsplit('/')
            .next()?
            .trim()
            .trim_end_matches("dB")
            .trim();
        if db == "-inf" {
            Some(-96.0)
        } else {
            db.parse().ok()
        }
    }

    /// wpctl's "Volume: 0.23" (or "Volume: 0.23 [MUTED]"): the cubic volume both tools use, as dB (60 log10 v).
    pub(super) fn parse_wpctl(out: &str) -> Option<f32> {
        let v: f32 = out
            .trim()
            .strip_prefix("Volume:")?
            .split_whitespace()
            .next()?
            .parse()
            .ok()?;
        Some(if v <= 0.0 { -96.0 } else { 60.0 * v.log10() })
    }

    pub(super) fn wpctl_volume(db: f32) -> f32 {
        10f32.powf(db / 60.0)
    }

    fn run(tool: &str, args: &[&str]) -> Option<String> {
        let out = Command::new(tool).args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).to_string())
    }

    // PipeWire's own tool (WirePlumber, on every PipeWire system) first; pactl on PulseAudio systems.
    pub fn get() -> Result<Level, String> {
        let db = if let Some(t) = run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"]) {
            parse_wpctl(&t).ok_or_else(|| format!("microphone level not readable: {}", t.trim()))?
        } else if let Some(t) = run("pactl", &["get-source-volume", "@DEFAULT_SOURCE@"]) {
            parse_db(&t).ok_or_else(|| format!("microphone level not readable: {}", t.trim()))?
        } else {
            return Err("the sound server's tools (wpctl, pactl) are not here".into());
        };
        // 100% is 0 dB; above it the sound server only raises it in software, so it stays at most there.
        Ok(Level {
            db,
            min_db: -60.0,
            max_db: 0.0,
        })
    }

    pub fn set(db: f32) -> Result<(), String> {
        let ok = if run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"]).is_some() {
            run(
                "wpctl",
                &[
                    "set-volume",
                    "@DEFAULT_AUDIO_SOURCE@",
                    &format!("{:.4}", wpctl_volume(db)),
                ],
            )
            .is_some()
        } else {
            run(
                "pactl",
                &[
                    "set-source-volume",
                    "@DEFAULT_SOURCE@",
                    &format!("{db:.1}dB"),
                ],
            )
            .is_some()
        };
        if ok {
            Ok(())
        } else {
            Err("the sound server did not take the microphone level".into())
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn wpctl_volumes_are_read_as_db_and_back() {
            // The laptop (Zorin 18.1, 2026-12-05), and pactl's 60% = -13.31 dB on the same scale.
            assert!((super::parse_wpctl("Volume: 0.23\n").unwrap() + 38.29).abs() < 0.05);
            assert!((super::parse_wpctl("Volume: 0.60 [MUTED]\n").unwrap() + 13.31).abs() < 0.01);
            assert_eq!(super::parse_wpctl("Volume: 0.00\n"), Some(-96.0));
            assert_eq!(super::parse_wpctl("nothing"), None);
            assert!((super::wpctl_volume(-13.31) - 0.6).abs() < 0.001);
        }

        #[test]
        fn pactl_volume_lines_are_read() {
            let out = "Volume: front-left: 39321 /  60% / -13.31 dB,   front-right: 39321 /  60% / -13.31 dB\n        balance 0.00\n";
            assert_eq!(super::parse_db(out), Some(-13.31));
            assert_eq!(
                super::parse_db("Volume: mono: 0 /   0% / -inf dB\n"),
                Some(-96.0)
            );
            assert_eq!(super::parse_db("nothing"), None);
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod imp {
    use super::Level;
    pub fn get() -> Result<Level, String> {
        Err("not on this system".into())
    }
    pub fn set(_: f32) -> Result<(), String> {
        Err("not on this system".into())
    }
}
