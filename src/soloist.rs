//! Spotify Soloist: Spotify's official headless player. Glovebox downloads it from
//! Spotify's own CDN (it is never bundled), runs it in the background, and
//! controls it through its local WebSocket API.

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::io::{BufRead, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::api::TrackInfo;

pub const KEY_PAGE: &str = "https://developer.spotify.com/dashboard/soloist";

/// Official archive for this computer, if Soloist supports it.
pub fn archive_url() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "https://soloist-builds.spotifycdn.com/soloist_release_osx_arm64.tar.gz",
        ("linux", "x86_64") => "https://soloist-builds.spotifycdn.com/soloist_release_x86_64.tar.gz",
        ("linux", "aarch64") => "https://soloist-builds.spotifycdn.com/soloist_release_arm64.tar.gz",
        ("linux", "arm") => "https://soloist-builds.spotifycdn.com/soloist_release_arm32.tar.gz",
        ("windows", "x86_64") => "https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip",
        _ => return None,
    })
}

pub fn unsupported_reason() -> String {
    if std::env::consts::OS == "macos" {
        "Spotify Soloist only runs on Apple Silicon Macs (macOS 13 or newer).".into()
    } else {
        format!("Spotify Soloist isn't available for {} {}.", std::env::consts::OS, std::env::consts::ARCH)
    }
}

fn root() -> PathBuf {
    if let Ok(p) = std::env::var("GLOVEBOX_SOLOIST_DIR") {
        return PathBuf::from(p); // testing only
    }
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("glovebox").join("soloist")
}

pub fn bin_path() -> PathBuf {
    root().join("bin").join(if cfg!(windows) { "soloist.exe" } else { "soloist" })
}
fn data_dir() -> PathBuf {
    root().join("data")
}
fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("glovebox").join("soloist")
}
pub fn log_path() -> PathBuf {
    root().join("soloist.log")
}

pub fn installed() -> bool {
    bin_path().exists()
}

pub fn device_name() -> String {
    let host = gethostname::gethostname().to_string_lossy().to_string();
    let host = host.split('.').next().unwrap_or("").trim().to_string();
    if host.is_empty() { "Glovebox".into() } else { format!("Glovebox ({host})") }
}

/// Forget the paired session (the next start asks to pair again).
pub fn forget_pairing() {
    let _ = std::fs::remove_dir_all(data_dir());
}

/// Download the official build from Spotify and unpack the executable.
pub async fn install(http: &reqwest::Client) -> Result<String> {
    let url = archive_url().ok_or_else(|| anyhow!(unsupported_reason()))?;
    let url_override = std::env::var("GLOVEBOX_SOLOIST_URL").ok(); // testing only
    let url_str = url_override.clone().unwrap_or_else(|| url.to_string());
    let bytes = http
        .get(&url_str)
        .send()
        .await
        .context("couldn't reach Spotify's download server")?
        .error_for_status()
        .context("Spotify's download server refused the request")?
        .bytes()
        .await?
        .to_vec();
    tokio::task::spawn_blocking(move || unpack(&bytes, url.ends_with(".zip"))).await??;
    let v = version().unwrap_or_default();
    Ok(v)
}

fn unpack(bytes: &[u8], is_zip: bool) -> Result<()> {
    let target = bin_path();
    std::fs::create_dir_all(target.parent().unwrap())?;
    let tmp = target.with_extension("download");
    let want = if cfg!(windows) { "soloist.exe" } else { "soloist" };
    let mut found = false;
    if is_zip {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            let name = f.name()?.rsplit('/').next().unwrap_or("").to_string();
            if name.eq_ignore_ascii_case(want) {
                let mut out = std::fs::File::create(&tmp)?;
                std::io::copy(&mut f, &mut out)?;
                found = true;
                break;
            }
        }
    } else {
        let gz = flate2::read::GzDecoder::new(bytes);
        let mut ar = tar::Archive::new(gz);
        for e in ar.entries()? {
            let mut e = e?;
            let p = e.path()?.to_path_buf();
            if p.file_name().map(|n| n == want).unwrap_or(false) && e.header().entry_type().is_file() {
                let mut buf = Vec::new();
                e.read_to_end(&mut buf)?;
                std::fs::write(&tmp, buf)?;
                found = true;
                break;
            }
        }
    }
    if !found {
        bail!("the download didn't contain the Soloist program");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&tmp, &target)?;
    Ok(())
}

