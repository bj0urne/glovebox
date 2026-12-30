#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod demo;
mod fx;
mod media;
mod soloist;
mod update;

slint::include_modules!();

use api::{Api, Item, PlaylistInfo, TrackInfo};
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use slint::{Color, ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub const LOGIN_DONE_HTML: &str = "<!doctype html><html><head><meta charset=utf-8><title>Glovebox</title></head><body style=\"font-family:sans-serif;background:#2b2b2b;color:#eee;text-align:center;padding-top:80px\"><h2>Logged in</h2><p>You can close this tab and go back to Glovebox.</p></body></html>";

static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
fn rt() -> &'static tokio::runtime::Runtime {
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap())
}

// ---------------------------------------------------------------- config

#[derive(Serialize, Deserialize, Default, Clone)]
struct Config {
    client_id: String,
    refresh_token: String,
    volume: Option<f32>,
    art_mode: Option<String>,
    #[serde(default)]
    scopes_version: u32,
    #[serde(default)]
    output_id: String,
    #[serde(default)]
    output_name: String,
    /// "soloist" or "remote"; empty = pick the default.
    #[serde(default)]
    output_kind: String,
    #[serde(default)]
    soloist_key: String,
    /// The song playing when Glovebox was last used, where it was played from, and how far in.
    #[serde(default)]
    last: Option<LastPlayed>,
    /// Compact mode (just the cover and the stereo), and the window size to go back to.
    #[serde(default)]
    compact: bool,
    #[serde(default)]
    normal_size: Option<(f32, f32)>,
    /// A release the user chose to skip ("v0.7.0"); not offered again.
    #[serde(default)]
    skip_version: String,
    /// Connect mode (only a Spotify Connect speaker, no Web API), set up and remembered.
    #[serde(default)]
    connect_mode: bool,
    /// Connect mode's cover size (the window scales with it), if made bigger than the default.
    #[serde(default)]
    connect_side: Option<f32>,
    /// Compact mode's cover size (its own, apart from Connect mode's), if made bigger.
    #[serde(default)]
    compact_side: Option<f32>,
    /// The last list you opened (playlist id, "liked", "album:…", "artist:…"): where Glovebox
    /// starts when the last song has no list to go back to.
    #[serde(default)]
    last_view: String,
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct LastPlayed {
    /// navigation key of the playlist/album/artist/liked/search the song was played from
    view: String,
    track: TrackInfo,
    pos_ms: u32,
}

#[derive(Clone, PartialEq)]
enum Output {
    Soloist, // Spotify's own player, run by Glovebox
    Remote { id: String, name: String },
}

fn config_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("glovebox").join("config.json")
}

fn load_config() -> Config {
    std::fs::read_to_string(config_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_config(c: &Config) {
    let p = config_path();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    if std::fs::write(&p, serde_json::to_string_pretty(c).unwrap()).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
        }
    }
}

// ---------------------------------------------------------------- state

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Login,
    Demo,
    Live,
}

#[derive(Default, Clone)]
struct View {
    id: String, // "liked", "queue", "search", or a playlist id
    query: String,
    title: String,
    sub: String,
    desc: String,
    cover: String,
    editable: bool,
    is_playlist: bool,
    public: bool,
    more: Option<u32>,
    loading: bool,
    tracks: Vec<TrackInfo>,
    kind: String,
    context_uri: String,
    context_only: bool,
    can_save: bool,
    saved: bool,
    albums: Vec<Item>,
    lists: Vec<Item>,
    artists: Vec<Item>,
    /// shown from the cache: the fresh copy loading behind it only replaces the songs if they changed
    cached: bool,
    /// column the list is sorted by ("" = the list's own order), and descending?
    sort_col: String,
    sort_desc: bool,
    /// the list in its own order while it's shown sorted
    base: Vec<TrackInfo>,
    /// a playlist's Spotify snapshot id when it was loaded: unchanged id = unchanged songs
    snapshot: String,
}

struct App {
    ui: AppWindow,
    /// Window size (physical) to return to when leaving compact mode, and whether it was maximized.
    normal_size: Option<slint::PhysicalSize>,
    max_before_compact: bool,
    /// Window position and size before full screen (Windows/Linux, where Glovebox animates into it).
    pre_full: Option<(slint::PhysicalPosition, slint::PhysicalSize)>,
    /// A newer release offered in the update popup.
    update: Option<update::Release>,
    /// Connect mode: Glovebox plays what the Spotify app sends it (through Soloist) and uses no
    /// Web API at all: no login, no playlists, always compact.
    connect: bool,
    model: Rc<VecModel<Track>>,
    mode: Mode,
    cfg: Config,
    api: Option<Arc<Api>>,
    playlists: Vec<PlaylistInfo>,
    demo_items: HashMap<String, Vec<TrackInfo>>,
    demo_liked: Vec<TrackInfo>,
    demo_seq: u32,
    view: View,
    history: Vec<String>,
    hpos: usize,
    sel: BTreeSet<usize>,
    anchor: Option<usize>,
    sel_version: i32,
    starred: HashSet<String>,
    ctx: Vec<TrackInfo>,
    ctx_src: Option<(String, u32)>, // the playing list isn't fully loaded: (list id, next offset)
    ctx_fetching: bool,
    queued: HashSet<usize>,        // ctx indices you queued yourself (they sit in `order` right after the current song)
    skipped_uris: HashSet<String>, // removed from the queue after the device already had them: skip if they come up
    ctx_view: String,
    ctx_key: String,               // navigation key of ctx_view (search keeps its query)
    restore: Option<LastPlayed>,   // waiting for the last session's view to load
    last_search: Option<View>,     // the latest search results, kept until the next search
    cache: HashMap<String, View>,  // lists already seen or preloaded, by navigation key
    star_known: HashSet<String>,   // songs whose liked/not-liked state is already known
    avatar_url: String,            // the user's Spotify profile picture ("" if none)
    reveal_uri: Option<String>,    // scroll to this song once its list is on screen
    new_cover: Option<(String, Vec<u8>)>, // picture chosen in the New Playlist dialog: (image key, JPEG)
    cover_seq: u32,                // numbering for pictures loaded from disk ("local:N")
    fresh_search: bool,            // the search box asked for this search: run it, don't reuse
    resume_pending: bool,          // Play should start the restored song in its context
    resume_ctx: Option<String>,    // ...which Spotify only plays as a whole (playlists you don't own)
    saved_last: (String, String),  // (song uri, view key) last written to the config
    save_tick: u32,
    order: Vec<usize>,
    opos: usize,
    shuffle: bool,
    repeat: bool,
    images: HashMap<String, Image>,
    tints: HashMap<String, Color>,
    pending: HashSet<String>,
    view_seq: u64,
    status_seq: u64,
    output: Output,
    devices: Vec<api::Device>,
    remote_busy: bool,
    quiet_until: Instant,
    window_end: usize,
    vol_seq: u64,
    solo: Option<soloist::Handle>,
    solo_ready: bool,
    solo_active: bool,
    /// Output follows a device the user started playback on elsewhere (not picked in Glovebox,
    /// so not saved): back to Soloist when that device stops or Glovebox is chosen again.
    following: bool,
    /// next look at the account's player while Soloist isn't active (3 s, 12 s while nothing plays)
    watch_next: Instant,
    /// Soloist's last song report, kept while a restored song waits for Play.
    solo_track: Option<(String, Option<TrackInfo>)>,
    solo_dev: Option<String>,
    /// Playback just moved to Soloist from another device: the song and where it was, and when.
    /// If Soloist then starts that song from the beginning, Glovebox seeks it back (`check_handover`).
    handover: Option<(String, u32, Instant)>,
    solo_busy: bool,
    solo_restarts: u32,
    solo_pending_play: bool,
    slot: i32,
    last_now: Option<(String, usize)>,
    ext_ctx: Option<String>,
    os: Option<media::Os>,
    os_tried: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Spotify's official logo, built in when `ui/brand/spotify-logo.png` (or `.svg`) exists.
fn spotify_logo() -> Image {
    #[cfg(spotify_logo_png)]
    {
        if let Ok(img) = image::load_from_memory(include_bytes!("../ui/brand/spotify-logo.png")) {
            let img = img.to_rgba8();
            let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(img.as_raw(), img.width(), img.height());
            return Image::from_rgba8(buf);
        }
    }
    #[cfg(spotify_logo_svg)]
    {
        if let Ok(img) = Image::load_from_svg_data(include_bytes!("../ui/brand/spotify-logo.svg")) {
            return img;
        }
    }
    Image::default()
}

/// Turn a picture from disk into a playlist cover: a centred square, at most 640px, as a JPEG
/// small enough for Spotify (256 KB once base64-encoded). Returns the JPEG and a preview.
fn prepare_cover(path: &std::path::Path) -> anyhow::Result<(Vec<u8>, image::RgbaImage)> {
    let img = image::open(path).map_err(|e| anyhow::anyhow!("couldn't read the picture ({e})"))?;
    let side = img.width().min(img.height());
    if side < 64 {
        anyhow::bail!("the picture is too small");
    }
    let sq = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side);
    let mut size = side.min(640);
    let mut quality = 90u8;
    loop {
        let rgb = sq.resize_exact(size, size, image::imageops::FilterType::Lanczos3).to_rgb8();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(&rgb)?;
        if jpeg.len() * 4 / 3 <= 250_000 || (quality <= 40 && size <= 300) {
            let preview = image::DynamicImage::ImageRgb8(rgb).to_rgba8();
            return Ok((jpeg, preview));
        }
        if quality > 60 {
            quality -= 10;
        } else {
            size = (size * 4 / 5).max(300);
        }
    }
}

/// Ask for a picture file with the system's own file picker.
async fn pick_picture() -> Option<std::path::PathBuf> {
    // for automated tests only: skip the file picker
    if let Ok(p) = std::env::var("GLOVEBOX_TEST_PICTURE") {
        return Some(p.into());
    }
    rfd::AsyncFileDialog::new()
        .set_title("Choose a playlist picture")
        .add_filter("Pictures", &["jpg", "jpeg", "png"])
        .pick_file()
        .await
        .map(|f| f.path().to_path_buf())
}

/// Append a line to glovebox.log in the app's data folder (kept under ~1 MB), so problems
/// can be looked at afterwards. Status messages only: no tokens or keys.
fn log_line(msg: &str) {
    use std::io::Write;
    let Some(dir) = dirs::data_dir().map(|d| d.join("glovebox")) else { return };
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("glovebox.log");
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("glovebox.old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "[{secs}] {msg}");
    }
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| match a.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

fn peek<R>(f: impl FnOnce(&App) -> R) -> Option<R> {
    APP.with(|a| match a.try_borrow() {
        Ok(g) => g.as_ref().map(f),
        Err(_) => None,
    })
}

/// Run a future on the background runtime, then `done` on the UI thread.
fn spawn<T: Send + 'static>(
    fut: impl Future<Output = T> + Send + 'static,
    done: impl FnOnce(&mut App, T) + Send + 'static,
) {
    rt().spawn(async move {
        let r = fut.await;
        let _ = slint::invoke_from_event_loop(move || {
            with(|a| done(a, r));
        });
    });
}

/// Scripts whose letters or accents reach higher than the display's line (Hebrew and Arabic points,
/// Thai tone marks, the Indic vowel signs, emoji...). The song title moves down two dots for them.
fn tall_text(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c, '\u{0590}'..='\u{10FF}' | '\u{1200}'..='\u{1CFF}' | '\u{A000}'..='\u{ABFF}'
            | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}' | '\u{1F000}'..='\u{1FAFF}')
    })
}

fn fmt_time(ms: i64) -> String {
    let s = (ms.max(0) / 1000) as i64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn fmt_added(iso: &str) -> String {
    // "2024-05-01T12:00:00Z" -> "2024-05-01"; demo strings pass through.
    if iso.len() >= 10 && iso.as_bytes()[4] == b'-' { iso[..10].to_string() } else { iso.to_string() }
}

/// The SOURCE menu's short tag for a Spotify device type.
fn device_tag(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "computer" => "APP",
        "smartphone" => "PHONE",
        "tablet" => "TABLET",
        "speaker" | "castaudio" | "audiodongle" => "SPKR",
        "tv" | "castvideo" | "stb" => "TV",
        "avr" => "AMP",
        "gameconsole" => "GAME",
        "automobile" => "CAR",
        _ => "",
    }
}

fn ss(s: &str) -> SharedString {
    SharedString::from(s)
}

// ---------------------------------------------------------------- drag payload

struct Payload {
    view: String,
    idx: Vec<usize>,
}

fn parse_payload(d: &slint::DataTransfer) -> Option<Payload> {
    let t = d.plain_text().ok()?;
    let mut lines = t.lines();
    if lines.next()? != "glovebox-tracks" {
        return None;
    }
    let view = lines.next()?.to_string();
    let idx = lines.next()?.split(',').filter_map(|x| x.parse().ok()).collect::<Vec<usize>>();
    if idx.is_empty() {
        return None;
    }
    Some(Payload { view, idx })
}

impl App {
    // ------------------------------------------------------------ UI refresh

    fn status(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        log_line(&msg);
        self.status_seq += 1;
        let seq = self.status_seq;
        self.ui.set_status(ss(&msg));
        slint::Timer::single_shot(Duration::from_secs(5), move || {
            with(|a| {
                if a.status_seq == seq {
                    a.ui.set_status(SharedString::new());
                }
            });
        });
    }

    fn current(&self) -> Option<&TrackInfo> {
        self.order.get(self.opos).and_then(|&i| self.ctx.get(i))
    }

    fn row(&self, i: usize, t: &TrackInfo) -> Track {
        let now_id = self.current().map(|c| c.id.clone()).unwrap_or_default();
        Track {
            id: ss(&t.id),
            uri: ss(&t.uri),
            title: ss(&t.title),
            artist: ss(&t.artist),
            album: ss(&t.album),
            time: ss(&fmt_time(t.duration_ms as i64)),
            added: ss(&fmt_added(&t.added_at)),
            starred: self.starred.contains(&t.id),
            selected: self.sel.contains(&i),
            now: !now_id.is_empty() && t.id == now_id,
        }
    }

    fn refresh_tracks(&mut self) {
        let mut rows: Vec<Track> = self.view.tracks.iter().enumerate().map(|(i, t)| self.row(i, t)).collect();
        if self.view.id == "queue" {
            // the "Added" column says where each song comes from
            for (i, r) in rows.iter_mut().enumerate() {
                let queued = self.order.get(self.opos + i).map(|x| self.queued.contains(x)).unwrap_or(false);
                r.added = ss(if i == 0 { "Now playing" } else if queued { "In your queue" } else { "" });
            }
        }
        self.model.set_vec(rows);
        self.sel_changed();
        self.try_restore();
        if !self.view.loading {
            if let Some(u) = self.reveal_uri.take() {
                if let Some(i) = self.view.tracks.iter().position(|t| t.uri == u) {
                    self.ui.set_reveal_row(i as i32);
                    self.ui.set_reveal_seq(self.ui.get_reveal_seq() + 1);
                }
            }
        }
    }

    /// Pick a picture for a playlist (`Some(id)`) or for the one being created (`None`).
    fn choose_cover(&mut self, playlist: Option<String>) {
        spawn(
            async move {
                let path = pick_picture().await?;
                Some(tokio::task::spawn_blocking(move || prepare_cover(&path)).await.ok().and_then(|r| r.map_err(|e| e.to_string()).into()))
            },
            move |a, r: Option<Option<Result<(Vec<u8>, image::RgbaImage), String>>>| {
                let Some(Some(r)) = r else { return }; // cancelled
                let (jpeg, preview) = match r {
                    Ok(x) => x,
                    Err(e) => return a.status(format!("Couldn't use that picture: {e}")),
                };
                a.cover_seq += 1;
                let key = format!("local:{}", a.cover_seq);
                let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(preview.as_raw(), preview.width(), preview.height());
                let img = Image::from_rgba8(buf);
                a.tints.insert(key.clone(), avg_color(preview.as_raw()));
                a.images.insert(key.clone(), img.clone());
                match playlist {
                    None => {
                        a.new_cover = Some((key, jpeg));
                        a.ui.set_new_cover(img);
                    }
                    Some(id) => a.set_cover(&id, key, jpeg),
                }
            },
        );
    }

