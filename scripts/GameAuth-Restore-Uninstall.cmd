@echo off
setlocal
title GameAuth — Full Environment Restore & Uninstall

echo ============================================================
echo   GameAuth — Full Environment Restore ^& Uninstall
echo ============================================================
echo.
echo This will cleanly revert EVERY change made by GameAuth:
echo   - Disable all HKCU URI hooks (Epic / Ubisoft)
echo   - Restore Ubisoft Connect settings.yaml from .gameauth.bak
echo   - Restore Battle.net.config from .gameauth.bak
echo   - Restore Steam LaunchOptions from .gameauth.bak
echo   - Clear saved DPAPI vault credentials ^& logs
echo   - Remove %%LOCALAPPDATA%%\GameAuth
echo.
set /p CONFIRM=Proceed with full restore and uninstall? [Y/n]: 
if /i "%CONFIRM%"=="n" (
    echo.
    echo Cancelled. Nothing was changed.
    pause
    exit /b 0
)

echo.
set "BIN=%~dp0gameauth.exe"
if not exist "%BIN%" set "BIN=%~dp0bin\gameauth.exe"
if not exist "%BIN%" set "BIN=%~dp0..\target\release\gameauth.exe"
if not exist "%BIN%" set "BIN=%LOCALAPPDATA%\GameAuth\bin\gameauth.exe"

if not exist "%BIN%" (
    echo ERROR: gameauth.exe was not found.
    echo Cannot run automated restore without gameauth.exe.
    echo.
    pause
    exit /b 1
)

"%BIN%" restore-all --purge
echo.
echo Your PC has been restored to its original pre-GameAuth state.
echo You may safely delete this folder now.
echo.
pause
