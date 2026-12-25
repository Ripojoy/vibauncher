@echo off
setlocal
chcp 65001 >nul
cd /d "%~dp0"

set "RELEASE_EXE=%~dp0src-tauri\target\release\vibauncher.exe"
if exist "%RELEASE_EXE%" (
  start "" "%RELEASE_EXE%"
  exit /b 0
)

where npx >nul 2>nul
if not errorlevel 1 (
  echo Релизная сборка не найдена, запускаю Vibauncher в режиме разработки...
  call npx tauri dev
  exit /b %errorlevel%
)

echo Vibauncher ещё не собран.
echo Выполните в этой папке:
echo     npx tauri build
echo После сборки запустите launch.bat снова.
pause
exit /b 1