    /// Show a new playlist picture right away and send it to Spotify.
    fn set_cover(&mut self, id: &str, key: String, jpeg: Vec<u8>) {
        if let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) {
            p.image = key.clone();
        }
        if self.view.id == id {
            self.view.cover = key.clone();
        }
        if let Some(c) = self.cache.get_mut(id) {
            c.cover = key.clone();
        }
        self.refresh_header();
        self.refresh_playlists();
        if self.mode != Mode::Live {
            self.status("Playlist picture changed");
            return;
        }
        let Some(api) = self.api.clone() else { return };
        let id = id.to_string();
        self.status("Uploading the picture…");
        spawn(async move { api.upload_cover(&id, &jpeg).await }, |a, r| match r {
            Ok(()) => a.status("Playlist picture updated"),
            Err(e) => a.status(format!("Spotify didn't take the picture: {e}")),
        });
    }

    /// Clicking the song name on the display: open the list it's playing from, scrolled to it.
    fn go_now_source(&mut self) {
        let Some(t) = self.current().cloned() else { return };
        let key = if !self.ctx_key.is_empty() { self.ctx_key.clone() } else if !t.album_id.is_empty() { format!("album:{}", t.album_id) } else { return };
        self.reveal_uri = Some(t.uri.clone());
        if self.view_key() == key {
            self.refresh_tracks();
        } else {
            self.navigate(&key);
        }
    }

    fn go_now_artist(&mut self) {
        let Some(t) = self.current().cloned() else { return };
        if !t.artist_id.is_empty() {
            self.navigate(&format!("artist:{}", t.artist_id));
        } else if let Some(first) = t.artist.split(", ").next().filter(|x| !x.is_empty()) {
            self.fresh_search = true;
            self.navigate(&format!("search:{first}"));
        }
    }

    fn go_now_album(&mut self) {
        let Some(t) = self.current().cloned() else { return };
        if !t.album_id.is_empty() {
            self.reveal_uri = Some(t.uri.clone());
            self.navigate(&format!("album:{}", t.album_id));
        }
    }

    /// Full screen: a cover beside the current one was clicked, k songs away.
    fn jump(&mut self, k: i32) {
        if k == 0 {
            return;
        }
        if self.ext_ctx.is_some() || self.order.is_empty() {
            // the device plays a whole album/playlist: skip one at a time
            if k > 0 { self.next(false) } else { self.prev() }
            return;
        }
        let n = self.order.len() as isize;
        let p = self.opos as isize + k as isize;
        let p = if self.repeat { p.rem_euclid(n) } else { p.clamp(0, n - 1) };
        self.opos = p as usize;
        self.start_current(true);
    }

    /// Open something in the Spotify app (falls back to the web player if the app isn't there).
    fn open_spotify(&mut self, uri: &str) {
        if self.mode == Mode::Demo || uri.is_empty() || uri.contains(":demo") || uri.contains("demo-") {
            self.status("Demo songs aren't on Spotify");
            return;
        }
        let parts: Vec<&str> = uri.split(':').collect();
        let web = match parts.as_slice() {
            ["spotify", "collection", "tracks"] => "https://open.spotify.com/collection/tracks".to_string(),
            ["spotify", kind, id] => format!("https://open.spotify.com/{kind}/{id}"),
            _ => "https://open.spotify.com".to_string(),
        };
        if open::that(uri).is_err() {
            if let Err(e) = open::that(&web) {
                self.status(format!("Open {web} in your browser ({e})"));
            }
        }
    }

    fn open_spotify_now(&mut self) {
        let uri = self.current().map(|t| t.uri.clone()).or_else(|| self.ext_ctx.clone()).unwrap_or_default();
        self.open_spotify(&uri);
    }

    fn open_spotify_view(&mut self) {
        let v = &self.view;
        let uri = if v.id == "liked" {
            "spotify:collection:tracks".to_string()
        } else if let Some(id) = v.id.strip_prefix("artist:") {
            format!("spotify:artist:{id}")
        } else {
            v.context_uri.clone()
        };
        self.open_spotify(&uri);
    }

    fn go_back(&mut self) {
        if self.hpos > 0 {
            self.hpos -= 1;
            let k = self.history[self.hpos].clone();
            self.open(&k);
        }
    }

    fn go_forward(&mut self) {
        if self.hpos + 1 < self.history.len() {
            self.hpos += 1;
            let k = self.history[self.hpos].clone();
            self.open(&k);
        }
    }

    /// Navigation key of the open view (search results keep their query).
    fn view_key(&self) -> String {
        if self.view.id == "search" {
            format!("search:{}", self.view.query)
        } else {
            self.view.id.clone()
        }
    }

    /// After a restart: show the last song, paused where it stopped, and open the
    /// playlist/album it was played from. The song list is attached once that view loads.
    fn restore_last(&mut self, l: LastPlayed) {
        if l.track.uri.is_empty() {
            return;
        }
        self.ext_ctx = None;
        self.ctx = vec![l.track.clone()];
        self.order = vec![0];
        self.opos = 0;
        self.ctx_key = l.view.clone();
        self.ctx_view = if l.view.starts_with("search:") { "search".into() } else { l.view.clone() };
        self.ui.set_playing(false);
        self.ui.set_position_ms(l.pos_ms as i32);
        self.resume_pending = true;
        self.saved_last = (l.track.uri.clone(), l.view.clone());
        if l.track.artist.is_empty() || l.track.album.is_empty() {
            self.fill_details(&l.track);
        }
        self.restore = Some(l);
        self.refresh_now();
    }

    /// A song known only by its URI and title (Spotify's player reports some that way): fetch
    /// the full details and put them in place wherever it still is, including the saved
    /// "last played".
    fn fill_details(&mut self, t: &TrackInfo) {
        let id = if t.id.is_empty() { t.uri.rsplit(':').next().unwrap_or("").to_string() } else { t.id.clone() };
        let (Some(api), false) = (self.api.clone(), id.is_empty()) else { return };
        let uri = t.uri.clone();
        spawn(async move { api.track(&id).await }, move |a, r| {
            let full = match r {
                Ok(f) => f,
                Err(e) => {
                    log_line(&format!("couldn't fetch song details for {uri}: {e}"));
                    return;
                }
            };
            for c in a.ctx.iter_mut().filter(|c| c.uri == uri) {
                *c = full.clone();
            }
            if let Some(r) = a.restore.as_mut().filter(|r| r.track.uri == uri) {
                r.track = full.clone();
            }
            if let Some(l) = a.cfg.last.as_mut().filter(|l| l.track.uri == uri) {
                l.track = full.clone();
                save_config(&a.cfg);
            }
            a.refresh_now();
        });
    }

    fn try_restore(&mut self) {
        let Some(r) = self.restore.clone() else { return };
        // a song saved without its list (older builds could lose it): adopt the first list
        // that opens, if the song is in it
        let unknown = r.view.is_empty();
        if self.view.loading || (!unknown && self.view_key() != r.view) {
            return;
        }
        self.restore = None;
        if unknown {
            if !self.view.tracks.iter().any(|t| t.uri == r.track.uri) {
                return;
            }
            self.ctx_key = self.view_key();
            self.ctx_view = self.view.id.clone();
        }
        // only if the user hasn't started something else meanwhile
        let untouched = self.ctx.len() == 1 && self.current().map(|c| c.uri == r.track.uri).unwrap_or(false);
        if !untouched {
            return;
        }
        if self.view.tracks.is_empty() && self.view.context_only && !self.view.context_uri.is_empty() {
            self.resume_ctx = Some(self.view.context_uri.clone());
            return;
        }
        if let Some(i) = self.view.tracks.iter().position(|t| t.uri == r.track.uri) {
            self.ctx = self.view.tracks.clone();
            self.queued.clear();
            self.order.clear();
            self.ctx_src = self.view.more.filter(|_| self.view.kind == "playlist" || self.view.id == "liked").map(|off| (self.view.id.clone(), off));
            self.build_order(i);
            self.refresh_now();
            let rows: Vec<Track> = self.view.tracks.iter().enumerate().map(|(i, t)| self.row(i, t)).collect();
            self.model.set_vec(rows);
        }
    }

    /// Keep the config's "last played" up to date: right away when the song or its
    /// source changes, and every ~10 s for the position while playing.
    fn remember_last(&mut self) {
        if self.mode != Mode::Live || self.restore.is_some() || self.connect {
            return;
        }
        let Some(t) = self.current().cloned() else { return };
        if t.artist.is_empty() {
            return; // fill_details is fetching it; save once it's complete
        }
        let key = self.ctx_key.clone();
        let pos = self.ui.get_position_ms().max(0) as u32;
        self.save_tick += 1;
        let changed = self.saved_last.0 != t.uri || self.saved_last.1 != key;
        if !changed && !(self.ui.get_playing() && self.save_tick % 20 == 0) {
            return;
        }
        self.saved_last = (t.uri.clone(), key.clone());
        self.cfg.last = Some(LastPlayed { view: key, track: t, pos_ms: pos });
        save_config(&self.cfg);
    }

    /// Cheap update of flags (selection, now playing, star) without rebuilding the list.
    fn refresh_flags(&mut self) {
        for i in 0..self.model.row_count() {
            if let (Some(old), Some(t)) = (self.model.row_data(i), self.view.tracks.get(i)) {
                let new = self.row(i, t);
                if old.selected != new.selected || old.now != new.now || old.starred != new.starred {
                    self.model.set_row_data(i, new);
                }
            }
        }
        self.sel_changed();
    }

    fn sel_changed(&mut self) {
        self.sel_version += 1;
        self.ui.set_sel_version(self.sel_version);
        self.ui.set_sel_count(self.sel.len() as i32);
    }

    fn refresh_header(&mut self) {
        let v = self.view.clone();
        self.ui.set_view_id(ss(&v.id));
        self.ui.set_view_title(ss(&v.title));
        self.ui.set_view_sub(ss(&v.sub));
        self.ui.set_view_desc(ss(&v.desc));
        self.ui.set_view_editable(v.editable);
        self.ui.set_view_is_playlist(v.is_playlist);
        self.ui.set_view_public(v.public);
        self.ui.set_view_more(v.more.is_some());
        self.ui.set_view_loading(v.loading);
        self.ui.set_view_kind(ss(&v.kind));
        self.ui.set_view_context_only(v.context_only && v.tracks.is_empty() && !v.loading);
        self.ui.set_view_can_save(v.can_save);
        self.ui.set_view_saved(v.saved);
        self.ui.set_search_query(ss(&v.query));
        self.ui.set_has_search(v.id == "search" || self.last_search.is_some());
        self.ui.set_sort_col(ss(&v.sort_col));
        self.ui.set_sort_desc(v.sort_desc);
        if !self.avatar_url.is_empty() {
            let u = self.avatar_url.clone();
            if let Some(img) = self.image(&u) {
                self.ui.set_user_avatar(img); // arrives on a later call once downloaded
            }
        }
        let tiles = |a: &mut App, items: &[Item]| -> Vec<Tile> {
            items
                .iter()
                .map(|i| {
                    let url = i.image.clone();
                    Tile { id: ss(&i.id), kind: ss(&i.kind), title: ss(&i.title), sub: ss(&i.sub), image: a.image(&url).unwrap_or_default() }
                })
                .collect()
        };
        let al = tiles(self, &v.albums);
        let pl = tiles(self, &v.lists);
        let ar = tiles(self, &v.artists);
        self.ui.set_shelf_artists(ModelRc::new(VecModel::from(ar)));
        self.ui.set_shelf_albums(ModelRc::new(VecModel::from(al)));
        self.ui.set_shelf_playlists(ModelRc::new(VecModel::from(pl)));
        let total: u64 = v.tracks.iter().map(|t| t.duration_ms as u64).sum();
        let mins = total / 60000;
        let dur = if mins >= 60 { format!("{} hr {} min", mins / 60, mins % 60) } else { format!("{mins} min") };
        self.ui.set_view_summary(ss(&if v.tracks.is_empty() {
            String::new()
        } else {
            format!("{} {}, {}", v.tracks.len(), if v.tracks.len() == 1 { "song" } else { "songs" }, dur)
        }));
        let cover = if !v.cover.is_empty() { v.cover.clone() } else { v.tracks.first().map(|t| t.cover.clone()).unwrap_or_default() };

        let img = self.image(&cover).unwrap_or_default();
        self.ui.set_view_cover(img);
        self.ui.set_can_back(self.hpos > 0);
        self.ui.set_can_forward(self.hpos + 1 < self.history.len());
    }

    fn refresh_playlists(&mut self) {
        let items: Vec<PlaylistItem> = self
            .playlists
            .iter()
            .map(|p| PlaylistItem { id: ss(&p.id), name: ss(&p.name), owned: p.owned, count: p.count })
            .collect();
        self.ui.set_playlists(ModelRc::new(VecModel::from(items)));
    }

    /// The playing list is only partly loaded: when within 5 songs of the end of what's loaded,
    /// fetch the next 50 and add them to the play order.
    fn ensure_ctx_ahead(&mut self) {
        let Some((id, off)) = self.ctx_src.clone() else { return };
        if self.ctx_fetching || self.order.len().saturating_sub(self.opos) > 5 {
            return;
        }
        let Some(api) = self.api.clone() else { return };
        self.ctx_fetching = true;
        let id2 = id.clone();
        spawn(
            async move { if id2 == "liked" { api.liked(off).await } else { api.playlist_page(&id2, off).await } },
            move |a, r| {
                a.ctx_fetching = false;
                if a.ctx_src.as_ref().map(|(i, o)| i != &id || *o != off).unwrap_or(true) {
                    return; // something else is playing now
                }
                match r {
                    Ok((t, next)) => {
                        let base = a.ctx.len();
                        let n = t.len();
                        a.ctx.extend(t);
                        let mut idx: Vec<usize> = (base..base + n).collect();
                        if a.shuffle {
                            idx.shuffle(&mut rand::rng());
                        }
                        a.order.extend(idx);
                        a.ctx_src = next.map(|o| (id.clone(), o));
                        a.refresh_now();
                    }
                    Err(e) => a.status(format!("Couldn't load more of the playlist: {e}")),
                }
            },
        );
    }

    fn refresh_now(&mut self) {
        self.ensure_ctx_ahead();
        let cur = self.current().cloned();
        // Slide direction for the cover animations: forward unless we moved back in the queue.
        let key = cur.as_ref().map(|t| (t.id.clone(), self.opos));
        if key.is_some() && key.as_ref().map(|k| &k.0) != self.last_now.as_ref().map(|k| &k.0) {
            let back = matches!((&key, &self.last_now), (Some((_, n)), Some((_, o))) if n < o && !(*n == 0 && *o + 1 == self.order.len()));
            if self.last_now.is_some() {
                self.slot += if back { -1 } else { 1 };
                self.ui.set_slot(self.slot);
            }
        }
        self.last_now = key;
        let mut cur_cover = Image::default();
        match cur {
            Some(t) => {
                self.ui.set_has_track(true);
                self.ui.set_now_title(ss(&t.title));
                self.ui.set_now_artist(ss(&t.artist));
                self.ui.set_now_album(ss(&t.album));
                self.ui.set_now_starred(self.starred.contains(&t.id));
                self.ui.set_duration_ms(t.duration_ms as i32);
                let img = self.image(&t.cover).unwrap_or_default();
                cur_cover = img.clone();
                self.ui.set_now_cover(img);
                let tint = self.tints.get(&t.cover).cloned().unwrap_or(Color::from_rgb_u8(0x3a, 0x3a, 0x3a));
                self.ui.set_tint(tint);
            }
            None => {
                self.ui.set_has_track(false);
                self.ui.set_now_title(SharedString::new());
                self.ui.set_now_artist(SharedString::new());
                self.ui.set_now_album(SharedString::new());
                self.ui.set_now_cover(Image::default());
                self.ui.set_duration_ms(0);
            }
        }
        let n = self.order.len();
        let neighbour = |a: &App, d: isize| -> Option<TrackInfo> {
            if n == 0 {
                return None;
            }
            let p = a.opos as isize + d;
            let p = if p < 0 || p >= n as isize {
                if a.repeat { p.rem_euclid(n as isize) } else { return None; }
            } else {
                p
            };
            a.order.get(p as usize).and_then(|&i| a.ctx.get(i)).cloned()
        };
        let prev = neighbour(self, -1);
        let next = neighbour(self, 1);
        let pi = prev.as_ref().and_then(|t| self.image(&t.cover)).unwrap_or_default();
        let ni = next.as_ref().and_then(|t| self.image(&t.cover)).unwrap_or_default();
        self.ui.set_prev_cover(pi);
        self.ui.set_next_cover(ni);
        // full screen: as many covers either side as could fit (the UI draws the ones that do)
        const K: isize = 8;
        let mut fs = Vec::with_capacity(2 * K as usize + 1);
        for d in -K..=K {
            let img = if d == 0 {
                cur_cover.clone()
            } else {
                neighbour(self, d).and_then(|t| self.image(&t.cover)).unwrap_or_default()
            };
            fs.push(img);
        }
        self.ui.set_fs_covers(ModelRc::new(VecModel::from(fs)));
        self.ui.set_fs_center(K as i32);
        self.ui.set_prev_title(ss(&prev.map(|t| t.title).unwrap_or_default()));
        self.ui.set_next_title(ss(&next.map(|t| t.title).unwrap_or_default()));
        self.ui.set_playing_view_id(ss(if self.current().is_some() { &self.ctx_view } else { "" }));
        self.ui.set_track_no(if self.current().is_some() { self.opos as i32 + 1 } else { 0 });
        self.refresh_flags();
    }

    // ------------------------------------------------------------ images

    fn image(&mut self, url: &str) -> Option<Image> {
        if url.is_empty() {
            return None;
        }
        if let Some(i) = self.images.get(url) {
            return Some(i.clone());
        }
        if let Some(n) = url.strip_prefix("demo:") {
            let buf = demo::cover(n.parse().unwrap_or(0), 480);
            let tint = avg_color(buf.as_bytes());
            let img = Image::from_rgba8(buf);
            self.images.insert(url.to_string(), img.clone());
            self.tints.insert(url.to_string(), tint);
            return Some(img);
        }
        if self.pending.insert(url.to_string()) {
            let u = url.to_string();
            spawn(
                async move {
                    let bytes = image_client().get(&u).send().await.ok()?.error_for_status().ok()?.bytes().await.ok()?;
                    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
                    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(img.as_raw(), img.width(), img.height());
                    let tint = avg_color(img.as_raw());
                    Some((u, buf, tint))
                },
                |a, r| {
                    if let Some((u, buf, tint)) = r {
                        a.pending.remove(&u);
                        a.images.insert(u.clone(), Image::from_rgba8(buf));
                        a.tints.insert(u, tint);
                        a.refresh_now();
                        a.refresh_header();
                    }
                },
            );
        }
        None
    }

    // ------------------------------------------------------------ navigation

    fn navigate(&mut self, key: &str) {
        // the sidebar's "Search Results" entry: back to the latest search
        let key = if key == "search-results" {
            match &self.last_search {
                Some(v) => format!("search:{}", v.query),
                None => return,
            }
        } else {
            key.to_string()
        };
        let key = key.as_str();
        self.history.truncate(self.hpos + 1);
        if self.history.last().map(|s| s.as_str()) != Some(key) {
            self.history.push(key.to_string());
        }
        self.hpos = self.history.len().saturating_sub(1);
        self.open(key);
    }

    fn open(&mut self, key: &str) {
        if self.mode == Mode::Live && !key.is_empty() && key != "queue" && !key.starts_with("search") && self.cfg.last_view != key {
            self.cfg.last_view = key.to_string();
            save_config(&self.cfg);
        }
        // leaving a search: keep its results (with everything scrolled in so far)
        if self.view.id == "search" && !self.view.loading {
            self.last_search = Some(self.view.clone());
        }
        if Self::cacheable(&self.view.id) && self.mode == Mode::Live && !self.view.loading {
            let mut v = self.view.clone();
            v.cached = false;
            self.cache.insert(v.id.clone(), v);
        }
        self.view_seq += 1;
        self.sel.clear();
        self.anchor = None;
        if let Some(q) = key.strip_prefix("search:") {
            let fresh = std::mem::take(&mut self.fresh_search);
            if let Some(v) = self.last_search.clone().filter(|v| !fresh && v.query == q) {
                // back to the latest results: show them as they were, no new search
                self.view = v;
                self.refresh_header();
                self.refresh_tracks();
                self.check_starred();
                return;
            }
            self.run_search(q.to_string(), 0);
            return;
        }
        let mut v = View { id: key.to_string(), loading: true, ..Default::default() };
        if let Some(rid) = key.strip_prefix("artist:") {
            self.open_artist(rid.to_string(), v);
            return;
        }
        if let Some(aid) = key.strip_prefix("album:") {
            v.kind = "album".into();
            v.title = "Album".into();
            if self.mode == Mode::Demo {
                v.tracks = demo::all_tracks().into_iter().filter(|t| t.album_id == aid).collect();
                if let Some(t) = v.tracks.first() {
                    v.title = t.album.clone();
                    v.sub = format!("Album · {} · 2026 · {} songs", t.artist, v.tracks.len());
                }
                v.loading = false;
                self.view = v;
                self.refresh_header();
                self.refresh_tracks();
                return;
            }
            if let Some(c) = self.cache.get(key) {
                v = c.clone();
                v.cached = true;
                v.loading = false;
            }
            self.view = v;
            self.refresh_header();
            self.refresh_tracks();
            let Some(api) = self.api.clone() else { return };
            let seq = self.view_seq;
            let aid = aid.to_string();
            spawn(
                async move {
                    let r = api.album(&aid).await;
                    let saved = match &r {
                        Ok((info, _)) => api.library_contains(&[info.uri.clone()]).await.ok().and_then(|v| v.first().copied()),
                        Err(_) => None,
                    };
                    (r, saved)
                },
                move |a, (r, saved)| {
                    if a.view_seq != seq {
                        return;
                    }
                    match r {
                        Ok((info, tracks)) => {
                            a.view.title = info.name.clone();
                            a.view.sub = format!(
                                "Album · {}{} · {} songs",
                                info.artist,
                                if info.year.is_empty() { String::new() } else { format!(" · {}", info.year) },
                                tracks.len()
                            );
                            a.view.cover = info.image.clone();
                            a.view.context_uri = info.uri.clone();
                            a.view.can_save = true;
                            a.view.saved = saved.unwrap_or(false);
                            a.merge_tracks(tracks, None, true);
                        }
                        Err(e) => a.status(format!("Could not load the album: {e}")),
                    }
                    a.view.loading = false;
                    a.refresh_header();
                    a.refresh_tracks();
                    a.check_starred();
                },
            );
            return;
        }
        match key {
            "queue" => {
                v.kind = "queue".into();
                v.title = "Play Queue".into();
                let q = self.queue_pending();
                let from = self.playlist_name(&self.ctx_key);
                v.sub = if self.ctx.is_empty() {
                    String::new()
                } else if q > 0 {
                    format!("{q} {} in your queue{}", if q == 1 { "song" } else { "songs" }, if from.is_empty() { String::new() } else { format!(", then {from}") })
                } else if !from.is_empty() {
                    format!("Next up from {from}")
                } else {
                    "Up next, in play order".into()
                };
                v.tracks = self.order.iter().skip(self.opos).filter_map(|&i| self.ctx.get(i).cloned()).collect();
                v.loading = false;
            }
            "liked" => {
                v.kind = "liked".into();
                v.title = "Liked Songs".into();
                v.sub = "Songs you starred".into();
                if self.mode == Mode::Demo {
                    v.tracks = self.demo_liked.clone();
                    v.loading = false;
                }
            }
            id => {
                v.kind = "playlist".into();
                v.is_playlist = true;
                v.context_uri = format!("spotify:playlist:{id}");
                if let Some(p) = self.playlists.iter().find(|p| p.id == id).cloned() {
                    v.can_save = !p.owned;
                    v.saved = true;
                    v.title = p.name.clone();
                    v.sub = format!("by {}", p.owner);
                    v.desc = p.description.clone();
                    v.cover = p.image.clone();
                    v.editable = p.owned;
                    v.is_playlist = true;
                    v.public = p.public;
                    if self.mode == Mode::Demo {
                        v.tracks = self.demo_items.get(id).cloned().unwrap_or_default();
                        v.loading = false;
                    }
                }
            }
        }
        // seen before: show it at once; the fresh copy below replaces it only if it changed
        if let Some(c) = self.cache.get(key).filter(|_| self.mode == Mode::Live && v.loading) {
            v = c.clone();
            v.cached = true;
            v.loading = false;
        }
        self.view = v;
        self.refresh_header();
        self.refresh_tracks();
        if self.view.loading == false && !self.view.cached {
            return;
        }
        let Some(api) = self.api.clone() else { return };
        let seq = self.view_seq;
        let key = key.to_string();
        if key == "liked" {
            spawn(async move { api.liked(0).await }, move |a, r| {
                if a.view_seq != seq {
                    return;
                }
                match r {
                    Ok((tracks, more)) => {
                        for t in &tracks {
                            a.starred.insert(t.id.clone());
                            a.star_known.insert(t.id.clone());
                        }
                        a.merge_tracks(tracks, more, false);
                    }
                    Err(e) => a.status(format!("Could not load Liked Songs: {e}")),
                }
                a.view.loading = false;
                a.refresh_header();
                a.refresh_tracks();
            });
        } else {
            let api2 = api.clone();
            let k2 = key.clone();
            let cached = self.view.cached;
            let cached_snap = self.view.snapshot.clone();
            let owned_hint = self.playlists.iter().any(|p| p.id == key && p.owned);
            spawn(
                async move {
                    let details = api2.playlist(&k2).await;
                    // from the cache with the same snapshot id: nothing changed, fetch no songs at all
                    let unchanged = cached && matches!(&details, Ok(p) if !p.snapshot.is_empty() && p.snapshot == cached_snap);
                    // otherwise the first 50 songs now, and the rest stream in
                    let items = if unchanged { Ok((Vec::new(), None)) } else { api2.playlist_page(&k2, 0).await };
                    // your own playlists are always "in your library"; only ask about others'
                    let saved = if owned_hint || cached {
                        None
                    } else {
                        api2.library_contains(&[format!("spotify:playlist:{k2}")]).await.ok().and_then(|v| v.first().copied())
                    };
                    (details, items, saved, unchanged)
                },
                move |a, (details, items, saved, unchanged)| {
                    if a.view_seq != seq {
                        return;
                    }
                    let mut owned = a.view.editable;
                    if let Ok(p) = details {
                        owned = p.owned;
                        a.view.snapshot = p.snapshot.clone();
                        a.view.editable = p.owned;
                        a.view.can_save = !p.owned;
                        a.view.sub = format!("Playlist · by {}{}", p.owner, if p.count > 0 { format!(" · {} songs", p.count) } else { String::new() });
                        a.view.title = p.name.clone();
                        a.view.desc = p.description.clone();
                        a.view.public = p.public;
                        if !p.image.is_empty() {
                            a.view.cover = p.image.clone();
                        }
                        if let Some(x) = a.playlists.iter_mut().find(|x| x.id == p.id) {
                            x.snapshot = p.snapshot.clone();
                            x.public = p.public;
                        }
                    }
                    if let Some(sv) = saved {
                        a.view.saved = sv;
                    }
                    let mut rest = None;
                    match items {
                        Ok(_) if unchanged => {
                            // same as the cached copy: keep it; finish loading it if it was only partly preloaded
                            a.view.cached = false;
                            rest = a.view.more.take();
                        }
                        Ok((t, next)) => {
                            a.view.context_only = t.is_empty() && !owned;
                            a.view.cached = false; // the list changed: show the fresh one
                            a.merge_tracks(t, None, true);
                            rest = next;
                        }
                        Err(e) => {
                            if owned {
                                a.status(format!("Could not load the playlist: {e}"));
                            } else {
                                a.view.context_only = true; // Spotify only lists songs of playlists you own
                            }
                        }
                    }
                    a.view.loading = false;
                    a.refresh_header();
                    a.refresh_tracks();
                    a.check_starred();
                    // the next 50 load when you scroll past the middle (load_more)
                    a.view.more = rest;
                    a.refresh_header();
                },
            );
        }
    }


    /// Lists worth keeping in memory (search results are kept separately; the queue is always live).
    fn cacheable(key: &str) -> bool {
        !key.is_empty() && key != "queue" && key != "search"
    }

    /// Put freshly loaded songs into the open view. If it was shown from the cache, keep what's
    /// on screen when nothing changed (exact: the whole list must match; otherwise the fresh
    /// first page just has to match the start of what's shown, which may have more pages).
    fn merge_tracks(&mut self, fresh: Vec<TrackInfo>, more: Option<u32>, exact: bool) {
        let cached = std::mem::take(&mut self.view.cached);
        if cached {
            let cur = if self.sorted() { &self.view.base } else { &self.view.tracks };
            let same = if exact {
                cur.len() == fresh.len() && cur.iter().zip(&fresh).all(|(a, b)| a.uri == b.uri)
            } else {
                cur.len() >= fresh.len() && cur.iter().zip(&fresh).all(|(a, b)| a.uri == b.uri)
            };
            if same {
                return;
            }
        }
        if self.sorted() {
            self.view.base = fresh;
            self.apply_sort();
        } else {
            self.view.tracks = fresh;
        }
        self.view.more = more;
    }

    fn sorted(&self) -> bool {
        !self.view.sort_col.is_empty()
    }

    /// Songs that just loaded (another page): keep them in the right place if the list is sorted.
    fn add_loaded(&mut self, t: Vec<TrackInfo>) {
        if self.sorted() {
            self.view.base.extend(t);
            self.apply_sort();
        } else {
            self.view.tracks.extend(t);
        }
    }

    /// Show `base` in the chosen column's order (stable, so equal values keep the list's order).
    fn apply_sort(&mut self) {
        if !self.sorted() {
            return;
        }
        let mut t = self.view.base.clone();
        let key = |x: &TrackInfo, col: &str| -> String {
            match col {
                "artist" => x.artist.to_lowercase(),
                "album" => x.album.to_lowercase(),
                "added" => x.added_at.clone(),
                _ => x.title.to_lowercase(),
            }
        };
        let col = self.view.sort_col.clone();
        if col == "time" {
            t.sort_by_key(|x| x.duration_ms);
        } else {
            t.sort_by(|a, b| key(a, &col).cmp(&key(b, &col)));
        }
        if self.view.sort_desc {
            // reverse, but keep equal values in the list's order
            if col == "time" {
                t.sort_by(|a, b| b.duration_ms.cmp(&a.duration_ms));
            } else {
                t.sort_by(|a, b| key(b, &col).cmp(&key(a, &col)));
            }
        }
        self.view.tracks = t;
    }

    /// Clicking a column name: sort by it; again: reverse; a third time: the list's own order.
    fn sort_by_column(&mut self, col: &str) {
        if self.view.id == "queue" || self.view.tracks.is_empty() && !self.sorted() {
            return;
        }
        if self.view.sort_col == col {
            if !self.view.sort_desc {
                self.view.sort_desc = true;
            } else {
                self.view.sort_col.clear();
                self.view.sort_desc = false;
                self.view.tracks = std::mem::take(&mut self.view.base);
            }
        } else {
            if !self.sorted() {
                self.view.base = self.view.tracks.clone();
            }
            self.view.sort_col = col.to_string();
            self.view.sort_desc = false;
        }
        self.apply_sort();
        self.sel.clear();
        self.anchor = None;
        self.refresh_header();
        self.refresh_tracks();
    }


    /// Ask Spotify which of the visible songs are liked.
    /// Ask Spotify which of the shown songs are liked: only songs not asked about before
    /// this session (Liked Songs, starring and earlier answers already tell us the rest).
    fn check_starred(&mut self) {
        let Some(api) = self.api.clone() else { return };
        let tracks: Vec<TrackInfo> = self
            .view
            .tracks
            .iter()
            .filter(|t| !t.id.is_empty() && !self.star_known.contains(&t.id))
            .take(400)
            .cloned()
            .collect();
        if tracks.is_empty() {
            return;
        }
        for t in &tracks {
            self.star_known.insert(t.id.clone()); // don't ask twice while the answer is on its way
        }
        let uris: Vec<String> = tracks.iter().map(|t| t.uri.clone()).collect();
        spawn(async move { api.library_contains(&uris).await }, move |a, r| {
            if let Ok(flags) = r {
                for (t, f) in tracks.iter().zip(flags) {
                    if f {
                        a.starred.insert(t.id.clone());
                        a.star_known.insert(t.id.clone());
                    } else {
                        a.starred.remove(&t.id);
                    }
                }
                a.refresh_flags();
                a.refresh_now();
            }
        });
    }

    /// An artist page: their albums and singles on a shelf, their songs in the list.
    fn open_artist(&mut self, rid: String, mut v: View) {
        v.kind = "artist".into();
        v.title = "Artist".into();
        v.context_uri = format!("spotify:artist:{rid}");
        if self.mode == Mode::Demo {
            let name = demo::artist_items().into_iter().find(|a| a.id == rid);
            if let Some(n) = name {
                v.title = n.title.clone();
                v.cover = n.image.clone();
                v.tracks = demo::all_tracks().into_iter().filter(|t| t.artist == n.title).collect();
                v.albums = demo::album_items().into_iter().filter(|a| a.sub.starts_with(&n.title)).collect();
                v.sub = format!("Artist · {} albums", v.albums.len());
            }
            v.loading = false;
            self.view = v;
            self.refresh_header();
            self.refresh_tracks();
            return;
        }
        self.view = v;
        self.refresh_header();
        self.refresh_tracks();
        let Some(api) = self.api.clone() else { return };
        let seq = self.view_seq;
        spawn(
            async move {
                let info = api.artist(&rid).await;
                let name = info.as_ref().map(|i| i.title.clone()).unwrap_or_default();
                let (albums, songs) = tokio::join!(api.artist_albums(&rid), async {
                    if name.is_empty() {
                        return Ok((Vec::new(), None));
                    }
                    // two pages straight away so the list fills the screen
                    let (mut t, more) = api.artist_tracks(&rid, &name, 0).await?;
                    if let Some(off) = more {
                        let (t2, m2) = api.artist_tracks(&rid, &name, off).await?;
                        t.extend(t2);
                        return Ok::<_, anyhow::Error>((t, m2));
                    }
                    Ok((t, None))
                });
                (info, albums, songs)
            },
            move |a, (info, albums, songs)| {
                if a.view_seq != seq {
                    return;
                }
                match info {
                    Ok(i) => {
                        a.view.title = i.title.clone();
                        a.view.query = i.title.clone();   // remembered for loading more songs
                        a.view.cover = i.image.clone();
                        a.view.sub = i.sub.clone();
                    }
                    Err(e) => a.status(format!("Could not load the artist: {e}")),
                }
                match albums {
                    Ok(al) => {
                        if !al.is_empty() {
                            a.view.sub = format!("{} · {} albums and singles", a.view.sub, al.len());
                        }
                        a.view.albums = al;
                    }
                    Err(e) => log::warn!("artist albums: {e}"),
                }
                match songs {
                    Ok((t, more)) => {
                        a.view.tracks = t;
                        a.view.more = more;
                    }
                    Err(e) => a.status(format!("Could not load the artist's songs: {e}")),
                }
                a.view.context_only = true;
                a.view.loading = false;
                a.refresh_header();
                a.refresh_tracks();
                a.check_starred();
            },
        );
    }

    fn run_search(&mut self, q: String, offset: u32) {
        if offset == 0 {
            self.view = View {
                id: "search".into(),
                kind: "search".into(),
                query: q.clone(),
                title: format!("“{q}”"),
                sub: "Search results".into(),
                loading: true,
                ..Default::default()
            };
            self.refresh_header();
            self.refresh_tracks();
        } else {
            self.view.loading = true;
            self.refresh_header();
        }
        if self.mode == Mode::Demo {
            let ql = q.to_lowercase();
            self.view.tracks = demo::all_tracks()
                .into_iter()
                .filter(|t| {
                    t.title.to_lowercase().contains(&ql) || t.artist.to_lowercase().contains(&ql) || t.album.to_lowercase().contains(&ql)
                })
                .collect();
            self.view.artists = demo::artist_items().into_iter().filter(|a| a.title.to_lowercase().contains(&ql)).collect();
            self.view.albums = demo::album_items()
                .into_iter()
                .filter(|a| a.title.to_lowercase().contains(&ql) || a.sub.to_lowercase().contains(&ql))
                .collect();
            self.view.lists = self
                .playlists
                .iter()
                .filter(|p| p.name.to_lowercase().contains(&ql))
                .map(|p| Item {
                    id: p.id.clone(),
                    uri: format!("spotify:playlist:{}", p.id),
                    kind: "playlist".into(),
                    title: p.name.clone(),
                    sub: format!("by {}", p.owner),
                    image: self.demo_items.get(&p.id).and_then(|t| t.first()).map(|t| t.cover.clone()).unwrap_or_default(),
                })
                .collect();
            self.view.loading = false;
            self.refresh_header();
            self.refresh_tracks();
            return;
        }
        let Some(api) = self.api.clone() else { return };
        let seq = self.view_seq;
        if offset == 0 {
            // First screen: 30 songs plus 20 artists, 20 albums and 20 playlists, fetched together.
            spawn(
                async move {
                    let (a, b, c) = tokio::join!(api.search_all(&q, 0), api.search_all(&q, 10), api.search(&q, 20));
                    (a, b, c)
                },
                move |a, (r0, r1, r2)| {
                    if a.view_seq != seq {
                        return;
                    }
                    let mut more = None;
                    for (i, r) in [r0, r1].into_iter().enumerate() {
                        match r {
                            Ok(p) => {
                                a.add_loaded(p.tracks);
                                a.view.artists.extend(p.artists);
                                a.view.albums.extend(p.albums);
                                a.view.lists.extend(p.playlists);
                                if i == 1 && p.more {
                                    more = Some(20);
                                }
                            }
                            Err(e) => a.status(format!("Search failed: {e}")),
                        }
                    }
                    if let Ok((t, m)) = r2 {
                        a.add_loaded(t);
                        more = m;
                    }
                    a.view.more = more;
                    a.view.loading = false;
                    a.refresh_header();
                    a.refresh_tracks();
                    a.check_starred();
                },
            );
            return;
        }
        spawn(async move { api.search(&q, offset).await }, move |a, r| {
            if a.view_seq != seq {
                return;
            }
            match r {
                Ok((t, more)) => {
                    a.add_loaded(t);
                    a.view.more = more;
                }
                Err(e) => a.status(format!("Search failed: {e}")),
            }
            a.view.loading = false;
            a.refresh_header();
            a.refresh_tracks();
            a.check_starred();
        });
    }

    fn load_more(&mut self) {
        let Some(off) = self.view.more else { return };
        if self.view.kind == "playlist" {
            let Some(api) = self.api.clone() else { return };
            let id = self.view.id.clone();
            self.view.loading = true;
            self.refresh_header();
            let seq = self.view_seq;
            spawn(async move { api.playlist_page(&id, off).await }, move |a, r| {
                if a.view_seq != seq {
                    return;
                }
                a.view.loading = false;
                match r {
                    Ok((t, next)) => {
                        a.add_loaded(t);
                        a.view.more = next;
                    }
                    Err(e) => a.status(format!("Could not load more songs: {e}")),
                }
                a.refresh_header();
                a.refresh_tracks();
                a.check_starred();
            });
            return;
        }
        if self.view.id == "search" {
            let q = self.view.query.clone();
            self.run_search(q, off);
            return;
        }
        if self.view.kind == "artist" {
            let Some(api) = self.api.clone() else { return };
            let Some(rid) = self.view.id.strip_prefix("artist:").map(|x| x.to_string()) else { return };
            let name = self.view.query.clone();
            self.view.loading = true;
            self.refresh_header();
            let seq = self.view_seq;
            spawn(async move { api.artist_tracks(&rid, &name, off).await }, move |a, r| {
                if a.view_seq != seq {
                    return;
                }
                match r {
                    Ok((t, more)) => {
                        let known: HashSet<String> = a.view.tracks.iter().map(|x| x.id.clone()).collect();
                        a.add_loaded(t.into_iter().filter(|x| !known.contains(&x.id)).collect());
                        a.view.more = more;
                    }
                    Err(e) => {
                        a.view.more = None;
                        a.status(format!("Could not load more songs: {e}"));
                    }
                }
                a.view.loading = false;
                a.refresh_header();
                a.refresh_tracks();
                a.check_starred();
            });
            return;
        }
        if self.view.id == "liked" {
            let Some(api) = self.api.clone() else { return };
            self.view.loading = true;
            self.refresh_header();
            let seq = self.view_seq;
            spawn(async move { api.liked(off).await }, move |a, r| {
                if a.view_seq != seq {
                    return;
                }
                if let Ok((t, more)) = r {
                    for x in &t {
                        a.starred.insert(x.id.clone());
                        a.star_known.insert(x.id.clone());
                    }
                    a.add_loaded(t);
                    a.view.more = more;
                }
                a.view.loading = false;
                a.refresh_header();
                a.refresh_tracks();
            });
        }
    }

    // ------------------------------------------------------------ selection

    fn select(&mut self, i: usize, ctrl: bool, shift: bool) {
        if i >= self.view.tracks.len() {
            return;
        }
        if shift {
            let a = self.anchor.unwrap_or(i);
            if !ctrl {
                self.sel.clear();
            }
            for k in a.min(i)..=a.max(i) {
                self.sel.insert(k);
            }
        } else if ctrl {
            if !self.sel.remove(&i) {
                self.sel.insert(i);
            }
            self.anchor = Some(i);
        } else {
            self.sel.clear();
            self.sel.insert(i);
            self.anchor = Some(i);
        }
        self.refresh_flags();
    }

    /// A click outside the song rows.
    fn clear_selection(&mut self) {
        if self.sel.is_empty() {
            return;
        }
        self.sel.clear();
        self.anchor = None;
        self.refresh_flags();
    }

    fn selected_tracks(&self) -> Vec<TrackInfo> {
        self.sel.iter().filter_map(|&i| self.view.tracks.get(i).cloned()).collect()
    }

    // ------------------------------------------------------------ playback

    fn play_view_from(&mut self, i: usize) {
        if self.view.context_only && self.view.tracks.is_empty() && !self.view.context_uri.is_empty() {
            let uri = self.view.context_uri.clone();
            self.play_context(uri);
            return;
        }
        self.ext_ctx = None;
        if self.view.id == "queue" {
            // jump within the current queue
            self.opos += i;
            self.start_current(true);
            return;
        }
        if self.view.tracks.is_empty() {
            return;
        }
        // your queue carries over to the new list
        let pending = self.pending_queue_tracks();
        self.ctx = self.view.tracks.clone();
        self.queued.clear();
        self.order.clear();
        self.opos = 0;
        // a long list that isn't fully loaded: fetch more for the play order as it gets close to the end
        self.ctx_src = if self.sorted() {
            None
        } else {
            self.view.more.filter(|_| self.view.kind == "playlist" || self.view.id == "liked").map(|off| (self.view.id.clone(), off))
        };
        self.ctx_view = self.view.id.clone();
        self.ctx_key = self.view_key();
        self.build_order(i.min(self.ctx.len() - 1));
        if !pending.is_empty() {
            let base = self.ctx.len();
            let n = pending.len();
            self.ctx.extend(pending);
            let idx: Vec<usize> = (base..base + n).collect();
            self.queued.extend(idx.iter().copied());
            let at = self.opos + 1;
            self.order.splice(at..at, idx);
        }
        self.start_current(true);
    }

    /// Play order for the current list, starting at ctx index `start`. Songs you queued that
    /// haven't played yet stay right after the current song; ones that already played don't come back.
    fn build_order(&mut self, start: usize) {
        let n = self.ctx.len();
        let pending: Vec<usize> = self.order.iter().skip(self.opos + 1).filter(|i| self.queued.contains(i) && **i != start).copied().collect();
        let regular: Vec<usize> = (0..n).filter(|i| !self.queued.contains(i)).collect();
        if self.shuffle || self.queued.contains(&start) {
            // the anchor for an unshuffled list: the last regular song played before a queued one
            let anchor = self.order.iter().take(self.opos + 1).rev().find(|i| !self.queued.contains(i)).copied();
            let mut rest: Vec<usize> = regular.iter().copied().filter(|&x| x != start).collect();
            if self.shuffle {
                rest.shuffle(&mut rand::rng());
            } else if let Some(a) = anchor {
                rest.retain(|&x| x > a);
            }
            self.order = std::iter::once(start).chain(pending).chain(rest).collect();
            self.opos = 0;
        } else {
            let p = regular.iter().position(|&x| x == start).unwrap_or(0);
            let mut o = regular;
            for (k, q) in pending.into_iter().enumerate() {
                o.insert(p + 1 + k, q);
            }
            self.order = o;
            self.opos = p;
        }
    }

    /// Queued songs waiting right after the current one.
    fn queue_pending(&self) -> usize {
        self.order.iter().skip(self.opos + 1).take_while(|i| self.queued.contains(i)).count()
    }

    /// Add songs to the play queue: after the other queued songs, or (next) before them.
    fn add_to_queue(&mut self, tracks: Vec<TrackInfo>, next: bool) {
        if tracks.is_empty() {
            return;
        }
        let n = tracks.len();
        let what = if n == 1 { format!("“{}”", tracks[0].title) } else { format!("{n} songs") };
        if self.ext_ctx.is_some() {
            // the device plays a whole album/playlist itself: use its own queue
            if let (Some((dev, _)), Some(api)) = (self.target(), self.api.clone()) {
                let uris: Vec<String> = tracks.iter().map(|t| t.uri.clone()).collect();
                spawn(
                    async move {
                        for u in uris {
                            api.queue(&dev, &u).await?;
                        }
                        Ok::<_, anyhow::Error>(())
                    },
                    |a, r| {
                        if let Err(e) = r {
                            a.status(format!("Couldn't add to the queue: {e}"));
                        }
                    },
                );
            }
            self.status(format!("Added {what} to the queue"));
            return;
        }
        if self.current().is_none() {
            // nothing loaded: the queue becomes the list, ready to play
            self.ctx_src = None;
            self.ctx = tracks;
            self.queued.clear();
            self.order = (0..n).collect();
            self.opos = 0;
            self.ctx_view.clear();
            self.ctx_key.clear();
            self.ui.set_playing(false);
            self.ui.set_position_ms(0);
        } else {
            let base = self.ctx.len();
            let at = self.opos + 1 + if next { 0 } else { self.queue_pending() };
            self.ctx.extend(tracks.iter().cloned());
            let idx: Vec<usize> = (base..base + n).collect();
            self.queued.extend(idx.iter().copied());
            self.order.splice(at..at, idx);
            if self.window_end >= at {
                self.window_end += n;
            }
            // a Spotify Connect device (or Soloist as one) plays its own list: put them in its queue too
            if self.mode == Mode::Live && self.ui.get_playing() {
                if let (Some((dev, _)), Some(api)) = (self.target(), self.api.clone()) {
                    let uris: Vec<String> = tracks.iter().map(|t| t.uri.clone()).collect();
                    spawn(
                        async move {
                            for u in uris {
                                api.queue(&dev, &u).await?;
                            }
                            Ok::<_, anyhow::Error>(())
                        },
                        |_, _| {},
                    );
                }
            }
        }
        self.status(format!("{} {what}", if next { "Playing next:" } else { "Added to the queue:" }));
        self.refresh_now();
        if self.view.id == "queue" {
            self.open("queue");
        }
    }

    /// Songs you queued that are still waiting (kept when you start another list).
    fn pending_queue_tracks(&self) -> Vec<TrackInfo> {
        self.order.iter().skip(self.opos + 1).filter(|i| self.queued.contains(i)).filter_map(|&i| self.ctx.get(i).cloned()).collect()
    }

    fn clear_queue(&mut self) {
        let before = self.order.len();
        let keep_to = self.opos + 1;
        let mut k = 0;
        let queued = self.queued.clone();
        let mut removed_uris = Vec::new();
        self.order.retain(|i| {
            let pos = k;
            k += 1;
            let drop = pos >= keep_to && queued.contains(i);
            if drop {
                removed_uris.push(*i);
            }
            !drop
        });
        let removed = before - self.order.len();
        if removed == 0 {
            return;
        }
        if self.target().is_some() {
            for i in removed_uris {
                if let Some(t) = self.ctx.get(i) {
                    self.skipped_uris.insert(t.uri.clone());
                }
            }
        }
        self.window_end = self.window_end.saturating_sub(removed);
        self.status("Cleared the queue");
        self.refresh_now();
        if self.view.id == "queue" {
            self.open("queue");
        }
    }

    fn start_current(&mut self, play: bool) {
        self.start_at(play, 0);
    }

    fn start_at(&mut self, play: bool, pos: u32) {
        let Some(t) = self.current().cloned() else { return };
        if play {
            self.resume_pending = false;
            self.resume_ctx = None;
        }
        self.ui.set_position_ms(pos as i32);
        self.ui.set_playing(play);
        if self.mode == Mode::Live && self.output == Output::Soloist {
            if play {
                if self.solo_ready {
                    self.remote_play(pos);
                } else {
                    self.ui.set_playing(false);
                    self.solo_pending_play = true;
                    self.ensure_soloist(true);
                }
            }
            self.refresh_now();
            if self.view.id == "queue" {
                self.open("queue");
            }
            return;
        }
        if self.mode == Mode::Live && matches!(self.output, Output::Remote { .. }) {
            if play {
                self.remote_play(pos);
            }
            self.refresh_now();
            if self.view.id == "queue" {
                self.open("queue");
            }
            return;
        }
        let _ = t;
        self.refresh_now();
        if self.view.id == "queue" {
            self.open("queue");
        }
    }

    fn next(&mut self, auto: bool) {
        if self.connect {
            if !auto {
                self.device_skip(true);
            }
            return;
        }
        if self.ext_ctx.is_some() {
            if !auto {
                self.device_skip(true);
            }
            return;
        }
        if self.order.is_empty() {
            return;
        }
        if self.opos + 1 < self.order.len() {
            self.opos += 1;
        } else if self.repeat {
            let n = self.ctx.len();
            if self.shuffle {
                let mut o: Vec<usize> = (0..n).collect();
                o.shuffle(&mut rand::rng());
                self.order = o;
            }
            self.opos = 0;
        } else {
            if auto {
                self.ui.set_playing(false);
                self.ui.set_position_ms(0);
            }
            return;
        }
        self.start_current(true);
    }

    fn prev(&mut self) {
        if self.connect {
            self.device_skip(false);
            return;
        }
        if self.ext_ctx.is_some() {
            self.device_skip(false);
            return;
        }
        if self.ui.get_position_ms() > 3000 || self.opos == 0 && !self.repeat {
            self.seek_ms(0);
            return;
        }
        if self.opos == 0 {
            self.opos = self.order.len() - 1;
        } else {
            self.opos -= 1;
        }
        self.start_current(true);
    }

    fn seek_ms(&mut self, ms: u32) {
        self.ui.set_position_ms(ms as i32);
        if self.output == Output::Soloist {
            if let Some(h) = &self.solo {
                h.cmd("seek", serde_json::json!({ "position_ms": ms }));
            }
            return;
        }
        if let Output::Remote { id, .. } = self.output.clone() {
            if let Some(api) = self.api.clone() {
                self.quiet_until = Instant::now() + Duration::from_millis(1500);
                spawn(async move { api.seek(&id, ms).await }, |a, r| {
                    if let Err(e) = r {
                        a.status(format!("Seek failed: {e}"));
                    }
                });
            }
            return;
        }
    }

    fn toggle_play(&mut self) {
        if self.connect {
            // Connect mode: play/pause whatever the Spotify app put on Soloist
            if let (Some(h), true) = (&self.solo, self.solo_ready) {
                let playing = !self.ui.get_playing();
                h.cmd(if playing { "play" } else { "pause" }, serde_json::json!({}));
                self.ui.set_playing(playing);
            }
            return;
        }
        if self.current().is_none() {
            let start = self.sel.iter().next().copied().unwrap_or(0);
            self.play_view_from(start);
            return;
        }
        if self.resume_pending && self.mode == Mode::Live && !self.ui.get_playing() {
            // First Play after a restart: start the remembered song, in its playlist/album, where it stopped.
            let pos = self.ui.get_position_ms().max(0) as u32;
            if let (Some(cu), Some((dev, name)), Some(api), Some(t)) =
                (self.resume_ctx.take(), self.target(), self.api.clone(), self.current().cloned())
            {
                // a playlist Spotify only plays as a whole: start it at the remembered song
                self.resume_pending = false;
                self.ext_ctx = Some(cu.clone());
                self.quiet_until = Instant::now() + Duration::from_millis(800);
                self.ui.set_playing(true);
                if self.output == Output::Soloist {
                    self.solo_active = true;
                }
                spawn(async move { api.play_context_at(&dev, &cu, &t.uri, pos).await }, move |a, r| {
                    if let Err(e) = r {
                        a.ui.set_playing(false);
                        a.status(format!("Couldn't play on {name}: {e}"));
                    }
                });
                return;
            }
            self.start_at(true, pos);
            return;
        }
        if self.output == Output::Soloist && self.mode == Mode::Live {
            let playing = !self.ui.get_playing();
            if !self.solo_ready || !self.solo_active {
                // Nothing loaded in Soloist yet: start our song there.
                let pos = self.ui.get_position_ms().max(0) as u32;
                self.start_at(playing, pos);
                return;
            }
            self.ui.set_playing(playing);
            if let Some(h) = &self.solo {
                h.cmd(if playing { "play" } else { "pause" }, serde_json::json!({}));
            }
            return;
        }
        if let Output::Remote { id, name } = self.output.clone() {
            let Some(api) = self.api.clone() else { return };
            let playing = !self.ui.get_playing();
            self.ui.set_playing(playing);
            self.quiet_until = Instant::now() + Duration::from_millis(1500);
            spawn(
                async move { if playing { api.play_resume(&id).await } else { api.pause(&id).await } },
                move |a, r| {
                    if let Err(e) = r {
                        if playing {
                            // Nothing loaded on the device yet: start our song there.
                            let pos = a.ui.get_position_ms().max(0) as u32;
                            a.remote_play(pos);
                        } else {
                            a.status(format!("{name}: {e}"));
                        }
                    }
                },
            );
            return;
        }
        // demo mode: no real playback
        let playing = !self.ui.get_playing();
        self.ui.set_playing(playing);
    }

    // ------------------------------------------------------------ Spotify Connect devices

    fn open_devices(&mut self, note: String) {
        self.ui.set_devices_note(ss(&note));
        self.ui.set_source_open(true);
        self.refresh_devices();
    }

    fn device_rows(&mut self) {
        let mut rows = Vec::new();
        if soloist::archive_url().is_some() {
            rows.push(DeviceItem {
                id: ss("soloist"),
                name: ss("THIS COMPUTER"),
                tag: ss(if self.solo_ready { "HERE" } else if self.cfg.soloist_key.is_empty() { "SETUP" } else { "WAIT" }),
                selected: self.output == Output::Soloist,
                waves: false,
                locked: false,
            });
        }
        let solo_name = soloist::device_name();
        let cur = match &self.output {
            Output::Remote { id, .. } => id.clone(),
            _ => String::new(),
        };
        for d in self.devices.iter().filter(|d| d.name != solo_name) {
            rows.push(DeviceItem {
                id: ss(&d.id),
                name: ss(&d.name.to_uppercase()),
                tag: ss(device_tag(&d.kind)),
                selected: d.id == cur,
                // Spotify's active device, while something plays
                waves: d.active && (self.ui.get_playing() || d.id != cur),
                locked: d.restricted,
            });
        }
        self.ui.set_devices(ModelRc::new(VecModel::from(rows)));
        let name = match &self.output {
            Output::Soloist => "This computer".to_string(),
            Output::Remote { name, .. } => name.clone(),
        };
        let short = if name.chars().count() > 18 { format!("{}…", name.chars().take(17).collect::<String>().trim_end()) } else { name };
        self.ui.set_device_name(ss(&short));
    }

    fn refresh_devices(&mut self) {
        self.device_rows();
        let Some(api) = self.api.clone() else { return };
        self.ui.set_devices_loading(true);
        spawn(async move { api.devices().await }, |a, r| {
            a.ui.set_devices_loading(false);
            match r {
                Ok(d) => a.devices = d,
                Err(e) => a.status(format!("Could not list devices: {e}")),
            }
            a.device_rows();
        });
    }

    fn pick_device(&mut self, id: &str) {
        // chosen in Glovebox: no longer just following another device
        self.following = false;
        let was_playing = self.ui.get_playing();
        let pos = self.ui.get_position_ms().max(0) as u32;
        self.ui.set_dialog(SharedString::new());
        self.ui.set_source_open(false);
        self.ui.set_devices_note(SharedString::new());
        // Something is playing on a Spotify device: hand that playback over with Spotify's own
        // transfer, the way Spotify's device picker does, so it carries on where it is. (Starting
        // the song again on the new device with a start position made some devices, e.g. the
        // desktop app, begin from the start.)
        let moving = was_playing
            && self.current().is_some()
            && match self.output {
                Output::Soloist => self.solo_active && self.solo_dev.is_some(),
                Output::Remote { .. } => true,
            };
        if id == "soloist" {
            if moving {
                if let Some(t) = self.current() {
                    self.handover = Some((t.uri.clone(), pos, Instant::now()));
                }
            }
            if moving && self.solo_ready {
                if let (Some(dev), Some(api)) = (self.solo_dev.clone(), self.api.clone()) {
                    self.output = Output::Soloist;
                    self.cfg.output_kind = "soloist".into();
                    save_config(&self.cfg);
                    self.device_rows();
                    self.solo_active = true;
                    self.transfer_playing(api, dev, pos, "this computer (Spotify Soloist)".into());
                    return;
                }
            }
            self.leave_output();
            self.output = Output::Soloist;
            self.cfg.output_kind = "soloist".into();
            save_config(&self.cfg);
            self.device_rows();
            if !self.solo_ready {
                self.solo_pending_play = was_playing;
                self.ui.set_playing(false);
                self.ensure_soloist(true);
            } else {
                self.status("Playing on this computer (Spotify Soloist)");
                if self.current().is_some() && was_playing {
                    self.remote_play(pos);
                }
            }
            return;
        }
        let Some(d) = self.devices.iter().find(|d| d.id == id).cloned() else { return };
        if moving {
            if let Some(api) = self.api.clone() {
                self.output = Output::Remote { id: d.id.clone(), name: d.name.clone() };
                self.cfg.output_id = d.id.clone();
                self.cfg.output_name = d.name.clone();
                self.cfg.output_kind = "remote".into();
                save_config(&self.cfg);
                self.device_rows();
                self.transfer_playing(api, d.id.clone(), pos, d.name.clone());
                return;
            }
        }
        self.leave_output();
        self.output = Output::Remote { id: d.id.clone(), name: d.name.clone() };
        self.cfg.output_id = d.id.clone();
        self.cfg.output_name = d.name.clone();
        self.cfg.output_kind = "remote".into();
        save_config(&self.cfg);
        self.device_rows();
        self.status(format!("Playing on {}", d.name));
        if self.current().is_some() && (was_playing || self.ui.get_playing()) {
            self.ui.set_playing(true);
            self.remote_play(pos);
        } else if let Some(api) = self.api.clone() {
            let id = d.id.clone();
            spawn(async move { api.transfer(&id, false).await }, |_, _| {});
        }
    }

    /// Moves the playing session to `dev` (it keeps its position and the songs after it); if
    /// Spotify refuses, starts the song there from `pos` instead.
    fn transfer_playing(&mut self, api: Arc<Api>, dev: String, pos: u32, name: String) {
        self.quiet_until = Instant::now() + Duration::from_millis(2500);
        self.ui.set_playing(true);
        self.status(format!("Playing on {name}"));
        spawn(async move { api.transfer(&dev, true).await }, move |a, r| {
            if let Err(e) = r {
                log_line(&format!("transfer to {name} failed ({e}); starting the song there instead"));
                a.remote_play(pos);
            }
        });
    }

    /// Right after playback moved here from another device, Soloist reported `at_ms` into the
    /// song. Some handovers start the song from the beginning (Spotify's transfer to Soloist, or
    /// the fallback that sends the songs again): then seek to where it was on the other device.
    fn check_handover(&mut self, at_ms: u64) {
        let Some((uri, pos, since)) = self.handover.clone() else { return };
        let waited = since.elapsed();
        if waited > Duration::from_secs(12) {
            self.handover = None;
            return;
        }
        if self.current().map(|t| t.uri != uri).unwrap_or(true) {
            // another song (or none yet): not ours to fix; give it a moment, a late report may follow
            if waited > Duration::from_secs(4) {
                self.handover = None;
            }
            return;
        }
        self.handover = None;
        let want = pos as u64 + waited.as_millis() as u64;
        if want > 5000 && at_ms + 3000 < want {
            if let Some(h) = &self.solo {
                log_line(&format!("Soloist started the song from {} ms after the switch; seeking to {} ms, where it was", at_ms, want));
                h.cmd("seek", serde_json::json!({ "position_ms": want }));
                self.ui.set_position_ms(want as i32);
            }
        }
    }

    /// Pause whatever the current output is playing, before switching.
    fn leave_output(&mut self) {
        match self.output.clone() {
            Output::Soloist => {
                if let Some(h) = &self.solo {
                    if self.solo_active {
                        h.cmd("pause", serde_json::json!({}));
                    }
                }
            }
            Output::Remote { id, .. } => {
                if let Some(api) = self.api.clone() {
                    spawn(async move { api.pause(&id).await }, |_, _| {});
                }
            }
        }
    }

    /// The Spotify Connect device id and name that songs are sent to.
    fn target(&self) -> Option<(String, String)> {
        match &self.output {
            Output::Remote { id, name } => Some((id.clone(), name.clone())),
            Output::Soloist => self.solo_dev.clone().map(|id| (id, "Spotify Soloist".to_string())),
        }
    }

    /// Send the current song and the next ones (in Glovebox's order) to the remote device.
    fn remote_play(&mut self, pos: u32) {
        if self.output == Output::Soloist && self.solo_dev.is_none() {
            // Spotify hasn't listed Soloist as a device yet: play the song directly.
            if let (Some(h), Some(t)) = (self.solo.clone(), self.current().cloned()) {
                self.solo_active = true;
                self.quiet_until = Instant::now() + Duration::from_millis(1500);
                h.cmd("play", serde_json::json!({ "uri": t.uri }));
                if pos > 0 {
                    let h2 = h.clone();
                    slint::Timer::single_shot(Duration::from_millis(800), move || {
                        h2.cmd("seek", serde_json::json!({ "position_ms": pos }));
                    });
                }
                self.ui.set_playing(true);
            }
            return;
        }
        let Some((id, name)) = self.target() else { return };
        let Some(api) = self.api.clone() else { return };
        if self.output == Output::Soloist {
            self.solo_active = true;
        }
        let end = (self.opos + 50).min(self.order.len());
        let uris: Vec<String> = (self.opos..end).filter_map(|p| self.order.get(p).and_then(|&i| self.ctx.get(i))).map(|t| t.uri.clone()).collect();
        if uris.is_empty() {
            return;
        }
        self.window_end = end;
        self.quiet_until = Instant::now() + Duration::from_millis(2500);
        self.ui.set_playing(true);
        spawn(async move { api.play_uris(&id, &uris, pos).await }, move |a, r| {
            if let Err(e) = r {
                if a.output == Output::Soloist {
                    // Fall back to playing directly through Soloist.
                    a.solo_dev = None;
                    a.remote_play(pos);
                    return;
                }
                a.ui.set_playing(false);
                a.open_devices(format!("Couldn't play on {name} ({e}). Open the Spotify app on that device, or choose another one:"));
            }
        });
    }

    /// Poll the remote device so the UI follows what it plays.
    fn poll(&mut self) {
        if self.output == Output::Soloist {
            self.watch_elsewhere();
            return;
        }
        if self.mode != Mode::Live || self.remote_busy || Instant::now() < self.quiet_until {
            return;
        }
        // following a device that's paused: every 6 s is enough
        if self.following && Instant::now() < self.watch_next {
            return;
        }
        let Some(api) = self.api.clone() else { return };
        self.remote_busy = true;
        spawn(async move { api.player_state().await }, |a, r| {
            a.remote_busy = false;
            let playing = matches!(&r, Ok(Some(st)) if st.is_playing);
            a.watch_next = Instant::now() + Duration::from_secs(if playing { 0 } else { 6 });
            if Instant::now() < a.quiet_until {
                return;
            }
            match r {
                Ok(Some(st)) => a.sync_remote(st),
                Ok(None) => {
                    a.ui.set_playing(false);
                    if a.following {
                        // the device that took over is gone: Glovebox plays here again
                        a.stop_following();
                    }
                }
                Err(_) => {}
            }
        });
    }

    /// While Soloist isn't the active device, look every 3 s at what the account plays: when you
    /// start something on your phone (or anywhere else), Glovebox follows it like a remote, so
    /// the display, cover and controls are that device's.
    fn watch_elsewhere(&mut self) {
        if self.mode != Mode::Live || self.connect || self.solo_active || self.remote_busy || Instant::now() < self.quiet_until {
            return;
        }
        if Instant::now() < self.watch_next {
            return;
        }
        let Some(api) = self.api.clone() else { return };
        self.remote_busy = true;
        spawn(async move { api.player_state().await }, |a, r| {
            a.remote_busy = false;
            // look again soon while something plays somewhere, less often while all is quiet
            let busy = matches!(&r, Ok(Some(st)) if st.is_playing);
            a.watch_next = Instant::now() + Duration::from_secs(if busy { 3 } else { 12 });
            if a.output != Output::Soloist || a.solo_active {
                return;
            }
            let Ok(Some(st)) = r else { return };
            let ours = a.solo_dev.as_deref() == Some(st.device_id.as_str()) || st.device_name == soloist::device_name();
            if st.is_playing && !st.device_id.is_empty() && !ours {
                log_line(&format!("Following playback on {}", st.device_name));
                a.output = Output::Remote { id: st.device_id.clone(), name: st.device_name.clone() };
                a.following = true;
                a.device_rows();
                a.status(format!("Playing on {}", st.device_name));
                a.sync_remote(st);
            }
        });
    }

    /// Back to playing here (Soloist), without touching the other device.
    fn stop_following(&mut self) {
        self.following = false;
        self.output = Output::Soloist;
        self.device_rows();
    }

    fn sync_remote(&mut self, st: api::RemoteState) {
        if !st.device_id.is_empty() && self.solo_dev.as_deref() == Some(st.device_id.as_str()) {
            // playback came back to this computer (chosen on the phone): Soloist reports from here on
            self.stop_following();
            return;
        }
        // a restored song waiting for Play stays, unless the device really plays something
        if self.resume_pending && !st.is_playing {
            return;
        }
        if self.resume_pending {
            // the device really plays something: that's the song now, Play mustn't start the restored one
            self.taken_over();
        }
        if !st.device_id.is_empty() {
            if let Output::Remote { id, .. } = &self.output {
                if *id != st.device_id {
                    // Playback was moved from another app; follow it.
                    self.output = Output::Remote { id: st.device_id.clone(), name: st.device_name.clone() };
                    self.device_rows();
                }
            }
        }
        self.follow_uri(&st.uri, st.track.clone());
        self.ui.set_position_ms(st.progress_ms as i32);
        self.ui.set_playing(st.is_playing);
    }

    /// Keep Glovebox's "now playing" in step with what the device reports.
    fn follow_uri(&mut self, uri: &str, track: Option<TrackInfo>) {
        if !uri.is_empty() && self.current().map(|t| t.uri.as_str()) != Some(uri) {
            let st_uri = uri.to_string();
            let lo = self.opos.saturating_sub(2);
            let hi = (self.opos + 60).min(self.order.len());
            let found = (lo..hi).find(|&p| self.order.get(p).and_then(|&i| self.ctx.get(i)).map(|t| t.uri == st_uri).unwrap_or(false));
            match found {
                Some(p) => {
                    self.opos = p;
                    // keep a few songs queued on the device beyond the first batch
                    if p + 3 >= self.window_end && self.window_end < self.order.len() {
                        if let (Some(t), Some((id, _)), Some(api)) =
                            (self.order.get(self.window_end).and_then(|&i| self.ctx.get(i)).cloned(), self.target(), self.api.clone())
                        {
                            self.window_end += 1;
                            spawn(async move { api.queue(&id, &t.uri).await }, |_, _| {});
                        }
                    }
                }
                None if self.connect => {
                    if let Some(t) = track {
                        self.ctx = vec![t];
                        self.order = vec![0];
                        self.opos = 0;
                    }
                }
                None => {
                    if self.skipped_uris.remove(&st_uri) {
                        // you removed it from the queue, but the device had it already
                        self.device_skip(true);
                        return;
                    }
                    if self.output == Output::Soloist && self.solo_dev.is_none() && !self.order.is_empty() && self.ext_ctx.is_none() {
                        // Direct mode: Soloist moved on by itself (autoplay); play our next song.
                        self.next(true);
                        return;
                    }
                    if let Some(t) = track {
                        // Spotify's player sometimes reports a song without its artist (e.g. its
                        // remembered song at startup): fetch the full details.
                        if t.artist.is_empty() || t.album.is_empty() {
                            self.fill_details(&t);
                        }
                        self.ctx = vec![t];
                        self.order = vec![0];
                        self.opos = 0;
                        self.ctx_view.clear();
                        self.ctx_key.clear();
                        self.resume_pending = false;
                    }
                }
            }
            self.refresh_now();
            if self.view.id == "queue" {
                self.open("queue");
            }
        }
    }

    /// Playback started here from elsewhere while the restored song waited for Play: drop the
    /// restore, so Play/Pause control what's really playing.
    fn taken_over(&mut self) {
        self.resume_pending = false;
        self.resume_ctx = None;
        self.restore = None;
    }

    // ------------------------------------------------------------ Spotify Soloist

    fn solo_ui(&mut self, stage: &str, msg: &str) {
        self.ui.set_soloist_stage(ss(stage));
        self.ui.set_soloist_msg(ss(msg));
    }

    /// Show the Soloist setup dialog, with an optional explanation on top.
    fn open_soloist(&mut self, note: &str) {
        self.ui.set_soloist_device(ss(&soloist::device_name()));
        self.ui.set_soloist_key(ss(&self.cfg.soloist_key));
        if soloist::archive_url().is_none() {
            self.solo_ui("error", &soloist::unsupported_reason());
        } else if self.cfg.soloist_key.is_empty() {
            self.solo_ui("key", note);
        } else if self.solo.is_some() && !self.solo_ready {
            self.solo_ui("pair", note);
        } else {
            self.solo_ui("working", note);
        }
        self.ui.set_dialog(ss("soloist"));
    }

    /// Make sure Soloist is installed and running. `show` opens the dialog when something is needed from the user.
    fn ensure_soloist(&mut self, show: bool) {
        if self.mode != Mode::Live {
            return;
        }
        if soloist::archive_url().is_none() {
            if show {
                self.open_soloist("");
            }
            return;
        }
        if self.cfg.soloist_key.is_empty() {
            if show {
                self.open_soloist("");
            }
            return;
        }
        if self.solo_busy || self.solo.is_some() {
            if show && !self.solo_ready {
                self.open_soloist("");
            }
            return;
        }
        if show {
            self.open_soloist("");
        }
        if !soloist::installed() {
            self.solo_busy = true;
            self.solo_ui("working", "Downloading Spotify Soloist from Spotify…");
            self.status("Downloading Spotify Soloist…");
            spawn(
                async move {
                    let http = reqwest::Client::builder().timeout(Duration::from_secs(300)).build().unwrap();
                    soloist::install(&http).await
                },
                |a, r| {
                    a.solo_busy = false;
                    match r {
                        Ok(_) => a.start_soloist(),
                        Err(e) => {
                            a.solo_ui("error", &format!("Couldn't download Spotify Soloist: {e}"));
                            if a.ui.get_dialog() != "soloist" {
                                a.status(format!("Couldn't download Spotify Soloist: {e}"));
                            }
                        }
                    }
                },
            );
            return;
        }
        self.start_soloist();
    }

    fn start_soloist(&mut self) {
        if self.solo.is_some() {
            return;
        }
        self.solo_ui("working", "Starting Spotify Soloist…");
        let key = self.cfg.soloist_key.clone();
        let h = soloist::start(rt(), key, |ev| {
            let _ = slint::invoke_from_event_loop(move || {
                with(|a| a.on_soloist(ev));
            });
        });
        self.solo = Some(h);
    }

    fn soloist_setup(&mut self) {
        let key = self.ui.get_soloist_key().trim().to_string();
        if key.is_empty() {
            return;
        }
        if key == self.cfg.soloist_key && self.solo_ready {
            // the same key, already running (e.g. opened from the menu): nothing to redo
            if self.ui.get_dialog() == "soloist" {
                self.ui.set_dialog(SharedString::new());
            }
            return;
        }
        if key != self.cfg.soloist_key {
            // A new key: restart with it.
            if let Some(h) = self.solo.take() {
                h.stop();
            }
            self.solo_ready = false;
        }
        self.cfg.soloist_key = key;
        self.cfg.output_kind = "soloist".into();
        save_config(&self.cfg);
        self.leave_output();
        self.output = Output::Soloist;
        self.device_rows();
        self.solo_restarts = 0;
        self.ensure_soloist(!self.connect);
    }

    fn on_soloist(&mut self, ev: soloist::Ev) {
        use soloist::Ev;
        // Glovebox was chosen as the speaker from another device (the phone's device list) while
        // it showed that device's playback: play here again.
        let picked_here = match &ev {
            Ev::State { status, active, .. } => *active && (status == "playing" || status == "buffering"),
            Ev::Active(active) => *active,
            Ev::Status(st) => self.solo_active && (st == "playing" || st == "buffering"),
            _ => false,
        };
        if picked_here && self.following {
            if self.ui.get_playing() {
                if let Some(t) = self.current() {
                    self.handover = Some((t.uri.clone(), self.ui.get_position_ms().max(0) as u32, Instant::now()));
                }
            }
            log_line("Playback moved to this computer");
            self.stop_following();
        }
        let ours = self.output == Output::Soloist;
        match ev {
            Ev::Connected => {}
            Ev::Auth { logged_in, active } => {
                self.solo_active = active;
                if logged_in && self.connect {
                    // set up: remember Connect mode for the next start
                    self.ui.set_connect_ready(true);
                    if !self.cfg.connect_mode {
                        self.cfg.connect_mode = true;
                        save_config(&self.cfg);
                    }
                } else if !logged_in && self.connect {
                    self.ui.set_connect_ready(false);
                }
                if logged_in && !self.solo_ready {
                    self.solo_ready = true;
                    self.solo_restarts = 0;
                    if self.ui.get_dialog() == "soloist" {
                        self.ui.set_dialog(SharedString::new());
                    }
                    self.status("Spotify Soloist is ready");
                    self.device_rows();
                    if self.solo_pending_play && ours {
                        // Start right away; songs go through Spotify's device list once it shows Soloist.
                        self.solo_pending_play = false;
                        let pos = self.ui.get_position_ms().max(0) as u32;
                        self.remote_play(pos);
                    }
                    self.find_soloist_device(0);
                } else if !logged_in {
                    self.solo_ready = false;
                    self.solo_ui("pair", "");
                    if ours && (self.ui.get_dialog() == "soloist" || self.solo_pending_play) {
                        self.ui.set_dialog(ss("soloist"));
                    }
                }
            }
            Ev::State { status, item, pos, volume, active } => {
                self.solo_active = active;
                if !ours || !active {
                    return;
                }
                // After a restart Glovebox shows the remembered song, paused, in its playlist.
                // Soloist reports its own remembered song when it starts; unless it's actually
                // playing, that mustn't replace ours (it used to: one song, no artist, no next/prev).
                let playing = status == "playing" || status == "buffering";
                if self.resume_pending && !playing {
                    return;
                }
                if self.resume_pending {
                    // Something else started playback here (Glovebox picked on the phone): that's
                    // the song now, not the restored one waiting for Play.
                    self.taken_over();
                    if item.is_none() {
                        if let Some((uri, t)) = self.solo_track.take() {
                            self.follow_uri(&uri, t);
                        }
                    }
                }
                if let Some((uri, t)) = item {
                    self.follow_uri(&uri, t);
                }
                if let Some((p, ts, sp)) = pos {
                    self.ui.set_position_ms(soloist::position_now(p, ts, sp) as i32);
                    if playing {
                        self.check_handover(soloist::position_now(p, ts, sp).max(0) as u64);
                    }
                }
                if let Some(v) = volume {
                    self.ui.set_volume(v as f32 / 100.0);
                }
                self.ui.set_playing(status == "playing" || status == "buffering");
            }
            Ev::Track(uri, t) => {
                // see Ev::State: a report while the restored song waits for Play isn't playback
                // (yet): keep it, in case playback starts here from another device
                if ours && self.resume_pending {
                    self.solo_track = Some((uri.clone(), t.clone()));
                }
                if ours && !self.resume_pending {
                    self.solo_active = true;
                    // Ignore a late report about the previous song right after Glovebox asked for a new one.
                    let stale = Instant::now() < self.quiet_until && self.current().map(|c| c.uri != uri).unwrap_or(false);
                    if !stale {
                        self.follow_uri(&uri, t);
                    }
                }
            }
            Ev::Status(st) => {
                if ours {
                    if st == "playing" || st == "buffering" {
                        self.solo_active = true;
                        if self.resume_pending {
                            self.taken_over();
                            if let Some((uri, t)) = self.solo_track.take() {
                                self.follow_uri(&uri, t);
                            }
                        }
                    }
                    self.ui.set_playing(st == "playing" || st == "buffering");
                }
            }
            Ev::Position(p, ts, sp) => {
                if ours {
                    self.ui.set_position_ms(soloist::position_now(p, ts, sp) as i32);
                    self.check_handover(soloist::position_now(p, ts, sp).max(0) as u64);
                }
            }
            Ev::Active(active) => {
                let was = self.solo_active;
                self.solo_active = active;
                if !active {
                    // another device took over: look at what it plays right away
                    self.watch_next = Instant::now();
                }
                if ours && was && !active {
                    self.ui.set_playing(false);
                    self.status("Playback moved to another device");
                }
            }
            Ev::Error(msg) => {
                if self.ui.get_dialog() == "soloist" && !self.solo_ready {
                    self.solo_ui("error", &format!("Spotify Soloist: {msg}"));
                } else {
                    self.status(format!("Spotify Soloist: {msg}"));
                }
            }
            Ev::Exited(code, log) => {
                self.solo = None;
                self.solo_ready = false;
                self.solo_active = false;
                if ours {
                    self.ui.set_playing(false);
                }
                self.device_rows();
                if code == Some(10) && self.solo_restarts < 2 {
                    // Builds expire after 90 days: fetch the current one and carry on.
                    self.solo_restarts += 1;
                    let _ = std::fs::remove_file(soloist::bin_path());
                    self.status("Updating Spotify Soloist…");
                    self.ensure_soloist(false);
                    return;
                }
                let detail = log.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").to_string();
                let msg = format!(
                    "Spotify Soloist stopped{}{}",
                    code.map(|c| format!(" (exit code {c})")).unwrap_or_default(),
                    if detail.is_empty() { ".".to_string() } else { format!(": {detail}") }
                );
                if self.ui.get_dialog() == "soloist" || ours && self.solo_pending_play {
                    self.solo_ui("error", &msg);
                    self.ui.set_dialog(ss("soloist"));
                } else {
                    self.status(msg);
                }
            }
        }
    }

    /// Find Soloist in the account's device list, so songs can be sent to it in Glovebox's order.
    fn find_soloist_device(&mut self, tries: u32) {
        let Some(api) = self.api.clone() else { return };
        let name = soloist::device_name();
        spawn(async move { api.devices().await }, move |a, r| {
            let found = r.ok().and_then(|d| d.into_iter().find(|d| d.name == name)).map(|d| d.id);
            match found {
                Some(id) => {
                    a.solo_dev = Some(id);
                    if a.solo_pending_play && a.output == Output::Soloist {
                        a.solo_pending_play = false;
                        let pos = a.ui.get_position_ms().max(0) as u32;
                        a.remote_play(pos);
                    }
                }
                None if tries < 8 => {
                    slint::Timer::single_shot(Duration::from_secs(2), move || {
                        with(|a| a.find_soloist_device(tries + 1));
                    });
                }
                None => {
                    // Not listed by Spotify: play songs directly through Soloist instead.
                    if a.solo_pending_play && a.output == Output::Soloist {
                        a.solo_pending_play = false;
                        let pos = a.ui.get_position_ms().max(0) as u32;
                        a.remote_play(pos);
                    }
                }
            }
        });
    }

    /// Play a whole album or playlist on the device (used when Spotify won't list its songs).
    fn play_context(&mut self, uri: String) {
        match self.output.clone() {
            Output::Soloist => {
                if !self.solo_ready {
                    self.ensure_soloist(true);
                    return;
                }
                if let Some(h) = &self.solo {
                    h.cmd("set_shuffle", serde_json::json!({ "enabled": self.shuffle }));
                    h.cmd("play", serde_json::json!({ "uri": uri }));
                }
                self.solo_active = true;
            }
            Output::Remote { id, name } => {
                let Some(api) = self.api.clone() else { return };
                let u = uri.clone();
                spawn(async move { api.play_context(&id, &u).await }, move |a, r| {
                    if let Err(e) = r {
                        a.ui.set_playing(false);
                        a.status(format!("Couldn't play on {name}: {e}"));
                    }
                });
            }
        }
        self.ext_ctx = Some(uri);
        self.ctx_src = None;
        self.ctx.clear();
        self.queued.clear();
        self.order.clear();
        self.opos = 0;
        self.ctx_view = self.view.id.clone();
        self.ctx_key = self.view_key();
        self.quiet_until = Instant::now() + Duration::from_millis(800);
        self.ui.set_position_ms(0);
        self.ui.set_playing(true);
        self.refresh_now();
    }

    /// Skip on the device itself (when it plays a whole album or playlist).
    fn device_skip(&mut self, forward: bool) {
        match self.output.clone() {
            Output::Soloist => {
                if let Some(h) = &self.solo {
                    h.cmd(if forward { "skip_next" } else { "skip_prev" }, serde_json::json!({}));
                }
            }
            Output::Remote { id, .. } => {
                if let Some(api) = self.api.clone() {
                    spawn(async move { api.skip(&id, forward).await }, |_, _| {});
                }
            }
        }
    }

    fn toggle_saved(&mut self) {
        let uri = self.view.context_uri.clone();
        if uri.is_empty() {
            return;
        }
        let on = !self.view.saved;
        self.view.saved = on;
        self.refresh_header();
        let is_playlist = uri.starts_with("spotify:playlist:");
        self.status(if on { "Added to your library" } else { "Removed from your library" });
        let Some(api) = self.api.clone() else { return };
        spawn(
            async move {
                api.set_saved(&[uri], on).await?;
                if is_playlist { api.my_playlists().await.map(Some) } else { Ok(None) }
            },
            |a, r: anyhow::Result<Option<Vec<PlaylistInfo>>>| match r {
                Ok(Some(p)) => {
                    a.playlists = p;
                    a.refresh_playlists();
                }
                Ok(None) => {}
                Err(e) => a.status(format!("Couldn't update your library: {e}")),
            },
        );
    }

    // ------------------------------------------------------------ OS media controls

    fn sync_os(&mut self) {
        self.remember_last();
        if self.os.is_none() {
            if self.os_tried {
                return;
            }
            self.os_tried = true;
            self.os = media::start(window_hwnd(&self.ui), |cmd| {
                let _ = slint::invoke_from_event_loop(move || {
                    with(|a| a.on_os(cmd));
                });
            });
            if self.os.is_none() {
                return;
            }
        }
        let cur = self.current().cloned();
        let cover = cur.as_ref().map(|t| os_cover(&t.cover)).unwrap_or_default();
        let playing = self.ui.get_playing();
        let pos = self.ui.get_position_ms() as i64;
        let now = cur.as_ref().map(|t| media::Now {
            id: &t.id,
            title: &t.title,
            artist: &t.artist,
            album: &t.album,
            cover: &cover,
            duration_ms: t.duration_ms,
        });
        if let Some(os) = self.os.as_mut() {
            os.sync(now, playing, pos);
        }
    }

    fn on_os(&mut self, cmd: media::Cmd) {
        use media::Cmd;
        let playing = self.ui.get_playing();
        // Connect mode is only a receiver: when another device has the music, a "play" from the
        // keyboard or headphones (AirPods switching over to this Mac send one) mustn't pull it
        // back here, or the music ping-pongs between the iPhone and the Mac.
        if self.connect && !self.solo_active && matches!(cmd, Cmd::Play | Cmd::Toggle | Cmd::Next | Cmd::Prev) {
            log_line("Connect mode: ignored a play/skip from the keyboard or headphones (another device has the music)");
            return;
        }
        match cmd {
            Cmd::Play if !playing => self.toggle_play(),
            Cmd::Pause if playing => self.toggle_play(),
            Cmd::Toggle => self.toggle_play(),
            Cmd::Next => self.next(false),
            Cmd::Prev => self.prev(),
            Cmd::SeekTo(ms) => self.seek_ms(ms),
            Cmd::SeekBy(d) => {
                let dur = self.ui.get_duration_ms().max(0) as i64;
                let p = (self.ui.get_position_ms() as i64 + d).clamp(0, dur.max(0));
                self.seek_ms(p as u32);
            }
            Cmd::Raise => {
                let _ = self.ui.show();
            }
            Cmd::Quit => {
                let _ = slint::quit_event_loop();
            }
            _ => {}
        }
        self.sync_os();
    }

    fn set_star(&mut self, tracks: Vec<TrackInfo>, on: bool) {
        for t in &tracks {
            if on {
                self.starred.insert(t.id.clone());
                self.star_known.insert(t.id.clone());
            } else {
                self.starred.remove(&t.id);
                self.star_known.insert(t.id.clone());
            }
        }
        if self.mode == Mode::Demo {
            for t in &tracks {
                self.demo_liked.retain(|x| x.id != t.id);
                if on {
                    self.demo_liked.insert(0, t.clone());
                }
            }
        }
        if self.view.id == "liked" && !on {
            let ids: HashSet<String> = tracks.iter().map(|t| t.id.clone()).collect();
            self.view.tracks.retain(|t| !ids.contains(&t.id));
            self.view.base.retain(|t| !ids.contains(&t.id));
            self.sel.clear();
            self.refresh_header();
            self.refresh_tracks();
        }
        self.refresh_flags();
        self.refresh_now();
        if let Some(api) = self.api.clone() {
            let uris: Vec<String> = tracks.iter().map(|t| t.uri.clone()).collect();
            spawn(async move { api.set_saved(&uris, on).await }, |a, r| {
                if let Err(e) = r {
                    a.status(format!("Could not update Liked Songs: {e}"));
                }
            });
        }
    }

    // ------------------------------------------------------------ playlist editing

    fn playlist_name(&self, id: &str) -> String {
        if id == "liked" {
            return "Liked Songs".into();
        }
        self.playlists.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default()
    }

    fn bump_count(&mut self, id: &str, d: i32) {
        if let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) {
            p.count = (p.count + d).max(0);
        }
        self.refresh_playlists();
    }

    /// Add songs to "liked", "new" or a playlist id, optionally at a position.
    fn add_to(&mut self, target: &str, tracks: Vec<TrackInfo>, pos: Option<usize>) {
        if tracks.is_empty() {
            return;
        }
        let n = tracks.len();
        let what = if n == 1 { format!("“{}”", tracks[0].title) } else { format!("{n} songs") };
        if target == "liked" {
            self.set_star(tracks, true);
            self.status(format!("Added {what} to Liked Songs"));
            return;
        }
        if target == "queue" {
            self.add_to_queue(tracks, false);
            return;
        }
        if target == "new" {
            let name = format!("New Playlist {}", self.playlists.iter().filter(|p| p.name.starts_with("New Playlist")).count() + 1);
            self.create_playlist(name, tracks);
            return;
        }
        let target = target.to_string();
        let name = self.playlist_name(&target);
        // dropped into a sorted list: a row there isn't a playlist position, so add at the end
        let pos = if self.view.id == target && self.sorted() { None } else { pos };
        if self.view.id == target && self.sorted() {
            self.view.base.extend(tracks.iter().cloned());
            self.apply_sort();
            self.sel.clear();
            self.refresh_header();
            self.refresh_tracks();
        } else if self.view.id == target {
            let at = pos.unwrap_or(self.view.tracks.len()).min(self.view.tracks.len());
            for (k, t) in tracks.iter().enumerate() {
                self.view.tracks.insert(at + k, t.clone());
            }
            self.sel = (at..at + n).collect();
            self.refresh_header();
            self.refresh_tracks();
        }
        self.bump_count(&target, n as i32);
        match self.mode {
            Mode::Demo => {
                let list = self.demo_items.entry(target.clone()).or_default();
                let at = pos.unwrap_or(list.len()).min(list.len());
                for (k, t) in tracks.into_iter().enumerate() {
                    list.insert(at + k, t);
                }
                self.status(format!("Added {what} to {name}"));
            }
            Mode::Live => {
                let Some(api) = self.api.clone() else { return };
                let uris: Vec<String> = tracks.iter().map(|t| t.uri.clone()).collect();
                let t2 = target.clone();
                spawn(async move { api.add_items(&t2, &uris, pos).await }, move |a, r| match r {
                    Ok(()) => a.status(format!("Added {what} to {name}")),
                    Err(e) => {
                        a.status(format!("Could not add to {name}: {e}"));
                        a.reload_if_viewing(&target);
                    }
                });
            }
            Mode::Login => {}
        }
    }

    fn reload_if_viewing(&mut self, id: &str) {
        if self.view.id == id {
            let k = id.to_string();
            self.open(&k);
        }
    }

    fn create_playlist(&mut self, name: String, tracks: Vec<TrackInfo>) {
        let name = if name.trim().is_empty() { "New Playlist".to_string() } else { name.trim().to_string() };
        // the picture chosen in the dialog (if any) goes onto the new playlist
        let pending_cover = self.new_cover.take();
        self.ui.set_new_cover(Image::default());
        match self.mode {
            Mode::Demo => {
                self.demo_seq += 1;
                let id = format!("pl-new{}", self.demo_seq);
                self.playlists.insert(
                    0,
                    PlaylistInfo { id: id.clone(), name: name.clone(), owned: true, count: 0, owner: "you".into(), ..Default::default() },
                );
                self.demo_items.insert(id.clone(), Vec::new());
                self.refresh_playlists();
                self.navigate(&id);
                if let Some((key, jpeg)) = pending_cover {
                    self.set_cover(&id, key, jpeg);
                }
                if !tracks.is_empty() {
                    self.add_to(&id, tracks, None);
                } else {
                    self.status(format!("Created “{name}”"));
                }
            }
            Mode::Live => {
                let Some(api) = self.api.clone() else { return };
                self.status(format!("Creating “{name}”…"));
                spawn(async move { api.create_playlist(&name).await }, move |a, r| match r {
                    Ok(p) => {
                        let id = p.id.clone();
                        let nm = p.name.clone();
                        a.playlists.insert(0, p);
                        a.refresh_playlists();
                        a.navigate(&id);
                        if let Some((key, jpeg)) = pending_cover {
                            a.set_cover(&id, key, jpeg);
                        }
                        if !tracks.is_empty() {
                            a.add_to(&id, tracks, None);
                        } else {
                            a.status(format!("Created “{nm}”"));
                        }
                    }
                    Err(e) => a.status(format!("Could not create the playlist: {e}")),
                });
            }
            Mode::Login => {}
        }
    }

    fn update_playlist(&mut self, id: &str, name: Option<String>, desc: Option<String>, public: Option<bool>) {
        if let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) {
            if let Some(n) = &name {
                p.name = n.clone();
            }
            if let Some(d) = &desc {
                p.description = d.clone();
            }
            if let Some(b) = public {
                p.public = b;
            }
        }
        if self.view.id == id {
            if let Some(n) = &name {
                self.view.title = n.clone();
            }
            if let Some(d) = &desc {
                self.view.desc = d.clone();
            }
            if let Some(b) = public {
                self.view.public = b;
            }
            self.refresh_header();
        }
        self.refresh_playlists();
        if let Some(api) = self.api.clone() {
            let mut body = serde_json::Map::new();
            if let Some(n) = name {
                body.insert("name".into(), n.into());
            }
            if let Some(d) = desc {
                body.insert("description".into(), d.into());
            }
            if let Some(b) = public {
                body.insert("public".into(), b.into());
            }
            let id = id.to_string();
            spawn(async move { api.update_playlist(&id, serde_json::Value::Object(body)).await }, |a, r| {
                if let Err(e) = r {
                    a.status(format!("Could not save the change: {e}"));
                }
            });
        }
    }

    fn delete_playlist(&mut self, id: &str) {
        let name = self.playlist_name(id);
        self.playlists.retain(|p| p.id != id);
        self.demo_items.remove(id);
        self.refresh_playlists();
        if self.view.id == id {
            self.navigate("liked");
        }
        self.status(format!("Deleted “{name}”"));
        if let Some(api) = self.api.clone() {
            let id = id.to_string();
            spawn(async move { api.remove_playlist(&id).await }, |a, r| {
                if let Err(e) = r {
                    a.status(format!("Could not delete: {e}"));
                }
            });
        }
    }

    fn remove_selected(&mut self) {
        if self.sel.is_empty() {
            return;
        }
        if self.view.id == "queue" {
            // remove upcoming songs (not the one playing) from the play order
            let mut pos: Vec<usize> = self.sel.iter().filter(|&&i| i > 0).map(|&i| self.opos + i).collect();
            pos.sort_unstable();
            for &p in pos.iter().rev() {
                if p < self.order.len() {
                    let i = self.order.remove(p);
                    if self.target().is_some() && self.queued.contains(&i) {
                        if let Some(t) = self.ctx.get(i) {
                            self.skipped_uris.insert(t.uri.clone());
                        }
                    }
                    if p < self.window_end {
                        self.window_end -= 1;
                    }
                }
            }
            self.sel.clear();
            self.refresh_now();
            self.open("queue");
            return;
        }
        if self.view.id == "liked" {
            let t = self.selected_tracks();
            self.set_star(t, false);
            return;
        }
        if !self.view.editable {
            return;
        }
        let tracks = self.selected_tracks();
        let uris: HashSet<String> = tracks.iter().map(|t| t.uri.clone()).collect();
        let before = self.view.tracks.len();
        self.view.tracks.retain(|t| !uris.contains(&t.uri));
        self.view.base.retain(|t| !uris.contains(&t.uri));
        let removed = before - self.view.tracks.len();
        self.sel.clear();
        self.refresh_header();
        self.refresh_tracks();
        let id = self.view.id.clone();
        self.bump_count(&id, -(removed as i32));
        let what = if removed == 1 { format!("“{}”", tracks[0].title) } else { format!("{removed} songs") };
        self.status(format!("Removed {what}"));
        match self.mode {
            Mode::Demo => {
                let own_order = if self.sorted() { self.view.base.clone() } else { self.view.tracks.clone() };
                self.demo_items.insert(id, own_order);
            }
            Mode::Live => {
                let Some(api) = self.api.clone() else { return };
                let list: Vec<String> = uris.into_iter().collect();
                let id2 = id.clone();
                spawn(async move { api.remove_items(&id2, &list).await }, move |a, r| {
                    if let Err(e) = r {
                        a.status(format!("Could not remove: {e}"));
                        a.reload_if_viewing(&id);
                    }
                });
            }
            Mode::Login => {}
        }
    }

    /// Move the given rows so they sit before `insert_before` (indices in the current list).
    fn move_rows(&mut self, mut rows: Vec<usize>, insert_before: usize) {
        if !self.view.editable {
            return;
        }
        if self.sorted() {
            self.status("The list is sorted. Click the column name until its arrow disappears to reorder songs.");
            return;
        }
        let n = self.view.tracks.len();
        rows.sort_unstable();
        rows.dedup();
        rows.retain(|&r| r < n);
        if rows.is_empty() {
            return;
        }
        let insert_before = insert_before.min(n);
        let target = insert_before - rows.iter().filter(|&&r| r < insert_before).count();
        // new local order
        let moving: Vec<TrackInfo> = rows.iter().map(|&r| self.view.tracks[r].clone()).collect();
        let mut rest: Vec<(usize, TrackInfo)> =
            self.view.tracks.iter().cloned().enumerate().filter(|(i, _)| !rows.contains(i)).collect();
        let mut new_ids: Vec<usize> = rest.iter().map(|(i, _)| *i).collect();
        for (k, &r) in rows.iter().enumerate() {
            new_ids.insert(target + k, r);
        }
        if new_ids == (0..n).collect::<Vec<_>>() {
            return;
        }
        rest.clear();
        let old = self.view.tracks.clone();
        self.view.tracks = new_ids.iter().map(|&i| old[i].clone()).collect();
        self.sel = (target..target + moving.len()).collect();
        self.anchor = Some(target);
        self.refresh_tracks();

        // API calls: one range move if contiguous, else one move per song.
        let mut ops: Vec<(usize, usize, usize)> = Vec::new();
        let contiguous = rows.windows(2).all(|w| w[1] == w[0] + 1);
        if contiguous {
            ops.push((rows[0], rows.len(), insert_before));
        } else {
            let mut cur: Vec<usize> = (0..n).collect();
            for (k, &r) in rows.iter().enumerate() {
                let p = cur.iter().position(|&x| x == r).unwrap();
                let q = target + k;
                if p == q {
                    continue;
                }
                let ib = if q < p { q } else { q + 1 };
                ops.push((p, 1, ib));
                let v = cur.remove(p);
                cur.insert(q, v);
            }
        }
        let id = self.view.id.clone();
        match self.mode {
            Mode::Demo => {
                self.demo_items.insert(id, self.view.tracks.clone());
            }
            Mode::Live => {
                let Some(api) = self.api.clone() else { return };
                spawn(
                    async move {
                        for (s, l, ib) in ops {
                            api.reorder(&id, s, l, ib).await?;
                        }
                        anyhow::Ok(id)
                    },
                    |a, r| {
                        if let Err(e) = r {
                            a.status(format!("Could not reorder: {e}"));
                            let k = a.view.id.clone();
                            a.open(&k);
                        }
                    },
                );
            }
            Mode::Login => {}
        }
    }

    fn move_selected(&mut self, dir: i32) {
        let rows: Vec<usize> = self.sel.iter().copied().collect();
        let (Some(&first), Some(&last)) = (rows.first(), rows.last()) else { return };
        if dir < 0 {
            if first == 0 {
                return;
            }
            self.move_rows(rows, first - 1);
        } else {
            if last + 1 >= self.view.tracks.len() {
                return;
            }
            self.move_rows(rows, last + 2);
        }
    }

    fn payload_tracks(&self, p: &Payload) -> Vec<TrackInfo> {
        if p.view != self.view.id {
            return Vec::new();
        }
        p.idx.iter().filter_map(|&i| self.view.tracks.get(i).cloned()).collect()
    }

    // ------------------------------------------------------------ session

    fn logged_in(&mut self, api: Api, refresh: String) {
        self.cfg.refresh_token = refresh;
        self.cfg.scopes_version = api::SCOPES_VERSION;
        self.output = match self.cfg.output_kind.as_str() {
            "remote" if !self.cfg.output_id.is_empty() => {
                Output::Remote { id: self.cfg.output_id.clone(), name: self.cfg.output_name.clone() }
            }
            "" if !self.cfg.output_id.is_empty() => {
                Output::Remote { id: self.cfg.output_id.clone(), name: self.cfg.output_name.clone() }
            }
            _ => Output::Soloist, // explains itself on systems Soloist doesn't support
        };
        save_config(&self.cfg);
        let api = Arc::new(api);
        self.api = Some(api.clone());
        self.mode = Mode::Live;
        self.ui.set_logged_in(true);
        self.ui.set_login_status(SharedString::new());
        self.device_rows();
        match self.output {
            Output::Soloist => self.ensure_soloist(false),
            _ => {}
        }
        self.load_profile(true, 0);
    }

    /// Your profile and playlists. If Spotify can't be reached (or asks Glovebox to slow down),
    /// try again after a pause (5 s, 15 s, 30 s, then every minute) instead of leaving the sidebar empty.
    fn load_profile(&mut self, first: bool, attempt: u32) {
        let Some(api) = self.api.clone() else { return };
        spawn(
            async move {
                let me = api.me().await;
                let pls = api.my_playlists().await;
                let rt = api.refresh_token().await;
                (me, pls, rt)
            },
            move |a, (me, pls, rt)| {
                if a.mode != Mode::Live {
                    return;
                }
                let mut failed = None;
                match me {
                    Ok((_, name, pic)) => {
                        a.ui.set_user_name(ss(&name));
                        a.ui.set_user_initial(ss(&name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()));
                        a.avatar_url = pic;
                        a.refresh_header(); // loads the picture
                    }
                    Err(e) => failed = Some(e.to_string()),
                }
                a.cfg.refresh_token = rt;
                save_config(&a.cfg);
                match pls {
                    Ok(p) => {
                        a.playlists = p;
                        a.refresh_playlists();
                    }
                    Err(e) => failed = Some(e.to_string()),
                }
                if let Some(e) = failed {
                    // retry after the usual pause, or after Spotify's own "wait" if that's longer
                    let base = [5u64, 15, 30].get(attempt as usize).copied().unwrap_or(60);
                    let cool = a.api.as_ref().and_then(|x| x.cool_left()).map(|d| d.as_secs() + 2).unwrap_or(0);
                    let wait = base.max(cool);
                    a.status(format!("Couldn't load your profile and playlists from Spotify ({e}). Trying again in {wait} s…"));
                    slint::Timer::single_shot(Duration::from_secs(wait), move || {
                        with(|a| a.load_profile(false, attempt + 1));
                    });
                } else if attempt > 0 {
                    a.status("Loaded your playlists");
                    // the list on screen may have failed meanwhile: load it again
                    if a.view.tracks.is_empty() && !a.view.loading && !a.view.id.is_empty() && a.view.id != "queue" {
                        let k = a.view_key();
                        a.open(&k);
                    }
                }
                if !first {
                    return;
                }
                let known = |a: &App, v: &str| v.contains(':') || v == "liked" || a.playlists.iter().any(|p| p.id == v);
                // with no list to go back to: the last list you opened, else your first playlist
                let first = Some(a.cfg.last_view.clone())
                    .filter(|v| !v.is_empty() && known(a, v))
                    .or_else(|| a.playlists.iter().find(|p| p.owned).map(|p| p.id.clone()))
                    .unwrap_or("liked".into());
                // reopen where the last song was played from, with that song loaded and paused
                match a.cfg.last.clone().filter(|l| !l.track.uri.is_empty()) {
                    Some(l) => {
                        let known = known(a, &l.view);
                        let view = l.view.clone();
                        a.restore_last(l);
                        if known && !view.is_empty() && view != "queue" {
                            a.navigate(&view);
                        } else {
                            // no list to go back to: try_restore attaches the song if it's in this one
                            if !view.is_empty() {
                                a.restore = None;
                            }
                            a.navigate(&first);
                        }
                    }
                    None => a.navigate(&first),
                }
            },
        );
    }

    fn start_demo(&mut self) {
        self.mode = Mode::Demo;
        let all = demo::all_tracks();
        self.playlists.clear();
        self.demo_items.clear();
        for (p, items) in demo::playlists() {
            self.demo_items.insert(p.id.clone(), items.iter().map(|&i| all[i].clone()).collect());
            self.playlists.push(p);
        }
        self.demo_liked = demo::liked().iter().map(|&i| all[i].clone()).collect();
        self.starred = self.demo_liked.iter().map(|t| t.id.clone()).collect();
        self.ui.set_demo(true);
        self.ui.set_user_name(ss("Demo"));
        self.ui.set_user_initial(ss("D"));
        self.refresh_playlists();
        self.navigate("pl-trains");
        // start with a song loaded, paused part-way in
        self.play_view_from(0);
        self.ui.set_playing(false);
        self.ui.set_position_ms(96_000);
    }

    fn logout(&mut self) {
        self.last_search = None;
        self.star_known.clear();
        self.avatar_url.clear();
        self.ui.set_user_avatar(Image::default());
        self.cache.clear();
        if let Some(h) = self.solo.take() {
            h.stop();
        }
        self.solo_ready = false;
        self.solo_dev = None;
        if self.mode == Mode::Live {
            // the key stays (Connect mode and the next login use it); the pairing belongs to the account
            soloist::forget_pairing();
        }
        self.api = None;
        if self.mode == Mode::Live {
            self.cfg.refresh_token.clear();
            save_config(&self.cfg);
        }
        self.mode = Mode::Login;
        self.output = Output::Soloist;
        self.cfg.output_id.clear();
        self.cfg.output_name.clear();
        self.cfg.output_kind.clear();
        save_config(&self.cfg);
        self.device_rows();
        self.playlists.clear();
        self.ctx.clear();
        self.order.clear();
        self.opos = 0;
        self.view = View::default();
        self.history.clear();
        self.hpos = 0;
        self.starred.clear();
        self.ui.set_demo(false);
        self.ui.set_logged_in(false);
        self.ui.set_user_name(SharedString::new());
        self.ui.set_user_initial(SharedString::new());
        self.ui.set_playing(false);
        self.refresh_playlists();
        self.refresh_header();
        self.refresh_tracks();
        self.refresh_now();
    }

    fn set_art_mode(&mut self, m: ArtMode) {
        let was_full = self.ui.get_art_mode() == ArtMode::Full;
        self.ui.set_art_mode(m);
        if was_full != (m == ArtMode::Full) {
            self.fullscreen(m == ArtMode::Full);
        }
        self.cfg.art_mode = Some(match m {
            ArtMode::Mini => "mini",
            ArtMode::Full => "sidebar",
            _ => "sidebar",
        }
        .into());
        save_config(&self.cfg);
    }

    /// Full screen. macOS animates it itself. On Windows/Linux (own title bar) the window first
    /// grows smoothly to fill the screen and then goes full screen, and on the way out it
    /// shrinks back to where it was, so neither direction jumps.
    fn fullscreen(&mut self, on: bool) {
        let win = self.ui.window();
        if cfg!(target_os = "macos") || !custom_frame() {
            win.set_fullscreen(on);
            return;
        }
        use slint::winit_030::WinitWindowAccessor;
        if on {
            let monitor = win
                .with_winit_window(|w| w.current_monitor().map(|m| (m.position(), m.size())))
                .flatten();
            let Some((mp, ms)) = monitor else {
                win.set_fullscreen(true);
                return;
            };
            if !win.is_maximized() {
                self.pre_full = Some((win.position(), win.size()));
            }
            let w = self.ui.as_weak();
            animate_window(
                &self.ui,
                Some(slint::PhysicalPosition::new(mp.x, mp.y)),
                slint::PhysicalSize::new(ms.width, ms.height),
                300,
                move || {
                    if let Some(u) = w.upgrade() {
                        if u.get_art_mode() == ArtMode::Full {
                            u.window().set_fullscreen(true);
                        }
                    }
                },
            );
        } else {
            win.set_fullscreen(false);
            if let Some((p, sz)) = self.pre_full.take() {
                animate_window(&self.ui, Some(p), sz, 300, || {});
            }
        }
    }

    /// Connect mode: no login, no Web API; Glovebox is a Spotify Connect speaker (Soloist) shown
    /// in compact mode. The cover area holds the setup steps until Soloist is paired.
    fn enter_connect(&mut self, animate: bool) {
        self.connect = true;
        self.mode = Mode::Live;
        self.api = None;
        self.output = Output::Soloist;
        self.ext_ctx = None;
        self.ctx.clear();
        self.order.clear();
        self.opos = 0;
        self.restore = None;
        self.resume_pending = false;
        self.ui.set_demo(false);
        self.ui.set_logged_in(false);
        self.ui.set_connect_mode(true);
        self.ui.set_connect_ready(self.solo_ready);
        self.ui.set_soloist_device(ss(&soloist::device_name()));
        self.ui.set_soloist_key(ss(&self.cfg.soloist_key));
        self.ui.set_playing(false);
        self.refresh_now();
        if self.ui.get_art_mode() == ArtMode::Full {
            self.set_art_mode(ArtMode::Sidebar);
        }
        if !self.ui.get_compact() {
            // Connect mode is always compact; cfg.compact stays the normal mode's own choice
            let keep = self.cfg.compact;
            if animate {
                self.toggle_compact();
            } else {
                self.ui.set_compact(true);
                self.ui.set_small_min(true);
            }
            self.cfg.compact = keep;
            save_config(&self.cfg);
        }
        if self.cfg.soloist_key.is_empty() {
            self.solo_ui("key", "");
        } else if soloist::archive_url().is_none() {
            self.solo_ui("error", &soloist::unsupported_reason());
        } else {
            self.ensure_soloist(false);
        }
    }

    /// The red "x Connect" button: stop the speaker and go back to the start screen. The key
    /// and the pairing are kept for next time.
    fn exit_connect(&mut self) {
        if let Some(h) = self.solo.take() {
            h.stop();
        }
        self.solo_ready = false;
        self.solo_active = false;
        self.solo_dev = None;
        self.connect = false;
        self.mode = Mode::Login;
        self.cfg.connect_mode = false;
        save_config(&self.cfg);
        self.ctx.clear();
        self.order.clear();
        self.opos = 0;
        self.ui.set_playing(false);
        self.ui.set_connect_ready(false);
        self.ui.set_connect_mode(false);
        self.ui.set_login_status(SharedString::new());
        self.refresh_now();
        if self.ui.get_compact() {
            self.toggle_compact();
        }
    }

    /// Menu: change the Soloist key (the same steps as the first setup).
    fn open_soloist_key(&mut self) {
        self.ui.set_soloist_device(ss(&soloist::device_name()));
        self.ui.set_soloist_key(ss(&self.cfg.soloist_key));
        self.solo_ui("key", "");
        self.ui.set_dialog(ss("soloist"));
    }

    /// Menu: change the Client ID. A different one needs a new login.
    fn save_client_id(&mut self, id: String) {
        let id = id.trim().to_string();
        if id == self.cfg.client_id {
            return;
        }
        self.cfg.client_id = id.clone();
        self.ui.set_client_id(ss(&id));
        if self.mode == Mode::Live && !self.connect {
            self.logout();
            self.ui.set_login_status(ss("Client ID changed: log in again."));
        } else {
            self.cfg.refresh_token.clear();
        }
        save_config(&self.cfg);
    }

    /// Asks GitHub once whether there's a newer Glovebox (set GLOVEBOX_NO_UPDATE_CHECK to skip).
    /// `manual`: Help → Check for Updates… It also offers a version you chose to skip, and says
    /// what it found (up to date, not built yet, or the error) instead of staying quiet.
    fn check_update(&mut self, manual: bool) {
        if !manual && std::env::var_os("GLOVEBOX_NO_UPDATE_CHECK").is_some() {
            return;
        }
        if manual {
            self.status("Checking for updates…");
        }
        spawn(update::latest(), move |a, r| match r {
            Ok(Some(rel)) if manual || rel.tag != a.cfg.skip_version => {
                // A release is published before GitHub has finished building its files: only
                // offer it once this system's file is there, and look again later meanwhile.
                let ready = update::kind().map(|k| update::asset_for(&rel, &k).is_some()).unwrap_or(true);
                if ready {
                    a.offer_update(rel);
                } else if manual {
                    a.status(format!("Glovebox {} is out, but its download is still being built. Try again in a few minutes.", rel.version));
                } else {
                    log_line(&format!("update: {} is out, but its file for this system isn't ready yet; checking again in 10 min", rel.tag));
                    slint::Timer::single_shot(Duration::from_secs(600), || with(|a| a.check_update(false)).unwrap_or(()));
                }
                }
                Ok(_) => {
                    if manual {
                        a.status(format!("Glovebox {} is the latest version", env!("CARGO_PKG_VERSION")));
                    }
                }
                Err(e) => {
                    if manual {
                        a.status(format!("Couldn't check for updates: {e}"));
                    } else {
                        log_line(&format!("update check: {e}"));
                    }
                }
                });
    }

    fn offer_update(&mut self, rel: update::Release) {
        // don't push another dialog aside; try again a little later
        if !self.ui.get_dialog().is_empty() {
            slint::Timer::single_shot(Duration::from_secs(8), move || {
                with(|a| a.offer_update(rel));
            });
            return;
        }
        log_line(&format!("update: {} is available", rel.tag));
        self.ui.set_update_version(ss(&rel.version));
        self.ui.set_update_current(ss(env!("CARGO_PKG_VERSION")));
        self.ui.set_update_notes(ss(&rel.notes));
        self.ui.set_update_error(SharedString::new());
        self.ui.set_update_state(0);
        self.ui.set_update_notes_open(false);
        self.update = Some(rel);
        self.ui.set_dialog("update".into());
    }

    /// UPDATE: download and install this system's build. RESTART: quit and start the new one.
    /// After a failure the button opens the release page instead.
    fn update_press(&mut self) {
        let Some(rel) = self.update.clone() else { return };
        match self.ui.get_update_state() {
            0 => {
                let kind = update::kind();
                let url = kind.as_ref().and_then(|k| update::asset_for(&rel, k)).map(str::to_string);
                let (Some(kind), Some(url)) = (kind, url) else {
                    self.update_failed("There's no download for this system in that release.".into());
                    return;
                };
                self.ui.set_update_state(1);
                log_line(&format!("update: installing {} from {url}", rel.tag));
                let k = kind.clone();
                spawn(update::install(url, kind), move |a, r| match r {
                    Ok(()) => {
                        log_line("update: installed");
                        *RESTART.lock().unwrap() = Some(k);
                        a.ui.set_update_state(2);
                    }
                    Err(e) => a.update_failed(e),
                });
            }
            2 => {
                let _ = slint::quit_event_loop();
            }
            3 => {
                let _ = open::that(&rel.page);
            }
            _ => {}
        }
    }

    fn update_failed(&mut self, e: String) {
        log_line(&format!("update failed: {e}"));
        self.ui.set_update_error(ss(&format!("Couldn't install it here ({e}). Press DOWNLOAD to get it from GitHub.")));
        self.ui.set_update_state(3);
    }

    /// Compact mode: just the cover above the stereo. The bar's parts move into their compact
    /// places (compact-t in the UI) while the window shrinks around them, both over 320 ms.
    /// Connect mode's window: the remembered cover size, or the default compact one.
    fn connect_size(&self) -> slint::LogicalSize {
        side_size(self.cfg.connect_side.unwrap_or(620.0).max(620.0))
    }

    /// The compact window, in Connect mode or the normal compact mode (each keeps its own size).
    fn compact_window_size(&self) -> slint::LogicalSize {
        if self.connect { self.connect_size() } else { side_size(self.cfg.compact_side.unwrap_or(620.0).max(620.0)) }
    }

    /// Connect mode scales the window diagonally: once a resize settles, the window eases back to
    /// the shape of cover + stereo, following whichever edge was dragged.
    /// Compact mode (and Connect mode, which is always compact) keeps the window's shape: once a
    /// resize settles, it eases back to cover + stereo, following whichever edge was dragged.
    fn snap_compact_size(&mut self) {
        let win = self.ui.window();
        if !(self.connect || self.ui.get_compact())
            || win.is_maximized()
            || win.is_fullscreen()
            || self.ui.get_art_mode() == ArtMode::Full
            || WIN_ANIM.with(|t| t.running())
        {
            return;
        }
        let scale = win.scale_factor();
        let now = win.size().to_logical(scale);
        let extra = compact_size().height - 620.0; // title bar row + stereo
        let saved = if self.connect { self.cfg.connect_side } else { self.cfg.compact_side };
        let last = saved.unwrap_or(620.0);
        let (by_w, by_h) = (now.width, now.height - extra);
        let side = if (by_w - last).abs() >= (by_h - last).abs() { by_w } else { by_h };
        let side = side.max(620.0).round();
        let want = side_size(side);
        if (want.width - now.width).abs() > 1.5 || (want.height - now.height).abs() > 1.5 {
            animate_window(&self.ui, None, want.to_physical(scale), 180, || {});
        }
        if saved != Some(side) {
            if self.connect {
                self.cfg.connect_side = Some(side);
            } else {
                self.cfg.compact_side = Some(side);
            }
            save_config(&self.cfg);
        }
    }

    fn toggle_compact(&mut self) {
        let on = !self.ui.get_compact();
        let win = self.ui.window();
        // leave full screen or maximized first, then come back
        if self.ui.get_art_mode() == ArtMode::Full {
            self.set_art_mode(ArtMode::Sidebar);
            let wait = if cfg!(target_os = "macos") { 800 } else { 360 };
            slint::Timer::single_shot(Duration::from_millis(wait), || {
                with(|a| {
                    if a.ui.get_art_mode() != ArtMode::Full {
                        a.toggle_compact();
                    }
                });
            });
            return;
        }
        if on && win.is_maximized() {
            win.set_maximized(false);
            self.max_before_compact = true;
            slint::Timer::single_shot(Duration::from_millis(250), || {
                with(|a| a.toggle_compact());
            });
            return;
        }
        let scale = win.scale_factor();
        let target = if on {
            self.normal_size = Some(win.size());
            let n = win.size().to_logical(scale);
            self.cfg.normal_size = Some((n.width, n.height));
            self.compact_window_size().to_physical(scale)
        } else {
            self.normal_size.take().unwrap_or_else(|| {
                let (w, h) = self.cfg.normal_size.unwrap_or((1300.0, 840.0));
                slint::LogicalSize::new(w, h).to_physical(scale)
            })
        };
        self.ui.set_small_min(true);
        self.ui.set_compact_min(false);
        self.ui.set_compact(on);
        self.cfg.compact = on;
        save_config(&self.cfg);
        let w = self.ui.as_weak();
        animate_window(&self.ui, None, target, 320, move || {
            if on {
                // there: the default compact size is also the smallest
                with(|a| {
                    if a.ui.get_compact() {
                        a.ui.set_compact_min(true);
                    }
                });
                return;
            }
            with(|a| {
                if !a.ui.get_compact() {
                    a.ui.set_small_min(false);
                    if std::mem::take(&mut a.max_before_compact) {
                        if let Some(u) = w.upgrade() {
                            u.window().set_maximized(true);
                        }
                    }
                }
            });
        });
    }

    fn open_dialog(&mut self, kind: &str, id: &str) {
        let id = if id.is_empty() { self.view.id.clone() } else { id.to_string() };
        let p = self.playlists.iter().find(|p| p.id == id).cloned().unwrap_or_default();
        let text = match kind {
            "rename" | "delete" => p.name.clone(),
            "desc" => p.description.clone(),
            _ => String::new(),
        };
        if kind == "add" && self.sel.is_empty() {
            self.status("Select one or more songs first");
            return;
        }
        if kind != "new" && kind != "add" && p.id.is_empty() {
            return;
        }
        self.ui.set_dialog_target(ss(&id));
        self.ui.set_dialog_text(ss(&text));
        self.ui.set_dialog(ss(kind));
    }

    fn key(&mut self, text: &str, ctrl: bool, shift: bool) -> bool {
        use slint::platform::Key;
        let k = |key: Key| -> bool { SharedString::from(key) == text };
        if k(Key::Escape) {
            if self.ui.get_source_open() {
                self.ui.set_source_open(false);
            } else if self.ui.get_dialog() != "" {
                self.ui.set_dialog(SharedString::new());
            } else if self.ui.get_art_mode() == ArtMode::Full {
                self.set_art_mode(ArtMode::Sidebar);
            }
            return true;
        }
        if self.ui.get_dialog() != "" {
            return false;
        }
        if text == " " {
            self.toggle_play();
            return true;
        }
        if k(Key::Delete) || k(Key::Backspace) {
            self.remove_selected();
            return true;
        }
        if k(Key::Return) {
            if let Some(&i) = self.sel.iter().next() {
                self.play_view_from(i);
            }
            return true;
        }
        if ctrl && (text == "a" || text == "A") {
            self.sel = (0..self.view.tracks.len()).collect();
            self.refresh_flags();
            return true;
        }
        if k(Key::F11) {
            let m = if self.ui.get_art_mode() == ArtMode::Full { ArtMode::Sidebar } else { ArtMode::Full };
            self.set_art_mode(m);
            return true;
        }
        let up = k(Key::UpArrow);
        let down = k(Key::DownArrow);
        if up || down {
            let n = self.view.tracks.len();
            if n == 0 {
                return true;
            }
            if ctrl && self.view.editable {
                self.move_selected(if up { -1 } else { 1 });
                return true;
            }
            let cur = self.anchor.unwrap_or(0);
            let tgt = if up { cur.saturating_sub(1) } else { (cur + 1).min(n - 1) };
            if shift {
                self.sel.insert(tgt);
                self.anchor = Some(tgt);
                self.refresh_flags();
            } else {
                self.select(tgt, false, false);
            }
            return true;
        }
        false
    }
}

