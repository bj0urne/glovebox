# Glovebox: notes for whoever works on this next

Glovebox is a native desktop Spotify client (Rust + Slint, no Electron, no web view) for
Linux, macOS and Windows. It looks like classic 2012-era Spotify (playlists left, song
table middle, bevelled buttons). The player bar at the bottom is styled as a 90s/2000s
car stereo. It's mostly used and built on a MacBook (`./build-macos.sh`), and also as a
Linux .deb.

## Layout of the code

| File | What |
|---|---|
| `src/main.rs` | All app state (`App` in a thread_local `APP`, accessed with `with(..)`), navigation/views, playback logic, UI callbacks, timers. `spawn(fut, done)` runs async work on tokio and calls `done` on the UI thread. |
| `src/api.rs` | Spotify Web API (PKCE login with the user's own Client ID, playlists, library, search, albums, artists, Connect device control). |
| `src/soloist.rs` | Spotify **Soloist** (official headless player): download from Spotify's CDN, run, talk over its local WebSocket. This is how audio plays. |
| `src/media.rs` | OS media controls via souvlaki: macOS Now Playing, Linux MPRIS, Windows SMTC. |
| `src/demo.rs` | Demo mode: invented Swedish albums/songs/artists and procedural covers. Demo mode is the easiest way to test the UI. |
| `ui/app.slint` | Main window: menu, toolbar, sidebar (+ docked cover art), main area (search shelves / header / selection toolbar / column header / ListView), player bar, full-screen cover carousel, dialogs, login overlay. |
| `ui/stereo.slint` | Car-stereo parts: `Hifi` palette, `Marquee` (dot-step scrolling text), `MetalBtn`, `MetalKey` (LED keys), `SegBar` (seek), `Knob` (volume). Fonts are imported here. |
| `ui/widgets.slint` | Classic-Spotify widgets: `Pal`, `Bevel`, `RoundBtn`, `LedToggle`, `Field`, `PlasticButton` (the glowing UPDATE)... |
| `src/update.rs` / `src/fx.rs` | Update check + self-install from GitHub releases / the button's press and release sounds. |
| `packaging/make_icon.py` | Generates the app icon (all sizes + .ico + packaging/icons + ui/icons/app*.png). |
| `packaging/make_square_dots.py` | Builds `ui/fonts/GloveboxDots-Square.ttf`: Doto Bold with square dots, plus every other script from bitmap fonts. |
| `README.md` / `docs/GUIDE.md` | Short GitHub front page (screenshot at `docs/screenshot.png`) / the full manual |
| `build-macos.sh` | Builds Glovebox.app (iconset via sips/iconutil, ad-hoc codesign) into ~/Applications. |
| `.github/workflows/build.yml` | CI builds for all three OSes. |

## Where we are (handoff, 2026-12-15)

- **Released:** 0.6.17 is committed and pushed to `main` (2026-12-30); the owner creates the
  release/tag in GitHub's UI. Repo is public.
  Next version: wait for his say-so; ask before committing.
- **0.6.17:** the app icon had white corners in the Windows taskbar
  (owner). Exact icon sizes from the .exe there, and small sizes drawn separately everywhere.
  See "Icon" below.
- **0.6.16** (never on its own, went out with 0.6.17): the display draws every script in square dots (owner: "フィジー"
  came out in a smooth system font). See "Display font" below.
- **0.6.15:** the title bar's minimise button did nothing on Windows (owner)
  and Linux X11. See "Title bar row" below for why; it now goes through `minimize-window` in Rust.
- **0.6.14:** the "OPEN SPOTIFY →" text is gone from list headers and
  full screen: everywhere it's the logo (or the word "Spotify") + box-and-arrow, one link.
- **0.6.13** (was previewed as 0.6.12-preview…preview4):
  - **Following other devices** (owner: "play on my iPhone and Glovebox doesn't notice"): while
    output is Soloist and Soloist isn't the active device, `poll` → `watch_elsewhere` reads
    `/me/player` (every 3 s while something plays, 12 s while quiet; right away after Soloist's
    `device_changed` inactive). Another device playing → `output = Remote`, `following = true`
    (not saved to cfg). Back to Soloist when that device is gone (204), when the player state names
    Soloist's device, when Soloist reports it was picked (`picked_here` in `on_soloist`), or on any
    `pick_device`. While following a paused device the poll slows to 6 s.
  - **Picked on the phone after a restart:** Soloist's song reports during `resume_pending` are kept
    in `solo_track`; once it really plays (`State` playing / `Status` playing), `taken_over()` drops
    the restore and the kept song is followed, so Pause/Play control Soloist instead of starting the
    restored song. A remote that really plays also ends the restore (`sync_remote`).
  - **SOURCE menu** replaces the "Play on" dialog (owner picked design B from a canvas mockup):
    `SourceMenu` in app.slint, a faceplate with screws and the device list on VFD glass (Glovebox
    Dots, ▸ on the output, waves on Spotify's active device, ghost dots for restricted ones, short
    tags from `device_tag`, names upper-cased in Rust). `source-open` (Rust: `open_devices`,
    `pick_device`, Escape); it points at whichever SOURCE key is on screen (`KeyBank.src-cx`,
    `keys-top`, read through `absolute-position`; full screen uses `fs-kb`), sits above all the
    keys (compact's 2x2 too) and latches SOURCE. A click outside or on SOURCE closes it.
    Opening, the SOURCE key "jumps off" and grows into the menu: `src-anim.t` (states with
    `in`/`out` animations: 320 ms with a little overshoot, 220 ms back) drives `SourceMenu.t`; the
    plate's rectangle morphs from the key's (`key-x`/`key-y` from `KeyBank.src-top`) to the menu's,
    light brushed metal turning into the faceplate, and the contents are scaled into it
    (`transform-scale-x/y`) and fade in. Femtovg (macOS, most Linux) scales; the software renderer
    ignores the scale, so there the plate just uncovers the contents. Checked with
    `SLINT_BACKEND=winit-femtovg LIBGL_ALWAYS_SOFTWARE=1` in Xvfb (`/tmp/follow_gl.sh`,
    `/tmp/capanim.sh` grabs frames). Two shadows (wide soft + tight dark). The glass has the
    display's bezel and inner shadow; its reflection was tried and removed (owner: didn't fit).
  - **Switching to this computer restarted the song** (owner: Glovebox → iPhone keeps the time,
    iPhone → Glovebox started over). Not reproducible with the fakes (Glovebox sends Spotify's
    transfer); the fix is a guard: `handover` (song, position, time) is set when SOURCE moves
    playback to Soloist and when the phone picks Glovebox while following it. Soloist's first
    position report for that song within 12 s (`check_handover`): more than 3 s short of where
    it was → `seek` there, logged ("Soloist started the song from … seeking to …"). Ask for that
    log line if it still happens.
  - **Compact cover drags the window** (`WindowMoveArea` around the double-click TouchArea).
  - **Bar too long with long artist names:** the hidden measuring texts in `Vfd` (`am`, `sm`) gave
    the display their own width as its minimum (a hidden child's min-width still counts, even with
    `width: 0px`), pushing the keys out of a compact window. They have `min-width: 0px` now, and
    `Marquee` too. Don't give them `max-width: 0px`: that collapses the whole display.
  - Tests: `/tmp/follow_test.sh` (mock API `/me/player` reads `/tmp/mock/player.json`; fake Soloist
    `soloist.follow` waits for `/tmp/fakesolo/pick`, `FAKE_SOLO_NOSTATE=1` sends only song + status).
- **0.6.12:** the update popup waits until the release has this system's file; Help → Check
  for Updates… (also offers a skipped version); About names Glovebox's version in its text.
- **CI note:** the release job `needs` all three builds, so a queued macOS runner (GitHub runs
  short of them; it happened for 0.6.1 and 0.6.11) holds back every file of a release. The
  owner can build the Mac zip himself (`./build-macos.sh`, then
  `ditto -c -k --keepParent Glovebox.app Glovebox-macos-arm64.zip`) and upload it. Offered:
  let each build attach its own file; not done unless he asks.
- **0.6.11:** compact mode keeps its shape when resized (`snap_compact_size`, own
  `cfg.compact_side`); the default compact size is the minimum (`compact-min`); startup opens
  the last list you opened when the last song has no list (`cfg.last_view`).
- **0.6.10:** tall views no longer push the player bar out of the window (compact mode and short
  windows); window minimum width 940 (the playlist header's right column was cut at 900);
  minimise / un-minimise both in the Spotify bar by the cover; search rows (Artists, Albums,
  Playlists) fold with an arrow by their title (`Shelf.collapsible`, `fold-*`, session only);
  About shows Glovebox's version.
- **0.6.9** holds:
  - LED toggles: LED bottom-left, no "stays pressed"; SOURCE key pulses a green LED when another
    device plays; wi-fi "streaming waves" before the clock; the display's text runs up to the
    clock block; the device name is hidden in compact mode.
  - Device switching uses Spotify's transfer (keeps the position).
  - Box-and-arrow icon after the Spotify logo; the restart fix (in 0.6.8 already).
  - **Connect mode** (see "Design decisions" below), tested only against the fake Soloist.
- **Connect-mode fixes after the owner's report (in 0.6.9):**
  - Covers: `entity_track` now finds any picture in the entity (`find_images`: any object
    with an http `url`/`uri`, or `spotify:image:<id>` → i.scdn.co; widest ≤1000 px for the big
    cover). The first 6 song reports of each run are saved raw to `soloist-messages.log`
    (next to glovebox.log), so the real JSON shape can be checked. **Real Soloist:** confirmed working on the owner's Mac.
  - Ping-pong (iPhone ↔ Mac): in Connect mode, OS media play/toggle/next/prev (keyboard,
    AirPods, Now Playing) are ignored while Soloist isn't the active device (`on_os`, logged).
    Advice given: AirPods "Connect to This Mac: When Last Connected to This Mac".
  - Strictly receiving: streaming waves always in Connect mode, the GLOVEBOX label left out
    (the waves say it). SOURCE's slot is covered by a `BlankPlate` (dark blued steel, two
    slotted screws, stereo.slint) in the same 2x2 block, so you can tell a key is missing.
  - Artist: Soloist's `creators[]` are envelopes (`{ "entity": { uri, decorations } }`, per
    Spotify's WebSocket API docs); `entity_track` reads them (and `artist_id`).
  - Display: artist only at the default size; the album shows once the window is ≥ 680 px wide.
  - Diagonal scaling: min size = the default (620 + row + 86). After a resize settles (350 ms,
    `SNAP` timer from the winit Resized event), `snap_compact_size` eases the window back to
    cover + stereo proportions, following whichever edge moved; the side is saved
    (`cfg.connect_side`) and used at startup and when entering Connect mode.
    A live lock during the drag (macOS `windowWillResize:toSize:`, Windows WM_SIZING, X11 aspect
    hints) was built and then reverted on the owner's request: on his Mac it jumped between
    sizes while dragging. Keep the snap-after-release unless he asks again.
  - Waves: the owner reported none on his Mac; they show with the fake Soloist (1x and 2x).
    Unresolved: ask for soloist-messages.log / a screenshot (they're ghost-coloured when
    `playing` is false, so a wrong playing state would hide them).
  - Closing the Spotify app keeps Glovebox playing: normal Connect behaviour (told the owner).

## Spotify constraints (important, they explain odd-looking code)

- Personal Client IDs are in **Development Mode**. Since Feb/Mar 2026 Spotify:
  - caps search at **limit=10** per request, which is why search and artist songs load
    10 at a time with infinite scroll;
  - renamed playlist `tracks` to `items`;
  - lists items **only for playlists you own**. Other people's playlists are played as a
    context (`context_only`), and next/prev then skip on the device;
  - removed artist top-tracks, several-albums/artists, new releases and markets;
  - moved save/remove to `/me/library`.
- **Artist page** = `GET /artists/{id}` + `GET /artists/{id}/albums` (10 per page) + songs
  from searching `artist:"Name"` filtered to tracks crediting that artist id. Not
  popularity-ordered (top tracks are gone).
- Audio plays through **Soloist**:
  - Glovebox runs it as `soloist --device-name "Glovebox (host)" --api-key KEY --ws 127.0.0.1:0 ...`.
  - Pairing is via the Spotify app on the same network.
  - Exit code 10 = build expired, so Glovebox re-downloads it.
  - Never redistribute Soloist binaries; always download them from Spotify's CDN.
- Glovebox never sees the audio samples, so there is **no real spectrum analyser**
  possible. Spotify's audio-analysis API is gone too. Don't add a fake one.
- Config: `~/.config/glovebox/config.json` (mode 0600) holds the client_id, refresh token,
  volume, art mode, output device and Soloist key. Never commit or ship secrets.

## Design decisions to keep

- **Title bar row (all systems):** Glovebox draws its own top row (`has-row`, `row-h`).
  - Windows/Linux (`custom-frame`): the window is frameless (`no-frame`,
    `resize-border-width`); one 30 px row: app icon, File/Edit/View/Playback/Help, then on the
    right `Divider` | the view buttons (full screen, compact) |
    `Divider` | minimise / maximise / close (close turns red on hover).
  - macOS (`mac-titlebar`): a transparent system title bar with full-size content
    (`BackendSelector` + winit attributes hook, macOS only); our 28 px row sits under it with the
    view buttons on the right, the traffic lights stay native on the left, the menus stay in the
    global menu bar. Can't be run in the cloud workspace: `GLOVEBOX_TEST_MAC_ROW=1` shows the
    macOS row's layout on Linux (plus Slint's in-window menu bar, which macOS doesn't have).
  - The cover's minimise / un-minimise button is **not** in the row (owner's choice): it sits in
    the "Spotify" attribution bar above the sidebar cover (to-bar while docked, to-sidebar while
    minimised). A hover overlay on the bar's small cover was tried and reverted: no overlays on
    the art. Clicking the small cover opens full screen.
  - Compact mode adds Spotify's logo to the row, before the view buttons (`Divider` between).
    In normal mode the logo stays in the thin bar above the sidebar cover (it must sit next
    to the art). With `GLOVEBOX_SYSTEM_TITLEBAR=1` there's no row, and the buttons go back
    into those bars.
  - `WindowMoveArea` moves the window; a double-click maximises. The menus are
    **ContextMenuArea copies of the MenuBar**: change both together. The MenuBar stays (native
    on macOS; `visible: false` elsewhere). Everything else starts below `frame-h`.
  - Windows gets the system shadow via `set_undecorated_shadow`. Linux:
    `set_xdg_app_id("glovebox")` lets the dock match the window to glovebox.desktop and its icon.
  - **Minimise** calls winit directly (`minimize-window` → `set_minimized(true)`). Don't go back to
    `root.minimized = true`: Slint 1.19 applies that property a moment later, and its redraw check
    (`is_minimized_on_screen`, runs while anything animates) resets it to false before then, so
    the click is lost.
  - `Divider` is the separator (the widgets' `Groove` is a slider: don't mix them up).
