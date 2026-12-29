@echo off
setlocal
set "MINGW=%LOCALAPPDATA%\comichut-tools\mingw64\bin"
if exist "%MINGW%\as.exe" set "PATH=%MINGW%;%PATH%"
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
cd /d "%~dp0"
rem Prefer the GNU toolchain when it is installed (original setup); otherwise use the default one (e.g. MSVC).
set "TOOLCHAIN="
rustup toolchain list 2>nul | findstr /b /c:"stable-x86_64-pc-windows-gnu" >nul && set "TOOLCHAIN=+stable-x86_64-pc-windows-gnu"
cargo %TOOLCHAIN% build --release
if errorlevel 1 exit /b 1
copy /y target\release\comichut.exe comichut.exe >nul 2>&1
if not errorlevel 1 (
  if exist comichut.new.exe del comichut.new.exe >nul 2>&1
  if exist comichut.latest.exe del comichut.latest.exe >nul 2>&1
  echo Built %~dp0comichut.exe
  exit /b 0
)
copy /y target\release\comichut.exe comichut.new.exe >nul 2>&1
if not errorlevel 1 (
  echo comichut.exe is currently running/locked; copied the new build to %~dp0comichut.new.exe
  exit /b 0
)
copy /y target\release\comichut.exe comichut.latest.exe >nul 2>&1
if not errorlevel 1 (
  echo comichut.exe and comichut.new.exe are currently running/locked; copied the new build to %~dp0comichut.latest.exe
  exit /b 0
)
echo comichut.exe, comichut.new.exe and comichut.latest.exe are all locked by running instances.
exit /b 1