pub fn version() -> Option<String> {
    let out = Command::new(bin_path()).arg("--version").output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Some(s.lines().next().unwrap_or("").to_string())
}

// ------------------------------------------------------------------ runtime

#[derive(Debug, Clone)]
pub enum Ev {
    Connected,
    Auth { logged_in: bool, active: bool },
    State { status: String, item: Option<(String, Option<TrackInfo>)>, pos: Option<(i64, i64, f64)>, volume: Option<i64>, active: bool },
    Track(String, Option<TrackInfo>),
    Status(String),
    Position(i64, i64, f64),
    Active(bool),
    Error(String),
    /// The daemon exited: exit code (10 = build expired) and the last log lines.
    Exited(Option<i32>, String),
}

#[derive(Clone)]
pub struct Handle {
    tx: mpsc::UnboundedSender<Value>,
    child: Arc<Mutex<Option<Child>>>,
}

impl Handle {
    pub fn cmd(&self, command: &str, extra: Value) {
        let mut v = json!({ "type": "command", "command": command });
        if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
            o.extend(e);
        }
        let _ = self.tx.send(v);
    }

    /// Stop the background player (only if Glovebox started it).
    pub fn stop(&self) {
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn read_port() -> Option<u16> {
    std::fs::read_to_string(data_dir().join("ws.port")).ok()?.trim().parse().ok()
}

fn tail_log(n: usize) -> String {
    let Ok(f) = std::fs::File::open(log_path()) else { return String::new() };
    let lines: Vec<String> = std::io::BufReader::new(f).lines().map_while(Result::ok).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Start (or attach to an already running) Soloist and connect to it.
pub fn start(rt: &tokio::runtime::Runtime, key: String, on_event: impl Fn(Ev) + Send + Sync + 'static) -> Handle {
    let (tx, rx) = mpsc::unbounded_channel::<Value>();
    let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
    let on_event = Arc::new(on_event);
    let h = Handle { tx, child: child.clone() };
    rt.spawn(async move {
        if let Err(e) = run(key, rx, child, on_event.clone()).await {
            on_event(Ev::Error(e.to_string()));
        }
    });
    h
}

async fn run(
    key: String,
    mut rx: mpsc::UnboundedReceiver<Value>,
    child: Arc<Mutex<Option<Child>>>,
    on_event: Arc<dyn Fn(Ev) + Send + Sync>,
) -> Result<()> {
    let data = data_dir();
    std::fs::create_dir_all(&data)?;
    std::fs::create_dir_all(cache_dir())?;

    // Attach to a copy left running by an earlier Glovebox session, if any.
    let mut port = None;
    if let Some(p) = read_port() {
        if tokio::net::TcpStream::connect(("127.0.0.1", p)).await.is_ok() {
            port = Some(p);
        } else {
            let _ = std::fs::remove_file(data.join("ws.port"));
            let _ = std::fs::remove_file(data.join("ws.addr"));
        }
    }

    if port.is_none() {
        let log = std::fs::File::create(log_path())?;
        let mut cmd = Command::new(bin_path());
        cmd.arg("--device-name")
            .arg(device_name())
            .arg("--api-key")
            .arg(&key)
            .arg("--data-dir")
            .arg(&data)
            .arg("--cache-dir")
            .arg(cache_dir())
            .arg("--cache-size")
            .arg("1024")
            .arg("--ws")
            .arg("127.0.0.1:0")
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let c = cmd.spawn().context("couldn't start Spotify Soloist")?;
        *child.lock().unwrap() = Some(c);

        // Watch for the daemon exiting.
        let child2 = child.clone();
        let ev2 = on_event.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(500));
            let mut g = child2.lock().unwrap();
            let Some(c) = g.as_mut() else { return };
            if let Ok(Some(status)) = c.try_wait() {
                g.take();
                drop(g);
                ev2(Ev::Exited(status.code(), tail_log(6)));
                return;
            }
        });

        // Wait for it to publish its WebSocket port.
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(150)).await;
            if child.lock().unwrap().is_none() {
                return Ok(()); // exited; Exited was reported
            }
            if let Some(p) = read_port() {
                port = Some(p);
                break;
            }
        }
    }
    let port = port.ok_or_else(|| anyhow!("Spotify Soloist started but didn't open its control port"))?;

    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}"))
        .await
        .context("couldn't connect to Spotify Soloist")?;
    let (mut sink, mut stream) = ws.split();
    on_event(Ev::Connected);
    let _ = sink.send(Message::Text(json!({"type":"command","command":"get_auth_state"}).to_string().into())).await;

    loop {
        tokio::select! {
            out = rx.recv() => {
                let Some(v) = out else { break };
                if sink.send(Message::Text(v.to_string().into())).await.is_err() { break; }
            }
            msg = stream.next() => {
                let Some(Ok(msg)) = msg else { break };
                if let Ok(t) = msg.to_text() {
                    if let Ok(v) = serde_json::from_str::<Value>(t) {
                        keep_sample(&v, t);
                        if let Some(ev) = parse_event(&v) { on_event(ev); }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Keeps the first few song reports of each run in `soloist-messages.log` (next to
/// glovebox.log), so how Soloist describes a song (cover, artists...) can be checked.
fn keep_sample(v: &Value, raw: &str) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
    if !matches!(kind, "track_changed" | "playback_state" | "player_state") || v.get("item").is_none() {
        return;
    }
    let n = N.fetch_add(1, Ordering::Relaxed);
    let Some(dir) = dirs::data_dir().map(|d| d.join("glovebox")) else { return };
    let path = dir.join("soloist-messages.log");
    let mut text = if n == 0 { String::new() } else { std::fs::read_to_string(&path).unwrap_or_default() };
    if n >= 6 {
        return;
    }
    let cut: String = raw.chars().take(8000).collect();
    text.push_str(&cut);
    text.push_str("\n\n");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&path, text);
}

/// Every picture in a Soloist entity (the song's own, then its album's, wherever they sit):
/// (url, width or a size rank). Spotify image URIs (`spotify:image:<id>`) become https links.
fn find_images(v: &Value, depth: usize, out: &mut Vec<(String, u64)>) {
    if depth > 8 {
        return;
    }
    match v {
        Value::Object(m) => {
            let url = m.get("url").or_else(|| m.get("uri")).and_then(|x| x.as_str()).unwrap_or("");
            let url = if let Some(id) = url.strip_prefix("spotify:image:") {
                format!("https://i.scdn.co/image/{id}")
            } else {
                url.to_string()
            };
            if url.starts_with("http") && (url.contains("/image/") || url.contains("scdn.co") || m.contains_key("size") || m.contains_key("width")) {
                let w = m.get("width").and_then(|x| x.as_u64()).unwrap_or_else(|| {
                    match m.get("size").and_then(|x| x.as_str()).unwrap_or("").to_ascii_lowercase().as_str() {
                        "xlarge" => 1000,
                        "large" => 640,
                        "default" | "medium" => 300,
                        "small" => 64,
                        _ => 1,
                    }
                });
                out.push((url, w));
            }
            for x in m.values() {
                find_images(x, depth + 1, out);
            }
        }
        Value::Array(a) => {
            for x in a {
                find_images(x, depth + 1, out);
            }
        }
        _ => {}
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// Turn a Soloist entity envelope into a track for display.
pub fn entity_track(e: &Value) -> Option<TrackInfo> {
    let uri = s(e, "uri");
    if uri.is_empty() {
        return None;
    }
    let d = e.get("decorations").cloned().unwrap_or(Value::Null);
    let name = d.get("identity").map(|i| s(i, "name")).unwrap_or_default();
    // creators[] are entity envelopes: { "entity": { "uri": "spotify:artist:…", "decorations": … } }
    // (older/other shapes put the decorations straight on the creator)
    let creators: Vec<Value> = d
        .get("creators")
        .and_then(|c| c.as_array())
        .map(|a| a.iter().map(|c| c.get("entity").cloned().unwrap_or_else(|| c.clone())).collect())
        .unwrap_or_default();
    let artists = creators
        .iter()
        .map(|c| c.get("decorations").and_then(|d| d.get("identity")).map(|i| s(i, "name")).unwrap_or_else(|| s(c, "name")))
        .filter(|n| !n.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let artist_id = creators
        .iter()
        .find_map(|c| s(c, "uri").strip_prefix("spotify:artist:").map(|x| x.to_string()))
        .unwrap_or_default();
    let album = d
        .get("parent")
        .and_then(|p| p.get("entity"))
        .and_then(|e| e.get("decorations"))
        .and_then(|d| d.get("identity"))
        .map(|i| s(i, "name"))
        .unwrap_or_default();
    // the cover: wherever Soloist keeps it (the song's visual identity, or its album's)
    let mut imgs = Vec::new();
    find_images(&d, 0, &mut imgs);
    if imgs.is_empty() {
        find_images(e, 0, &mut imgs);
    }
    imgs.sort_by_key(|(_, w)| *w);
    let big = imgs.iter().rev().find(|(_, w)| *w <= 1000).or(imgs.last()).map(|(u, _)| u.clone()).unwrap_or_default();
    let small = imgs.iter().find(|(_, w)| *w >= 200).or(imgs.last()).map(|(u, _)| u.clone()).unwrap_or_default();
    let dur = d.get("playback").and_then(|p| p.get("duration_ms")).and_then(|x| x.as_u64()).unwrap_or(0);
    Some(TrackInfo {
        id: uri.rsplit(':').next().unwrap_or("").to_string(),
        uri,
        title: name,
        artist: artists,
        album,
        duration_ms: dur as u32,
        added_at: String::new(),
        cover: big,
        album_id: d
            .get("parent")
            .and_then(|p| p.get("entity"))
            .map(|e| s(e, "uri"))
            .and_then(|u| u.strip_prefix("spotify:album:").map(|x| x.to_string()))
            .unwrap_or_default(),
        artist_id,
        cover_small: small,
    })
}

fn pos(v: &Value) -> Option<(i64, i64, f64)> {
    let p = v.get("position")?;
    Some((
        p.get("position_ms").and_then(|x| x.as_i64()).unwrap_or(0),
        p.get("timestamp_ms").and_then(|x| x.as_i64()).unwrap_or(0),
        p.get("speed").and_then(|x| x.as_f64()).unwrap_or(0.0),
    ))
}

fn parse_event(v: &Value) -> Option<Ev> {
    let item = |v: &Value| v.get("item").map(|i| (s(i, "uri"), entity_track(i)));
    match v.get("type")?.as_str()? {
        "auth_state" => Some(Ev::Auth {
            logged_in: v.get("logged_in").and_then(|x| x.as_bool()).unwrap_or(false),
            active: v.get("is_active").and_then(|x| x.as_bool()).unwrap_or(false),
        }),
        "playback_state" => Some(Ev::State {
            status: s(v, "status"),
            item: item(v),
            pos: pos(v),
            volume: v.get("volume").and_then(|x| x.as_i64()),
            active: v.get("is_active").and_then(|x| x.as_bool()).unwrap_or(false),
        }),
        "track_changed" => item(v).map(|(u, t)| Ev::Track(u, t)),
        "playback_changed" => Some(Ev::Status(s(v, "status"))),
        "position_sync" => pos(v).map(|(a, b, c)| Ev::Position(a, b, c)),
        "device_changed" => Some(Ev::Active(v.get("is_active").and_then(|x| x.as_bool()).unwrap_or(false))),
        "error" => Some(Ev::Error(s(v, "message"))),
        _ => None,
    }
}

/// Current position from an anchor (position at wall-clock time, speed).
pub fn position_now(pos_ms: i64, ts_ms: i64, speed: f64) -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(ts_ms);
    if ts_ms <= 0 || speed == 0.0 {
        return pos_ms;
    }
    let elapsed = (now - ts_ms).clamp(0, 60_000);
    pos_ms + (elapsed as f64 * speed) as i64
}