- **Dialogs and the login card:** 12 px corners, matching macOS window corners. Dialogs
  animate both ways: in, they fade in and settle 16 px up; out, the same backwards.
  `dialog` is which one is open; `dlg-kind` keeps the closing one on screen (a Timer clears
  it after 230 ms), so the dialog's contents read `dlg-kind`, never `dialog`. While closing,
  a TouchArea on top swallows clicks.
- **Pressed buttons (`Bevel`):** sunk in: one even tone, no hard dark top line, and a soft
  *inward* shadow from all four edges (strongest at the top), fading in over 140 ms. Slint
  has no inset shadow, so it's four gradient strips clipped to the face. Unpressed keeps
  the dark bottom edge (drop shadow), so it looks raised; pressed drops it.
- **Compact mode** (`compact`, the "compact" button in the title bar row; View → Compact
  Mode): the cover above the stereo, nothing else.
  - The window is 620 px wide: title bar row + square cover + 86 px bar (`compact_size()`).
    It's as narrow as the stereo goes with a readable display.
  - `compact-t` (320 ms) drives the bar's morph: `Transport` (prev above next, play beside)
    and `KeyBank` (2x2 keys, knob, labels fade) take `compact: float` and place their parts
    by interpolating between the row and compact positions. At 0 they're pixel-identical
    to the old layouts (checked by diffing screenshots). The transport's cover glow spreads
    over the whole bar. The small cover in the bar is hidden in compact.
  - The sidebar + main area sit in a wrapper (`mid`) with `min-height: 0` and `clip`: before, a
    tall view (search shelves, a wrapped header) pushed the player bar out of the window, in
    compact mode (the full layout showed between the cover and the bar; owner's Mac, 0.6.9) and
    in a short normal window. Now the main area is clipped at the bottom instead.
  - Resizing keeps the shape, like Connect mode: `snap_compact_size` (350 ms after the last
    Resized event) eases the window back to cover + stereo, following the edge that moved, never
    below 620. Compact remembers its own size (`cfg.compact_side`; Connect keeps `connect_side`).
  - The default compact size is also the window's minimum (owner's wish), in Connect mode and,
    once the shrink animation is done, in compact mode (`compact-min`, set in `toggle_compact`'s
    done callback and at a compact startup; cleared when leaving). `small-min` (360) only covers
    the animation.
    Before this (0.6.10 and earlier) the normal compact mode letterboxed with dark side bars on
    every system; only Connect mode snapped.
  - Rust (`toggle_compact`) animates the window size in step (`animate_window`, 15 ms ticks,
    cubic ease) and lowers the window's minimum (`small-min`) until it's back. It leaves full
    screen / maximized first, remembers the normal size (`cfg.normal_size`) and restores
    maximized on the way back. `cfg.compact` survives restarts.