/// Cover address for the OS: web covers as-is, demo covers written to a file.
fn os_cover(url: &str) -> String {
    let Some(n) = url.strip_prefix("demo:") else { return url.to_string() };
    let dir = dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("glovebox").join("covers");
    let path = dir.join(format!("demo-{n}.png"));
    if !path.exists() {
        let _ = std::fs::create_dir_all(&dir);
        let buf = demo::cover(n.parse().unwrap_or(0), 300);
        let _ = image::save_buffer(&path, buf.as_bytes(), buf.width(), buf.height(), image::ExtendedColorType::Rgba8);
    }
    format!("file://{}", path.display())
}

#[cfg(windows)]
fn window_hwnd(ui: &AppWindow) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let h = ui.window().window_handle();
    match h.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(w) => Some(w.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

#[cfg(not(windows))]
fn window_hwnd(_: &AppWindow) -> Option<*mut std::ffi::c_void> {
    None
}

fn avg_color(rgba: &[u8]) -> Color {
    let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
    for px in rgba.chunks_exact(4).step_by(7) {
        r += px[0] as u64;
        g += px[1] as u64;
        b += px[2] as u64;
        n += 1;
    }
    if n == 0 {
        return Color::from_rgb_u8(0x3a, 0x3a, 0x3a);
    }
    Color::from_rgb_u8((r / n) as u8, (g / n) as u8, (b / n) as u8)
}

// ---------------------------------------------------------------- main

/// Covers come straight from Spotify's image server (no login needed).
fn image_client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap())
}

