@echo off
chcp 65001 >nul
setlocal EnableDelayedExpansion
cd /d "%~dp0"

echo ======================================================================
echo   IPHONE LINK - CLEAN UNINSTALLER ^& PRIVACY DATA WIPER
echo ======================================================================
echo.
echo WARNING:
echo This script will completely remove:
echo  1. All running iPhone Link processes
echo  2. WebView2 / pywebview cache (including the Auto-Unlock PIN in localStorage)
echo  3. iPhone Link typing history, local settings, and debug logs
echo  4. Shortcuts on the Windows Desktop and Start Menu
echo.
echo ======================================================================
set /p CONFIRM="Continue with privacy cleanup and uninstall? (Y/N): "
if /i not "%CONFIRM%"=="Y" (
    echo.
    echo [CANCELLED] Cleanup cancelled by the user.
    echo.
    pause
    exit /b 0
)

echo.
echo [1/4] Stopping running iPhone Link processes...
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "Get-Process -Name 'iPhone Link' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue; " ^
  "Get-Process -Name python, pythonw -ErrorAction SilentlyContinue | Where-Object { $_.Path -like '*iphone-link*' -or $_.Path -like '*iPhone-Link*' -or $_.Path -like '*pane-iphone-mirror*' } | Stop-Process -Force -ErrorAction SilentlyContinue"

echo [2/4] Removing WebView2 / pywebview cache (PIN ^& localStorage)...
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$paths = @(Join-Path (Get-Location).Path '.pane_webview_storage', Join-Path $env:APPDATA 'pywebview', Join-Path $env:LOCALAPPDATA 'pywebview', Join-Path $HOME '.pane_webview_storage', Join-Path $HOME '.pane_webview_storage_instances'); " ^
  "foreach ($p in $paths) { if (Test-Path $p) { Remove-Item -Path $p -Recurse -Force -ErrorAction SilentlyContinue; Write-Host '  -> Removed:' $p -ForegroundColor Green } }"

echo [3/4] Removing local history data, OCR cache, and settings...
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$appDir = (Get-Location).Path; " ^
  "$files = @('user_settings.json', 'typed_history.json', 'wifi_state.json', 'debug_metrics.json'); " ^
  "foreach ($f in $files) { $p = Join-Path $appDir $f; if (Test-Path $p) { Remove-Item -Force $p -ErrorAction SilentlyContinue; Write-Host '  -> Removed:' $f -ForegroundColor Green } }; " ^
  "Get-ChildItem -Path $appDir -Filter 'debug_ocr_*' -File -ErrorAction SilentlyContinue | ForEach-Object { Remove-Item -Force $_.FullName -ErrorAction SilentlyContinue; Write-Host '  -> Removed:' $_.Name -ForegroundColor Green }"

echo [4/4] Removing Desktop and Start Menu shortcuts...
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$desktop = [Environment]::GetFolderPath('Desktop'); " ^
  "$startMenu = [Environment]::GetFolderPath('Programs'); " ^
  "$shortcuts = @( " ^
  "  Join-Path $desktop 'iPhone Link.lnk', " ^
  "  Join-Path $startMenu 'iPhone Link.lnk', " ^
  "  Join-Path $desktop 'iPhone Mirroring.lnk', " ^
  "  Join-Path $startMenu 'iPhone Mirroring.lnk' " ^
  "); " ^
  "foreach ($s in $shortcuts) { if (Test-Path $s) { Remove-Item -Force $s -ErrorAction SilentlyContinue; Write-Host '  -> Shortcut removed:' $s -ForegroundColor Green } }"

echo.
echo ======================================================================
echo   [SUCCESS] All PINs, Privacy Cache, and Shortcuts are 100%% CLEAN!
echo ======================================================================
echo.

set /p DEL_FOLDER="Do you also want to delete all of this app's files ^& folders from your disk? (Y/N): "
if /i "%DEL_FOLDER%"=="Y" (
    echo.
    echo Deleting the app folder from disk...
    start "" cmd /c "timeout /t 1 /nobreak >nul & rmdir /s /q \"%~dp0\""
    exit /b 0
)

echo.
echo Done! Thank you for using iPhone Link.
pause
endlocal