- **Full screen on Windows/Linux** (own title bar): the window first animates to the monitor's
  rectangle, then goes full screen; leaving, it animates back (`fullscreen`, `pre_full`).
  The title bar slides up out of view (`frame-h` animates). macOS keeps its native animation.
- **Updates** (`src/update.rs`, the "update" dialog, `PlasticButton` in widgets.slint):
  - 4 s after start, one request to GitHub's `releases/latest` (`GLOVEBOX_UPDATE_API`
    overrides the base, `GLOVEBOX_NO_UPDATE_CHECK` turns it off). A 404 (no release, or the
    repo is private) is silent. Newer than `CARGO_PKG_VERSION` and not `cfg.skip_version`
    → the popup ("What's new" shows the release notes, "Skip this version").
    The popup waits until the release has this system's file (`asset_for`): a release is
    published before CI has built and attached its files, and offering it then ended in
    "couldn't update" (owner, 0.6.11). Until the file is there it logs and checks again every
    10 min.
  - Help → Check for Updates… (`check-updates`, `check_update(true)`): ignores `skip_version`,
    and says what it found in the status toast (up to date / still being built / error). Both
    menus (MenuBar and its ContextMenuArea copy) have it. The About dialog's text starts with
    "Glovebox <version>" (`update-current`, set at startup); AboutSlint shows Slint's own.
  - UPDATE downloads this system's file and swaps it in (`update::kind`): Linux tarball /
    loose binary → rename over the running exe; .deb in /usr → `pkexec apt-get install`;
    Windows → rename the running .exe to `.old.exe` (deleted next start), copy the new one;
    macOS → unzip with `ditto`, move the old .app aside, `ditto` the new one in. RESTART quits,
    and `main` starts the new copy after shutdown (`RESTART`, `update::relaunch`). On failure
    the button says DOWNLOAD and opens the release page.
  - The button: see-through plastic with a coarse grid, lit from inside. Light blue for
    UPDATE, breathing on/off (1.3 s) while "Installing...", fading to light green for RESTART.
    Its light spills onto the UI (two big drop shadows); pressing sinks the cap 3 px and pulls
    the spill back. Sounds (`src/fx.rs`): `ui/sounds/press.wav` on press, `release.wav` on
    release, cut from the owner's recording of a real button; played with PlaySound
    (Windows), afplay (macOS), pw-play / paplay / aplay (Linux).
  - The release asset names the updater looks for are the ones CI's release job makes:
    `glovebox-linux-<arch>.tar.gz`, `glovebox_*_amd64.deb`, `Glovebox-macos-*.zip`, `*.exe`.
  - Test with a mock server (`/tmp/mockrel/server.py` in the cloud workspace, port 9998) and a
    copy of the binary somewhere writable, since UPDATE replaces the running file.