/// Windows and Linux: Glovebox draws its own title bar. GLOVEBOX_SYSTEM_TITLEBAR=1 brings back the system's.
fn custom_frame() -> bool {
    !cfg!(target_os = "macos")
        && std::env::var_os("GLOVEBOX_SYSTEM_TITLEBAR").is_none()
        && std::env::var_os("GLOVEBOX_TEST_MAC_ROW").is_none()
}

/// macOS: a transparent title bar with Glovebox's own row under it (the traffic lights and the
/// menu bar stay the system's). GLOVEBOX_SYSTEM_TITLEBAR=1 turns it off here too.
/// (GLOVEBOX_TEST_MAC_ROW=1 shows the macOS row on other systems, to check its layout in tests.)
fn mac_titlebar() -> bool {
    (cfg!(target_os = "macos") || std::env::var_os("GLOVEBOX_TEST_MAC_ROW").is_some())
        && std::env::var_os("GLOVEBOX_SYSTEM_TITLEBAR").is_none()
}

/// The compact window: a square cover with the 86 px stereo below and Glovebox's title bar row
/// above (30 px; 28 px on macOS, the height of its title bar), which holds the Spotify logo and the
/// view buttons. With a system title bar, a 30 px attribution bar above the cover holds them instead.
/// 620 px is about as narrow as the stereo goes with its parts rearranged.
fn compact_size() -> slint::LogicalSize {
    side_size(620.0)
}

