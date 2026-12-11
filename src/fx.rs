//! Little interface sounds (the UPDATE button's press and release). Glovebox has no audio output of its own
//! (music goes through Soloist), so this uses what each system already has: PlaySound on
//! Windows (from memory), `afplay` on macOS, and PipeWire / PulseAudio / ALSA players on Linux.
//! Both come from one recording of a real button (the owner's): the press is 104 ms from the
//! first transient, the release 132 ms from the second (~0.1 s later). High-passed at 40 Hz,
//! one shared gain (so their balance stays natural, peaks about -1 dBFS), 48 kHz mono.
//! If nothing can play them, they're silently skipped.

pub const PRESS: &[u8] = include_bytes!("../ui/sounds/press.wav");
pub const RELEASE: &[u8] = include_bytes!("../ui/sounds/release.wav");

pub fn press() {
    play(PRESS, "press.wav");
}

pub fn release() {
    play(RELEASE, "release.wav");
}

#[cfg(windows)]
fn play(wav: &'static [u8], _name: &str) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    // SND_MEMORY: the "name" is a pointer to the whole .wav in memory (it's 'static, so it stays put)
    unsafe {
        PlaySoundW(wav.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

#[cfg(not(windows))]
fn play(wav: &'static [u8], name: &str) {
    use std::process::{Command, Stdio};
    let path = std::env::temp_dir().join(format!("glovebox-{name}"));
    if std::fs::metadata(&path).map(|m| m.len() as usize).ok() != Some(wav.len()) && std::fs::write(&path, wav).is_err() {
        return;
    }
    let players: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("afplay", &[])]
    } else {
        &[("pw-play", &[]), ("paplay", &[]), ("aplay", &["-q"])]
    };
    std::thread::spawn(move || {
        for (cmd, args) in players {
            let ok = Command::new(cmd)
                .args(*args)
                .arg(&path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                break;
            }
        }
    });
}