- **Connect mode** (`connect`, `cfg.connect_mode`; "Connect Only" on the setup card): Glovebox is
  only a Spotify Connect speaker. No login and **no Web API calls at all** (`api` is None):
  - Soloist does everything: its events give the song, artist, album and cover (covers come
    from Spotify's image server via `image_client()`, no API); play/pause, next/prev, seek,
    volume and shuffle go to Soloist's own commands. LIKE, REPEAT and SOURCE are disabled
    (`KeyBank.connect`), so are View → Compact and Playback → Play On… / Repeat.
  - Always compact. The cover area shows the setup until Soloist is paired (key → working →
    pair, the same `soloist-stage`s as the Soloist dialog), and a "Ready, choose <device>"
    panel while nothing plays. `follow_uri` adopts whatever Soloist reports.
  - The title bar row shows Spotify's logo and a red "x Connect" (`ConnectPill`) instead of
    the view buttons; it (or File → Leave Connect Mode) stops Soloist and goes back to the
    start screen at the normal size. The key and pairing are kept.
  - `cfg.connect_mode` is saved once Soloist is ready, so the next start goes straight in.
    `cfg.compact` stays the normal mode's own choice.
  - File → Spotify Client ID… / Spotify Soloist Key… change the keys any time (a new Client ID
    logs you out). A normal Log Out keeps the Soloist key (it forgets the pairing).
  - Test: `/tmp/connect_run.sh fresh|keep` with the fake Soloist (`FAKE_SOLO_UNPAIRED=1`,
    `FAKE_SOLO_NOTRACK=1` show the pairing / ready screens).
- **Selection:** a click on empty space anywhere (a background TouchArea, the sidebar's empty
  space, the list below the last song) or on a sidebar item clears it. Buttons and menus keep
  it, since they act on it.

- **Main area left edge = 12 px** from the sidebar border for everything: header cover,
  selection-toolbar buttons, search shelves, column header's star, row stars. Song titles
  sit after the 12 px star column (+12 spacing), and "Track" lines up with them.
  - Earlier mistake: aligning everything to the titles kept pushing the page right
    (24 → 36 px). Don't repeat it.
  - The star glyph has 3 px of air in its box, so it uses `x: -3px`; the speaker uses
    `x: -1px`.
- **Player bar keys** (LIKE, SHUFFLE, REPEAT, SOURCE) and the volume knob each get a
  fixed 60 px column, so they are equally spaced. Every key has an LED; none stays pressed
  in. SOURCE's LED is green and breathes (`pulse`, 0.5 s on / 0.5 s off) while another device plays.
- **LED toggles** (`LedToggle`, e.g. Public): the LED sits in the bottom-left corner and shows
  "on"; the button itself only sinks while it's clicked.
- **Streaming waves** in the display (`Vfd.streaming`, another device playing): a wi-fi style
  icon before the time; while playing it steps 1 → 2 → 3 bars every 0.5 s (unlit bars in the
  ghost colour).
- **Display layout:** the clock block (waves + time, and TR SHUF RPT under it) sits on the
  right and is only as wide as it needs (`top-w`, `bot-w`); the song line runs up to the
  waves/clock and the artist/album line and seek bar up to TR SHUF RPT. In compact mode the device name is
  left out of the bar's display (the waves say it), so artist and album have room.
- **Display (VFD)**:
  - The title line is `▸` + Marquee(20px).
  - The artist/album line (15px) is **flush left** (no indent), in line with the progress
    bar. This is the original, preferred alignment.
  - The time is DSEG7 seven-segment with ghost segments.
  - The TR/SHUF/RPT labels use the dot font.
- **Display font**:
  - "Glovebox Dots" is Doto Bold with every round dot replaced by a 66-unit square on its
    100-unit grid (`make_square_dots.py`, `SIDE`).
  - Wanted: **square dots, clearly separated, bright**. Round or merged dots read
    as a normal font, and he dislikes that.
  - **Other scripts** are in the same font file, so nothing falls back to a smooth system font:
    Doto only has basic Latin. `make_square_dots.py` turns bitmap fonts into square dots on Doto's
    grid, one dot per pixel: Fusion Pixel 10px (kana, kanji, hangul, Cyrillic, Greek, Latin
    Extended), 12px (rarer kanji), GNU Unifont (Arabic, Thai, Indic, symbols, emoji...). 60,000
    characters, 7 MB; Doto's own glyphs are untouched. Its docstring says where to get the sources.
  - Kanji are the Japanese shapes. Conjuncts in Indic scripts and Khmer aren't joined (Unifont has
    no such glyphs): they show as separate letters with the joining sign.
  - The font has Arabic joining (`init`/`medi`/`fina`/`rlig`) and centres Indic marks (`mark`).
  - Unifont's letters are up to 14 dots above the baseline, the line has 9. `Marquee` lets them
    reach outside the line, and the title moves down two dots for the tall scripts (`tall_text` in
    main.rs, `Marquee.drop`), or the glass would cut their accents.
  - The test `display_font_covers_scripts` fails if the font is rebuilt without the other scripts.
