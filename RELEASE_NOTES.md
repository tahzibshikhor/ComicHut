# ComicHut Release Notes

## v80 (0.3.1) — Cross-Platform Source & External Player Polish

### Highlights
- **Always Open in External Player** — New toggle in **Settings** to launch streams directly into your external player (MPV/VLC) by default.
- **External Player Overlay & Controls** — When streaming externally, ComicHut displays a clean centered overlay (*"Playing on external player / Restore here?"*) with **Yes**, **Back**, **< Prev Episode**, and **Next Episode >** buttons.
- **MPV Episode Navigation Keybinds** — Press `Shift+N` / `>` for the next episode and `Shift+P` / `<` for the previous episode right from inside MPV.
- **Cross-Platform MPV Helper** — Switched the MPV Lua navigation script and signal file from hardcoded `/tmp/` paths to `std::env::temp_dir()` so it works natively on Linux, Windows, and macOS.
- **Movies/Series Continue Watching** — Added a horizontal **Continue Watching** row to the Movies/Series Home screen to jump right back into titles in progress.
- **Streamlined Startup** — Removed the startup Manga/Anime chooser popup and added **Movies/Series** to **Settings → Startup workspace** (`Last used`, `Manga`, `Anime`, `Movies/Series`).
- **Cross-Platform Build Files** — Added `.github/workflows/build-all.yml` (Linux, Windows, macOS `arm64` & `x86_64`), `build-windows-v80.bat`, and `build-macos.sh`.
- **Rebranding & Documentation** — Renamed the crate/binary package (`comichut`), scripts, internal references, and refreshed `README.md` and `RELEASE_NOTES.md` for ComicHut.

---

## v79 (0.3.1) — Artwork Quality & Stream Picker Fixes
- Restored wide hero banner images (`url_banner`) on Movies/Series Home.
- Upgraded Cinemeta `metahub` artwork URLs (`/small/` & `/medium/` → `/large/` for hero banners, `/small/` → `/medium/` for poster cards) with aspect-ratio-preserving cover cropping.
- Dynamically sized the **Streams & Quality** popup so longer labels (such as `MovieBox (Hindi/Tamil/Telugu dub) DASH`) display without clipping.
- Removed missing glyph (`▴`) from the stream quality trigger button.

---

## v78 (0.3.1) — Sidebar Isolation, Playback Headers & UI Icons
- Fixed **Movies/Series** and **Manga** sidebar items mixing when switching workspaces.
- Labeled the Movies/Series source clearly as `Stream Source: Cinemeta + MovieBox`.
- Added per-stream `User-Agent` and `Cookie` headers to both embedded `libmpv` and external MPV/VLC playback to fix buffering stalls.
- Replaced the native OS `ComboBox` workspace switcher with a custom dark dropdown and vector chevron.
- Replaced missing/tofu font glyphs (`▾`, `←`, `🔍`, `★`, `▶`, `✓`) with clean vector icons and standard text.

---

## v77 (0.3.1) — Movies/Series, Search History & Settings
- Added the **Movies/Series** workspace powered by **Cinemeta** + direct pure-Rust **MovieBox** streaming (zero API keys required).
- Added `All | Movies | Series` and `Popular | Top Rated` filters, Watchlist, and a **"Wrong video?"** match switcher.
- Added the sidebar dropdown switcher for **Manga**, **Anime**, and **Movies/Series**.
- Added per-section **Search History** (up to 10 recent queries per section) with per-item `×` delete and **Clear history**.
- Added **Default Stream Quality** (`best`, `1080p`, `720p`, `480p`, `360p`) and **Default Subtitle Language** (`en`, `es`, `fr`, `hi`, `bn`, `ja`, `off`) settings.
- Fixed the **Anime** hero card right-edge shadow cutoff using a smooth rounded-corner gradient mesh.
