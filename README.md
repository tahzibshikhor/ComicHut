# ComicHut Desktop

**ComicHut** is a fast, dark-themed Rust desktop application for reading **Manga**, watching **Anime**, and streaming **Movies & Series**—all from a single unified workspace with zero API keys required.

Built with `eframe`/`egui` and `libmpv` (plus optional external MPV/VLC playback), ComicHut combines a Tachiyomi/Mihon-compatible local and extension-based manga reader with built-in anime and movie/series streaming catalogs.

---

## Features

### Unified Workspace Switcher
- **Custom Dark Dropdown** in the sidebar to seamlessly switch between **Manga**, **Anime**, and **Movies/Series**.
- **Per-Section Search History** storing up to 10 deduplicated recent searches per section, with one-click item removal (`×`) and **Clear history**.
- **Startup Workspace Preference** in **Settings** (`Last used`, `Manga`, `Anime`, or `Movies/Series`)—no startup chooser popup.

### Manga
- Local archive reader supporting **CBZ, ZIP, CBR, RAR, 7Z, and TAR**.
- Chapter recognition, library management, reading history, updates, and download queue with resume support.
- Support for **Tachiyomi/Mihon APK/JAR extensions** (via the embedded Suwayomi-Server + AndroidCompat Java bridge) and **Rhai script extensions**.
- Built-in **Global Search**, pinned sources, and optional on-device comic translation support.

### Anime
- Dark streaming catalog with hero banner, genre/category browsing, episode lists, and watchlist/history tracking.
- Embedded **`libmpv`** video player with quality selector, subtitle/dub toggle, audio/subtitle controls, and smooth rounded-corner hero card styling.

### Movies/Series *(Zero API Keys)*
- Powered by **Cinemeta** (`https://v3-cinemeta.strem.io`) for catalogs, metadata, IMDb ratings, and episode lists—no API keys or local Stremio/Nuvio server required.
- Built-in pure-Rust **MovieBox** stream client with multi-host fallback, automatic `User-Agent`/`Cookie` headers, and audio dub/quality selection.
- **All | Movies | Series** and **Popular | Top Rated** filters, high-resolution hero banners and posters, **Watchlist**, **Continue Watching** row on Home, and a **"Wrong video?"** match switcher.

### Playback & External Player
- **Default Stream Quality** (`best`, `1080p`, `720p`, `480p`, `360p`) and **Default Subtitle Language** (`en`, `es`, `fr`, `hi`, `bn`, `ja`, `off`) in **Settings**.
- **Always open in external player** option in **Settings** to launch streams straight into MPV or VLC by default.
- **External Player Overlay** in ComicHut showing *Playing on external player / Restore here? [Yes]*, plus `Back`, `< Prev Episode`, and `Next Episode >` controls.
- **MPV Episode Navigation Keybinds** injected via a cross-platform Lua script: `Shift+N` / `>` for next episode and `Shift+P` / `<` for previous episode.

---

## App Data Locations

ComicHut stores settings, library data, watchlists, history, caches, and downloads in your user data directory:

- **Windows:** `%LOCALAPPDATA%\comichut`
- **Linux / Unix:** `$XDG_DATA_HOME/comichut` (defaults to `~/.local/share/comichut`)
- **macOS:** `~/.local/share/comichut` (or `$XDG_DATA_HOME/comichut` if set)

---

## Building from Source

### Prerequisites
- **Rust** (stable toolchain via [rustup.rs](https://rustup.rs))
- **System dependencies** for `dav1d` (`>= 1.3.0`), `libmpv`, and `pkg-config`

### Linux (Ubuntu / Debian)
```bash
sudo apt-get update
sudo apt-get install -y libdav1d-dev libmpv-dev pkg-config libgtk-3-dev libxcb-shape0-dev libxcb-xfixes0-dev
cargo build --release
./target/release/comichut
```

### Windows
Run the included script from the repository root:
```bat
build-windows-v80.bat
```
Or build manually:
```bat
cargo build --release
```
> **Tip:** Place `mpv-2.dll` or `libmpv-2.dll` next to `target\release\comichut.exe` for embedded playback, or install **MPV** / **VLC** for external playback.

### macOS (Apple Silicon & Intel)
Run the included script (automatically installs `dav1d`, `mpv`, and `pkg-config` via Homebrew if available):
```bash
chmod +x build-macos.sh
./build-macos.sh
./target/release/comichut
```

### Automated Builds via GitHub Actions
Push this repository to GitHub and run the **Build ComicHut v80 (Linux, Windows, macOS)** workflow (`.github/workflows/build-all.yml`). It automatically compiles native binaries for:
- `ubuntu-24.04` (Linux `x86_64`)
- `windows-latest` (Windows `x86_64`)
- `macos-14` (macOS Apple Silicon `arm64`)
- `macos-13` (macOS Intel `x86_64`)

---

## CLI Quick Reference

```bash
# Launch ComicHut GUI with an optional local manga library folder
comichut "/path/to/manga/library"

# Manage Rhai script extensions
comichut ext scripts install "examples/mangadex"

# Add a Tachiyomi/Mihon extension repo and install an extension
comichut ext repo add "https://github.com/keiyoushi/extensions/raw/repo/index.pb"
comichut ext install eu.kanade.tachiyomi.extension.all.mangadex
```

---

## License & Acknowledgments

ComicHut is licensed under the **Apache-2.0 License** (see `LICENSE` and `THIRD_PARTY_NOTICES.md`).
It builds on desktop Rust porting foundations from Mihon-inspired readers and integrates Cinemeta metadata, MovieBox streaming support, `eframe`/`egui`, `libmpv`, and Suwayomi-Server/AndroidCompat for extension compatibility.