- **Marquee** scrolls in whole-dot steps (`pitch = font-size/10`, `step-ms` 70). Dots
  switch columns like a real LED/VFD matrix rather than gliding. The repeat gap is 24 dots.
- **Palette**: `Hifi.lit #7afbe2`, `lit-soft #5fe9d0` (brightened on request).
- **Shared stereo parts** (`ui/stereo.slint`): `Vfd` (display), `Transport`, `KeyBank`
  (keys + knob), `Screw`. The player bar and the full-screen view use the very same parts.
  Full screen shows one "head unit" under the cover: a faceplate with the display on top, a
  groove, then transport on the left and keys + knob on the right, with screws in the corners.
- **Cover art**:
  - Docked with the player: sidebar / mini (in the bar) / full screen.
  - Minimising morphs the big cover straight down into the bar.
  - Full screen is a carousel with the previous and next covers faded at the sides; the
    covers slide on track change.
- **Artist pictures** are cut to circles in Rust (`round_image`, image key `round:<url>`),
  because the software renderer doesn't clip images to rounded rectangles.
- **Icon**: a brushed-metal macOS squircle, then a glossy black bezel, then convex glass
  with a dot-matrix play triangle.
  - Ghostty's icon is the reference.
  - Bezel and screen are *scaled copies* of the outer superellipse (n=5): body 824 on the
    1024 grid, metal 54, bezel 34. That keeps the inner corners proportional; inset
    outlines looked too tight.
  - It took many iterations; change it only if asked.
  - 16-64 px are drawn separately (`small()` in make_icon.py) with the rings on whole pixels.
    Plain shrinking fades the ring's straight sides and leaves its corners looking white.
  - Windows: `set_windows_icon` loads the 16/32 px icons (times the display scale) from the .exe.
    Slint's `icon` hands Windows one 256 px picture, which the taskbar shrinks by skipping
    pixels, so `native-icon` turns that off there.
  - The top row picks `ui/icons/app-<px>.png` by display scale; Linux installs
    `packaging/icons/*` into hicolor; macOS uses them in the .icns.

