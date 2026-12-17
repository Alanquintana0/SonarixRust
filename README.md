# Soranix — Migración de Electron a Rust + Tauri v2

Migración completa del reproductor de escritorio **Soranix** (`v1.0.349`, originalmente basado en Electron `main.js` + `preload.js`) a una arquitectura **Rust + Tauri v2**, conservando toda la interfaz clásica (`frontend/`), skins `.wsz`, visualizador MilkDrop/Butterchurn WebGL, los 5 idiomas y los 9 modos de reproducción.

---

## Arquitectura del proyecto

```text
.
├── Cargo.toml                  # Workspace Rust (default-members = crates/soranix-core)
├── package.json                # Scripts de verificación (JS + Rust)
├── crates/soranix-core/        # Núcleo 100% Rust puro (sin dependencias C / OpenSSL / GTK)
│   ├── src/
│   │   ├── api_server.rs       # Servidor HTTP local 127.0.0.1:8889 (REST + seguridad Origin/Host/Bearer)
│   │   ├── audio_math.rs       # Solucionador EQ Winamp 10 bandas + balance/ducking
│   │   ├── config.rs           # Configuración GPU, tray e i18n
│   │   ├── discord_rpc.rs      # Discord Rich Presence IPC (Named Pipe Windows / Unix socket)
│   │   ├── downloads.rs        # Cola de descargas (yt-dlp + ffmpeg + SHA-256 + .m3u8)
│   │   ├── error.rs            # Errores tipados (CoreError / CoreResult)
│   │   ├── http_server.rs      # Servidor 127.0.0.1:8888 (estáticos, /lf, /lf-art, proxy CORS)
│   │   ├── lastfm.rs           # Scrobbling Last.fm (firma MD5)
│   │   ├── link_watch.rs       # Monitor de portapapeles y resolvedor de enlaces cortos
│   │   ├── local_music.rs      # Biblioteca local, caché incremental y file watcher (notify)
│   │   ├── local_tags.rs       # Parser binario sin dependencias (MP3 ID3v2, FLAC, WAV, M4A, OGG/Opus)
│   │   ├── lyrics.rs           # NetEase, Limusic y LRCLIB publish + PoW SHA-256 multihilo
│   │   ├── mcp.rs              # Servidor MCP JSON-RPC 2.0 stateless (2026-07-28 + legacy)
│   │   ├── models.rs           # Modelos compartidos y reordenamiento de playlists
│   │   ├── navidrome.rs        # Cliente Subsonic / Navidrome (auth MD5 + salt, OpenSubsonic lyrics)
│   │   ├── pandora.rs          # Cliente Pandora JSON + Blowfish-ECB + topGenres
│   │   ├── plex.rs             # Cliente Plex Media Server + PIN auth + secciones + timeline
│   │   ├── radio.rs            # Radio Browser + metadatos ICY StreamTitle
│   │   ├── skins_presets.rs    # Gestión segura de skins (.wsz/.zip), presets (.json) y startup sound
│   │   ├── soundcloud.rs       # API v2 SoundCloud, client_id, refresh JWT, DataDome delegate
│   │   ├── spotify_embed.rs    # Extractor de playlists públicas (__NEXT_DATA__)
│   │   ├── storage.rs          # Rutas, modo portable (portable.txt) y SecretLocker
│   │   ├── tunein.rs           # TuneIn OPML, browse recursivo, PLS/M3U y nowPlaying
│   │   ├── updater.rs          # Actualizador GitHub Releases con verificación SHA-256
│   │   └── yt_comments.rs      # InnerTube comentarios/respuestas/likes/suscripciones (SAPISIDHASH)
│   └── tests/                  # Pruebas unitarias y de integración con servidores mock
├── frontend/                   # UI clásica migrada + puente Tauri
│   ├── index.html              # Carga tauri-bridge.js antes del primer paint
│   ├── tauri-bridge.js         # Implementa window.desktop sobre Tauri v2 invoke/listen
│   └── injected/               # Scripts inyectados en WebViews (eval-rpc, eq-frame, ytm, spw)
├── src-tauri/                  # Shell de escritorio multiplataforma Tauri v2
│   ├── tauri.conf.json
│   ├── capabilities/default.json
│   └── src/
│       ├── lib.rs              # Arranque, single-instance, plugins y generate_handler!
│       ├── commands.rs         # 57 comandos #[tauri::command] con paridad 1:1
│       ├── windowing.rs        # Overlay transparente multimonitor, host taskbar, OSD, login OAuth
│       ├── webviews.rs         # WebViews ocultos (ytm, spw, scw) + puente eval RPC + EQ
│       ├── tray.rs             # Icono y menú contextual de bandeja
│       ├── shortcuts.rs        # Atajos globales (Ctrl+Alt+Espacio/Flechas)
│       ├── audio.rs            # Control WASAPI (Windows) y pactl/parec (Linux)
│       └── platform.rs         # DPAPI (Windows), protocolo spotify:, autostart y actualizador
└── test/                       # Pruebas Node.js para tauri-bridge y paridad de comandos
```

---

## Pruebas y verificación

### Ejecutar pruebas de `soranix-core` (Rust puro)
```bash
cargo test --manifest-path crates/soranix-core/Cargo.toml
cargo clippy --manifest-path crates/soranix-core/Cargo.toml --all-targets -- -D warnings
```

### Ejecutar pruebas de paridad del puente Tauri (`frontend` <-> `src-tauri`)
```bash
node --test "test/*.test.js"
```

---

## Compilar la aplicación de escritorio Tauri v2 (`src-tauri`)

### Windows
- Requiere Rust toolchain + MSVC Build Tools + WebView2 (incluido en Windows 10/11).
- ```bash
  cargo build --manifest-path src-tauri/Cargo.toml --release
  ```
- **Nota sobre Spotify Premium (DRM/Widevine):** WebView2 en Windows soporta Widevine DRM de forma nativa cuando el entorno del sistema lo habilita; en modo Spotify Free el audio se reproduce vía YouTube Music.

### Linux (Ubuntu / Debian)
Instala primero las dependencias de desarrollo del sistema para GTK3 / WebKitGTK / AppIndicator:
```bash
sudo apt update
sudo apt install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf pkg-config libssl-dev
cargo build --manifest-path src-tauri/Cargo.toml --release
```
- **Nota:** En Linux, WebKitGTK no incluye Widevine CDM propietario; para cuentas Spotify sin Widevine usa el modo Spotify Free integrado o cualquiera de los otros 8 servicios.

### macOS
- Requiere Xcode Command Line Tools (`xcode-select --install`).
- ```bash
  cargo build --manifest-path src-tauri/Cargo.toml --release
  ```
