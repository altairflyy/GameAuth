@echo off
setlocal
title GameAuth — Guided Setup (Zero-Admin)

set "BIN=%~dp0gameauth.exe"
if not exist "%BIN%" set "BIN=%~dp0..\target\release\gameauth.exe"
if not exist "%BIN%" set "BIN=%LOCALAPPDATA%\GameAuth\bin\gameauth.exe"

if not exist "%BIN%" (
    echo ERROR: gameauth.exe was not found next to this script.
    echo Please extract the full GameAuth release ZIP before running setup.
    echo.
    pause
    exit /b 1
)

"%BIN%" setup
echo.
pause
