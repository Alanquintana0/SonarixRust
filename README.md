# Soranix (Rust Native)

**A classic-style native desktop music player written in Rust for Spotify (Premium or Free), YouTube Music, SoundCloud, Pandora (USA), live internet radio, TuneIn stations and podcasts, your own Plex or Navidrome server, and your own local music files — for Linux, Windows, and macOS.**

Built with **Rust, GTK 3, Cairo, GStreamer, and `librespot`** — no Electron, no WebKit, and no JavaScript runtime. Includes six built-in Winamp [skins](crates/soranix-native/assets/skins/CREDITS.txt), dockable multi-window layout, 10-band equalizer, 17 Cairo visualizers, synced lyrics (LRCLIB + local `.lrc`), IRC-style song comments, mixed playlists across every service, Discord Rich Presence, Last.fm scrobbling, and a local HTTP/MCP API.

> Unofficial, fan-made Rust port of [Soranix](https://github.com/mixooo/Soranix). Not made, endorsed, or supported by Spotify, YouTube, SoundCloud, Plex, Pandora, Navidrome, Radio Browser, TuneIn, Discord, or Last.fm. All trademarks belong to their respective owners.

---

## One player, nine ways to listen

Pick a service when Soranix starts, or switch any time by clicking the logo in the bottom-right corner of the main player. Each service has its own accent color:

- **Spotify** (green) — **Free** or **Premium**:
  - **Spotify Free (no Premium, no Client ID):** signs in on `open.spotify.com` (automatic cookie capture via Chromium CDP or isolated Firefox login window, or manual `sp_dc` paste). Your library, Liked Songs, Saved Albums, playlists, and search come from Spotify, while audio plays through Soranix's YouTube Music pipeline.
  - **Spotify Premium (direct Spotify streaming):** uses OAuth PKCE token sign-in and streams 320 kbps audio directly from Spotify via **`librespot`** into GStreamer (with full EQ, balance, and visualizers), with Spotify Connect and MPRIS support.
- **YouTube Music** (red): Discover new music with cover cards, search (All / Songs / Videos / Albums / Artists / Playlists), direct seekable WebM/Opus audio playback (with `yt-dlp` fallback), optional 480p music video in Now Playing, local favorites and history. No account required.
- **SoundCloud** (orange): Discover cover cards, search, Likes, playlists, and live timed song comments. Optional sign-in with your `oauth_token`.
- **Radio** (mint green): tens of thousands of live internet radio stations from [Radio Browser](https://www.radio-browser.info/), with tabbed **Discover new music** cover cards (Top Voted, Most Played, Recently Played, Lo-Fi & Chill, Jazz, Rock, Pop, News & Talk) and local Favorite stations. No account required.
- **TuneIn** (teal): live stations and podcasts with **Discover new music**, **Browse TuneIn** (Trending, Local radio, Music, News & talk, Sports, By location, By language, Podcasts), and local Favorite stations. No account required.
- **Local player** (light blue): your own MP3, FLAC, M4A, OGG/Opus, and WAV files with tags, embedded/folder covers, `.lrc` lyrics, folder browsing, and sorting. No sign-in, no internet.
- **Navidrome** (violet): any Navidrome / Subsonic / OpenSubsonic server with Discover cover cards, All songs, Starred songs/albums/artists, playlists, cover art, lyrics, scrobbling, and private PEM CA certificate support.
- **Plex** (gold): your own Plex Media Server with Discover cover cards, Top rated songs/albums/artists, music library switching, playlists, and direct audio streaming.
- **Pandora** (blue, USA only): your Pandora stations, Shuffle (all stations), and Discover.
- **Mixed playlists:** combine tracks from any service (and local files) into a single playlist, color-coded by service.

---

## Downloads & Packaging

Release artifacts are written to `target/release/bundle/`:

| System | Artifact |
|---|---|
| Linux (x64) | `target/release/bundle/appimage/Soranix-Native_<version>_x86_64.AppImage` |
| Windows (x64 Installer) | `target/release/bundle/windows/Soranix-<version>-Windows-x64-Setup.exe` |
| Windows (x64 Portable) | `target/release/bundle/windows/Soranix-<version>-Windows-x64-Portable.exe` |
| macOS (Apple Silicon / Intel) | `target/release/bundle/macos/Soranix-<version>-macOS-<arch>.dmg` |

### Running the Linux AppImage

```bash
chmod +x Soranix-Native_<version>_x86_64.AppImage
./Soranix-Native_<version>_x86_64.AppImage
```

### Windows Installer & Portable EXE

- **Setup EXE:** installs per-user into `%LOCALAPPDATA%\Programs\Soranix` with Start Menu and Desktop shortcuts, GTK3, GStreamer, and all required DLLs bundled.
- **Portable EXE:** self-contained single executable that unpacks its runtime into a temporary directory and stores your settings in `Soranix Data` next to the `.exe` (`SORANIX_PORTABLE_DIR`).

---

## Features

### Player, windows, and skins
- **Classic 7-window layout:** Main Player, Up Next, Playlist Editor, Soranix Library, 10-band Equalizer, Visualizer, and Now Playing (with Cover Art / Video / Synced Lyrics / Comments).
- **Dockable & resizable windows:** drag the main player on X11 to move docked windows together; drag the transparent bottom-right grip on any panel to resize; double-click a title bar to shade/roll up; single taskbar entry for the window group.
- **Winamp `.wsz` skins:** drop any `.wsz` skin onto Soranix or pick from the Skins menu. Includes 6 built-in skins (`Classic`, `Classic Amber`, `Classic Cherry`, `Classic Emerald`, `Bento Classified`, `Nucleo NLog`), `region.txt` window transparency masks, auto-sampled theme palettes for skins without `gen.bmp`/`genex.bmp`, and a skin-reactive pixelated Soranix badge.
- **10-band Equalizer & 17 Visualizers:** GStreamer 10-band EQ with presets and per-song Auto-EQ; 17 native Cairo visualizer effects with optional synced lyrics and comments overlays.
- **Now Playing:** Cover Art, optional YouTube Music video (up to 480p), synced lyrics from LRCLIB or local `.lrc` files with 0.1s timing offset controls and 10 lyrics themes.
- **Integrations:** Discord Rich Presence, Last.fm scrobbling, system tray (Linux AppIndicator), global hotkeys (X11), call ducking (`pactl` on Linux), and a local HTTP/MCP API (`127.0.0.1:8889`).

### Keyboard shortcuts

| Action | Keys |
|---|---|
| Play / pause | `Space` |
| Classic transport | `Z` previous, `X` play, `C` pause, `V` stop, `B` next |
| Seek ±5 seconds | `←` / `→` |
| Volume ±5% | `↑` / `↓` (or mouse wheel over the player) |
| Shuffle / repeat | `S` / `R` |
| Open library | `L` (or click the **Eject `⏏`** button on the player) |
| Double size / Settings | `O A I D V` vertical buttons on the main player |

---

## Building from source (Rust)

### Prerequisites

- **Rust** (stable toolchain via [rustup](https://rustup.rs/))
- **C compiler** (`gcc` / `clang`) and **`pkg-config`**
- **GTK 3** development libraries (`gtk+-3.0`, `cairo`, `pango`, `gdk-pixbuf-2.0`)
- **GStreamer 1.0** development libraries and plugins (`base`, `good`, `bad`, `ugly` for MP3/AAC/Opus/FLAC/HLS playback)

#### Linux

- **Fedora:**
  ```bash
  sudo dnf install gcc pkg-config gtk3-devel gstreamer1-devel gstreamer1-plugins-base-devel \
      gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugins-ugly-free
  ```
- **Ubuntu / Debian:**
  ```bash
  sudo apt install build-essential pkg-config libgtk-3-dev libgstreamer1.0-dev \
      libgstreamer-plugins-base1.0-dev gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
      gstreamer1.0-plugins-ugly gstreamer1.0-libav
  ```
- **Arch Linux:**
  ```bash
  sudo pacman -S base-devel pkgconf gtk3 gstreamer gst-plugins-base gst-plugins-good \
      gst-plugins-bad gst-plugins-ugly
  ```

#### Windows (native build via MSYS2 UCRT64)

1. Install [MSYS2](https://www.msys2.org/) and open the **UCRT64** shell:
   ```bash
   pacman -S mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-pkgconf \
       mingw-w64-ucrt-x86_64-gtk3 mingw-w64-ucrt-x86_64-gstreamer \
       mingw-w64-ucrt-x86_64-gst-plugins-base mingw-w64-ucrt-x86_64-gst-plugins-good \
       mingw-w64-ucrt-x86_64-gst-plugins-bad mingw-w64-ucrt-x86_64-gst-plugins-ugly
   ```
2. Install Rust with the `x86_64-pc-windows-gnu` target:
   ```bash
   rustup target add x86_64-pc-windows-gnu
   ```

#### macOS (Apple Silicon & Intel via Homebrew)

```bash
brew install gtk+3 gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly pkg-config
```

---

### Run & test

From the repository root:

```bash
# Run Soranix directly
cargo run --locked -p soranix-native

# Run with local audio files queued from the CLI
cargo run --locked -p soranix-native -- track1.flac track2.mp3

# Build optimized release binary
cargo build --release --locked -p soranix-native

# Run unit tests
cargo test --locked -p soranix-core -p soranix-native
```

*(Ignored integration tests require a local private-CA Subsonic server or live internet access for `public_catalog`.)*

---

### Packaging scripts

Three ready-to-run build scripts are provided in [`scripts/`](scripts/):

```bash
# 1. Linux AppImage (builds release binary + packs AppImage + verifies SHA-256)
./scripts/build-appimage.sh

# 2. Windows x64 Setup EXE + Portable EXE (cross-compiles from Linux with MinGW + NSIS)
./scripts/build-windows.sh

# 3. macOS .app bundle + .dmg (run on macOS with Homebrew GTK3 & GStreamer)
./scripts/build-mac.sh
```

---

## Project layout

| Path | Description |
|---|---|
| `Cargo.toml` | Rust workspace manifest (`soranix-core` + `soranix-native`) |
| `crates/soranix-core/` | Shared async service clients (Navidrome, Plex, Radio Browser, TuneIn, SoundCloud, Pandora), local tag reader, HTTP media proxy, Discord RPC, Last.fm, and local API server |
| `crates/soranix-native/src/main.rs` | Entry point and Windows runtime/environment setup |
| `crates/soranix-native/src/desktop/mod.rs` | Core `App` and `Player` state, GStreamer bus handling, settings persistence (`settings.json`) |
| `crates/soranix-native/src/desktop/audio.rs` | GStreamer `playbin` pipeline, 10-band EQ, balance, spectrum analyzer, and `appsrc` PCM input for `librespot` |
| `crates/soranix-native/src/desktop/catalog.rs` | Spotify Free (`sp_dc` / Pathfinder) and Premium (OAuth PKCE / `librespot` / Connect) integration, YTM track matching |
| `crates/soranix-native/src/desktop/librespot_player.rs` | Native Spotify Premium 320 kbps streaming into GStreamer PCM |
| `crates/soranix-native/src/desktop/sp_browser.rs` | Automatic Spotify login capture via Chromium CDP or isolated Firefox profile |
| `crates/soranix-native/src/desktop/ytm.rs` | Direct YouTube Music catalog search, Discover shelves, VISIONOS stream resolution, caching, and prefetch |
| `crates/soranix-native/src/desktop/library.rs` | Soranix Library UI, per-service sidebars, tabbed Discover cover grids, search, and mixed playlists |
| `crates/soranix-native/src/desktop/skin.rs` | Winamp `.wsz` skin loader, `region.txt` transparency masks, auto-sampled palettes, pixelated Soranix badge |
| `crates/soranix-native/src/desktop/classic.rs` | Built-in Soranix Classic vector/bitmap skin renderer |
| `crates/soranix-native/src/desktop/ui.rs`, `resize.rs`, `dock.rs`, `group.rs` | Window layout, transparent resize grips, edge docking, taskbar grouping, transport controls |
| `crates/soranix-native/src/desktop/now.rs`, `lyrics.rs`, `comments.rs`, `visual.rs` | Now Playing panel, LRCLIB/local lyrics, YouTube/SoundCloud comments, and 17 Cairo visualizers |
| `crates/soranix-native/assets/` | Embedded built-in `.wsz` skins and app/badge icons |
| `scripts/` | Build & packaging scripts for Linux AppImage, Windows EXEs, and macOS DMG |

---

## Privacy

- All settings, playlists, and cached metadata stay on your machine (`~/.config/soranix-native/` on Linux, `%APPDATA%\soranix-native\` or `Soranix Data` in portable mode on Windows, `~/Library/Application Support/soranix-native/` on macOS). There is no Soranix server.
- Visualizers analyze audio locally inside GStreamer; nothing is recorded or transmitted.
- Local player reads only the folders and files you select.
- Lyrics (LRCLIB), Last.fm scrobbling, Discord Rich Presence, and optional `yt-dlp` fallback are only contacted when used.

---

## Credits

- Original Soranix project and design by [mixooo](https://github.com/mixooo/Soranix) and contributors.
- Rust ecosystem: [gtk-rs](https://gtk-rs.org/), [gstreamer-rs](https://gitlab.freedesktop.org/gstreamer/gstreamer-rs), [librespot](https://github.com/librespot-org/librespot), [reqwest](https://github.com/seanmonstar/reqwest), [tokio](https://tokio.rs/), [axum](https://github.com/tokio-rs/axum).
- Music & metadata services: [LRCLIB](https://lrclib.net), [Radio Browser](https://www.radio-browser.info/), [Last.fm API](https://www.last.fm/api), [yt-dlp](https://github.com/yt-dlp/yt-dlp).
- Built-in skins: Classic (four colors), Bento Classified by [Victhor](https://victhor.deviantart.com/), and Nucleo NLog — see [crates/soranix-native/assets/skins/CREDITS.txt](crates/soranix-native/assets/skins/CREDITS.txt).

## License

[MIT](LICENSE). This software is provided "as is", without warranty of any kind.
