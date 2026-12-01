@echo off
title ZERO AI — Windows Setup
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Install-Zero.ps1"
echo.
pause
