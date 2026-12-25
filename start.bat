@echo off
rem RustBox launcher (Windows). All arguments are passed through to rustbox.exe.
cd /d "%~dp0"
set "EXE=bin\rustbox.exe"
if not exist "%EXE%" set "EXE=target\release\rustbox.exe"
if not exist "%EXE%" (
  echo [RustBox] binary not found. Build first: cargo build --release
  exit /b 1
)
"%EXE%" %*
