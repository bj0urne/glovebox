# Glovebox

A desktop Spotify player in the classic 2012 style, with a playback bar that simulates a 90s car stereo!

![Glovebox](docs/screenshot.png)

- **Classic layout:** Playlists on the left, songs in the middle, real-looking buttons.
- **Car-stereo player bar:** A glowing dot-matrix display with scrolling titles, seven-segment time, metal buttons and LED keys.
- **Cover art connected to the player:** No more segmented player and album art. Now they stick together once again!.
- **Playlists your way:** Drag and drop to add, reorder and create playlists, sort by any column, and give them your own pictures.
- **A real play queue:** Play Next and Add to Queue, and your queue carries over when you start another playlist.
- **Search:** Songs, artists, albums and playlists, with endless scrolling.
- **Native and light:** Rust and Slint, no Electron. Works with your system's media keys and Now Playing on macOS, Linux and Windows.
- **Compact mode:** Just the cover and the stereo, in a small window of its own.
- **Connect Only mode:** Use Glovebox as a Spotify Connect speaker. Pick music in the Spotify app on your phone or computer and Glovebox plays it, no developer app needed.
- **Updates itself:** When a new version is out, one press installs it.

<p align="center"><img src="docs/compact.png" alt="Glovebox in compact mode" width="366"></p>

![Glovebox in full screen](docs/fullscreen.png)

## Install

Download the latest build from [Releases](../../releases):

| System | File | First launch |
|---|---|---|
| macOS | `Glovebox-macos-arm64.zip` | Unzip and move Glovebox to Applications. It isn't notarised by Apple, so the first time macOS blocks it: open **System Settings → Privacy & Security** and click **Open Anyway** (on macOS 14 and older, right-click the app and choose **Open**) |
| Windows | `Glovebox-windows-x86_64.exe` | If SmartScreen warns, click **More info → Run anyway** |
| Linux | `glovebox_*.deb` or `.tar.gz` | `sudo apt install ./glovebox_*.deb`, or unpack the `.tar.gz` and run `./install.sh` (`./uninstall.sh` removes it) |

## Getting started

You need **Spotify Premium**. Spotify only lets personal apps serve up to 5 users, so each person uses their own free developer app:

1. Create an app at [developer.spotify.com/dashboard](https://developer.spotify.com/dashboard) with **Web API** ticked, and add the redirect URI `http://127.0.0.1:8989/login`.
2. Open Glovebox, paste the app's **Client ID** and log in.
3. The first time you press Play, Glovebox walks you through getting a [Soloist key](https://developer.spotify.com/dashboard/soloist) so the music plays right in the app.

Only want Glovebox as a speaker for the Spotify app? Click **Connect Only** on the login screen instead: it needs just a Soloist key.

Just want to look around? Click **Try Demo Mode** on the login screen.

## Build from source

Install [Rust](https://rustup.rs), then run `cargo build --release`. On a Mac, `./build-macos.sh` builds Glovebox.app into `~/Applications`. On Linux, you need a few system libraries first (see the [guide](docs/GUIDE.md#building)).

## More

The [guide](docs/GUIDE.md) covers playback options, every feature, Spotify's limits and how the code fits together.
Disclaimer; This software was coded using Claude, I personally directed the design, animation, and feature set for Claude to build.

## Licence

MIT. Glovebox is an independent project and isn't affiliated with or endorsed by Spotify. Content, artwork and the Spotify logo shown in the app come from Spotify and are attributed and linked back to Spotify as its design guidelines require.
