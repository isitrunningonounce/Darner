@echo off
setlocal
title Darner - Series S (Keyboard + Mouse)
set "DARNER_ROOT=%~dp0"
if "%DARNER_ROOT:~-1%"=="\" set "DARNER_ROOT=%DARNER_ROOT:~0,-1%"

if exist "%DARNER_ROOT%\darner.exe" goto :have_darner
echo ERROR: darner.exe not found in:
echo   %DARNER_ROOT%
echo Put this .bat file in the same folder as darner.exe.
pause
exit /b 1
:have_darner

rem The game beside darner.exe first (darner.exe in the game folder), else the folder in game-dir.txt.
set "DARNER_GAME_EXE=%DARNER_ROOT%\game_scarlett_master.exe"
if exist "%DARNER_GAME_EXE%" goto :have_game
if exist "%DARNER_ROOT%\game-dir.txt" goto :read_game_dir
echo ERROR: game_scarlett_master.exe is not beside darner.exe, and there is no game-dir.txt.
echo Put darner.exe and these .bat files into the game folder,
echo or run 1-Select-Game-Folder.bat to choose the game folder.
pause
exit /b 1

:read_game_dir
rem game-dir.txt is UTF-8 (written by 1-Select-Game-Folder.bat): read it with code page 65001, then restore.
set "DARNER_OLD_CP="
for /f "tokens=2 delims=:." %%c in ('chcp') do set /a "DARNER_OLD_CP=%%c"
chcp 65001 >nul
set /p "DARNER_GAME_DIR="<"%DARNER_ROOT%\game-dir.txt"
if defined DARNER_OLD_CP chcp %DARNER_OLD_CP% >nul
set "DARNER_GAME_DIR=%DARNER_GAME_DIR:"=%"
if "%DARNER_GAME_DIR:~-1%"=="\" set "DARNER_GAME_DIR=%DARNER_GAME_DIR:~0,-1%"
set "DARNER_GAME_EXE=%DARNER_GAME_DIR%\game_scarlett_master.exe"
if exist "%DARNER_GAME_EXE%" goto :have_game
echo ERROR: game_scarlett_master.exe not found at:
echo   %DARNER_GAME_EXE%
echo Please re-run 1-Select-Game-Folder.bat and pick the correct folder.
pause
exit /b 1

:have_game
set "DARNER_CONTROLS=mnk"
set "DARNER_PROMPTS=keys"
set "DARNER_MOUSE_CAMERA=direct"
set "DARNER_KEYBOARD_DRIVING=1"
set "DARNER_VEHICLE_AUTO_CENTER=0"
set "DARNER_DISPLAY_MODE=borderless"
set "DARNER_PRELOAD_THREADS=high"

echo Starting Darner (Series S, Keyboard + Mouse)...
echo Game:     %DARNER_GAME_EXE%
echo Mode:     Keyboard + Mouse (PC key prompts, direct 1:1 mouse, keyboard driving)
echo In-game:  F1 = Settings, F3 = Stats panel, F7 = 1st-Person, Alt+Enter = Fullscreen
echo Settings, saves and logs stay in the Darner folder (darner.exe config shows where).
echo.

"%DARNER_ROOT%\darner.exe" run "%DARNER_GAME_EXE%" --console series-s --execute
set "RC=%ERRORLEVEL%"
if "%RC%"=="0" exit /b 0
echo.
echo Darner ended with code %RC%. Bundling the logs for a bug report:
"%DARNER_ROOT%\darner.exe" zip-logs
echo Attach the zip named above to your report. Review it for personal information first.
pause
exit /b %RC%
