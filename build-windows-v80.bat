@echo off
echo === ComicHut v80 Windows Builder ===
where cargo >nul 2>nul
if errorlevel 1 (
  echo Rust not found. Install it from https://rustup.rs and re-run.
  pause
  exit /b 1
)
cargo build --release
if errorlevel 1 (
  echo Build failed. See errors above.
  pause
  exit /b 1
)
echo Built: target\release\comichut.exe
echo Tip: Place mpv-2.dll or libmpv-2.dll beside comichut.exe for embedded playback, or install MPV/VLC for external playback.
pause
