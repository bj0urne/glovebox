//! Tells the operating system what's playing (macOS Now Playing / Control Center,
//! Linux MPRIS, Windows media overlay) and takes play/pause/skip/seek from it and from media keys.

use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};
use std::ffi::c_void;
use std::time::{Duration, Instant};

pub enum Cmd {
    Play,
    Pause,
    Toggle,
    Next,
    Prev,
    SeekTo(u32),
    SeekBy(i64),
    Raise,
    Quit,
}

pub struct Now<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub cover: &'a str,
    pub duration_ms: u32,
}

pub struct Os {
    c: MediaControls,
    id: String,
    playing: Option<bool>,
    pos: i64,
    at: Instant,
}

pub fn start(hwnd: Option<*mut c_void>, on: impl Fn(Cmd) + Send + 'static) -> Option<Os> {
    let config = PlatformConfig { display_name: "Glovebox", dbus_name: "glovebox", hwnd };
    let mut c = match MediaControls::new(config) {
        Ok(c) => c,
        Err(e) => {
            log::warn!("media controls unavailable: {e:?}");
            return None;
        }
    };
    let res = c.attach(move |e: MediaControlEvent| {
        let cmd = match e {
            MediaControlEvent::Play => Cmd::Play,
            MediaControlEvent::Pause => Cmd::Pause,
            MediaControlEvent::Toggle => Cmd::Toggle,
            MediaControlEvent::Next => Cmd::Next,
            MediaControlEvent::Previous => Cmd::Prev,
            MediaControlEvent::Stop => Cmd::Pause,
            MediaControlEvent::Seek(SeekDirection::Forward) => Cmd::SeekBy(10_000),
            MediaControlEvent::Seek(SeekDirection::Backward) => Cmd::SeekBy(-10_000),
            MediaControlEvent::SeekBy(SeekDirection::Forward, d) => Cmd::SeekBy(d.as_millis() as i64),
            MediaControlEvent::SeekBy(SeekDirection::Backward, d) => Cmd::SeekBy(-(d.as_millis() as i64)),
            MediaControlEvent::SetPosition(MediaPosition(d)) => Cmd::SeekTo(d.as_millis() as u32),
            MediaControlEvent::Raise => Cmd::Raise,
            MediaControlEvent::Quit => Cmd::Quit,
            _ => return,
        };
        on(cmd);
    });
    if let Err(e) = res {
        log::warn!("media controls unavailable: {e:?}");
        return None;
    }
    Some(Os { c, id: String::new(), playing: None, pos: 0, at: Instant::now() })
}

impl Os {
    /// Push changes only: a new song, play/pause, or a jump in position.
    pub fn sync(&mut self, now: Option<Now>, playing: bool, pos_ms: i64) {
        let Some(n) = now else {
            if !self.id.is_empty() || self.playing.is_some() {
                let _ = self.c.set_metadata(MediaMetadata::default());
                let _ = self.c.set_playback(MediaPlayback::Stopped);
                self.id.clear();
                self.playing = None;
            }
            return;
        };
        let mut force = false;
        if n.id != self.id {
            let cover = if n.cover.is_empty() { None } else { Some(n.cover) };
            let _ = self.c.set_metadata(MediaMetadata {
                title: Some(n.title),
                artist: Some(n.artist),
                album: Some(n.album),
                cover_url: cover,
                duration: if n.duration_ms > 0 { Some(Duration::from_millis(n.duration_ms as u64)) } else { None },
            });
            self.id = n.id.to_string();
            force = true;
        }
        let expected = self.pos + if self.playing == Some(true) { self.at.elapsed().as_millis() as i64 } else { 0 };
        let jumped = (pos_ms - expected).abs() > 1500;
        if force || self.playing != Some(playing) || jumped {
            let progress = Some(MediaPosition(Duration::from_millis(pos_ms.max(0) as u64)));
            let _ = self.c.set_playback(if playing { MediaPlayback::Playing { progress } } else { MediaPlayback::Paused { progress } });
            self.playing = Some(playing);
        }
        self.pos = pos_ms;
        self.at = Instant::now();
    }
}