## Staying under Spotify's request limits (important)

Development-mode apps have unpublished request quotas. Too many requests → 429 with long
Retry-After waits, and then *everything* fails (empty sidebar, empty lists). So:

- **No preloading at all (by design):** only the open list loads. Long
  lists load 50 at a time, and the next 50 only once you've scrolled past the middle of
  what's loaded (`want-more`, rows are 24px).
- **Playing a partly loaded list:** `ctx_src` remembers where the rest comes from;
  `ensure_ctx_ahead` (from `refresh_now`) fetches the next 50 into the play order when
  within 5 songs of the end.
- **Revalidating a cached playlist** costs one request: if its `snapshot_id` is unchanged,
  no songs are fetched (`View.snapshot`).
- **Liked checks** (`/me/library/contains`) only ask about songs not seen this session
  (`star_known`).
- **429 handling:** a long Retry-After sets `cool_until`. Calls fail fast with a clear message
  until then, instead of hammering.
- **Startup:** profile + playlists retry automatically (`load_profile`: 5/15/30/60 s, or
  longer if Spotify asked). After recovering, the list on screen reloads if it had failed.
- **The log:** status messages are appended to `glovebox.log` in the data folder
  (macOS: `~/Library/Application Support/glovebox/`). Ask the owner for it when something
  fails.
- **Switching device while playing** (`pick_device` → `transfer_playing`): uses Spotify's
  transfer (`PUT /me/player`, play) so the session moves with its position and following
  songs, like Spotify's own device picker. Re-sending the songs with `position_ms` made the
  desktop app start from the beginning. Only falls back to `remote_play(pos)` if transfer fails.