/// The compact window for a square cover of `w`: title bar row + cover + the 86 px stereo.
fn side_size(w: f32) -> slint::LogicalSize {
    let top = if custom_frame() {
        30.0
    } else if mac_titlebar() {
        28.0
    } else {
        30.0
    };
    slint::LogicalSize::new(w, top + w + 86.0)
}

thread_local! {
    static WIN_ANIM: slint::Timer = slint::Timer::default();
}

/// Set once an update is installed: main() starts the new copy after shutting down.
static RESTART: std::sync::Mutex<Option<update::Kind>> = std::sync::Mutex::new(None);

thread_local! {
    /// Connect mode: waits for a window resize to settle before snapping its proportions.
    static SNAP: slint::Timer = slint::Timer::default();
}

/// Moves and resizes the window smoothly (physical pixels), then calls `done`. Starting a new one
/// replaces the running one (its `done` is dropped). `pos` None leaves the position alone (Wayland
/// can't move windows anyway).
fn animate_window(ui: &AppWindow, pos: Option<slint::PhysicalPosition>, size: slint::PhysicalSize, ms: u64, done: impl FnOnce() + 'static) {
    let w = ui.as_weak();
    let (from_s, from_p) = (ui.window().size(), ui.window().position());
    let start = Instant::now();
    let done: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(Some(Box::new(done)));
    WIN_ANIM.with(|t| {
        t.start(slint::TimerMode::Repeated, Duration::from_millis(15), move || {
            let Some(u) = w.upgrade() else { return };
            let p = (start.elapsed().as_secs_f32() * 1000.0 / ms as f32).min(1.0);
            // ease in-out (cubic), like the UI's own animations
            let e = if p < 0.5 { 4.0 * p * p * p } else { 1.0 - (-2.0 * p + 2.0).powi(3) / 2.0 };
            let lerp = |a: f32, b: f32| a + (b - a) * e;
            u.window().set_size(slint::PhysicalSize::new(
                lerp(from_s.width as f32, size.width as f32).round() as u32,
                lerp(from_s.height as f32, size.height as f32).round() as u32,
            ));
            if let Some(to) = pos {
                u.window().set_position(slint::PhysicalPosition::new(
                    lerp(from_p.x as f32, to.x as f32).round() as i32,
                    lerp(from_p.y as f32, to.y as f32).round() as i32,
                ));
            }
            if p >= 1.0 {
                WIN_ANIM.with(|t| t.stop());
                if let Some(f) = done.borrow_mut().take() {
                    f();
                }
            }
        });
    });
}

