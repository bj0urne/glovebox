//! Minimal Spotify Web API client (only the endpoints Glovebox needs).
//! Uses the app owner's own Client ID with PKCE tokens.

use anyhow::{anyhow, bail, Context, Result};
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub const REDIRECT_URI: &str = "http://127.0.0.1:8989/login";
pub const SCOPES: &[&str] = &[
    "user-read-private",
    "playlist-read-private",
    "playlist-read-collaborative",
    "playlist-modify-private",
    "playlist-modify-public",
    "user-library-read",
    "user-library-modify",
    "user-read-playback-state",
    "user-modify-playback-state",
    "ugc-image-upload",
];
/// Bump when SCOPES change so stored logins are renewed.
pub const SCOPES_VERSION: u32 = 3;
// Overridable only for testing against a local mock server.
fn base() -> String {
    std::env::var("GLOVEBOX_API_BASE").unwrap_or_else(|_| "https://api.spotify.com/v1".into())
}
fn authorize_url() -> String {
    std::env::var("GLOVEBOX_AUTH_URL").unwrap_or_else(|_| "https://accounts.spotify.com/authorize".into())
}

fn token_url() -> String {
    std::env::var("GLOVEBOX_TOKEN_URL").unwrap_or_else(|_| "https://accounts.spotify.com/api/token".into())
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TrackInfo {
    pub id: String,
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u32,
    pub added_at: String,
    pub cover: String,       // largest image URL ("demo:N" in demo mode)
    pub album_id: String,
    pub artist_id: String,   // first credited artist; empty if unknown
    #[allow(dead_code)]
    pub cover_small: String, // smallest image URL
}

#[derive(Clone, Debug, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub active: bool,
    pub restricted: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RemoteState {
    pub device_id: String,
    pub device_name: String,
    pub uri: String,
    pub track: Option<TrackInfo>,
    pub progress_ms: u32,
    pub is_playing: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PlaylistInfo {
    pub id: String,
    pub name: String,
    pub owned: bool,
    pub count: i32,
    pub image: String,
    pub description: String,
    pub public: bool,
    pub owner: String,
    pub snapshot: String,
}

struct Tok {
    access: String,
    refresh: String,
    expires: Instant,
}

pub struct Api {
    http: Client,
    client_id: String,
    tok: Mutex<Tok>,
    pub user_id: std::sync::Mutex<String>,
    /// Spotify said "too many requests" with a long wait: don't ask again before this
    cool_until: std::sync::Mutex<Option<Instant>>,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn pick_images(imgs: Option<&Value>) -> (String, String) {
    let arr = imgs.and_then(|i| i.as_array()).cloned().unwrap_or_default();
    if arr.is_empty() {
        return (String::new(), String::new());
    }
    let w = |v: &Value| v.get("width").and_then(|w| w.as_i64()).unwrap_or(0);
    let big = arr.iter().max_by_key(|v| w(v)).map(|v| s(v, "url")).unwrap_or_default();
    let small = arr
        .iter()
        .filter(|v| w(v) >= 60 || w(v) == 0)
        .min_by_key(|v| w(v))
        .map(|v| s(v, "url"))
        .unwrap_or_else(|| big.clone());
    (big, small)
}

pub fn parse_track(t: &Value, added_at: &str) -> Option<TrackInfo> {
    if t.is_null() {
        return None;
    }
    let id = s(t, "id");
    let uri = s(t, "uri");
    if uri.is_empty() {
        return None;
    }
    let artists = t
        .get("artists")
        .and_then(|a| a.as_array())
        .map(|a| a.iter().map(|x| s(x, "name")).collect::<Vec<_>>().join(", "))
        .unwrap_or_else(|| t.get("show").map(|sh| s(sh, "name")).unwrap_or_default());
    let artist_id = t
        .get("artists")
        .and_then(|a| a.as_array())
        .and_then(|a| a.first())
        .map(|x| s(x, "id"))
        .unwrap_or_default();
    let album = t.get("album").map(|a| s(a, "name")).unwrap_or_default();
    let album_id = t.get("album").map(|a| s(a, "id")).unwrap_or_default();
    let imgs = t
        .get("album")
        .and_then(|a| a.get("images"))
        .or_else(|| t.get("images"));
    let (cover, cover_small) = pick_images(imgs);
    Some(TrackInfo {
        id,
        uri,
        title: s(t, "name"),
        artist: artists,
        album,
        duration_ms: t.get("duration_ms").and_then(|d| d.as_u64()).unwrap_or(0) as u32,
        added_at: added_at.to_string(),
        cover,
        album_id,
        artist_id,
        cover_small,
    })
}

/// An album or playlist shown as a tile in search results.
#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct Item {
    pub id: String,
    pub uri: String,
    pub kind: String, // "album", "playlist" or "artist"
    pub title: String,
    pub sub: String,
    pub image: String,
}

/// One page of a combined search.
#[derive(Clone, Debug, Default)]
pub struct SearchPage {
    pub tracks: Vec<TrackInfo>,
    pub artists: Vec<Item>,
    pub albums: Vec<Item>,
    pub playlists: Vec<Item>,
    pub more: bool,
}

/// Spotify sends playlist descriptions as HTML: entities (`&#x27;`, `&amp;`…) and sometimes
/// links (`<a href=…>name</a>`). Turn that into plain text.
pub fn html_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find(['&', '<']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with('<') {
            // drop the tag, keep its text
            match rest.find('>') {
                Some(end) => rest = &rest[end + 1..],
                None => {
                    out.push_str(rest);
                    rest = "";
                }
            }
            continue;
        }
        let end = rest.find(';').filter(|&e| e <= 10);
        let decoded = end.and_then(|e| {
            let ent = &rest[1..e];
            let c = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            c.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::html_text;

    #[test]
    fn descriptions_become_plain_text() {
        assert_eq!(
            html_text("Classic &#x27;ole tunes for when you&#x27;re working on the car"),
            "Classic 'ole tunes for when you're working on the car"
        );
        assert_eq!(html_text("Rock &amp; roll &quot;hits&quot; &#39;65"), "Rock & roll \"hits\" '65");
        assert_eq!(html_text("Inspired by <a href=\"spotify:playlist:x\">Late Nights</a>."), "Inspired by Late Nights.");
        assert_eq!(html_text("Tom & Jerry; fine"), "Tom & Jerry; fine");
    }
}

fn artists_of(v: &Value) -> String {
    v.get("artists")
        .and_then(|a| a.as_array())
        .map(|a| a.iter().map(|x| s(x, "name")).collect::<Vec<_>>().join(", "))
        .unwrap_or_default()
}

pub fn parse_album_item(v: &Value) -> Option<Item> {
    if v.is_null() || s(v, "id").is_empty() {
        return None;
    }
    let year = s(v, "release_date").chars().take(4).collect::<String>();
    let (_, small) = pick_images(v.get("images"));
    let (big, _) = pick_images(v.get("images"));
    Some(Item {
        id: s(v, "id"),
        uri: s(v, "uri"),
        kind: "album".into(),
        title: s(v, "name"),
        sub: if year.is_empty() { artists_of(v) } else { format!("{} · {year}", artists_of(v)) },
        image: if small.is_empty() { big } else { small },
    })
}

pub fn parse_artist_item(v: &Value) -> Option<Item> {
    if v.is_null() || s(v, "id").is_empty() {
        return None;
    }
    let (big, small) = pick_images(v.get("images"));
    let genre = v.get("genres").and_then(|g| g.as_array()).and_then(|g| g.first()).and_then(|g| g.as_str()).unwrap_or("");
    Some(Item {
        id: s(v, "id"),
        uri: s(v, "uri"),
        kind: "artist".into(),
        title: s(v, "name"),
        sub: if genre.is_empty() { "Artist".into() } else { format!("Artist · {genre}") },
        image: if small.is_empty() { big } else { small },
    })
}

pub fn parse_playlist_item(v: &Value) -> Option<Item> {
    if v.is_null() || s(v, "id").is_empty() {
        return None;
    }
    let owner = v.get("owner").map(|o| {
        let n = s(o, "display_name");
        if n.is_empty() { s(o, "id") } else { n }
    });
    let (big, small) = pick_images(v.get("images"));
    Some(Item {
        id: s(v, "id"),
        uri: s(v, "uri"),
        kind: "playlist".into(),
        title: s(v, "name"),
        sub: owner.map(|o| format!("by {o}")).unwrap_or_default(),
        image: if small.is_empty() { big } else { small },
    })
}

#[derive(Clone, Debug, Default)]
pub struct AlbumInfo {
    pub uri: String,
    pub name: String,
    pub artist: String,
    pub year: String,
    pub image: String,
}

impl Api {
    /// Interactive login in the browser (OAuth with PKCE). Returns the API and the refresh
    /// token to store. Spotify redirects back to a one-shot page on 127.0.0.1:8989.
    pub async fn login(client_id: &str) -> Result<(Api, String)> {
        use base64::Engine;
        use rand::Rng;
        use sha2::Digest;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
        // (the thread-local random generator must not be held across an await)
        let (verifier, state) = {
            let mut rng = rand::rng();
            let mut random = |n: usize| (0..n).map(|_| CHARS[rng.random_range(0..CHARS.len())] as char).collect::<String>();
            (random(96), random(24))
        };
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));

        let redirect = url::Url::parse(REDIRECT_URI)?;
        let addr = format!("{}:{}", redirect.host_str().unwrap_or("127.0.0.1"), redirect.port().unwrap_or(8989));
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .map_err(|e| anyhow!("Couldn't open the login page on {addr} ({e}). Is another copy of Glovebox logging in?"))?;

        let mut auth = url::Url::parse(&authorize_url())?;
        auth.query_pairs_mut()
            .append_pair("client_id", client_id)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", REDIRECT_URI)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge)
            .append_pair("state", &state)
            .append_pair("scope", &SCOPES.join(" "));
        if let Err(e) = open::that(auth.as_str()) {
            log::warn!("couldn't open the browser ({e}); open this address: {auth}");
        }

        // Wait (up to 5 minutes) for the browser to come back with the code.
        let code = tokio::time::timeout(Duration::from_secs(300), async {
            loop {
                let (mut sock, _) = listener.accept().await?;
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let u = url::Url::parse(&format!("http://localhost{path}"))?;
                if u.path() != redirect.path() {
                    let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await;
                    continue; // e.g. the browser asking for a favicon
                }
                let q: std::collections::HashMap<String, String> = u.query_pairs().into_owned().collect();
                let ok = q.get("state") == Some(&state) && q.contains_key("code");
                let body = if ok {
                    crate::LOGIN_DONE_HTML.to_string()
                } else {
                    "<!doctype html><meta charset=utf-8><body style=\"font-family:sans-serif;background:#2b2b2b;color:#eee;text-align:center;padding-top:80px\"><h2>Login didn't complete</h2><p>Go back to Glovebox and try again.</p></body>".to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
                if ok {
                    return Ok::<String, anyhow::Error>(q["code"].clone());
                }
                if let Some(err) = q.get("error") {
                    bail!("Spotify said: {err}");
                }
                if q.get("state").is_some() {
                    bail!("The login answer didn't match; please try again");
                }
            }
        })
        .await
        .map_err(|_| anyhow!("The login timed out; please try again"))??;

        // Exchange the code for tokens.
        let http = Client::builder().timeout(Duration::from_secs(30)).build()?;
        let resp = http
            .post(token_url())
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", REDIRECT_URI),
                ("client_id", client_id),
                ("code_verifier", verifier.as_str()),
            ])
            .send()
            .await?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            bail!("Spotify refused the login ({status}): {}", s(&v, "error_description"));
        }
        let access = s(&v, "access_token");
        let refresh = s(&v, "refresh_token");
        let secs = v.get("expires_in").and_then(|x| x.as_u64()).unwrap_or(3600);
        let api = Api::new(client_id, access, refresh.clone(), Instant::now() + Duration::from_secs(secs));
        Ok((api, refresh))
    }

    /// Log in silently with a stored refresh token.
    pub async fn resume(client_id: &str, refresh: &str) -> Result<(Api, String)> {
        let api = Api::new(client_id, String::new(), refresh.to_string(), Instant::now());
        api.token().await?;
        let r = api.tok.lock().await.refresh.clone();
        Ok((api, r))
    }

    fn new(client_id: &str, access: String, refresh: String, expires: Instant) -> Api {
        Api {
            http: Client::builder().timeout(Duration::from_secs(30)).build().unwrap(),
            client_id: client_id.to_string(),
            tok: Mutex::new(Tok { access, refresh, expires }),
            user_id: std::sync::Mutex::new(String::new()),
            cool_until: std::sync::Mutex::new(None),
        }
    }

    pub async fn refresh_token(&self) -> String {
        self.tok.lock().await.refresh.clone()
    }

    async fn token(&self) -> Result<String> {
        let mut t = self.tok.lock().await;
        if !t.access.is_empty() && t.expires > Instant::now() + Duration::from_secs(60) {
            return Ok(t.access.clone());
        }
        let resp = self
            .http
            .post(token_url())
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", t.refresh.as_str()),
                ("client_id", self.client_id.as_str()),
            ])
            .send()
            .await?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            bail!("Could not refresh the login ({status}): {}", s(&v, "error_description"));
        }
        t.access = s(&v, "access_token");
        if let Some(r) = v.get("refresh_token").and_then(|r| r.as_str()) {
            t.refresh = r.to_string();
        }
        let secs = v.get("expires_in").and_then(|e| e.as_u64()).unwrap_or(3600);
        t.expires = Instant::now() + Duration::from_secs(secs);
        Ok(t.access.clone())
    }

    /// Set a playlist's picture: a JPEG of at most 256 KB once base64-encoded (Spotify's limit).
    pub async fn upload_cover(&self, id: &str, jpeg: &[u8]) -> Result<()> {
        use base64::Engine;
        let body = base64::engine::general_purpose::STANDARD.encode(jpeg);
        let url = format!("{}/playlists/{id}/images", base());
        for attempt in 0..3 {
            let tok = self.token().await?;
            let resp = self
                .http
                .put(&url)
                .bearer_auth(&tok)
                .header("content-type", "image/jpeg")
                .body(body.clone())
                .send()
                .await
                .context("network error")?;
            let status = resp.status();
            if status == StatusCode::UNAUTHORIZED && attempt == 0 {
                self.tok.lock().await.access.clear();
                continue;
            }
            if status == StatusCode::TOO_MANY_REQUESTS && attempt < 2 {
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
            if !status.is_success() {
                let text = resp.text().await.unwrap_or_default();
                let msg = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| v.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()).map(|m| m.to_string()))
                    .unwrap_or(text);
                bail!("{status}: {msg}");
            }
            return Ok(());
        }
        bail!("Spotify didn't accept the picture")
    }

    /// How much longer Spotify has asked Glovebox to wait, if at all.
    pub fn cool_left(&self) -> Option<Duration> {
        self.cool_until.lock().unwrap().and_then(|t| t.checked_duration_since(Instant::now()))
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let url = if path.starts_with("http") { path.to_string() } else { format!("{}{path}", base()) };
        if let Some(t) = *self.cool_until.lock().unwrap() {
            if let Some(left) = t.checked_duration_since(Instant::now()) {
                bail!("Spotify has asked Glovebox to slow down; trying again in {} s", left.as_secs() + 1);
            }
        }
        for attempt in 0..4 {
            let tok = self.token().await?;
            let mut req = self.http.request(method.clone(), &url).bearer_auth(&tok);
            if let Some(b) = &body {
                req = req.json(b);
            } else if method != Method::GET {
                req = req.header("content-length", "0");
            }
            let resp = req.send().await.context("network error")?;
            let status = resp.status();
            if status == StatusCode::TOO_MANY_REQUESTS && attempt < 3 {
                let wait = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|h| h.to_str().ok())
                    .and_then(|h| h.parse::<u64>().ok())
                    .unwrap_or(2);
                if wait > 20 {
                    // a long wait: remember it and stop asking (the caller retries later)
                    *self.cool_until.lock().unwrap() = Some(Instant::now() + Duration::from_secs(wait));
                    bail!("Spotify has asked Glovebox to slow down; trying again in {wait} s");
                }
                tokio::time::sleep(Duration::from_secs(wait)).await;
                continue;
            }
            if status == StatusCode::UNAUTHORIZED && attempt == 0 {
                self.tok.lock().await.access.clear();
                continue;
            }
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                let msg = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| v.get("error").map(|e| s(e, "message")))
                    .unwrap_or_default();
                bail!("Spotify said {status}{}", if msg.is_empty() { String::new() } else { format!(": {msg}") });
            }
            if text.trim().is_empty() {
                return Ok(Value::Null);
            }
            return Ok(serde_json::from_str(&text).unwrap_or(Value::Null));
        }
        bail!("Spotify is rate limiting requests; try again in a minute")
    }

    async fn get(&self, path: &str) -> Result<Value> {
        self.call(Method::GET, path, None).await
    }

    /// The logged-in user: (id, display name, profile picture URL or "").
    pub async fn me(&self) -> Result<(String, String, String)> {
        let v = self.get("/me").await?;
        let id = s(&v, "id");
        *self.user_id.lock().unwrap() = id.clone();
        let name = s(&v, "display_name");
        let (big, small) = pick_images(v.get("images"));
        Ok((id.clone(), if name.is_empty() { id } else { name }, if small.is_empty() { big } else { small }))
    }

    fn parse_playlist(&self, p: &Value) -> PlaylistInfo {
        let me = self.user_id.lock().unwrap().clone();
        let owner = p.get("owner").cloned().unwrap_or(Value::Null);
        let count = p
            .get("items")
            .or_else(|| p.get("tracks"))
            .and_then(|t| t.get("total"))
            .and_then(|t| t.as_i64())
            .unwrap_or(0) as i32;
        let (image, _) = pick_images(p.get("images"));
        PlaylistInfo {
            id: s(p, "id"),
            name: s(p, "name"),
            owned: s(&owner, "id") == me || p.get("collaborative").and_then(|c| c.as_bool()).unwrap_or(false),
            count,
            image,
            description: html_text(&s(p, "description")),
            public: p.get("public").and_then(|x| x.as_bool()).unwrap_or(false),
            owner: {
                let n = s(&owner, "display_name");
                if n.is_empty() { s(&owner, "id") } else { n }
            },
            snapshot: s(p, "snapshot_id"),
        }
    }

    pub async fn my_playlists(&self) -> Result<Vec<PlaylistInfo>> {
        let mut out = Vec::new();
        let mut next = Some("/me/playlists?limit=50".to_string());
        while let Some(u) = next {
            let v = self.get(&u).await?;
            for p in v.get("items").and_then(|i| i.as_array()).into_iter().flatten() {
                if !p.is_null() {
                    out.push(self.parse_playlist(p));
                }
            }
            next = v.get("next").and_then(|n| n.as_str()).map(|s| s.to_string());
        }
        Ok(out)
    }

    pub async fn playlist(&self, id: &str) -> Result<PlaylistInfo> {
        let v = self
            .get(&format!("/playlists/{id}"))
            .await?;
        Ok(self.parse_playlist(&v))
    }

    /// One page (50) of a playlist's songs. Returns (songs, next offset).
    pub async fn playlist_page(&self, id: &str, offset: u32) -> Result<(Vec<TrackInfo>, Option<u32>)> {
        let v = self.get(&format!("/playlists/{id}/items?limit=50&offset={offset}")).await?;
        let mut out = Vec::new();
        let items = v.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
        for it in &items {
            let t = it.get("item").or_else(|| it.get("track")).cloned().unwrap_or(Value::Null);
            if let Some(ti) = parse_track(&t, &s(it, "added_at")) {
                out.push(ti);
            }
        }
        let more = v.get("next").map(|n| !n.is_null()).unwrap_or(false) && !items.is_empty();
        Ok((out, if more { Some(offset + items.len() as u32) } else { None }))
    }

    /// Liked songs, one page. Returns (tracks, next offset).
    pub async fn liked(&self, offset: u32) -> Result<(Vec<TrackInfo>, Option<u32>)> {
        let v = self.get(&format!("/me/tracks?limit=50&offset={offset}")).await?;
        let mut out = Vec::new();
        for it in v.get("items").and_then(|i| i.as_array()).into_iter().flatten() {
            let t = it.get("track").or_else(|| it.get("item")).cloned().unwrap_or(Value::Null);
            if let Some(ti) = parse_track(&t, &s(it, "added_at")) {
                out.push(ti);
            }
        }
        let more = v.get("next").map(|n| !n.is_null()).unwrap_or(false);
        Ok((out.clone(), if more { Some(offset + 50) } else { None }))
    }

    /// Track search, 10 results per page (Spotify's current maximum).
    pub async fn search(&self, q: &str, offset: u32) -> Result<(Vec<TrackInfo>, Option<u32>)> {
        let q = url::form_urlencoded::byte_serialize(q.as_bytes()).collect::<String>();
        let v = self.get(&format!("/search?type=track&limit=10&offset={offset}&q={q}")).await?;
        let tr = v.get("tracks").cloned().unwrap_or(Value::Null);
        let mut out = Vec::new();
        for t in tr.get("items").and_then(|i| i.as_array()).into_iter().flatten() {
            if let Some(ti) = parse_track(t, "") {
                out.push(ti);
            }
        }
        let more = tr.get("next").map(|n| !n.is_null()).unwrap_or(false) && offset < 990;
        Ok((out, if more { Some(offset + 10) } else { None }))
    }

    /// Songs, artists, albums and playlists in one search (10 of each per page).
    pub async fn search_all(&self, q: &str, offset: u32) -> Result<SearchPage> {
        let qe = url::form_urlencoded::byte_serialize(q.as_bytes()).collect::<String>();
        let v = self.get(&format!("/search?type=track,artist,album,playlist&limit=10&offset={offset}&q={qe}")).await?;
        let list = |k: &str| v.get(k).and_then(|x| x.get("items")).and_then(|i| i.as_array()).cloned().unwrap_or_default();
        Ok(SearchPage {
            tracks: list("tracks").iter().filter_map(|t| parse_track(t, "")).collect(),
            artists: list("artists").iter().filter_map(parse_artist_item).collect(),
            albums: list("albums").iter().filter_map(parse_album_item).collect(),
            playlists: list("playlists").iter().filter_map(parse_playlist_item).collect(),
            more: v.get("tracks").and_then(|t| t.get("next")).map(|n| !n.is_null()).unwrap_or(false),
        })
    }

    /// An artist's name and picture.
    pub async fn artist(&self, id: &str) -> Result<Item> {
        let v = self.get(&format!("/artists/{id}")).await?;
        let mut it = parse_artist_item(&v).ok_or_else(|| anyhow!("no such artist"))?;
        let (big, _) = pick_images(v.get("images"));
        if !big.is_empty() {
            it.image = big;
        }
        Ok(it)
    }

    /// An artist's albums and singles, newest first as Spotify orders them.
    pub async fn artist_albums(&self, id: &str) -> Result<Vec<Item>> {
        let mut out = Vec::new();
        let mut offset = 0;
        loop {
            let v = self.get(&format!("/artists/{id}/albums?include_groups=album,single&limit=10&offset={offset}")).await?;
            let items = v.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
            out.extend(items.iter().filter_map(parse_album_item));
            if v.get("next").map(|n| n.is_null()).unwrap_or(true) || items.is_empty() || out.len() >= 50 {
                break;
            }
            offset += 10;
        }
        Ok(out)
    }

    /// Songs by an artist, one page of search results. Spotify no longer offers an
    /// artist's top tracks to personal apps, so this searches for the artist and keeps
    /// the songs they are credited on.
    pub async fn artist_tracks(&self, id: &str, name: &str, offset: u32) -> Result<(Vec<TrackInfo>, Option<u32>)> {
        let q = format!("artist:\"{name}\"");
        let qe = url::form_urlencoded::byte_serialize(q.as_bytes()).collect::<String>();
        let v = self.get(&format!("/search?type=track&limit=10&offset={offset}&q={qe}")).await?;
        let tr = v.get("tracks").cloned().unwrap_or(Value::Null);
        let mut out = Vec::new();
        for t in tr.get("items").and_then(|i| i.as_array()).into_iter().flatten() {
            let credited = t
                .get("artists")
                .and_then(|a| a.as_array())
                .map(|a| a.iter().any(|x| s(x, "id") == id))
                .unwrap_or(true);
            if credited {
                if let Some(ti) = parse_track(t, "") {
                    out.push(ti);
                }
            }
        }
        let more = tr.get("next").map(|n| !n.is_null()).unwrap_or(false) && offset < 990;
        Ok((out, if more { Some(offset + 10) } else { None }))
    }

    /// One song's full details.
    pub async fn track(&self, id: &str) -> Result<TrackInfo> {
        let v = self.get(&format!("/tracks/{id}")).await?;
        parse_track(&v, "").ok_or_else(|| anyhow!("no such song"))
    }

    /// An album and all its songs.
    pub async fn album(&self, id: &str) -> Result<(AlbumInfo, Vec<TrackInfo>)> {
        let v = self.get(&format!("/albums/{id}")).await?;
        let (big, small) = pick_images(v.get("images"));
        let info = AlbumInfo {
            uri: s(&v, "uri"),
            name: s(&v, "name"),
            artist: artists_of(&v),
            year: s(&v, "release_date").chars().take(4).collect(),
            image: big.clone(),
        };
        let mut raw: Vec<Value> = Vec::new();
        let tr = v.get("tracks").or_else(|| v.get("items")).cloned().unwrap_or(Value::Null);
        raw.extend(tr.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default());
        let mut next = tr.get("next").and_then(|n| n.as_str()).map(|x| x.to_string());
        while let Some(u) = next {
            let p = self.get(&u).await?;
            raw.extend(p.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default());
            next = p.get("next").and_then(|n| n.as_str()).map(|x| x.to_string());
            if raw.len() > 1000 {
                break;
            }
        }
        let tracks = raw
            .iter()
            .filter_map(|t| parse_track(t, ""))
            .map(|mut t| {
                t.album = info.name.clone();
                t.album_id = id.to_string();
                t.cover = big.clone();
                t.cover_small = small.clone();
                t
            })
            .collect();
        Ok((info, tracks))
    }

    /// Play a whole album/playlist starting at one of its songs, part-way in.
    pub async fn play_context_at(&self, device: &str, uri: &str, track_uri: &str, pos_ms: u32) -> Result<()> {
        let body = json!({ "context_uri": uri, "offset": { "uri": track_uri }, "position_ms": pos_ms });
        self.call(Method::PUT, &format!("/me/player/play?device_id={device}"), Some(body)).await?;
        Ok(())
    }

    pub async fn play_context(&self, device: &str, uri: &str) -> Result<()> {
        self.call(Method::PUT, &format!("/me/player/play?device_id={device}"), Some(json!({ "context_uri": uri }))).await?;
        Ok(())
    }

    pub async fn skip(&self, device: &str, forward: bool) -> Result<()> {
        let what = if forward { "next" } else { "previous" };
        self.call(Method::POST, &format!("/me/player/{what}?device_id={device}"), None).await?;
        Ok(())
    }

    pub async fn create_playlist(&self, name: &str) -> Result<PlaylistInfo> {
        let v = self
            .call(Method::POST, "/me/playlists", Some(json!({"name": name, "public": false, "description": ""})))
            .await?;
        let mut p = self.parse_playlist(&v);
        p.owned = true;
        Ok(p)
    }

    pub async fn update_playlist(&self, id: &str, body: Value) -> Result<()> {
        self.call(Method::PUT, &format!("/playlists/{id}"), Some(body)).await?;
        Ok(())
    }

    fn uris_query(uris: &[String]) -> String {
        url::form_urlencoded::byte_serialize(uris.join(",").as_bytes()).collect()
    }

    /// Delete (unfollow) a playlist: it leaves the user's library.
    pub async fn remove_playlist(&self, id: &str) -> Result<()> {
        let u = Self::uris_query(&[format!("spotify:playlist:{id}")]);
        self.call(Method::DELETE, &format!("/me/library?uris={u}"), None).await?;
        Ok(())
    }

    pub async fn add_items(&self, id: &str, uris: &[String], position: Option<usize>) -> Result<()> {
        let mut pos = position;
        for chunk in uris.chunks(100) {
            let mut body = json!({ "uris": chunk });
            if let Some(p) = pos {
                body["position"] = json!(p);
            }
            self.call(Method::POST, &format!("/playlists/{id}/items"), Some(body)).await?;
            pos = pos.map(|p| p + chunk.len());
        }
        Ok(())
    }

    pub async fn remove_items(&self, id: &str, uris: &[String]) -> Result<()> {
        for chunk in uris.chunks(100) {
            let items: Vec<Value> = chunk.iter().map(|u| json!({ "uri": u })).collect();
            self.call(Method::DELETE, &format!("/playlists/{id}/items"), Some(json!({ "items": items })))
                .await?;
        }
        Ok(())
    }

    /// Move `len` items starting at `start` so they sit before `insert_before`.
    pub async fn reorder(&self, id: &str, start: usize, len: usize, insert_before: usize) -> Result<()> {
        self.call(
            Method::PUT,
            &format!("/playlists/{id}/items"),
            Some(json!({ "range_start": start, "range_length": len, "insert_before": insert_before })),
        )
        .await?;
        Ok(())
    }

    pub async fn library_contains(&self, uris: &[String]) -> Result<Vec<bool>> {
        let mut out = Vec::new();
        for chunk in uris.chunks(40) {
            let v = self.get(&format!("/me/library/contains?uris={}", Self::uris_query(chunk))).await?;
            let arr = v.as_array().cloned().unwrap_or_default();
            for i in 0..chunk.len() {
                out.push(arr.get(i).and_then(|b| b.as_bool()).unwrap_or(false));
            }
        }
        Ok(out)
    }

    pub async fn set_saved(&self, uris: &[String], saved: bool) -> Result<()> {
        for chunk in uris.chunks(40) {
            let m = if saved { Method::PUT } else { Method::DELETE };
            self.call(m, &format!("/me/library?uris={}", Self::uris_query(chunk)), None).await?;
        }
        Ok(())
    }

    // ---------------------------------------------------------- Spotify Connect remote control

    pub async fn devices(&self) -> Result<Vec<Device>> {
        let v = self.get("/me/player/devices").await?;
        Ok(v.get("devices")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .filter(|d| !s(d, "id").is_empty())
            .map(|d| Device {
                id: s(d, "id"),
                name: s(d, "name"),
                kind: s(d, "type"),
                active: d.get("is_active").and_then(|x| x.as_bool()).unwrap_or(false),
                restricted: d.get("is_restricted").and_then(|x| x.as_bool()).unwrap_or(false),
            })
            .collect())
    }

    pub async fn player_state(&self) -> Result<Option<RemoteState>> {
        let v = self.get("/me/player?additional_types=track,episode").await?;
        if v.is_null() {
            return Ok(None);
        }
        let dev = v.get("device").cloned().unwrap_or(Value::Null);
        let item = v.get("item").cloned().unwrap_or(Value::Null);
        Ok(Some(RemoteState {
            device_id: s(&dev, "id"),
            device_name: s(&dev, "name"),
            uri: s(&item, "uri"),
            track: parse_track(&item, ""),
            progress_ms: v.get("progress_ms").and_then(|p| p.as_u64()).unwrap_or(0) as u32,
            is_playing: v.get("is_playing").and_then(|p| p.as_bool()).unwrap_or(false),
        }))
    }

    pub async fn transfer(&self, device: &str, play: bool) -> Result<()> {
        self.call(Method::PUT, "/me/player", Some(json!({ "device_ids": [device], "play": play }))).await?;
        Ok(())
    }

    pub async fn play_uris(&self, device: &str, uris: &[String], position_ms: u32) -> Result<()> {
        self.call(
            Method::PUT,
            &format!("/me/player/play?device_id={device}"),
            Some(json!({ "uris": uris, "position_ms": position_ms })),
        )
        .await?;
        // Glovebox keeps its own order, so the device should not shuffle or repeat on its own.
        let _ = self.call(Method::PUT, &format!("/me/player/shuffle?state=false&device_id={device}"), None).await;
        let _ = self.call(Method::PUT, &format!("/me/player/repeat?state=off&device_id={device}"), None).await;
        Ok(())
    }

    pub async fn play_resume(&self, device: &str) -> Result<()> {
        self.call(Method::PUT, &format!("/me/player/play?device_id={device}"), None).await?;
        Ok(())
    }

    pub async fn pause(&self, device: &str) -> Result<()> {
        self.call(Method::PUT, &format!("/me/player/pause?device_id={device}"), None).await?;
        Ok(())
    }

    pub async fn seek(&self, device: &str, ms: u32) -> Result<()> {
        self.call(Method::PUT, &format!("/me/player/seek?position_ms={ms}&device_id={device}"), None).await?;
        Ok(())
    }

    pub async fn volume(&self, device: &str, pct: u32) -> Result<()> {
        self.call(Method::PUT, &format!("/me/player/volume?volume_percent={}&device_id={device}", pct.min(100)), None)
            .await?;
        Ok(())
    }

    pub async fn queue(&self, device: &str, uri: &str) -> Result<()> {
        let u: String = url::form_urlencoded::byte_serialize(uri.as_bytes()).collect();
        self.call(Method::POST, &format!("/me/player/queue?uri={u}&device_id={device}"), None).await?;
        Ok(())
    }

    pub async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>> {
        Ok(self.http.get(url).send().await?.error_for_status()?.bytes().await?.to_vec())
    }
}