- **Remote output** polls `/me/player` every 1.5 s. Keep it that way only while playing on
  a Connect device.
- **Watching for other devices** (Soloist idle): `/me/player` every 3 s while something plays
  elsewhere, every 12 s while nothing does; following a paused device: every 6 s.

## Loading speed

- Every list you leave is kept in `cache` (by navigation key). Opening it again shows the
  cached copy at once (`View.cached`). The fresh copy loads behind it, and `merge_tracks`
  only swaps the songs if they changed.
- Lists you've opened are cached; nothing is loaded in the background.
- All paged lists (playlists, Liked, search, artist) load their next page past the middle of
  the loaded rows ("Loading more…" bottom right).
- Profile picture: `/me` images → `avatar_url`, shown top right. If there is none, the
  initial of the name is shown instead.

## Play queue and playlist pictures

- **Queue:**
  - Queued songs are put into `order` right after the current song, and their ctx indices are
    in `queued`. Next/prev, the device window, the cover row and the display all just work.
  - `build_order` keeps the pending queue after the current song, and never replays queued
    songs that have already played.
  - `play_view_from` carries the pending queue into the new list.
  - When playing on a Connect device, queued songs also go to the device's own queue
    (`api.queue`). Songs removed after that go into `skipped_uris`, and `follow_uri` skips
    them on the device.
  - Row menus call `row-menu-select(i)` first: a right-click doesn't select the row by itself.
- **Pictures:** `choose_cover` → rfd's system file picker (`GLOVEBOX_TEST_PICTURE` skips it,
  for tests) → `prepare_cover` (centred square, ≤640px JPEG, ≤256 KB base64; there's a unit
  test) → shown at once as `local:N` → `api.upload_cover` (scope `ugc-image-upload`,
  SCOPES_VERSION 3).
  - The hover "Choose Picture…" on your own playlist's header cover is a deliberate
    overlay on artwork: it's an editing control for the user's own playlist, not playback.
    (The hover darkening on the player bar's small cover was reverted.)

## Spotify attribution (design guidelines)

- **Logo:** Spotify's full logo, white on dark, at least 70px wide, never on artwork, next to
  Spotify content, with a small box-and-arrow after it; both are the link (`SpotifyLink`).
  The guidelines' wording is "OPEN SPOTIFY", but the owner wanted that text gone (0.6.14), so
  don't bring it back. Where:
  - the sidebar's attribution bar (always shown with a song; it also holds the to-bar /
    to-sidebar / full-screen buttons, so nothing covers the art);
  - the top left of full screen;
  - list headers;
  - the row menu ("Open Spotify").
- **The logo file:** `ui/brand/spotify-logo.png|svg` is built in via a build.rs cfg. Until
  it's there, the word "Spotify" stands in. Never draw or recreate the logo: it must be the
  official file.
- **Artwork:** 4px corners (8px in full screen), and no cropping, fading or overlays. Artist
  pictures are square.
- **Full screen:** a row of covers (`fs-covers`, ±8 songs, centre `fs-center`). The UI
  draws the ones that fit, and clicking one calls `jump(k)`.
- **Links:** `open_spotify` tries the `spotify:` URI (the app), then open.spotify.com.

## Sorting, links, back/forward

- **Sorting:** column names in the list header sort the list (`sort_by_column`): asc, then desc,
  then the list's own order. While sorted, the own order is kept in `View.base`; new pages
  (`add_loaded`), removals and the cache all keep `base` in sync. Reordering is paused while
  sorted, and drops into a sorted playlist append at the end. Play follows the sorted order.
- **Links:** artist and album names in rows are links (`LinkText`). In the display (`Vfd`):
  - the song name opens the list it's playing from, scrolled to it (`reveal_uri` /
    `reveal-row`);
  - the artist part opens the artist, and the album part opens the album. Which part was
    clicked is worked out from hidden text measurements, plus the Marquee's `shift` while it
    scrolls.
- **Back/forward:**
  - mouse side buttons via `on_winit_window_event` (slint feature `unstable-winit-030`);
  - Alt+←/→ (Windows/Linux) and ⌘[ / ⌘] (macOS; Slint's `control` is ⌘ there).
- **The display's device label** shows GLOVEBOX for this computer (Soloist), or the Connect
  device's name.

## Search results stay

- Leaving a search snapshots the view into `last_search`. The sidebar's "Search Results"
  (`has-search`) stays until the next search.
- Clicking it (`select-view("search-results")`) or going back restores the snapshot
  without searching again. Only the search box (`fresh_search`) runs a new search.

## Remembering the last song

- `Config.last` (`LastPlayed`): the song (full `TrackInfo`, which is serde-enabled), the
  navigation key of the view it was played from (`ctx_key`; search keeps `search:<query>`)
  and the position.
- `remember_last()` runs from the 500 ms OS-sync timer. It saves at once when the song or
  its source changes, and every ~10 s while playing.
- At login, `restore_last()` shows the song paused at its position and navigates to that
  view. `try_restore()` (called from `refresh_tracks`) attaches the view's song list once it
  has loaded.
- The first Play after a restart (`resume_pending`) starts the song in its context at the
  saved position. Playlists you don't own play as a whole via `play_context_at` (context +
  offset + position).
