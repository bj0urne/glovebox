# Glovebox guide

A classic-style desktop player for Spotify, written in Rust with [Slint](https://slint.dev) for the interface. Audio plays through Spotify's own [Soloist](https://developer.spotify.com/documentation/soloist) player, or on any Spotify Connect device. Runs on Linux, Windows and macOS. Not affiliated with Spotify.

You need **Spotify Premium**: Spotify's developer apps and Soloist keys both require it.

## Install

Download the latest build for your system from the [Releases](../../releases) page:

- **macOS (Apple Silicon):** `Glovebox-macos-arm64.zip`. Unzip it and move Glovebox to Applications. The app isn't notarised by Apple, so the first time macOS blocks it: open **System Settings → Privacy & Security** and click **Open Anyway** (on macOS 14 and older, right-click it and choose **Open**). Or run `xattr -dr com.apple.quarantine /Applications/Glovebox.app`.
- **Windows:** `Glovebox-windows-x86_64.exe`. Windows SmartScreen may warn the first time: click **More info → Run anyway**.
- **Linux:** `glovebox_*.deb` for Debian/Ubuntu (`sudo apt install ./glovebox_*.deb`, remove with `sudo apt remove glovebox`), or the `.tar.gz` for any distribution: unpack it and run `./install.sh` (installs for your user, no root needed). `./uninstall.sh` removes it again together with everything Glovebox has stored (settings, login, Soloist, logs, caches); `./uninstall.sh --keep-settings` keeps your settings, login and Soloist. For the .deb: `sudo apt remove glovebox`, then delete `~/.config/glovebox`, `~/.local/share/glovebox` and `~/.cache/glovebox` if you want those gone too. On Windows and Linux, Glovebox draws its own title bar with the menus in it; start it with `GLOVEBOX_SYSTEM_TITLEBAR=1` to use your system's title bar instead (useful on tiling window managers).

Or build it yourself: install [Rust](https://rustup.rs), then `cargo build --release`. On a Mac, `./build-macos.sh` builds Glovebox.app and puts it in `~/Applications`.

**Every user needs their own Spotify developer app (Client ID).** Spotify lets a personal developer app be used by at most 5 people, and only by the app owner's allow-listed accounts, so Glovebox can't ship a shared one. Making your own takes a couple of minutes (see *First login* below) and needs Spotify Premium.

## Try it without an account

```sh
glovebox --demo
```

Demo mode uses invented songs and drawn covers so you can try the interface, playlist editing and drag and drop. Nothing is sent to Spotify.

## First login

1. Go to <https://developer.spotify.com/dashboard>, create an app, and tick **Web API**.
2. In the app's settings, add this redirect URI exactly: `http://127.0.0.1:8989/login`
3. Start Glovebox, paste the app's **Client ID** and click **Log In with Spotify**.
4. Your browser opens so you can allow Glovebox access to your library, playlists and playback.

After that, Glovebox remembers you. **File → Log Out** forgets the login.

## Where the sound comes from

Press **SOURCE** on the stereo (or **Playback → Play On…**) to choose. A small panel rises out of the stereo with the devices on the same dot-matrix glass as the display: ▸ marks the one Glovebox plays on, the waves show which one Spotify is playing, and devices that can't be controlled from here are dimmed. **REFRESH** looks again; click outside it, press SOURCE again or Esc to close it.


- **This computer** (Spotify Soloist), the default and recommended choice. Soloist is Spotify's own player for headless setups. It uses the same playback engine as the Spotify app, so it plays every Premium account, in lossless where your plan has it. Glovebox runs it in the background and controls it, so no other app needs to be open. The first time you press play, Glovebox asks for two things:
  1. **A personal Soloist key.** Open <https://developer.spotify.com/dashboard/soloist>, accept Spotify's terms, generate a key and paste it into Glovebox. Glovebox then downloads Soloist from Spotify's own server (`soloist-builds.spotifycdn.com`). It's never bundled with Glovebox.
  2. **Pairing, once.** On your phone or another computer on the same Wi-Fi, open Spotify, tap the devices icon and choose **Glovebox (your computer's name)**. After that, Glovebox starts it automatically.

  Soloist runs on Apple Silicon Macs (macOS 13+), Linux (x86_64, ARM) and Windows (x86_64). Spotify's builds expire after 90 days, and Glovebox downloads the current one automatically when that happens. Soloist's log is in Glovebox's data folder (`soloist/soloist.log`), which on a Mac is `~/Library/Application Support/glovebox/soloist/soloist.log`.
- **Any Spotify Connect device**: the official app on another computer, your phone, a speaker or a TV. Glovebox sends the songs there and follows what's playing.

When you start something on another device yourself (say, your phone) while Glovebox isn't playing, Glovebox follows it within a few seconds: the display, cover and controls show what that device plays, and play, pause and skip control it. Choose Glovebox in that device's list (or this computer under SOURCE) and it plays here again.

If you're upgrading from the first version, Glovebox asks you to log in once more, because controlling devices needs one extra permission.

## Using it

**The player bar** is styled like an old car stereo. The display shows the song (long names scroll), artist, time, track number and shuffle/repeat state. Names in any script (Japanese, Korean, Chinese, Cyrillic, Greek, Arabic, Thai, Hindi...) are drawn in the same square dots. Click or drag along the segment bar to seek. Drag the volume knob up/down or use the scroll wheel on it.

**Search** finds songs, artists, albums and playlists. Artists, albums and playlists appear as rows of pictures above the songs (click the little arrow by a row's title to fold it away, and again to open it), and more songs load as you scroll. Open an album to see all its songs. Open an artist to see their albums and singles and a list of their songs (Spotify no longer gives personal apps an artist's top tracks, so the list comes from searching for the artist and keeps the songs they're credited on). Right-click any song and choose **Go to Artist** or **Go to Album**. Albums and other people's playlists have an **Add to Library** button.

Spotify only lets apps list the songs of playlists you own (or collaborate on). Other people's playlists, including ones you follow, show their details and a **Play** button that plays the whole playlist on Soloist or the device you've chosen. Next and previous then skip within that playlist.

**Spotify attribution**: as Spotify's design guidelines require, Spotify's logo sits next to its content, with a small box-and-arrow after it. Click either to open Spotify. You'll find it in a thin bar above the cover in the sidebar, at the top left in full screen, and in the header of every playlist, album and artist. Right-click a song for **Open Spotify** too. Links open the Spotify app, or the web player if it isn't installed. Artwork is never cropped or covered: the cover's buttons live in that bar. The logo file itself goes in `ui/brand/` (see the README there).

**OS media controls**: Glovebox reports what's playing to the system: Now Playing and Control Center on macOS, the media controls of GNOME, KDE and other Linux desktops (MPRIS), and the Windows media overlay. Media keys and those controls can play, pause, skip and seek.

**The cover** has three places, switched from the **View** menu or the view buttons at the right end of the title bar (*move to bar* / *back to sidebar*, *full screen* and *compact*):
- **In the sidebar**: a large cover at the bottom of the sidebar, sitting directly above the play buttons, under a thin bar with Spotify's logo. Double-click it for full screen.
- **In the player bar**: a small cover next to the play buttons, which frees the sidebar. Click it for full screen.
- **Full screen**: a large cover with the stereo unit underneath, and a row of the songs before and after it on either side, as many as fit; click one to jump to it. **Esc** or **F11** leaves.

**Updates**: a few seconds after it starts, Glovebox asks GitHub once whether there's a newer release. If there is, a popup offers it: **What's new** shows the release notes, **Skip this version** stops it asking until the next one, and the big glowing **UPDATE** button downloads the right file for your system and installs it over this copy (for the .deb, your system asks for your password). Then press **RESTART**. If it can't install it where it is, the button turns into **DOWNLOAD** and opens the release page instead. The popup waits until the new version's download for your system has finished building. **Help → Check for Updates…** checks right away, also for a version you skipped, and tells you if you're up to date. Set `GLOVEBOX_NO_UPDATE_CHECK=1` to turn the automatic check off.

**Connect mode** is for when you don't want to make a Spotify developer app: choose **Connect Only** on the setup screen. Glovebox becomes a Spotify Connect speaker: pick music in the Spotify app on your phone or computer, choose Glovebox as the device, and it plays and shows it here in compact mode. It needs only a Soloist key (the steps are shown where the cover goes) and pairing once from the Spotify app. There are no playlists, library or search in this mode: LIKE and REPEAT are off (they need Spotify's Web API), and SOURCE is covered by a blank plate, since Glovebox only receives. The display shows the song and artist; drag a window corner to make the whole player bigger (it keeps its shape), and the display then has room for the album too. Glovebox remembers Connect mode; the red **✕ Connect** button in the title bar (or File → Leave Connect Mode) goes back to the setup screen. File → **Spotify Client ID…** and **Spotify Soloist Key…** change either key at any time.

**Compact mode** shrinks Glovebox to a small player: just the cover, square, with the stereo under it. The stereo's parts rearrange to fit (previous and next stacked beside play, the four keys in a 2x2 block next to the volume knob) and the display gets the room that's left. Turn it on and off with the **compact** button in the title bar, or **View → Compact Mode**. In compact mode Spotify's logo moves up into the title bar too, right above the cover. Drag an edge or corner to make the compact player bigger; when you let go it settles back into shape (square cover, stereo under it). Drag the cover to move the window; double-click it for full screen. Glovebox remembers compact mode, its size, and the window size to go back to.

Moving between the normal window, compact mode and full screen is animated: the window grows and shrinks smoothly while the parts move into place. (On macOS, full screen uses the system's own animation. On Linux with Wayland, the system decides where the window sits, so it only changes size.)

**Playlists**
- Drag songs onto a playlist in the sidebar to add them, or onto **Liked Songs** to star them.
- Drag songs onto **+ New Playlist** to create a new playlist that contains them.
- Drag songs up and down inside your own playlist to reorder them. Dropping in the empty space under the list moves them to the end.
- Ctrl+click and Shift+click select several songs. Ctrl+A selects all.
- The toolbar above the list has **Add to Playlist…**, **Remove**, and move up/down buttons. **Ctrl+↑/↓** moves songs too.
- Right-click a song or a playlist for more actions. The playlist header has **Rename…**, **Description…**, **Delete…** and a **Public** switch.
- **Delete** removes the selected songs from your playlist (or unstars them in Liked Songs). **Enter** plays the selection and **Space** plays or pauses.

**Play queue**
- Right-click songs for **Play Next** (straight after the current song) or **Add to Queue** (after the songs already queued), or drag them onto **Play Queue** in the sidebar.
- Queued songs play before the rest of the playlist or album, which then carries on where it left off. Starting another playlist keeps your queue.
- **Play Queue** shows the song playing, then *In your queue*, then what's next from the list. Select songs and press **Remove** (or Delete) to take them out, or **Clear Queue** to empty your queue.

**Playlist pictures**: hover your own playlist's picture and click **Choose Picture…**, or click the square in the **New Playlist** dialog, to use a JPEG or PNG from your computer. Glovebox crops it to a centred square and shrinks it to fit Spotify's 256 KB limit. (This needs one extra permission, so Glovebox asks you to log in once more after updating.)

**If lists don't load**: Spotify limits how many requests a personal developer app may make, and when that limit is hit it asks apps to wait (sometimes for minutes). Glovebox then shows a message, waits as asked and tries again by itself. To stay well under the limit it only ever loads the list you have open, 50 songs at a time: the next 50 load when you scroll past the middle, or when playback gets close to the end of what's loaded. Status messages are also written to `glovebox.log` (on a Mac in `~/Library/Application Support/glovebox/`), which helps when reporting a problem.

**Limits from Spotify's side (2026 API rules for personal apps)**
- Search returns 10 results per request, so Glovebox loads more as you scroll.
- Song lists are only available for playlists you own or collaborate on (see above).
- Spotify has no way for apps to change the order of playlists in your sidebar.
- Removing a song removes every copy of it from that playlist.

## Building

Install Rust (<https://rustup.rs>), then:

**Linux (Debian/Ubuntu)**
```sh
sudo apt install build-essential pkg-config libfontconfig1-dev libxkbcommon-dev libwayland-dev libssl-dev
cargo build --release
./target/release/glovebox
```
On Fedora: `sudo dnf install fontconfig-devel libxkbcommon-devel wayland-devel openssl-devel`.
To make a .deb: `cargo install cargo-deb && cargo deb`.

**macOS**: install the Xcode command line tools (`xcode-select --install`) and Rust, then run `./build-macos.sh`. It builds `Glovebox.app` and copies it to `~/Applications`.

**Windows**: `cargo build --release` works with no extra packages.

**All three at once**: the workflow in `.github/workflows/build.yml` builds Linux (binary + .deb), Windows (.exe) and macOS (.app in a zip) on every push; download them from the run's *Artifacts*. Pushing a version tag (`git tag v1.0.0 && git push --tags`) also publishes them as a GitHub Release.


## How it fits together

| File | What it does |
|---|---|
| `ui/app.slint` | The window: sidebar, track table, player bar, full-screen cover, dialogs, login |
| `ui/widgets.slint` | Raised buttons, round transport buttons, LED toggles, grooves, text fields |
| `src/main.rs` | App state, views, play queue, playlist editing, drag and drop, keyboard |
| `src/api.rs` | Spotify Web API calls (playlists, library, search, device control) using your Client ID |
| `src/soloist.rs` | Downloads, starts and controls Spotify Soloist (default playback) |
| `src/media.rs` | Reports now playing to macOS / Linux (MPRIS) / Windows and takes their play, pause, skip and seek commands |
| `src/demo.rs` | Demo songs and drawn covers |

## Licences

Glovebox's own code is MIT-licensed (see [`LICENSE`](../LICENSE)).

- **Fonts:** the display fonts are under the SIL Open Font License (`ui/fonts/OFL-*.txt`): Doto by Óliver Lalan (dot matrix; Glovebox makes its dots square with `packaging/make_square_dots.py`, which also adds the other scripts from Fusion Pixel by TakWolf and GNU Unifont), DSEG7 by keshikan (7-segment) and Michroma by Vernon Adams (labels). They're renamed inside Glovebox, as the licence asks for modified copies.
- **Slint:** used under its royalty-free licence, which requires the "About Slint" notice in **Help → About Glovebox**.

Glovebox is an independent project, not affiliated with or endorsed by Spotify. Spotify is a trademark of Spotify AB.
