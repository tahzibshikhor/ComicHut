@echo off
setlocal
cd /d "%~dp0"
set "EXE=%~dp0comichut.exe"
if exist "%~dp0comichut.new.exe" set "EXE=%~dp0comichut.new.exe"
if exist "%~dp0comichut.latest.exe" set "EXE=%~dp0comichut.latest.exe"
if "%~1"=="" (
  start "" "%EXE%" "%~dp0library"
) else (
  start "" "%EXE%" "%~1"
)
