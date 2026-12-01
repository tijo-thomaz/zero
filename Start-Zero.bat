@echo off
title ZERO AI
cd /d "%~dp0"
if not exist ".\target\release\zero.exe" (
    echo [ZERO] Release binary not found. Running Install-Zero.bat first...
    call "%~dp0Install-Zero.bat"
    exit /b %errorlevel%
)
.\target\release\zero.exe voice
pause