- **The restart bug (fixed in 0.6.8, found with a fake Soloist):** when Soloist starts it
  reports *its own* remembered song (paused, often without the artist). `follow_uri` took
  that as "the device moved on" and replaced the restored song with a one-song context: no
  list (so next/prev did nothing) and no artist, and `remember_last` then saved that broken
  state, so it came back on every restart. Now:
  - while `resume_pending` (restored, Play not pressed yet), Soloist's `track_changed` and
    non-playing `playback_state`, and a non-playing remote state, are ignored;
  - `fill_details` fetches `/tracks/{id}` for any song missing its artist/album (also on
    restore, for configs saved by older builds) and updates ctx, `restore` and `cfg.last`;
  - `remember_last` doesn't save a song without its artist;
  - a saved song with no list (`view: ""`) attaches to the first list that opens if it's in it.
- **Where it starts when the last song has no list** (`view: ""`: the song was started from
  another device or by Soloist's autoplay, so `follow_uri` cleared `ctx_key`): the last list
  you *opened* (`cfg.last_view`, saved in `open()`: playlists, liked, album:/artist:, not
  search or the queue), else the first playlist you own. Before (0.6.10), always the first
  owned playlist, which looked like "always the same random playlist" to the owner.
- Test: `/tmp/mock/mock_spotify.py` (fake Web API, port 9999) + `/tmp/fakesolo/bin/soloist`
  (fake Soloist that reports a different paused song at startup), via `GLOVEBOX_API_BASE`,
  `GLOVEBOX_TOKEN_URL`, `GLOVEBOX_SOLOIST_DIR` (cloud workspace only; `/tmp/restore_test.sh`).

## Testing (in the cloud workspace)

- Virtual display (cloud workspace only):
  `Xvfb :98 -screen 0 2600x1700x24 &`, then
  `DISPLAY=:98 SLINT_BACKEND=winit-software SLINT_SCALE_FACTOR=2 ./target/release/glovebox`.
  2x shows what a Retina Mac sees. Use 1280x820 at 1x for layout checks.
- Click "Try Demo Mode" on the login screen (with xdotool), double-click a row to play.
- Typing needs `xdotool windowfocus --sync $W` and `xdotool type --window $W ...`.
- Grab the screen with `import -window root out.png`, then crop and zoom with PIL and look
  at it. Measure alignment by scanning pixel rows.
- Without a D-Bus session, souvlaki panics in its own thread. The app keeps running, so
  that is harmless in tests.
- **The Windows build under Wine:** `cargo build --release --target x86_64-pc-windows-gnu` (needs
  `mingw-w64`), then run it with Wine in Xvfb + openbox with the default renderer and
  `LIBGL_ALWAYS_SOFTWARE=1` (the software renderer finds no fonts there). Start Wine with a clean
  environment (`env -i`), and set `HKCU\Software\Wine\X11 Driver` `Decorated`=`N`, or the window
  manager's frame covers our title bar. Good for window behaviour; it isn't real Windows.
- Mock Web API / fake Soloist: see "The restart bug" above (env overrides `GLOVEBOX_API_BASE`,
  `GLOVEBOX_TOKEN_URL`, `GLOVEBOX_SOLOIST_DIR`, `GLOVEBOX_SOLOIST_URL`). They live in /tmp, so
  recreate them if they're gone.

## Build gotchas

- librespot was removed in 0.6.0 (Spotify refuses it the audio for many accounts, and it was the
  part of the app most at odds with Spotify's rules). Login is Glovebox's own PKCE flow in
  `Api::login`; audio is Soloist or a Connect device only. Don't bring librespot back.

- `.cargo/config.toml` silences the future-incompat warning about the `block` crate
  (a macOS dependency).
- Slint:
  - `color` and `col` clash with built-in properties (use `text-color`, `bar-w`), and so
    does `center` (an enum).
  - Use `content-x/y`, not the deprecated `viewport-*`.
  - Flickables need `max-width/height: 100000px`, or they cap the layout.
- Fonts are OFL and renamed ("Glovebox Dots", "Glovebox Segments", "Glovebox Label"); the
  licences are in `ui/fonts/`.

## Ideas not done yet

- An unlit "ghost" dot grid behind the display text would make dots visibly switch
  on and off. It needs the text's dot grid aligned exactly with a tiled background,
  which is tricky because of font ascent and vertical centring.
- Follow/save artists via `/me/library`: not wired up, because support is unverified.
- Soloist track events don't carry an artist id, so "Go to Artist" on such songs
  falls back to a search for the artist's name.