/// The taskbar, Alt+Tab and window icon, taken from the .exe at exactly the sizes this display
/// scale uses. (Given one big picture, Windows shrinks it by skipping pixels: most of the icon's
/// metal ring disappears and only its corners are left, as white marks.)
#[cfg(target_os = "windows")]
fn set_windows_icon(w: &slint::winit_030::winit::window::Window) {
    use slint::winit_030::winit::{
        dpi::PhysicalSize,
        platform::windows::{IconExtWindows, WindowExtWindows},
        window::Icon,
    };
    thread_local!(static DONE: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) });
    let scale = w.scale_factor();
    if DONE.with(|d| d.replace(scale)) == scale {
        return;
    }
    let load = |px: f64| {
        let px = (px * scale).round() as u32;
        // 1: the icon's id in the .exe (build.rs)
        Icon::from_resource(1, Some(PhysicalSize::new(px, px)))
            .map_err(|e| log::warn!("couldn't load the {px} px icon: {e}"))
            .ok()
    };
    w.set_window_icon(load(16.0));
    w.set_taskbar_icon(load(32.0));
}

fn main() -> Result<(), slint::PlatformError> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // macOS: let Glovebox's top row (view buttons, and the Spotify logo in compact mode) share the
    // title bar with the traffic lights
    #[cfg(target_os = "macos")]
    if mac_titlebar() {
        use slint::winit_030::winit::platform::macos::WindowAttributesExtMacOS;
        slint::BackendSelector::new()
            .backend_name("winit".into())
            .with_winit_window_attributes_hook(|a| {
                a.with_titlebar_transparent(true).with_title_hidden(true).with_fullsize_content_view(true)
            })
            .select()?;
    }
    let _ = rt();
    let ui = AppWindow::new()?;
    ui.set_native_icon(cfg!(target_os = "windows"));
    // the About dialog shows this version (the update popup sets it again)
    ui.set_update_current(env!("CARGO_PKG_VERSION").into());
    // Linux: lets the dock/taskbar match the window to glovebox.desktop (and its icon); must be set before the window shows
    let _ = slint::set_xdg_app_id("glovebox");
    let cfg = load_config();
    let model = Rc::new(VecModel::<Track>::default());
    ui.set_tracks(ModelRc::from(model.clone()));
    ui.set_client_id(ss(&cfg.client_id));
    ui.set_volume(cfg.volume.unwrap_or(0.7));
    if cfg.art_mode.as_deref() == Some("mini") {
        ui.set_art_mode(ArtMode::Mini);
    }

    let app = App {
        ui: ui.clone_strong(),
        normal_size: None,
        max_before_compact: false,
        pre_full: None,
        update: None,
        connect: false,
        model,
        mode: Mode::Login,
        cfg: cfg.clone(),
        api: None,
        playlists: Vec::new(),
        demo_items: HashMap::new(),
        demo_liked: Vec::new(),
        demo_seq: 0,
        view: View::default(),
        history: Vec::new(),
        hpos: 0,
        sel: BTreeSet::new(),
        anchor: None,
        sel_version: 0,
        starred: HashSet::new(),
        ctx: Vec::new(),
        ctx_src: None,
        ctx_fetching: false,
        queued: HashSet::new(),
        skipped_uris: HashSet::new(),
        ctx_view: String::new(),
        ctx_key: String::new(),
        restore: None,
        last_search: None,
        cache: HashMap::new(),
        star_known: HashSet::new(),
        avatar_url: String::new(),
        reveal_uri: None,
        new_cover: None,
        cover_seq: 0,
        fresh_search: false,
        resume_pending: false,
        resume_ctx: None,
        saved_last: (String::new(), String::new()),
        save_tick: 0,
        order: Vec::new(),
        opos: 0,
        shuffle: false,
        repeat: false,
        images: HashMap::new(),
        tints: HashMap::new(),
        pending: HashSet::new(),
        view_seq: 0,
        status_seq: 0,
        output: Output::Soloist,
        devices: Vec::new(),
        remote_busy: false,
        quiet_until: Instant::now(),
        window_end: 0,
        vol_seq: 0,
        solo: None,
        solo_ready: false,
        solo_active: false,
        following: false,
        watch_next: Instant::now(),
        solo_track: None,
        solo_dev: None,
        handover: None,
        solo_busy: false,
        solo_restarts: 0,
        solo_pending_play: false,
        slot: 0,
        last_now: None,
        ext_ctx: None,
        os: None,
        os_tried: false,
    };
    APP.with(|a| *a.borrow_mut() = Some(app));

    // ---- callbacks
    ui.on_fmt_time(|ms| ss(&fmt_time(ms as i64)));
    ui.on_tall(|t| tall_text(&t));
    ui.on_ghost(|t| ss(&t.chars().map(|c| if c.is_ascii_digit() { '8' } else { c }).collect::<String>()));
    ui.on_login(|| {
        with(|a| {
            let id = a.ui.get_client_id().trim().to_string();
            if id.is_empty() {
                return;
            }
            a.cfg.client_id = id.clone();
            save_config(&a.cfg);
            a.ui.set_login_status(ss("Opening your browser… approve access there, then come back."));
            spawn(async move { Api::login(&id).await }, |a, r| match r {
                Ok((api, refresh)) => a.logged_in(api, refresh),
                Err(e) => a.ui.set_login_status(ss(&format!("Login failed: {e}"))),
            });
        });
    });
    ui.on_start_demo(|| {
        with(|a| a.start_demo());
    });
    ui.on_logout(|| {
        with(|a| a.logout());
    });
    ui.on_select_view(|id| {
        with(|a| {
            a.clear_selection();
            a.navigate(&id);
        });
    });
    ui.on_go_back(|| {
        with(|a| a.go_back());
    });
    ui.on_go_forward(|| {
        with(|a| a.go_forward());
    });
    // Windows and Linux: Glovebox draws its own title bar (the menus share a row with the window buttons).
    // GLOVEBOX_SYSTEM_TITLEBAR=1 brings back the system's title bar and menu row.
    ui.set_custom_frame(custom_frame());
    ui.set_mac_titlebar(mac_titlebar());
    ui.on_toggle_compact(|| {
        with(|a| {
            if !a.connect {
                a.toggle_compact();
            }
        });
    });
    ui.on_enter_connect(|| {
        with(|a| a.enter_connect(true));
    });
    ui.on_exit_connect(|| {
        with(|a| a.exit_connect());
    });
    ui.on_open_soloist_key(|| {
        with(|a| a.open_soloist_key());
    });
    ui.on_open_client_id(|| {
        with(|a| {
            a.ui.set_dialog_text(ss(&a.cfg.client_id));
            a.ui.set_dialog("clientid".into());
        });
    });
    ui.on_save_client_id(|id| {
        with(|a| a.save_client_id(id.to_string()));
    });
    ui.on_update_press(|| {
        with(|a| a.update_press());
    });
    ui.on_update_skip(|| {
        with(|a| {
            if let Some(rel) = &a.update {
                a.cfg.skip_version = rel.tag.clone();
                save_config(&a.cfg);
            }
            a.ui.set_dialog(SharedString::new());
        });
    });
    ui.on_update_sound(|down| if down { fx::press() } else { fx::release() });
    ui.on_check_updates(|| {
        with(|a| a.check_update(true));
    });
    // leftovers from the last update, then a look for a new one once the window is up
    update::clean_up();
    slint::Timer::single_shot(Duration::from_secs(4), || {
        with(|a| a.check_update(false));
    });
    // the mouse's side buttons (back/forward) anywhere in the window, on every system
    {
        use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
        ui.window().on_winit_window_event(move |_win, ev| {
            // on the first event, then only when the display scale has changed
            #[cfg(target_os = "windows")]
            _win.with_winit_window(|w| set_windows_icon(w));
            #[cfg(target_os = "windows")]
            if let winit::event::WindowEvent::Resized(_) = ev {
                _win.with_winit_window(|w| {
                    use winit::platform::windows::WindowExtWindows;
                    // a frameless window still gets the system's drop shadow
                    w.set_undecorated_shadow(true);
                });
            }
            if let winit::event::WindowEvent::Resized(_) = ev {
                // compact / Connect mode: snap to the cover's proportions once the resize stops
                if with(|a| a.connect || a.ui.get_compact()).unwrap_or(false) && !WIN_ANIM.with(|t| t.running()) {
                    SNAP.with(|t| t.start(slint::TimerMode::SingleShot, Duration::from_millis(350), || {
                        with(|a| a.snap_compact_size());
                    }));
                }
            }
            if let winit::event::WindowEvent::MouseInput { state: winit::event::ElementState::Pressed, button, .. } = ev {
                match button {
                    winit::event::MouseButton::Back => {
                        with(|a| a.go_back());
                        return EventResult::PreventDefault;
                    }
                    winit::event::MouseButton::Forward => {
                        with(|a| a.go_forward());
                        return EventResult::PreventDefault;
                    }
                    _ => {}
                }
            }
            EventResult::Propagate
        });
    }
    // The title bar's minimise button asks the system directly. Setting Slint's `minimized` from
    // the .slint file only takes effect a moment later, and Slint's redraw check (every frame while
    // something animates) sees a window that isn't minimised yet and puts it back to false first.
    {
        let w = ui.as_weak();
        ui.on_minimize_window(move || {
            use slint::winit_030::WinitWindowAccessor;
            if let Some(u) = w.upgrade() {
                u.window().with_winit_window(|w| w.set_minimized(true));
            }
        });
    }
    ui.set_spotify_logo(spotify_logo());
    ui.on_jump(|k| {
        with(|a| a.jump(k));
    });
    ui.on_open_spotify_now(|| {
        with(|a| a.open_spotify_now());
    });
    ui.on_open_spotify_view(|| {
        with(|a| a.open_spotify_view());
    });
    ui.on_open_spotify_row(|i| {
        with(|a| {
            let uri = a.view.tracks.get(i as usize).map(|t| t.uri.clone()).unwrap_or_default();
            a.open_spotify(&uri);
        });
    });
    ui.on_row_menu_select(|i| {
        with(|a| {
            let i = i as usize;
            if !a.sel.contains(&i) {
                a.sel = std::iter::once(i).collect();
                a.anchor = Some(i);
                a.refresh_flags();
            }
        });
    });
    ui.on_choose_cover(|| {
        with(|a| {
            let id = a.view.id.clone();
            a.choose_cover(Some(id));
        });
    });
    ui.on_choose_new_cover(|| {
        with(|a| a.choose_cover(None));
    });
    ui.on_forget_new_cover(|| {
        with(|a| {
            a.new_cover = None;
            a.ui.set_new_cover(Image::default());
        });
    });
    ui.on_queue_selected(|next| {
        with(|a| {
            let t = a.selected_tracks();
            a.add_to_queue(t, next);
        });
    });
    ui.on_clear_queue(|| {
        with(|a| a.clear_queue());
    });
    ui.on_sort_by(|col| {
        with(|a| a.sort_by_column(&col));
    });
    ui.on_go_now_source(|| {
        with(|a| a.go_now_source());
    });
    ui.on_go_now_artist(|| {
        with(|a| a.go_now_artist());
    });
    ui.on_go_now_album(|| {
        with(|a| a.go_now_album());
    });
    ui.on_search(|q| {
        let q = q.trim().to_string();
        if !q.is_empty() {
            with(|a| {
                a.fresh_search = true;
                a.navigate(&format!("search:{q}"));
            });
        }
    });
    ui.on_load_more(|| {
        with(|a| a.load_more());
    });
    ui.on_row_select(|i, c, s| {
        with(|a| a.select(i as usize, c, s));
    });
    ui.on_clear_selection(|| {
        with(|a| a.clear_selection());
    });
    ui.on_row_play(|i| {
        with(|a| a.play_view_from(i as usize));
    });
    ui.on_row_star(|i| {
        with(|a| {
            if let Some(t) = a.view.tracks.get(i as usize).cloned() {
                let on = !a.starred.contains(&t.id);
                a.set_star(vec![t], on);
            }
        });
    });
    ui.on_star_now(|| {
        with(|a| {
            if a.connect {
                return;
            }
            if let Some(t) = a.current().cloned() {
                let on = !a.starred.contains(&t.id);
                a.set_star(vec![t], on);
            }
        });
    });
    ui.on_play_view(|| {
        with(|a| a.play_view_from(0));
    });
    ui.on_toggle_play(|| {
        with(|a| a.toggle_play());
    });
    ui.on_next(|| {
        with(|a| a.next(false));
    });
    ui.on_prev(|| {
        with(|a| a.prev());
    });
    ui.on_track_ended(|| {
        with(|a| a.next(true));
    });
    ui.on_seek(|v| {
        with(|a| {
            let d = a.ui.get_duration_ms().max(0) as f32;
            a.seek_ms((v.clamp(0.0, 1.0) * d) as u32);
        });
    });
    ui.on_set_volume(|v| {
        with(|a| {
            a.ui.set_volume(v);
            a.cfg.volume = Some(v);
            if a.output == Output::Soloist {
                if let Some(h) = &a.solo {
                    h.cmd("set_volume", serde_json::json!({ "volume": (v * 100.0).round() as i64 }));
                }
            } else if let Output::Remote { id, .. } = a.output.clone() {
                a.vol_seq += 1;
                let seq = a.vol_seq;
                slint::Timer::single_shot(Duration::from_millis(350), move || {
                    with(|a| {
                        if a.vol_seq != seq {
                            return;
                        }
                        if let Some(api) = a.api.clone() {
                            let pct = (v * 100.0).round() as u32;
                            let id = id.clone();
                            spawn(async move { api.volume(&id, pct).await }, |a, r| {
                                if r.is_err() {
                                    a.status("This device doesn't allow volume control from other apps");
                                }
                            });
                        }
                    });
                });
            }
        });
    });
    ui.on_toggle_shuffle(|| {
        with(|a| {
            a.shuffle = !a.shuffle;
            a.ui.set_shuffle(a.shuffle);
            if a.connect {
                if let Some(h) = &a.solo {
                    h.cmd("set_shuffle", serde_json::json!({ "enabled": a.shuffle }));
                }
                return;
            }
            if let Some(&cur) = a.order.get(a.opos) {
                a.build_order(cur);
            }
            a.refresh_now();
            if a.view.id == "queue" {
                a.open("queue");
            }
        });
    });
    ui.on_toggle_repeat(|| {
        with(|a| {
            if a.connect {
                return;
            }
            a.repeat = !a.repeat;
            a.ui.set_repeat(a.repeat);
            a.refresh_now();
        });
    });
    ui.on_set_art_mode(|m| {
        with(|a| a.set_art_mode(m));
    });
    ui.on_open_dialog(|k, id| {
        with(|a| a.open_dialog(&k, &id));
    });
    ui.on_create_playlist(|name| {
        with(|a| a.create_playlist(name.to_string(), Vec::new()));
    });
    ui.on_rename_playlist(|id, name| {
        let n = name.trim().to_string();
        if !n.is_empty() {
            with(|a| a.update_playlist(&id, Some(n), None, None));
        }
    });
    ui.on_describe_playlist(|id, d| {
        with(|a| a.update_playlist(&id, None, Some(d.trim().to_string()), None));
    });
    ui.on_delete_playlist(|id| {
        with(|a| a.delete_playlist(&id));
    });
    ui.on_toggle_public(|| {
        with(|a| {
            let id = a.view.id.clone();
            let p = !a.view.public;
            a.update_playlist(&id, None, None, Some(p));
        });
    });
    ui.on_add_selected_to(|target| {
        with(|a| {
            a.ui.set_dialog(SharedString::new());
            let t = a.selected_tracks();
            a.add_to(&target, t, None);
        });
    });
    ui.on_remove_selected(|| {
        with(|a| a.remove_selected());
    });
    ui.on_move_selected(|d| {
        with(|a| a.move_selected(d));
    });
    ui.on_drag_payload(|row, _ver| {
        let mut d = slint::DataTransfer::default();
        let text = peek(|a| {
            let row = row as usize;
            let idx: Vec<usize> = if a.sel.contains(&row) { a.sel.iter().copied().collect() } else { vec![row] };
            format!(
                "glovebox-tracks\n{}\n{}",
                a.view.id,
                idx.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")
            )
        })
        .unwrap_or_default();
        d.set_plain_text(ss(&text));
        d
    });
    ui.on_payload_kind(|d, target| {
        let Some(p) = parse_payload(&d) else { return 0 };
        peek(|a| {
            if p.view != a.view.id {
                return 0;
            }
            if let Some(view) = target.strip_prefix("row:") {
                return if view == a.view.id && a.view.editable { 2 } else { 0 };
            }
            match target.as_str() {
                "new" => 1,
                "queue" => if a.view.id == "queue" { 0 } else { 1 },
                "liked" => if a.view.id == "liked" { 0 } else { 1 },
                id => {
                    let owned = a.playlists.iter().any(|x| x.id == id && x.owned);
                    if owned && id != a.view.id { 1 } else { 0 }
                }
            }
        })
        .unwrap_or(0)
    });
    ui.on_drop_on_row(|d, i| {
        let Some(p) = parse_payload(&d) else { return };
        with(|a| {
            if p.view == a.view.id && a.view.editable {
                a.move_rows(p.idx.clone(), i as usize);
            } else if a.view.editable {
                let t = a.payload_tracks(&p);
                let id = a.view.id.clone();
                a.add_to(&id, t, Some(i as usize));
            }
        });
    });
    ui.on_drop_on_playlist(|d, id| {
        let Some(p) = parse_payload(&d) else { return };
        with(|a| {
            let t = a.payload_tracks(&p);
            a.add_to(&id, t, None);
        });
    });
    ui.on_drop_on_new(|d| {
        let Some(p) = parse_payload(&d) else { return };
        with(|a| {
            let t = a.payload_tracks(&p);
            a.add_to("new", t, None);
        });
    });
    ui.on_key(|text, ctrl, shift| with(|a| a.key(&text, ctrl, shift)).unwrap_or(false));
    ui.on_open_devices(|| {
        with(|a| {
            if a.connect {
                return;
            }
            if a.mode == Mode::Demo {
                a.status("Devices are available after logging in to Spotify");
                return;
            }
            a.open_devices(String::new());
        });
    });
    ui.on_refresh_devices(|| {
        with(|a| a.refresh_devices());
    });
    ui.on_pick_device(|id| {
        with(|a| a.pick_device(&id));
    });
    ui.on_open_item(|kind, id| {
        with(|a| {
            if kind == "album" {
                a.navigate(&format!("album:{id}"));
            } else if kind == "artist" {
                a.navigate(&format!("artist:{id}"));
            } else {
                a.navigate(&id);
            }
        });
    });
    ui.on_toggle_saved(|| {
        with(|a| a.toggle_saved());
    });
    ui.on_go_album(|i| {
        with(|a| {
            let id = a.view.tracks.get(i as usize).map(|t| t.album_id.clone()).unwrap_or_default();
            if id.is_empty() {
                a.status("This song has no album to show");
            } else {
                a.navigate(&format!("album:{id}"));
            }
        });
    });
    ui.on_go_artist(|i| {
        with(|a| {
            let Some(t) = a.view.tracks.get(i as usize).cloned() else { return };
            if !t.artist_id.is_empty() {
                a.navigate(&format!("artist:{}", t.artist_id));
            } else if let Some(first) = t.artist.split(", ").next().filter(|x| !x.is_empty()) {
                a.navigate(&format!("search:{first}"));
            } else {
                a.status("This song has no artist to show");
            }
        });
    });
    ui.on_open_dashboard(|| {
        const DASHBOARD: &str = "https://developer.spotify.com/dashboard";
        if let Err(e) = open::that(DASHBOARD) {
            with(|a| a.ui.set_login_status(ss(&format!("Open {DASHBOARD} in your browser ({e})"))));
        }
    });
    ui.on_soloist_key_page(|| {
        if let Err(e) = open::that(soloist::KEY_PAGE) {
            with(|a| a.status(format!("Open {} in your browser ({e})", soloist::KEY_PAGE)));
        }
    });
    ui.on_soloist_setup(|| {
        with(|a| a.soloist_setup());
    });
    let os_timer = slint::Timer::default();
    os_timer.start(slint::TimerMode::Repeated, Duration::from_millis(500), || {
        with(|a| a.sync_os());
    });
    let poll_timer = slint::Timer::default();
    poll_timer.start(slint::TimerMode::Repeated, Duration::from_millis(1500), || {
        with(|a| a.poll());
    });

    // ---- startup: demo flag, or resume a saved login
    if std::env::args().any(|a| a == "--demo") {
        with(|a| a.start_demo());
    } else if cfg.connect_mode {
        with(|a| a.enter_connect(false));
    } else if !cfg.client_id.is_empty() && !cfg.refresh_token.is_empty() && cfg.scopes_version < api::SCOPES_VERSION {
        ui.set_login_status(ss("Glovebox needs a new permission from Spotify (to change playlist pictures). Please log in once more."));
    } else if !cfg.client_id.is_empty() && !cfg.refresh_token.is_empty() {
        ui.set_login_status(ss("Logging in…"));
        let (cid, rtok) = (cfg.client_id.clone(), cfg.refresh_token.clone());
        spawn(async move { Api::resume(&cid, &rtok).await }, |a, r| match r {
            Ok((api, refresh)) => a.logged_in(api, refresh),
            Err(e) => a.ui.set_login_status(ss(&format!("Please log in again ({e})"))),
        });
    }

    // start as you left it: compact (always in Connect mode), or the normal window
    let compact = with(|a| a.cfg.compact || a.connect).unwrap_or(false);
    if compact {
        ui.set_compact(true);
        ui.set_small_min(true);
        ui.set_compact_min(true);
        let size = with(|a| a.compact_window_size()).unwrap_or_else(compact_size);
        ui.window().set_size(size);
    } else {
        ui.window().set_size(slint::LogicalSize::new(1300.0, 840.0));
    }
    let r = ui.run();
    with(|a| {
        save_config(&a.cfg);
        if let Some(h) = a.solo.take() {
            h.stop();
        }
    });
    // an update was installed and RESTART pressed: start the new copy
    if let Some(k) = RESTART.lock().unwrap().take() {
        update::relaunch(&k);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everyday scripts keep the title where it is; only the tall ones move it.
    #[test]
    fn tall_scripts() {
        for t in ["Kvällståg", "フィジーSunburst", "夜に駆ける", "봄날", "Привет", "Μίκης", "Tiếng Việt"] {
            assert!(!tall_text(t), "{t}");
        }
        for t in ["เพลงรักที่", "हिन्दी", "فيروز", "שלום", "🔥"] {
            assert!(tall_text(t), "{t}");
        }
    }

    /// The display font must have every script itself: whatever it lacks shows in a smooth system font.
    #[test]
    fn display_font_covers_scripts() {
        let font = ttf_parser::Face::parse(include_bytes!("../ui/fonts/GloveboxDots-Square.ttf"), 0).unwrap();
        let text = "Åé Dvořák Łódź Đừng Привет Ґї Μίκης フィジー ﾌｨｼﾞｰ 夜東京 周杰倫稻香陈奕迅 봄날 เพลงที่ हिन्दी বাংলা \
                    தமிழ் తెలుగు ಕನ್ನಡ മലയാളം සිංහල မြန်မာ ខ្មែរ ລາວ བོད فيروز پښتو اردو שלום Հայ ქართ አማር ♥★♫→™ 🔥🎵";
        for c in text.chars() {
            assert!(font.glyph_index(c).is_some(), "no dots for {c:?}");
        }
    }

    /// A big, detailed (hard to compress) photo must still come out under Spotify's 256 KB limit.
    #[test]
    fn cover_fits_spotify_limit() {
        let mut img = image::RgbImage::new(3000, 2000);
        let mut x: u32 = 12345;
        for p in img.pixels_mut() {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            *p = image::Rgb([x as u8, (x >> 8) as u8, (x >> 16) as u8]);
        }
        let path = std::env::temp_dir().join("glovebox-cover-test.png");
        img.save(&path).unwrap();
        let (jpeg, preview) = prepare_cover(&path).unwrap();
        assert!(jpeg.len() * 4 / 3 <= 256 * 1024, "base64 size {}", jpeg.len() * 4 / 3);
        assert_eq!(preview.width(), preview.height());
    }
}
