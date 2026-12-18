@echo off
REM Build the selectable Windows installer: Desktop, Web, CLI or All.
REM Can be run from anywhere; it changes to the repository root itself.
REM Output: dist\pbsgui_<version>-g<commit>.local.<timestamp>_x64-setup.exe
setlocal

REM Move to the repository root (the directory above this script).
cd /d "%~dp0.." || exit /b 1

REM Stamp the build with the short commit so installer + in-app are identifiable.
REM The "g" prefix keeps the version a valid semver pre-release for any hex SHA.
set SHORT=local
for /f %%i in ('git rev-parse --short HEAD 2^>nul') do set SHORT=%%i
set BASEVERSION=
for /f %%i in ('powershell -NoProfile -Command "(Get-Content -Raw src-tauri/tauri.conf.json | ConvertFrom-Json).version"') do set BASEVERSION=%%i
if not defined BASEVERSION exit /b 1
set BUILDSTAMP=
for /f %%i in ('powershell -NoProfile -Command "[DateTime]::UtcNow.ToString('yyyyMMddHHmmssfff')"') do set BUILDSTAMP=%%i
if not defined BUILDSTAMP exit /b 1
set PBSGUI_VERSION=%BASEVERSION%
set PBSGUI_INSTALLER_VERSION=%BASEVERSION%-g%SHORT%.local.%BUILDSTAMP%
set PBSGUI_BUILD=%PBSGUI_INSTALLER_VERSION%
echo {"version":"%BASEVERSION%"}>build-version.json

set RUSTFLAGS=%RUSTFLAGS% -C target-feature=+crt-static
cargo build --locked -p pbsgui-engine -p pbsgui-web -p pbsgui-cli --release || exit /b 1

if not exist src-tauri\binaries mkdir src-tauri\binaries
for %%b in (pbsgui-engine pbsgui-web pbsgui-config pbsgui-cli) do (
  copy /Y target\release\%%b.exe src-tauri\binaries\%%b-x86_64-pc-windows-msvc.exe || exit /b 1
)

REM engine-sidecar.conf.json adds the engine as a bundled sidecar (externalBin);
REM Export-WindowsInstaller adds the full commit/timestamp identity to the download.
call npm ci --prefix .github\tools --ignore-scripts || exit /b 1
call .github\tools\node_modules\.bin\tauri.cmd build --config src-tauri\engine-sidecar.conf.json --config build-version.json || exit /b 1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\Export-WindowsInstaller.ps1 -Version "%PBSGUI_INSTALLER_VERSION%" -Variant Offline || exit /b 1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-server-core.ps1 -SkipBuild -IncludeDesktop || exit /b 1

echo.
echo Installer written to dist\pbsgui_%PBSGUI_INSTALLER_VERSION%_x64-setup.exe
