//! Demo mode: invented songs and procedurally drawn covers, no account needed.

use crate::api::{PlaylistInfo, TrackInfo};
use slint::{Rgba8Pixel, SharedPixelBuffer};

struct Album {
    name: &'static str,
    artist: &'static str,
    sky: [u32; 3],
    sun: u32,
    hills: [u32; 2],
}

const ALBUMS: [Album; 6] = [
    Album { name: "Kvällståg", artist: "Östra Kusten", sky: [0x2a1408, 0x7a3b12, 0xf6c453], sun: 0xfff0b8, hills: [0x3d1d0a, 0x1f0e05] },
    Album { name: "Halvljus", artist: "Östra Kusten", sky: [0x10263a, 0x3d4f6b, 0xf2a65a], sun: 0xffcf8a, hills: [0x24384a, 0x142230] },
    Album { name: "Tidvatten", artist: "Marit Lund", sky: [0x1d1036, 0x5b2a6e, 0xe86f7c], sun: 0xffd1c2, hills: [0x2c1a45, 0x170d26] },
    Album { name: "Glasberg", artist: "Nordvind", sky: [0x0c2b2a, 0x1f6f68, 0xa8e0c8], sun: 0xf4fff7, hills: [0x0f3b39, 0x082322] },
    Album { name: "Fyrljus", artist: "Marit Lund", sky: [0x0b1a33, 0x1d4e89, 0x9fd3f0], sun: 0xfff8e0, hills: [0x123058, 0x0a1a33] },
    Album { name: "Rost", artist: "Sävstaholm", sky: [0x1a0a0a, 0x6b1e1e, 0xd9773f], sun: 0xffe0a0, hills: [0x3a1010, 0x1c0606] },
];

const SONGS: [(&str, usize, u32); 30] = [
    ("Kvällståget mot Övre Älvdalen genom höstmörkret (live)", 0, 305), ("Halvljus", 1, 238), ("Tidvatten", 2, 261), ("Glasberg", 3, 192),
    ("Perrong 4", 0, 224), ("Saltvind", 2, 215), ("Färjeläge", 1, 252), ("Isranden", 3, 301),
    ("Midnattsljus", 2, 288), ("Sista turen", 3, 270), ("Nattfärja", 1, 233), ("Ebb", 2, 176),
    ("Snösmältning", 3, 246), ("Sovvagn", 0, 318), ("Strömmen", 4, 227), ("Polcirkeln", 3, 284),
    ("Gryningståg", 0, 263), ("Skärgården", 1, 241), ("Fyrljus", 4, 199), ("Norrsken", 3, 352),
    ("Rostigt räcke", 5, 211), ("Lågvatten", 4, 248), ("Järnväg", 5, 193), ("Sjörök", 4, 276),
    ("Banvallen", 5, 230), ("Utskär", 4, 217), ("Gnistor", 5, 185), ("Kustradio", 1, 259),
    ("Natttåget norrut", 0, 341), ("Hamnljus", 4, 205),
];

pub fn all_tracks() -> Vec<TrackInfo> {
    let added = ["2 hours ago", "yesterday", "3 days ago", "1 week ago", "2 weeks ago", "1 month ago"];
    SONGS
        .iter()
        .enumerate()
        .map(|(i, (title, a, secs))| TrackInfo {
            id: format!("demo{i}"),
            uri: format!("spotify:track:demo{i}"),
            title: title.to_string(),
            artist: ALBUMS[*a].artist.to_string(),
            album: ALBUMS[*a].name.to_string(),
            duration_ms: secs * 1000,
            added_at: added[i % added.len()].to_string(),
            cover: format!("demo:{a}"),
            album_id: format!("demo{a}"),
            artist_id: artist_id(ALBUMS[*a].artist),
            cover_small: format!("demo:{a}"),
        })
        .collect()
}

pub fn playlists() -> Vec<(PlaylistInfo, Vec<usize>)> {
    let mk = |id: &str, name: &str, desc: &str, public: bool, items: Vec<usize>| {
        (
            PlaylistInfo {
                id: id.into(),
                name: name.into(),
                owned: true,
                count: items.len() as i32,
                image: String::new(),
                description: desc.into(),
                public,
                owner: "you".into(),
                snapshot: String::new(),
            },
            items,
        )
    };
    vec![
        mk("pl-trains", "Late Trains", "Night rides along the coast.", true, vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 16, 28]),
        mk("pl-coffee", "Sunday Coffee", "", false, vec![1, 6, 11, 14, 17, 18, 25, 29]),
        mk("pl-run", "Running 170 bpm", "", false, vec![20, 22, 24, 26, 5, 15]),
        mk("pl-archipelago", "Archipelago Summer", "Boats, piers, long evenings.", true, vec![17, 25, 29, 10, 6, 21, 23]),
        mk("pl-focus", "Focus, no vocals", "", false, vec![12, 15, 19, 3, 7]),
        mk("pl-old", "Old Favourites", "", false, vec![]),
    ]
}

/// Demo artists have their name as id.
pub fn artist_id(name: &str) -> String {
    format!("demo-{name}")
}

/// One tile per demo artist, pictured with their first album's cover.
pub fn artist_items() -> Vec<crate::api::Item> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (i, a) in ALBUMS.iter().enumerate() {
        if seen.contains(&a.artist) {
            continue;
        }
        seen.push(a.artist);
        out.push(crate::api::Item {
            id: artist_id(a.artist),
            uri: format!("spotify:artist:{}", artist_id(a.artist)),
            kind: "artist".into(),
            title: a.artist.into(),
            sub: "Artist".into(),
            image: format!("demo:{i}"),
        });
    }
    out
}

pub fn album_items() -> Vec<crate::api::Item> {
    ALBUMS
        .iter()
        .enumerate()
        .map(|(i, a)| crate::api::Item {
            id: format!("demo{i}"),
            uri: format!("spotify:album:demo{i}"),
            kind: "album".into(),
            title: a.name.into(),
            sub: format!("{} · 2026", a.artist),
            image: format!("demo:{i}"),
        })
        .collect()
}

pub fn liked() -> Vec<usize> {
    vec![1, 4, 9, 14, 19, 23, 27]
}

fn rgb(c: u32) -> [f32; 3] {
    [((c >> 16) & 255) as f32, ((c >> 8) & 255) as f32, (c & 255) as f32]
}

fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Draw an album cover: sky gradient, low sun, two hill lines.
pub fn cover(n: usize, size: u32) -> SharedPixelBuffer<Rgba8Pixel> {
    let a = &ALBUMS[n % ALBUMS.len()];
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(size, size);
    let s = size as f32;
    let (sx, sy, sr) = (0.66 * s, 0.50 * s, 0.17 * s);
    let hill = |x: f32, base: f32, amp: f32, phase: f32| base + amp * ((x / s) * 6.0 + phase).sin() + amp * 0.5 * ((x / s) * 13.0 + phase * 2.0).sin();
    let px = buf.make_mut_slice();
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32, y as f32);
            let t = fy / s;
            let mut c = if t < 0.55 {
                lerp(rgb(a.sky[0]), rgb(a.sky[1]), t / 0.55)
            } else {
                lerp(rgb(a.sky[1]), rgb(a.sky[2]), (t - 0.55) / 0.45)
            };
            let d = ((fx - sx).powi(2) + (fy - sy).powi(2)).sqrt();
            if d < sr {
                c = rgb(a.sun);
            } else if d < sr * 1.6 {
                c = lerp(c, rgb(a.sun), 0.18 * (1.0 - (d - sr) / (sr * 0.6)));
            }
            if fy > hill(fx, 0.64 * s, 0.035 * s, n as f32) {
                c = rgb(a.hills[0]);
            }
            if fy > hill(fx, 0.76 * s, 0.03 * s, n as f32 + 2.0) {
                c = rgb(a.hills[1]);
            }
            px[(y * size + x) as usize] = Rgba8Pixel { r: c[0] as u8, g: c[1] as u8, b: c[2] as u8, a: 255 };
        }
    }
    buf
}
